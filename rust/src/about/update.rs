//! Portable releases are staged in a new private directory. Never replace the running
//! application, a package-manager installation, or user files in the current directory.
use super::{VERSION, binary::validate_binary, network::REPO, package, version};
use ring::signature;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use tempfile::TempDir;
use url::Url;

const KEY: Option<&str> = option_env!("CANVASTTY_RELEASE_PUBLIC_KEY");
const MAX: u64 = 256 * 1024 * 1024;
const SUMS: &str = "SHA256SUMS";
const SIG: &str = "SHA256SUMS.sig";
static RESTART: OnceLock<PathBuf> = OnceLock::new();
type Result<T> = std::result::Result<T, String>;
fn err(e: impl ToString) -> String {
    e.to_string()
}

pub(super) fn stable(s: &str) -> Option<([u32; 3], Option<u64>)> {
    if let Some((base, fix)) = s.split_once("-hotfix.") {
        if fix.is_empty()
            || fix.len() > 19
            || (fix.len() > 1 && fix.starts_with('0'))
            || !fix.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        Some((version(base)?, Some(fix.parse().ok()?)))
    } else {
        Some((version(s)?, None))
    }
}

pub(super) fn digest(data: &[u8], name: &str) -> Result<[u8; 32]> {
    let mut lines = std::str::from_utf8(data)
        .map_err(err)?
        .lines()
        .filter_map(|line| {
            let (sha, file) = line.split_once("  ")?;
            (file == name).then_some(sha)
        });
    let mut bytes = [0; 32];
    let value = lines.next().ok_or("Missing package checksum")?;
    if lines.next().is_some() {
        return Err("Duplicate package checksum".into());
    }
    hex::decode_to_slice(value, &mut bytes).map_err(err)?;
    Ok(bytes)
}

fn verify_signature(key: &str, v: &str, manifest: &[u8], sig: &[u8]) -> Result<()> {
    let mut bytes = [0; 32];
    hex::decode_to_slice(key, &mut bytes).map_err(|_| "Invalid release public key")?;
    let mut data = format!("CanvasTTY Rust v{v}\n").into_bytes();
    data.extend_from_slice(manifest);
    signature::UnparsedPublicKey::new(&signature::ED25519, bytes)
        .verify(&data, sig)
        .map_err(|_| "Invalid release signature".into())
}

fn redirect(value: &str) -> Option<Url> {
    let u = Url::parse(value).ok()?;
    (u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.fragment().is_none()
        && matches!(
            u.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        ))
    .then_some(u)
}

fn fetch(v: &str, name: &str) -> Result<ureq::Body> {
    let repo = crate::market::repository(REPO)?;
    if stable(v).ok_or("Invalid version")? <= stable(VERSION).unwrap()
        || ![package(), SUMS, SIG].contains(&name)
        || name.is_empty()
    {
        return Err("Invalid update request".into());
    }
    let client = crate::market::client();
    let mut url = format!("https://github.com/{repo}/releases/download/v{v}/{name}");
    for attempt in 0..2 {
        let response = client
            .get(&url)
            .config()
            .timeout_connect(Some(Duration::from_secs(12)))
            .timeout_global(Some(Duration::from_secs(300)))
            .build()
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|_| "Could not download release asset")?;
        if response.status().as_u16() == 200 {
            return Ok(response.into_body());
        }
        if attempt != 0 || !response.status().is_redirection() {
            break;
        }
        url = response
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .and_then(redirect)
            .ok_or("Unexpected release redirect")?
            .into();
    }
    Err("Invalid release download".into())
}

pub(super) struct Download {
    pub rx: mpsc::Receiver<Result<Package>>,
    size: u64,
    bytes: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}
