//! Appearance commands use the same bounded importers and target names as the desktop controls.
use super::*;
use crate::{
    border::pack,
    wallpaper::Art,
    workshop::{Artwork, PREFIX, art_path},
};
const BUILTIN: [&str; 6] = [
    "sakura",
    "matrix",
    "forest-cabin",
    "gold-black",
    "cat",
    "gothic-eclipse",
];
const KEYS: [&str; 3] = [
    "canvasBackground",
    "homeAvatarWallpaper",
    "homeClockWallpaper",
];
fn package(params: &Value, key: &str) -> Result<PathBuf, Failure> {
    let path = PathBuf::from(string(params, key, 4096)?);
    if !path.is_absolute()
        || !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !m.is_symlink())
    {
        return Err(invalid("Expected an absolute, regular package file"));
    }
    Ok(path)
}
fn public(raw: &Value) -> Value {
    raw.as_str()
        .and_then(|v| v.strip_prefix(PREFIX))
        .map_or_else(|| raw.clone(), |name| json!(format!("wallpaper:{name}")))
}
fn art(id: &str, item: &Art) -> Value {
    let media = crate::wallpaper::inspect(&item.bytes)
        .ok()
        .map(|(format, width, height)| {
            use image::ImageFormat;
            let data = std::io::Cursor::new(item.bytes.as_ref());
            let (format, animated) = match format {
                ImageFormat::Gif => ("gif", pack::animated_gif(&item.bytes).unwrap_or(false)),
                ImageFormat::WebP => (
                    "webp",
                    image_webp::WebPDecoder::new(data).is_ok_and(|d| d.is_animated()),
                ),
                ImageFormat::Png => (
                    "png",
                    image::codecs::png::PngDecoder::new(data)
                        .and_then(|d| d.is_apng())
                        .unwrap_or(false),
                ),
                _ => ("jpg", false),
            };
            json!({"format":format,"animated":animated,"width":width,"height":height})
        });
    json!({"id":format!("wallpaper:{id}"),"name":item.name,"recipe":item.recipe,"media":media})
}
pub(super) fn execute(app: &mut Canvas, ctx: &Context, method: &str, p: &Value) -> Answer {
    if method.starts_with("skin-") {
        let detail = if let Some(d) = p.get("detail") {
            Some(
                d.as_str()
                    .filter(|s| matches!(*s, "minimal" | "detailed"))
                    .ok_or_else(|| invalid("Invalid skin detail"))?,
            )
        } else {
            None
        };
        let row = |pack: &pack::Pack| pack.summary.clone();
        let skin = match method {
            "skin-list" => {
                fields(p, &[])?;
                return Ok(
                    json!({"builtIn":BUILTIN,"installed":pack::all().iter().map(|item|row(item)).collect::<Vec<_>>(),
                    "activeId":app.w.prefs["terminalBorderSkin"],"detail":app.w.prefs["terminalSkinDetail"]}),
                );
            }
            "skin-install" => {
                fields(
                    p,
                    &["archivePath", "name", "activate", "detail", "apertures"],
                )?;
                if p.get("activate").is_some_and(|v| !v.is_boolean())
                    || detail.is_some() && p["activate"] != true
                {
                    return Err(invalid("Detail requires activation"));
                }
                let path = package(p, "archivePath")?;
                let name = if p.get("name").is_some() {
                    string(p, "name", 64)?
                } else {
                    path.file_stem()
                        .and_then(|v| v.to_str())
                        .ok_or_else(|| invalid("Invalid theme name"))?
                };
                let pack = pack::install_archive(&path, name, p.get("apertures"))
                    .map_err(|e| Failure::new("INVALID_PACK", e))?;
                if p["activate"] != true {
                    return Ok(json!({"pack":row(&pack),"active":false}));
                }
                pack.id.clone()
            }
            _ => {
                fields(p, &["skinId", "detail"])?;
                let id = string(p, "skinId", 128)?;
                if !BUILTIN.contains(&id) && pack::get(id).is_none() {
                    return Err(invalid("Unknown theme ID"));
                }
                id.to_string()
            }
        };
        let before = crate::border::pixel(
            app.w.prefs["terminalBorderSkin"]
                .as_str()
                .unwrap_or_default(),
        );
        app.w.prefs["terminalBorderSkin"] = json!(skin);
        if let Some(detail) = detail {
            app.w.prefs["terminalSkinDetail"] = json!(detail);
        }
        if !before {
            crate::border::expand(&mut app.w.cards, app.focus);
        }
        app.changed(ctx);
        if method == "skin-install" {
            let pack = pack::get(&skin).ok_or_else(|| invalid("Missing theme"))?;
            return Ok(json!({"pack":row(&pack),"active":true}));
        }
        return Ok(json!({"activeId":skin,"detail":app.w.prefs["terminalSkinDetail"]}));
    }
    let root = app.art_dir();
    if method == "wallpaper-list" {
        fields(p, &[])?;
        let mut installed = Vec::new();
        for file in std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .take(256)
        {
            let path = file.path();
            if path.extension().is_none_or(|s| s != "ctwallpaper") {
                continue;
            }
            if let Some(id) = path.file_stem().and_then(|v| v.to_str())
                && let Ok(item) = Art::import(&path)
            {
                installed.push(art(id, &item));
            }
        }
        installed.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        return Ok(
            json!({"installed":installed,"active":{"canvas":public(&app.w.prefs[KEYS[0]]),"avatar":public(&app.w.prefs[KEYS[1]]),"clock":public(&app.w.prefs[KEYS[2]])}}),
        );
    }
    let target = match p.get("target") {
        None if method == "wallpaper-install" => None,
        Some(x) if x == "canvas" => Some(0),
        Some(x) if x == "avatar" => Some(1),
        Some(x) if x == "clock" => Some(2),
        _ => return Err(invalid("Choose canvas, avatar or clock")),
    };
    let (name, item) = if method == "wallpaper-install" {
        fields(p, &["packagePath", "target"])?;
        let path = package(p, "packagePath")?;
        if path
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("ctwallpaper"))
        {
            return Err(invalid("Expected a .ctwallpaper package"));
        }
        let item = Art::import(&path).map_err(|e| Failure::new("INVALID_PACK", e))?;
        let name = item
            .save(&root)
            .map_err(|e| Failure::new("INVALID_PACK", e))?;
        (name, item)
    } else {
        fields(p, &["wallpaperId", "target"])?;
        let name = string(p, "wallpaperId", 180)?
            .strip_prefix("wallpaper:")
            .ok_or_else(|| invalid("Unknown wallpaper"))?;
        let path = art_path(&root, &format!("{PREFIX}{name}"))
            .ok_or_else(|| invalid("Invalid wallpaper ID"))?;
        (
            name.to_owned(),
            Art::import(&path).map_err(|_| invalid("Unknown wallpaper"))?,
        )
    };
    if let Some(index) = target {
        app.w.prefs[KEYS[index]] = json!(format!("{PREFIX}{name}"));
        match index {
            0 => app.w.prefs["canvasBackgroundPaused"] = json!(false),
            1 => {
                app.w.prefs["mediaPath"] = Value::Null;
                app.avatar = None;
            }
            _ => {
                app.w.prefs["homeClockDesign"] = json!("new");
                app.w.prefs["homeClockFont"] = item.recipe["clockFont"].clone();
            }
        }
        app.art[index] = Some(Artwork::new(&item));
        app.changed(ctx);
    }
    Ok(json!({"wallpaper":art(&name,&item),"target":p["target"]}))
}
