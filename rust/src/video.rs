//! Silent canvas video. Native readers are constructed and used only in their decoder thread.
use eframe::egui::ColorImage;
use std::path::Path;
#[cfg(feature = "visual-tests")]
pub mod checks;
#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub mod webm;
#[cfg(windows)]
mod windows;
#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
pub use linux::Reader;
#[cfg(target_os = "macos")]
pub use mac::Reader;
#[cfg(windows)]
pub use windows::Reader;

pub type Frame = (u32, [usize; 2], ColorImage);
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
pub struct Reader;
#[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
impl Reader {
    pub fn open(_: &Path) -> Result<Self, String> {
        Err("Video requires the full build with GStreamer".into())
    }
    pub fn next(&mut self) -> Option<Frame> {
        None
    }
}

pub fn supported_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("mp4") || s.eq_ignore_ascii_case("webm"))
}
#[cfg(any(test, not(target_os = "linux"), feature = "linux-webkit"))]
pub fn size(width: usize, height: usize) -> Result<[usize; 2], String> {
    if (1..=8192).contains(&width)
        && (1..=8192).contains(&height)
        && width * height <= 16 * 1024 * 1024
    {
        Ok([width, height])
    } else {
        Err("Unsupported video size".into())
    }
}

#[cfg(any(target_os = "macos", windows))]
fn bgra(bytes: &[u8], size: [usize; 2], stride: usize, reverse: bool) -> Option<ColorImage> {
    let [w, h] = size;
    if stride < w * 4 || bytes.len() < stride.checked_mul(h)? {
        return None;
    }
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let start = if reverse { h - 1 - y } else { y } * stride;
        pixels.extend(
            bytes[start..start + w * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| eframe::egui::Color32::from_rgb(c[2], c[1], c[0])),
        );
    }
    Some(ColorImage::new(size, pixels))
}

pub fn validate(path: &Path) -> Result<(), String> {
    dimensions(path).map(|_| ())
}

pub fn dimensions(path: &Path) -> Result<[usize; 2], String> {
    #[cfg(target_os = "macos")]
    if webm::is_webm(path) {
        let mut file = matroska_demuxer::MatroskaFile::open(crate::material_text::regular(path)?)
            .map_err(|e| e.to_string())?;
        let track = file
            .tracks()
            .iter()
            .find(|t| t.video().is_some() && matches!(t.codec_id(), "V_VP9" | "V_VP8" | "V_AV1"))
            .ok_or("No supported WebM video track")?;
        let video = track.video().ok_or("No video")?;
        let dimensions = size(
            video.pixel_width().get() as usize,
            video.pixel_height().get() as usize,
        )?;
        let number = track.track_number().get();
        let mut packet = matroska_demuxer::Frame::default();
        while file.next_frame(&mut packet).map_err(|e| e.to_string())? {
            if packet.track == number && !packet.data.is_empty() {
                return Ok(dimensions);
            }
        }
        return Err("Empty WebM video track".into());
    }
    let mut decoder = Reader::open(path)?;
    let (_, _, image) = decoder.next().ok_or("No video frames in this file")?;
    Ok(image.size)
}

#[cfg(test)]
#[test]
fn bounded_video_dimensions() {
    assert!(size(3840, 2160).is_ok());
    assert!(size(0, 1).is_err());
    assert!(size(8192, 4320).is_err());
    assert!(size(usize::MAX, 1).is_err());
    #[cfg(any(target_os = "macos", windows))]
    {
        let top = bgra(&[4, 5, 6, 0, 1, 2, 3, 0], [1, 2], 4, true).unwrap();
        assert_eq!(top.pixels[0], eframe::egui::Color32::from_rgb(3, 2, 1));
        assert!(bgra(&[0; 7], [1, 2], 4, false).is_none());
    }
}

#[test]
#[ignore = "requires a local video fixture"]
fn native_background() {
    let path = std::env::var_os("CANVASTTY_MEDIA_FIXTURE")
        .expect("Supply the path to a moving video sample");
    let mut reader = Reader::open(Path::new(&path)).unwrap();
    let mut count = 0;
    let mut first = None;
    let mut changed = false;
    while let Some((duration, _, image)) = reader.next() {
        assert!((1..=5000).contains(&duration));
        changed |= first.get_or_insert_with(|| image.clone()) != &image;
        count += 1;
        if count >= 75 {
            break;
        }
    }
    eprintln!(
        "Decoded {count} frames at {:?}, changes={changed}",
        first.as_ref().map(|f| f.size)
    );
    assert!(count >= 2 && changed);
    if let Ok(n) = std::env::var("CANVASTTY_TEST_EXPECT_FRAMES") {
        assert_eq!(count, n.parse::<usize>().unwrap());
    }
}