impl Download {
    pub fn start(v: String, size: u64, ctx: eframe::egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        let job = Self {
            rx,
            size,
            bytes: Arc::default(),
            stop: Arc::default(),
        };
        let (progress, stop) = (job.bytes.clone(), job.stop.clone());
        std::thread::spawn(move || {
            let _ = tx.send(download(&v, size, &progress, &stop));
            ctx.request_repaint();
        });
        job
    }
    pub fn fraction(&self) -> f32 {
        self.bytes.load(Ordering::Relaxed) as f32 / self.size.max(1) as f32
    }
}
impl Drop for Download {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(super) struct Package {
    pub archive: PathBuf,
    ready: Option<(TempDir, PathBuf)>,
}
impl Package {
    pub fn signed(&self) -> bool {
        self.ready.is_some()
    }
    pub fn arm(self) -> bool {
        let Some((dir, program)) = self.ready else {
            return false;
        };
        if RESTART.set(program).is_err() {
            return false;
        }
        let _ = dir.keep();
        true
    }
}
pub(crate) fn restart() -> io::Result<()> {
    if let Some(exe) = RESTART.get() {
        let mut cmd = std::process::Command::new(exe);
        if *crate::profile::TESTING {
            cmd.arg("--test-profile");
        }
        cmd.spawn()?;
    }
    Ok(())
}
fn download(v: &str, size: u64, progress: &AtomicU64, stop: &AtomicBool) -> Result<Package> {
    if size == 0 || size > MAX {
        return Err("Invalid package size".into());
    }
    let manifest = fetch(v, SUMS)?
        .with_config()
        .limit(65536)
        .read_to_vec()
        .map_err(err)?;
    if let Some(key) = KEY {
        let sig = fetch(v, SIG)?
            .with_config()
            .limit(64)
            .read_to_vec()
            .map_err(err)?;
        verify_signature(key, v, &manifest, &sig)?;
    }
    let mut body = fetch(v, package())?;
    stage(v, size, &manifest, body.as_reader(), progress, stop)
}
pub(super) fn local(archive: PathBuf) -> Result<Package> {
    use crate::material_text::{read, regular};
    let Some(key) = KEY else {
        return Ok(Package {
            archive,
            ready: None,
        });
    };
    let v = archive
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .ok_or("Missing release version")?;
    if stable(v).ok_or("Invalid release version")? <= stable(VERSION).unwrap() {
        return Err("Not a newer version".into());
    }
    let manifest = read(regular(&archive.with_file_name(SUMS))?, 65536)?;
    let sig = read(regular(&archive.with_file_name(SIG))?, 64)?;
    verify_signature(key, v, &manifest, &sig)?;
    let input = regular(&archive)?;
    stage(
        v,
        input.metadata().map_err(err)?.len(),
        &manifest,
        input,
        &AtomicU64::new(0),
        &AtomicBool::new(false),
    )
}
fn stage(
    v: &str,
    size: u64,
    manifest: &[u8],
    input: impl Read,
    progress: &AtomicU64,
    stop: &AtomicBool,
) -> Result<Package> {
    if size == 0 || size > MAX {
        return Err("Invalid package size".into());
    }
    let expected = digest(manifest, package())?;
    let base = crate::profile::data()
        .ok_or("No local data folder")?
        .join("updates");
    fs::create_dir_all(&base).map_err(err)?;
    let staging = tempfile::Builder::new()
        .prefix(&format!("v{v}-"))
        .tempdir_in(&base)
        .map_err(err)?;
    let archive = staging.path().join(package());
    let mut output = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&archive)
        .map_err(err)?;
    copy_verified(input, &mut output, size, expected, progress, stop)?;
    output.sync_all().map_err(err)?;
    fs::write(staging.path().join(SUMS), manifest).map_err(err)?;
    if stop.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let ready = if KEY.is_some() {
        let exe = unpack(output, staging.path(), package())?;
        Some((staging, exe))
    } else {
        let _ = staging.keep();
        None
    };
    Ok(Package { archive, ready })
}

fn copy_verified(
    mut input: impl Read,
    mut output: impl Write,
    size: u64,
    expected: [u8; 32],
    progress: &AtomicU64,
    stop: &AtomicBool,
) -> Result<()> {
    let mut hash = Sha256::new();
    let mut read = 0;
    let mut block = [0; 65536];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let n = input.read(&mut block).map_err(err)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > size {
            return Err("Package larger than expected".into());
        }
        output.write_all(&block[..n]).map_err(err)?;
        hash.update(&block[..n]);
        progress.store(read, Ordering::Relaxed);
    }
    if read != size || hash.finalize()[..] != expected {
        return Err("Package checksum mismatch".into());
    }
    Ok(())
}

