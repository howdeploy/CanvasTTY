//! Package the application. The galleries fetch additional themes on demand.
use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use zip::{ZipWriter, write::SimpleFileOptions};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(target_os = "linux")]
fn debian(files: &[(PathBuf, PathBuf)], output: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir_in(output.parent().ok_or("Missing destination")?)?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755))?;
    let write = |relative: &Path, bytes: &[u8], mode| -> io::Result<()> {
        let dest = root.path().join(relative);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::write(&dest, bytes)?;
        fs::set_permissions(dest, fs::Permissions::from_mode(mode))
    };
    let control = include_str!("../packaging/debian-control");
    if !control
        .lines()
        .any(|line| line == concat!("Version: ", env!("CARGO_PKG_VERSION")))
    {
        return Err("Debian and Cargo versions differ".into());
    }
    write(Path::new("DEBIAN/control"), control.as_bytes(), 0o644)?;
    write(
        Path::new("usr/share/applications/canvastty-rs.desktop"),
        include_bytes!("../packaging/canvastty-rs.desktop"),
        0o644,
    )?;
    write(
        Path::new("usr/share/icons/hicolor/64x64/apps/canvastty-rs.png"),
        include_bytes!(concat!(env!("OUT_DIR"), "/icon-64.png")),
        0o644,
    )?;
    for (file, path) in files {
        let exe = path == Path::new("canvastty-rs");
        let dir = if exe {
            "usr/bin"
        } else {
            "usr/share/doc/canvastty-rs"
        };
        write(
            &Path::new(dir).join(path),
            &fs::read(file)?,
            if exe { 0o755 } else { 0o644 },
        )?;
    }
    let status = std::process::Command::new("dpkg-deb")
        .args(["--root-owner-group", "-Zgzip", "-z9", "--build"])
        .arg(root.path())
        .arg(output)
        .status()?;
    if !status.success() {
        return Err("dpkg-deb failed".into());
    }
    Ok(())
}

// Sign the staged bundle, never the input executable. Preserve the resource
// seal so that the archive can be verified immediately after extraction.
#[cfg(target_os = "macos")]
fn sign_mac_app(files: &mut Vec<(PathBuf, PathBuf)>) -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    let app = Path::new("CanvasTTY Rust.app");
    for (source, relative) in files.iter_mut() {
        if relative.starts_with(app) {
            let copy = dir.path().join(&*relative);
            fs::create_dir_all(copy.parent().unwrap())?;
            fs::copy(&*source, &copy)?;
            *source = copy;
        }
    }
    for args in [
        &["--force", "--sign", "-", "--timestamp=none"][..],
        &["--verify", "--strict"][..],
    ] {
        if !std::process::Command::new("/usr/bin/codesign")
            .args(args)
            .arg(dir.path().join(app))
            .status()?
            .success()
        {
            return Err("macOS application signing or verification failed".into());
        }
    }
    let seal = app.join("Contents/_CodeSignature/CodeResources");
    files.push((dir.path().join(&seal), seal));
    Ok(dir)
}

