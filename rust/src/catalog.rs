mod download;
#[cfg(feature = "visual-tests")]
pub(crate) use download::Check;
pub(crate) use download::Downloads;
mod install;
mod library;
use bytes::Bytes;
pub(crate) use library::{frame_path, live_root};
use serde::Deserialize;
use std::{io::Read, path::PathBuf, sync::LazyLock};

type Wallpaper = (&'static str, &'static str, &'static [u8], &'static [u8]);
macro_rules! wallpaper {
    ($id:literal,$key:literal) => {
        (
            $id,
            $key,
            include_bytes!(concat!("../assets/gallery/", $id, ".webp")),
            include_bytes!(concat!("../assets/gallery/", $id, "-preview.webp")),
        )
    };
}
pub const BUNDLED: &[Wallpaper] = &[
    wallpaper!("sakura", "borderSkinSakura"),
    wallpaper!("matrix", "borderSkinMatrix"),
    wallpaper!("forest-cabin", "borderSkinForestCabin"),
    wallpaper!("gold-black", "borderSkinGoldBlack"),
    wallpaper!("cat", "borderSkinCat"),
    wallpaper!("gothic-eclipse", "borderSkinGothicEclipse"),
];
#[derive(Deserialize)]
pub struct Piece {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub ru: String,
    #[serde(default)]
    pub apertures: serde_json::Value,
}
#[derive(Deserialize)]
struct Themes {
    presets: Vec<Piece>,
}
static TERMINAL: LazyLock<Vec<Piece>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/terminal-catalog.json")).unwrap()
});
static CANVAS: LazyLock<Themes> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/canvas-catalog.json")).unwrap());
pub(crate) static ROOT: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    #[cfg(feature = "visual-tests")]
    if library::FIXTURE.get().is_some() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    let mut options = vec![parent.join("themes")];
    #[cfg(target_os = "macos")]
    if parent.ends_with("Contents/MacOS") {
        let contents = parent.parent()?;
        options.push(contents.join("Resources/themes"));
        // Older portable ZIPs kept their media next to the application.
        options.push(contents.parent()?.parent()?.join("themes"))
    }
    #[cfg(target_os = "linux")]
    options.push(PathBuf::from("/usr/share/canvastty-rs/themes"));
    if let Some(dir) = crate::profile::root() {
        options.push(dir.data_local_dir().join("themes"))
    }
    #[cfg(debug_assertions)]
    options.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dist/themes"));
    options.into_iter().find(|p| p.is_dir())
});
pub fn terminals() -> &'static [Piece] {
    &TERMINAL
}
pub(crate) fn known_canvas(id: &str) -> bool {
    id == "none"
        || BUNDLED.iter().any(|item| item.0 == id)
        || CANVAS.presets.iter().any(|item| item.id == id)
}
pub fn canvases() -> &'static [Piece] {
    &CANVAS.presets
}
fn items(terminal: bool) -> &'static [Piece] {
    if terminal { &TERMINAL } else { &CANVAS.presets }
}
pub(crate) fn path(base: &std::path::Path, id: &str, terminal: bool) -> PathBuf {
    if terminal {
        base.join("terminal").join(format!("{id}.webp"))
    } else {
        let ext = if id.ends_with('4') { "gif" } else { "webp" };
        base.join("canvas")
            .join(format!("{}.{ext}", id.trim_start_matches("pixel:")))
    }
}
pub fn poster(id: &str) -> Option<Bytes> {
    installed_poster(id).or_else(|| library::preview(id, false))
}
fn installed_poster(id: &str) -> Option<Bytes> {
    if id == "night-coast" {
        return Some(Bytes::from_static(include_bytes!(
            "../assets/night-coast-poster.webp"
        )));
    }
    let piece = terminals().iter().find(|piece| piece.id == id)?;
    let path = ROOT
        .as_ref()?
        .join("posters")
        .join(format!("{}.webp", piece.id));
    let f = crate::material_text::regular(&path).ok()?;
    let bytes = crate::material_text::read(f, 512 * 1024).ok()?;
    let decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(&bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    (w <= 640 && h <= 360 && !decoder.is_animated()).then(|| bytes.into())
}
pub fn available(id: &str, terminal: bool) -> bool {
    (!terminal && crate::border::pack::path(id).is_some())
        || id == "night-coast" && terminal
        || library::source(id, terminal).is_some_and(|p| p.is_file())
}
pub fn load(id: &str, terminal: bool) -> Option<Bytes> {
    if !terminal && let Some((_, _, bytes, _)) = BUNDLED.iter().find(|piece| piece.0 == id) {
        return Some(Bytes::from_static(bytes));
    }
    if !terminal && let Some(p) = crate::border::pack::path(id) {
        return crate::material_text::read(
            crate::material_text::regular(&p).ok()?,
            20 * 1024 * 1024,
        )
        .ok()
        .map(Into::into);
    }
    let file = crate::material_text::regular(&library::source(id, terminal)?).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return None;
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(32 * 1024 * 1024).read_to_end(&mut data).ok()?;
    Some(data.into())
}

fn png_poster(id: &str, slot: &str) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let piece = items(false).iter().find(|p| p.id == id)?;
    let name = piece.id.strip_prefix("pixel:")?;
    let path = ROOT
        .as_ref()?
        .join("posters")
        .join(format!("{name}-{slot}.png"));
    let bytes =
        crate::material_text::read(crate::material_text::regular(&path).ok()?, 512 * 1024).ok()?;
    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    if w > 640 || h > 360 {
        return None;
    }
    image::DynamicImage::from_decoder(decoder).ok()
}
fn texture(image: image::DynamicImage) -> eframe::egui::ColorImage {
    let image = image.into_rgba8();
    eframe::egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        &image,
    )
}
pub(crate) fn frame_thumb(id: &str) -> Option<eframe::egui::ColorImage> {
    let data = library::preview(id, id.starts_with("pixel:"))?;
    Some(texture(image::load_from_memory(&data).ok()?))
}
pub(crate) fn frame_preview(key: &str) -> Option<eframe::egui::ColorImage> {
    let id = key.strip_suffix("/detailed_idle")?;
    png_poster(id, "detailed_idle")
        .or_else(|| image::load_from_memory(&library::preview(id, true)?).ok())
        .map(texture)
}
pub(crate) fn canvas_preview(id: &str) -> Option<eframe::egui::ColorImage> {
    if let Some(path) = crate::border::pack::path(id) {
        return crate::border::pack::poster(&path);
    }
    let image = if let Some(item) = BUNDLED.iter().find(|v| v.0 == id) {
        image::load_from_memory(item.3).ok()?
    } else {
        png_poster(id, "background")
            .or_else(|| image::load_from_memory(&library::preview(id, false)?).ok())?
    };
    Some(texture(image))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn themes() {
        assert_eq!(items(true).len(), 144);
        for (id, label, bytes, thumb) in BUNDLED {
            assert_eq!(load(id, false).unwrap().len(), bytes.len());
            assert_ne!(crate::settings::text(label, 0), *label);
            assert_eq!(image::load_from_memory(thumb).unwrap().width(), 360);
        }
        assert_eq!(items(false).len(), 6);
        for terminal in [true, false] {
            let mut ids = std::collections::HashSet::new();
            for item in items(terminal) {
                assert!(ids.insert(&item.id));
                assert!(!item.id.contains(['/', '\\', '.']));
            }
        }
        assert!(load("../outside", true).is_none());
        assert!(canvas_preview("../outside").is_none());
        for (id, _, _, _) in BUNDLED {
            assert!(canvas_preview(id).is_some())
        }
        for p in canvases() {
            let name = p.id.trim_start_matches("pixel:");
            if ROOT.as_ref().is_some_and(|root| {
                root.join(format!("posters/{name}-background.png"))
                    .is_file()
            }) {
                assert!(canvas_preview(&p.id).is_some(), "{name}");
            }
        }
    }
}
