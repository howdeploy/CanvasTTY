//! Build the data shipped alongside the Rust executables. No Electron runtime is used.
#[path = "assets/catalog.rs"]
mod catalog;
use flate2::{Compression, write::GzEncoder};
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!(
            "{} exited with {status}",
            command.get_program().to_string_lossy()
        )
        .into());
    }
    Ok(())
}

fn wasm(module: &str) -> Result<()> {
    if module == "hooks" {
        wasm("container_pi")?;
    }
    let (binary, target, name) = match module {
        "dom" => ("page", "no-modules", "canvas"),
        "plugin" | "rtc" => (module, "no-modules", "canvas"),
        "hooks" => ("hooks", "experimental-nodejs-module", "gate"),
        "container_pi" => ("container_pi", "experimental-nodejs-module", "pi"),
        "mobile" => ("mobile", "web", "app"),
        _ => return Err("Unknown WebAssembly module".into()),
    };
    let version = Command::new("wasm-bindgen").arg("--version").output()?;
    if !version.status.success()
        || String::from_utf8_lossy(&version.stdout).trim() != "wasm-bindgen 0.2.130"
    {
        return Err("Install wasm-bindgen-cli 0.2.130".into());
    }
    let src = Path::new("target/wasm-assets");
    let mut flags = Vec::new();
    for (variable, replacement) in [
        ("HOME", "/build"),
        ("USERPROFILE", "/build"),
        ("CARGO_MANIFEST_DIR", "/src"),
        ("CARGO_HOME", "/cargo"),
        ("RUSTUP_HOME", "/rust"),
    ] {
        if let Ok(path) = env::var(variable)
            && !path.is_empty()
        {
            flags.push(format!("--remap-path-prefix={path}={replacement}"));
            // rustc may resolve a symlinked toolchain inside the workspace. The last match wins.
            if let Ok(real) = fs::canonicalize(&path)
                && real != Path::new(&path)
            {
                flags.push(format!(
                    "--remap-path-prefix={}={replacement}",
                    real.display()
                ));
            }
        }
    }
    let pi = module == "container_pi";
    let package = if pi { "hooks" } else { module };
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .env_remove("RUSTFLAGS")
        // Incremental desktop builds otherwise change the order of generated WASM shims.
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .args([
            "build",
            "--locked",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
            "--manifest-path",
        ])
        .arg(Path::new(package).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(src);
    let file = if pi {
        cargo.args(["--example", binary]);
        format!("examples/{binary}.wasm")
    } else {
        format!("canvastty_{binary}.wasm")
    };
    run(&mut cargo)?;
    let stage = tempfile::tempdir_in(src)?;
    run(Command::new("wasm-bindgen")
        .args([
            "--target",
            target,
            "--out-name",
            name,
            "--no-typescript",
            "--remove-name-section",
            "--remove-producers-section",
            "--out-dir",
        ])
        .arg(stage.path())
        .arg(src.join("wasm32-unknown-unknown/release").join(file)))?;
    let mut loader = fs::read_to_string(stage.path().join(format!("{name}.js")))?;
    let wasm = fs::read(stage.path().join(format!("{name}_bg.wasm")))?;
    if !wasm.starts_with(b"\0asm") || !loader.contains("wasm") {
        return Err("Invalid WebAssembly output".into());
    }
    if pi {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        // Pi inside the container can read only one temporary ES module, not the host assets.
        let original = "const wasmUrl = new URL('pi_bg.wasm', import.meta.url);\nconst wasmBytes = readFileSync(wasmUrl);";
        if !loader.contains(original) || !loader.contains("export function activate(") {
            return Err("Unexpected Pi module loader".into());
        }
        let mut gz = GzEncoder::new(Vec::new(), Compression::best());
        gz.write_all(&wasm)?;
        let bytes = STANDARD.encode(gz.finish()?);
        let script = loader
            .replace(
                "import { readFileSync } from 'node:fs';",
                "import { gunzipSync } from 'node:zlib';",
            )
            .replace(
                original,
                &format!("const wasmBytes = gunzipSync(Buffer.from('{bytes}', 'base64'));"),
            );
        if script.len() > 23000 || script.contains("readFileSync(") {
            return Err("Pi module must fit the Windows command line".into());
        }
        let dir = Path::new("assets/hooks");
        fs::create_dir_all(dir)?;
        let mut out = tempfile::NamedTempFile::new_in(dir)?;
        out.write_all(script.as_bytes())?;
        out.persist(dir.join("pi.mjs"))?;
        return Ok(());
    }
    let mobile = module == "mobile";
    if mobile {
        if !loader.contains("function __wbg_init(") {
            return Err("Unexpected wasm-bindgen loader".into());
        }
        // Only the generated browser entry point is invoked here. Rust owns the application.
        loader.push_str("\n__wbg_init().catch(() => document.getElementById(\"body\").textContent = \"Could not load the companion. Reload this page in a browser with WebAssembly enabled.\");\n");
    }
    let destination = Path::new("assets").join(module);
    fs::create_dir_all(&destination)?;
    for (suffix, data) in [(".js", loader.as_bytes()), ("_bg.wasm", &wasm[..])] {
        let mut path = format!("{name}{suffix}");
        let permissions = fs::metadata(stage.path().join(&path))?.permissions();
        let mut file = tempfile::NamedTempFile::new_in(&destination)?;
        if mobile {
            path.push_str(".gz");
            let mut gz = GzEncoder::new(&mut file, Compression::best());
            gz.write_all(data)?;
            gz.finish()?;
        } else {
            file.write_all(data)?;
        }
        let output = destination.join(path);
        file.as_file().set_permissions(permissions)?;
        file.persist(output)?;
    }
    Ok(())
}

fn author_media(assets: &Path, out: &Path) -> Result<()> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    let entries: Vec<Value> = serde_json::from_str(include_str!("../assets/author-themes.json"))?;
    if entries.len() != 6 {
        return Err("Missing author theme".into());
    }
    fs::create_dir(out.join("authors"))?;
    for theme in entries {
        let source = assets.join(format!(
            "{}-profile",
            theme["id"].as_str().ok_or("Missing author ID")?
        ));
        let manifest: Value = serde_json::from_slice(&fs::read(source.join("preset.json"))?)?;
        for (name, value) in theme["settings"].as_object().ok_or("Missing appearance")? {
            if &manifest["settings"][name] != value {
                return Err("Unexpected author settings".into());
            }
        }
        for role in ["canvas", "avatar", "clock"] {
            let entry = &theme["slots"][role];
            let file = source.join(entry["source"].as_str().ok_or("Missing author file")?);
            let package = fs::read(&file)?;
            let wallpaper: Value = serde_json::from_slice(&package)?;
            let data = STANDARD.decode(
                wallpaper["source"]["base64"]
                    .as_str()
                    .ok_or("Missing wallpaper bytes")?,
            )?;
            if hex::encode(Sha256::digest(package)) != manifest["wallpapers"][role]["sha256"]
                || hex::encode(Sha256::digest(&data)) != entry["sha256"]
                || entry["name"] != wallpaper["name"]
                || entry["recipe"] != wallpaper["recipe"]
                || entry["width"] != wallpaper["source"]["width"]
                || entry["height"] != wallpaper["source"]["height"]
            {
                return Err(format!("Mismatched author wallpaper {}", file.display()).into());
            }
            let path = out.join(entry["path"].as_str().ok_or("Missing wallpaper path")?);
            if role == "canvas" {
                if fs::read(path)? != data {
                    return Err("Canvas and author backgrounds differ".into());
                }
            } else {
                fs::write(path, data)?;
            }
        }
    }
    Ok(())
}