#[path = "../src/about/binary.rs"]
mod binary;
use binary::validate_binary;
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let platform = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or("Expected Linux-x86_64, Debian-amd64, Windows-x64 or macOS-arm64")?;
    let release = PathBuf::from(args.next().ok_or("Missing release directory")?);
    let dest = PathBuf::from(args.next().ok_or("Missing package directory")?);
    let (executable, name, ext) = match platform.as_str() {
        #[cfg(target_os = "linux")]
        "Debian-amd64" => ("canvastty-rs", "canvastty-rs", "deb"),
        "Linux-x86_64" | "Linux-aarch64" => ("canvastty-rs", "canvastty-rs", "tar.gz"),
        "Windows-x64" | "Windows-arm64" => ("canvastty-rs.exe", "canvastty-rs.exe", "zip"),
        "macOS-arm64" | "macOS-x86_64" => (
            "canvastty-rs",
            "CanvasTTY Rust.app/Contents/MacOS/canvastty-rs",
            "zip",
        ),
        _ => return Err("Unknown target".into()),
    };
    validate_binary(&release.join(executable), &platform)?;
    let file_name = if ext == "deb" {
        format!("canvastty-rs_{}_amd64.deb", env!("CARGO_PKG_VERSION"))
    } else {
        format!("CanvasTTY-Rust-{platform}.{ext}")
    };
    fs::create_dir_all(&dest)?;
    let target = dest.join(&file_name);
    if target.try_exists()? {
        return Err(format!("File already exists: {}", target.display()).into());
    }
    let mut files = vec![(release.join(executable), PathBuf::from(name))];
    for doc in [
        "LICENSE",
        "README.md",
        "README.ru.md",
        "MAP.md",
        "BUILD.md",
        "VM-CHECKS.md",
        "rust/PLAN.md",
        "rust/research/agents.md",
        "rust/research/browser.md",
        "rust/research/duo.md",
        "rust/research/duo-sessions.md",
        "rust/research/custom-skins.md",
        "rust/research/files.md",
        "rust/research/mascots.md",
        "rust/research/terminal.md",
        "assets/README.md",
        "assets/chromium/README.md",
        "assets/providers.md",
        "dom/README.md",
        "hooks/README.md",
        "mobile/README.md",
        "plugin/README.md",
        "rtc/README.md",
        "assets/InstrumentSans-OFL.txt",
        "assets/NotoSansSC-OFL.txt",
        "assets/Lucide-LICENSE.txt",
        "assets/chromium/LICENSE",
        "assets/ghostty/LICENSE",
    ] {
        files.push((doc.into(), doc.into()));
    }
    if platform.starts_with("Windows") {
        let dll = PathBuf::from("WebView2Loader.dll");
        let loader = args
            .next()
            .map(PathBuf::from)
            .unwrap_or_else(|| release.join(&dll));
        validate_binary(&loader, &platform)?;
        files.push((loader, dll))
    }
    if platform.starts_with("macOS") {
        files.push((
            "packaging/Info.plist".into(),
            "CanvasTTY Rust.app/Contents/Info.plist".into(),
        ));
        files.push((
            "packaging/icon.icns".into(),
            "CanvasTTY Rust.app/Contents/Resources/icon.icns".into(),
        ));
    }
    #[cfg(target_os = "macos")]
    let _staging = platform
        .starts_with("macOS")
        .then(|| sign_mac_app(&mut files))
        .transpose()?;
    let mut temp = tempfile::NamedTempFile::new_in(&dest)?;
    let root = Path::new("CanvasTTY-Rust");
    if ext == "deb" {
        #[cfg(target_os = "linux")]
        debian(&files, temp.path())?;
    } else if ext == "tar.gz" {
        let mut archive = tar::Builder::new(GzEncoder::new(&mut temp, Compression::best()));
        for (from, to) in files {
            let mut f = fs::File::open(&from)?;
            let mut h = tar::Header::new_gnu();
            h.set_mode(if to == Path::new(name) { 0o755 } else { 0o644 });
            h.set_size(f.metadata()?.len());
            h.set_cksum();
            archive.append_data(&mut h, root.join(to), &mut f)?
        }
        archive.into_inner()?.finish()?;
    } else {
        let mut zip = ZipWriter::new(&mut temp);
        for (from, to) in files {
            let opts = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .compression_level(Some(9))
                .unix_permissions(if to == Path::new(name) { 0o755 } else { 0o644 });
            zip.start_file(
                root.join(to)
                    .to_str()
                    .ok_or("Invalid archive path")?
                    .replace('\\', "/"),
                opts,
            )?;
            io::copy(&mut fs::File::open(from)?, &mut zip)?;
        }
        zip.finish()?;
    }
    temp.flush()?;
    temp.reopen()?.sync_all()?;
    temp.persist_noclobber(&target)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644))?;
    }
    let mut hash = Sha256::new();
    let bytes = io::copy(&mut fs::File::open(&target)?, &mut hash)?;
    let line = format!("{:x}  {file_name}", hash.finalize());
    let mut sums = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dest.join("SHA256SUMS"))?;
    writeln!(sums, "{line}")?;
    println!("{line} ({bytes} bytes)");
    Ok(())
}

#[test]
fn packager_rejects_mislabeled_binary() {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), b"MZ").unwrap();
    assert!(validate_binary(file.path(), "Windows-x64").is_err());
    let mut elf = *b"\x7fELF\x02\x01..............";
    elf[18..].copy_from_slice(&[62, 0]);
    fs::write(file.path(), elf).unwrap();
    assert!(validate_binary(file.path(), "Linux-x86_64").is_ok());
    assert!(validate_binary(file.path(), "Linux-aarch64").is_err());
    assert!(validate_binary(file.path(), "macOS-arm64").is_err());
}
