use std::{env, fs, path::PathBuf, process::Command};

// In a regular PowerShell/SSH session MSVC is discovered by Cargo, but
// the resource compiler may only be present in the Windows SDK directory.
fn resource_compiler() -> PathBuf {
    println!("cargo:rerun-if-env-changed=RC");
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    if let Some(rc) = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("rc.exe"))
            .find(|file| file.is_file())
    }) {
        return rc;
    }
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };
    env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .and_then(|root| fs::read_dir(root.join("Windows Kits/10/bin")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|dir| {
            let version = dir
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let file = dir.path().join(arch).join("rc.exe");
            file.is_file().then_some((version, file))
        })
        .max_by_key(|(version, _)| version.clone())
        .map(|(_, file)| file)
        .unwrap_or_else(|| PathBuf::from("rc.exe"))
}

fn console_launcher(out: &std::path::Path) {
    let source = "src/shell_codex/launcher.rs";
    println!("cargo:rerun-if-changed={source}");
    let mut rustc = Command::new(env::var_os("RUSTC").unwrap());
    rustc
        .args(["--edition=2024", "--target"])
        .arg(env::var_os("TARGET").unwrap())
        .args(["-Copt-level=z", "-Cpanic=abort", "-Clto", "-Cstrip=symbols"]);
    if let Some(linker) = env::var_os("RUSTC_LINKER") {
        let mut flag = std::ffi::OsString::from("-Clinker=");
        flag.push(linker);
        rustc.arg(flag);
    }
    if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" {
        rustc.arg("-Ctarget-feature=+crt-static");
    }
    let status = rustc
        .arg(source)
        .arg("-o")
        .arg(out.join("codex.exe"))
        .status()
        .expect("Cannot build the Windows console launcher");
    assert!(status.success(), "Windows console launcher build failed");
}

fn main() {
    println!("cargo:rerun-if-changed=packaging/icon.icns");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let icns = include_bytes!("packaging/icon.icns");
    let mut part = &icns[8..];
    let mut pngs = Vec::new();
    while !part.is_empty() {
        let n = u32::from_be_bytes(part[4..8].try_into().unwrap()) as usize;
        if matches!(&part[..4], b"icp4" | b"icp5" | b"icp6" | b"ic07" | b"ic08") {
            pngs.push(&part[8..n]);
        }
        part = &part[n..];
    }
    assert_eq!(pngs.len(), 5);
    fs::write(out.join("icon-64.png"), pngs[2]).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    console_launcher(&out);
    let mut ico = vec![0, 0, 1, 0, pngs.len() as u8, 0];
    let mut offset = 6 + 16 * pngs.len() as u32;
    for png in &pngs {
        ico.extend([png[19], png[23], 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for png in pngs {
        ico.extend(png)
    }
    fs::write(out.join("app.ico"), ico).unwrap();
    for name in ["hand_grab.cur", "hand_grabbing.cur"] {
        println!("cargo:rerun-if-changed=assets/chromium/{name}");
        fs::copy(format!("assets/chromium/{name}"), out.join(name)).unwrap();
    }
    fs::write(
        out.join("app.rc"),
        "1 ICON \"app.ico\"\n101 CURSOR \"hand_grab.cur\"\n102 CURSOR \"hand_grabbing.cur\"\n",
    )
    .unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let mut cmd = if msvc {
        Command::new(resource_compiler())
    } else {
        Command::new(env::var_os("WINDRES").unwrap_or_else(|| "windres".into()))
    };
    let file = if msvc {
        cmd.args(["/foapp.res", "app.rc"]);
        "app.res"
    } else {
        cmd.args([
            "-F",
            "pe-x86-64",
            "-i",
            "app.rc",
            "-O",
            "coff",
            "-o",
            "app.o",
        ]);
        "app.o"
    };
    let status = cmd.current_dir(&out).status().unwrap_or_else(|error|
        panic!("Cannot start {:?}: {error}. Set RC to the Windows SDK rc.exe path for MSVC, or WINDRES for GNU.",cmd.get_program()));
    assert!(status.success(), "Resource compiler failed: {status}");
    println!("cargo:rustc-link-arg={}", out.join(file).display());
}