fn unpack(mut archive: File, base: &Path, name: &str) -> Result<PathBuf> {
    let platform = name
        .strip_prefix("CanvasTTY-Rust-")
        .and_then(|s| s.strip_suffix(".zip").or_else(|| s.strip_suffix(".tar.gz")))
        .ok_or("Unexpected package name")?
        .trim_end_matches("-light");
    let exe = if platform.starts_with("Windows-") {
        "canvastty-rs.exe"
    } else if platform.starts_with("macOS-") {
        "CanvasTTY Rust.app/Contents/MacOS/canvastty-rs"
    } else {
        "canvastty-rs"
    };
    let root = base.join("CanvasTTY-Rust");
    fs::create_dir(&root).map_err(err)?;
    const UNPACKED: u64 = 768 * 1024 * 1024;
    let mut budget = UNPACKED;
    let mut store = |path: &str, size: u64, reader: &mut dyn Read| -> Result<()> {
        let relative = path
            .strip_prefix("CanvasTTY-Rust/")
            .ok_or("Incorrect package root")?;
        if relative.len() > 512
            || relative.split('/').any(|p| {
                let stem = p.split('.').next().unwrap_or_default().to_ascii_uppercase();
                p.is_empty()
                    || p.ends_with(['.', ' '])
                    || matches!(stem.as_str(), "NUL" | "CON" | "AUX" | "PRN")
                    || ((stem.starts_with("LPT") || stem.starts_with("COM")) && stem.len() == 4)
            })
        {
            return Err("Unsupported package file name".into());
        }
        let destination = root.join(crate::manifest::safe_relative(relative)?);
        budget = budget
            .checked_sub(size)
            .ok_or("Release unpacking limit exceeded")?;
        fs::create_dir_all(destination.parent().unwrap()).map_err(err)?;
        let mut out = File::create_new(&destination).map_err(err)?;
        if io::copy(&mut reader.take(size + 1), &mut out).map_err(err)? != size {
            return Err("Incomplete release".into());
        }
        #[cfg(unix)]
        if relative == exe {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(err)?;
        }
        Ok(())
    };
    archive.rewind().map_err(err)?;
    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(archive).map_err(err)?;
        if zip.len() > 2048 {
            return Err("Too many ZIP entries".into());
        }
        for i in 0..zip.len() {
            let mut item = zip.by_index(i).map_err(err)?;
            if !item.is_file() || item.is_symlink() || item.enclosed_name().is_none() {
                return Err("Unexpected ZIP entry".into());
            }
            let path = item.name().map_err(err)?.into_owned();
            store(&path, item.size(), &mut item)?;
        }
    } else {
        let decoder = flate2::read::GzDecoder::new(archive).take(UNPACKED + 2 * 1024 * 1024);
        let mut tar = tar::Archive::new(decoder);
        for (i, entry) in tar.entries().map_err(err)?.enumerate() {
            let mut entry = entry.map_err(err)?;
            if i >= 2048 || !entry.header().entry_type().is_file() {
                return Err("Unexpected TAR entry".into());
            }
            let path = entry.path().map_err(err)?.into_owned();
            store(
                path.to_str().ok_or("Release paths must be UTF-8")?,
                entry.size(),
                &mut entry,
            )?;
        }
    }
    let binary = root.join(exe);
    validate_binary(&binary, platform).map_err(err)?;
    if platform.starts_with("Windows-") {
        validate_binary(&root.join("WebView2Loader.dll"), platform).map_err(err)?;
    }
    if platform.starts_with("macOS-")
        && !root
            .join("CanvasTTY Rust.app/Contents/Info.plist")
            .is_file()
    {
        return Err("Missing macOS application manifest".into());
    }
    Ok(binary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn hotfixes_follow_the_base_release_but_do_not_change_plugin_versions() {
        assert!(stable("2.2.2") < stable("2.2.2-hotfix.0"));
        assert!(stable("2.2.2-hotfix.10") > stable("2.2.2-hotfix.9"));
        assert!(stable("2.2.3") > stable("2.2.2-hotfix.10"));
        for s in [
            "2.2.2-rc.1",
            "2.2.2-hotfix.01",
            "3.2.1-hotfix.",
            "2.2.2-hotfix.-1",
            "2.3.4-hotfix.1/extra",
        ] {
            assert!(stable(s).is_none());
        }
        assert!(version("2.2.2-hotfix.0").is_none());
    }
    #[test]
    fn checksum_requires_one_exact_platform_and_signature_binds_version() {
        let manifest = format!("{:x}  {}\n", Sha256::digest(b"package"), package());
        let data = manifest.as_bytes();
        assert!(digest(data, package()).is_ok());
        assert!(digest(data, "wrong-platform").is_err());
        assert!(digest(&data.repeat(2), package()).is_err());
        let pk = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pk.as_ref()).unwrap();
        let signed = pair.sign(format!("CanvasTTY Rust v1.0.1\n{manifest}").as_bytes());
        let key = hex::encode(pair.public_key().as_ref());
        assert!(verify_signature(&key, "1.0.1", data, signed.as_ref()).is_ok());
        assert!(verify_signature(&key, "1.0.2", data, signed.as_ref()).is_err());
        assert!(verify_signature(&key, "1.0.1", b"changed", signed.as_ref()).is_err());
        assert!(verify_signature("", "1.0.1", data, signed.as_ref()).is_err());
    }
    #[test]
    fn download_rejects_external_redirects_truncation_and_cancellation() {
        assert!(
            redirect("https://release-assets.githubusercontent.com/asset/x?key=example").is_some()
        );
        for url in [
            "https://evil.example/a",
            "https://objects.githubusercontent.com.evil.example/",
            "https://a@objects.githubusercontent.com/",
            "http://objects.githubusercontent.com/",
            "file:///tmp/a",
        ] {
            assert!(redirect(url).is_none());
        }
        let data = vec![2; 130000];
        let expected: [u8; 32] = Sha256::digest(&data).into();
        let progress = AtomicU64::new(0);
        let stop = AtomicBool::new(false);
        let mut out = Vec::new();
        let size = data.len() as u64;
        copy_verified(data.as_slice(), &mut out, size, expected, &progress, &stop).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), size);
        assert_eq!(data, out);
        for (n, digest) in [(size + 1, expected), (size - 1, expected), (size, [0; 32])] {
            assert!(
                copy_verified(data.as_slice(), io::sink(), n, digest, &progress, &stop).is_err()
            );
        }
        stop.store(true, Ordering::Relaxed);
        assert!(
            copy_verified(
                data.as_slice(),
                io::sink(),
                size,
                expected,
                &progress,
                &stop
            )
            .is_err()
        );
    }
    fn portable_zip(extra: Option<&str>) -> File {
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        let mut pe = [0; 96];
        pe[0..2].copy_from_slice(b"MZ");
        pe[60] = 64;
        pe[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        for entry in [
            Some("CanvasTTY-Rust/canvastty-rs.exe"),
            Some("CanvasTTY-Rust/WebView2Loader.dll"),
            extra,
        ]
        .into_iter()
        .flatten()
        {
            zip.start_file(entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&pe).unwrap();
        }
        zip.finish().unwrap()
    }
    #[test]
    fn portable_zip_stays_in_a_new_directory_and_requires_the_matching_architecture() {
        let temp = tempfile::tempdir().unwrap();
        let name = "CanvasTTY-Rust-Windows-x64.zip";
        let exe = unpack(portable_zip(None), temp.path(), name).unwrap();
        assert_eq!(
            exe,
            temp.path().join("CanvasTTY-Rust").join("canvastty-rs.exe")
        );
        assert!(unpack(portable_zip(None), temp.path(), name).is_err());
        assert!(
            unpack(
                portable_zip(None),
                tempfile::tempdir().unwrap().path(),
                "CanvasTTY-Rust-Windows-arm64.zip"
            )
            .is_err()
        );
        for file in [
            "other/a",
            "CanvasTTY-Rust/../escape.txt",
            "CanvasTTY-Rust/COM1.log",
            "CanvasTTY-Rust/x:stream",
            "CanvasTTY-Rust/a\\b",
        ] {
            let dir = tempfile::tempdir().unwrap();
            assert!(
                unpack(portable_zip(Some(file)), dir.path(), name).is_err(),
                "{file}"
            );
            assert!(!dir.path().join("escape.txt").exists());
        }
    }
    #[test]
    fn linux_tar_requires_regular_entries_and_preserves_executable_mode() {
        for link in [false, true] {
            let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
                tempfile::tempfile().unwrap(),
                flate2::Compression::fast(),
            ));
            let mut elf = [0; 24];
            elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
            elf[18] = 62;
            let mut h = tar::Header::new_gnu();
            h.set_size(elf.len() as u64);
            h.set_entry_type(if link {
                tar::EntryType::Symlink
            } else {
                tar::EntryType::Regular
            });
            h.set_cksum();
            tar.append_data(&mut h, "CanvasTTY-Rust/canvastty-rs", elf.as_slice())
                .unwrap();
            let input = tar.into_inner().unwrap().finish().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let result = unpack(input, dir.path(), "CanvasTTY-Rust-Linux-x86_64.tar.gz");
            assert_eq!(result.is_ok(), !link, "{result:?}");
            #[cfg(unix)]
            if let Ok(exe) = result {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(exe.metadata().unwrap().permissions().mode() & 0o777, 0o755);
            }
        }
    }
}
