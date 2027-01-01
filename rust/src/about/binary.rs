use std::{fs, io::Read, path::Path};

pub fn validate_binary(path: &Path, target: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut header = vec![];
    fs::File::open(path)?.take(4096).read_to_end(&mut header)?;
    let arm = target.ends_with("arm64") || target.ends_with("aarch64");
    let valid = if target.starts_with("Windows") {
        let offset =
            u32::from_le_bytes(header.get(60..64).ok_or("Missing PE header")?.try_into()?) as usize;
        let pe = header.get(offset..).ok_or("Malformed PE offset")?;
        header.starts_with(b"MZ")
            && pe.starts_with(b"PE\0\0")
            && pe.get(4..6) == Some(if arm { &[0x64, 0xaa] } else { &[0x64, 0x86] })
    } else if target.starts_with("macOS") {
        header.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
            && header.get(4..8) == Some(if arm { &[12, 0, 0, 1] } else { &[7, 0, 0, 1] })
    } else {
        header.starts_with(b"\x7fELF\x02\x01")
            && header.get(18..20) == Some(if arm { &[183, 0] } else { &[62, 0] })
    };
    if !valid {
        return Err(format!("Wrong binary format for {target}").into());
    }
    Ok(())
}