fn themes(upstream: &Path, dest: &Path) -> Result<()> {
    // Stage the complete data set. Never merge a partial pack into an existing installation.
    if dest.try_exists()? {
        return Err(format!("Output already exists: {}", dest.display()).into());
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let out = staging.path().canonicalize()?;
    let source = upstream.canonicalize()?;
    let renderer = source.join("src/renderer/src");
    let base = renderer.join("assets");
    let assets = source.join("assets");
    let zipdir = assets.join("live-terminal-presets");
    let catalog: Value = serde_json::from_str(include_str!("../assets/canvas-catalog.json"))?;
    if serde_json::from_slice::<Value>(&fs::read(zipdir.join("catalog.json"))?)? != catalog {
        return Err("Expected the v2.2.2 preset catalog".into());
    }
    for sub in ["canvas", "terminal", "posters", "fonts"] {
        fs::create_dir(out.join(sub))?
    }
    fs::copy(
        "assets/NotoSansSC.ttf.gz",
        out.join("fonts/NotoSansSC.ttf.gz"),
    )?;
    let terminals: Vec<Value> =
        serde_json::from_str(include_str!("../assets/terminal-catalog.json"))?;
    for row in terminals {
        let id = row["id"].as_str().ok_or("Missing terminal ID")?;
        if id == "night-coast" {
            continue;
        }
        let name = format!("{id}.webp");
        fs::copy(
            base.join("ascii-animations").join(&name),
            out.join("terminal").join(&name),
        )?;
        fs::copy(
            base.join("ascii-posters").join(&name),
            out.join("posters").join(&name),
        )?;
    }
    for scene in catalog["presets"].as_array().ok_or("Expected presets")? {
        let id = scene["id"]
            .as_str()
            .and_then(|s| s.strip_prefix("pixel:"))
            .ok_or("Invalid preset ID")?;
        let ext = if id.ends_with('4') { "gif" } else { "webp" };
        let path = zipdir.join(scene["archive"].as_str().ok_or("Missing archive")?);
        let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
        let mut background = archive.by_name(&format!("background.{ext}"))?;
        if background.size() > 32 * 1024 * 1024 {
            return Err("Oversized theme background".into());
        }
        let mut file = fs::File::create(out.join(format!("canvas/{id}.{ext}")))?;
        if io::copy(&mut background, &mut file)? != background.size() {
            return Err("Truncated theme background".into());
        }
        for suffix in ["background", "detailed_idle"] {
            let file = format!("{id}-{suffix}.png");
            fs::copy(
                renderer.join("features/settings/theme-posters").join(&file),
                out.join("posters").join(file),
            )?;
        }
    }
    author_media(&assets, &out)?;
    let tool = out.join(format!("pack-frames{}", env::consts::EXE_SUFFIX));
    run(Command::new("rustc")
        .args(["--edition=2024", "packaging/build-frame-pack.rs", "-o"])
        .arg(&tool))?;
    run(Command::new(&tool).arg(&source).arg(out.join("frames")))?;
    fs::remove_file(tool)?;
    run(Command::new(env!("CARGO"))
        .args([
            "test",
            "--locked",
            "--bin",
            "canvastty-rs",
            "--",
            "--ignored",
            "--exact",
            "border::pack::tests::original_live_themes",
        ])
        .env("CANVASTTY_TEST_ASSETS", assets)
        .env("CANVASTTY_BUILD_LIVE", out.join("live")))?;
    for (dir, expected) in [
        ("canvas", 6),
        ("live", 6),
        ("terminal", 143),
        ("posters", 155),
        ("frames", 53),
        ("authors", 12),
    ] {
        if fs::read_dir(out.join(dir))?.count() != expected {
            return Err(format!("Incomplete {dir} pack").into());
        }
    }
    fs::rename(staging.path(), dest)?;
    println!("Theme pack ready at {}", dest.display());
    Ok(())
}
fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    match args.next().and_then(|s| s.into_string().ok()).as_deref() {
        Some("wasm") => {
            if let Some(name) = args.next() {
                return wasm(name.to_str().ok_or("Invalid module name")?);
            }
            for module in ["dom", "hooks", "plugin", "rtc", "mobile"] {
                wasm(module)?;
            }
            Ok(())
        }
        Some("mobile") => wasm("mobile"),
        Some("catalog") => {
            let src = PathBuf::from(args.next().ok_or("Missing reference path")?);
            let dst = PathBuf::from(args.next().ok_or("Missing catalog directory")?);
            catalog::build(&src, &dst)
        }
        Some("themes") => {
            let src = PathBuf::from(args.next().ok_or("Missing reference path")?);
            let dst = PathBuf::from(args.next().ok_or("Missing output path")?);
            themes(&src, &dst)
        }
        _ => Err(
            "Expected wasm [dom|hooks|plugin|rtc|mobile] or [themes|catalog] <v2.2.2> <new-directory>".into(),
        ),
    }
}
