//! rustc --edition=2024 packaging/build-frame-pack.rs -o target/build-frame-pack
//! target/build-frame-pack ../CanvasTTY-upstream dist/themes/frames
use std::{
    env, fs, io,
    path::PathBuf,
    process::{Command, Stdio},
};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let src = PathBuf::from(args.next().expect("original 2.2.2 source directory"))
        .join("src/renderer/src/features/skins/assets/pilots");
    let dst = PathBuf::from(args.next().expect("themes/frames output directory"));
    fs::create_dir_all(&dst)?;
    let mut frames = fs::read_dir(src)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?;
    frames.retain(|p| p.extension().is_some_and(|e| e == "avif"));
    frames.sort();
    assert_eq!(frames.len(), 53, "unexpected set of pilot assets");
    let mut size = 0;
    for image in frames {
        let stem = image.file_stem().unwrap().to_str().expect("ASCII filename");
        assert!(
            include_str!("../assets/pixel-layout.json").contains(&format!("\"{stem}\"")),
            "unknown artwork {stem}"
        );
        let work = dst.join(format!(".{stem}-{}.png", std::process::id()));
        let output = dst.join(format!("{stem}.webp"));
        assert!(
            !work.exists() && !output.exists(),
            "output already exists for {stem}"
        );
        let decode = Command::new("avifdec")
            .args(["-j", "1"])
            .arg(&image)
            .arg(&work)
            .stdout(Stdio::null())
            .status()?;
        assert!(decode.success(), "failed to decode {stem}");
        let encode = Command::new("cwebp")
            .args(["-quiet", "-z", "5", "-exact"])
            .arg(&work)
            .arg("-o")
            .arg(&output)
            .status()?;
        fs::remove_file(work)?;
        assert!(encode.success(), "failed to pack {stem}");
        let data = fs::read(&output)?;
        assert_eq!(
            data.get(8..16),
            Some(&b"WEBPVP8L"[..]),
            "lossless stream expected"
        );
        size += data.len();
    }
    println!("53 frames, {size} bytes");
    Ok(())
}
