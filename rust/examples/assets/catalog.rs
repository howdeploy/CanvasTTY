//! Regenerate the offline download index only from the pinned upstream checkout.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

pub(super) fn build(src: &Path, dest: &Path) -> Result<()> {
    let mut index = Vec::new();
    let mut images = Vec::new();
    let mut thumbnail = |file: &Path| -> Result<[usize; 2]> {
        let result = Command::new("cwebp")
            .args(["-quiet", "-q", "66", "-resize", "168", "0"])
            .arg(file)
            .args(["-o", "-"])
            .output()?;
        if !result.status.success() || !result.stdout.starts_with(b"RIFF") {
            return Err(format!("Failed to make thumbnail of {}", file.display()).into());
        }
        let range = [images.len(), images.len() + result.stdout.len()];
        images.extend(result.stdout);
        Ok(range)
    };
    let asset = |path: String| -> Result<Value> {
        let data = fs::read(src.join(&path))?;
        Ok(json!([path, data.len(), hex::encode(Sha256::digest(data))]))
    };
    let base = "src/renderer/src";
    let catalogue: Vec<Value> =
        serde_json::from_str(include_str!("../../assets/terminal-catalog.json"))?;
    for row in catalogue {
        let id = row["id"].as_str().unwrap();
        if id != "night-coast" {
            let file = asset(format!("{base}/assets/ascii-animations/{id}.webp"))?;
            let preview = thumbnail(&src.join(format!("{base}/assets/ascii-posters/{id}.webp")))?;
            index.push(json!({"id":id, "files":[file], "preview":preview}));
        }
    }
    let presets: Value = serde_json::from_str(include_str!("../../assets/canvas-catalog.json"))?;
    let authors: Vec<Value> =
        serde_json::from_str(include_str!("../../assets/author-themes.json"))?;
    for scene in presets["presets"].as_array().unwrap() {
        let id = scene["id"].as_str().unwrap();
        let key = id.strip_prefix("pixel:").unwrap();
        let author = authors
            .iter()
            .find(|t| t["skin"] == id)
            .ok_or("Missing author")?;
        let mut files = vec![asset(format!(
            "assets/live-terminal-presets/{}",
            scene["archive"].as_str().unwrap()
        ))?];
        for role in ["avatar", "clock"] {
            files.push(asset(format!(
                "assets/{}-profile/{}",
                author["id"].as_str().unwrap(),
                author["slots"][role]["source"].as_str().unwrap()
            ))?);
        }
        let prefix = format!("{base}/features/settings/theme-posters/{key}");
        let preview = thumbnail(&src.join(format!("{prefix}-background.png")))?;
        let frame = thumbnail(&src.join(format!("{prefix}-detailed_idle.png")))?;
        index.push(json!({"id":id, "files":files, "preview":preview, "frame":frame}));
    }
    let layouts: Value = serde_json::from_str(include_str!("../../assets/pixel-layout.json"))?;
    let tmp = tempfile::tempdir()?;
    for (skin, levels) in layouts.as_object().unwrap() {
        let mut files = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for level in ["detailed", "minimal", "master"] {
            for item in levels[level]["files"].as_array().unwrap() {
                let key = item.as_str().unwrap();
                // As in skinViewAssets.ts, the minimal gold working state reuses idle.
                if key != "gold_black_l1_working" && seen.insert(key) {
                    files.push(asset(format!(
                        "{base}/features/skins/assets/pilots/{key}.avif"
                    ))?);
                }
            }
        }
        let png = tmp.path().join(format!("{skin}.png"));
        run(Command::new("avifdec")
            .args(["-j", "1"])
            .arg(src.join(files[0][0].as_str().unwrap()))
            .arg(&png))?;
        let preview = thumbnail(&png)?;
        index.push(json!({"id":format!("frame:{skin}"), "files":files, "preview":preview}));
    }
    if index.len() != 155
        || index
            .iter()
            .map(|i| i["files"].as_array().unwrap().len())
            .sum::<usize>()
            != 214
    {
        return Err("Unexpected v2.2.2 gallery".into());
    }
    fs::create_dir_all(dest)?;
    fs::write(dest.join("theme-index.json"), serde_json::to_vec(&index)?)?;
    fs::write(dest.join("theme-previews.bin"), images)?;
    Ok(())
}
