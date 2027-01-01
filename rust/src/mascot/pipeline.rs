//! Resolve character.json once for QA, atlas construction, review and installation.
use super::{BTreeMap, Deserialize, Path, PathBuf, Serialize, Value, files::*, json};
use image::RgbaImage;
use std::collections::BTreeSet;

pub(super) type Steps = Vec<(String, f64)>;

#[derive(Deserialize)]
pub(super) struct Recipe {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub frames_dir: String,
    pub plugin_dir: String,
    pub floor_frame: Option<String>,
    pub floor_y: Option<u32>,
    #[serde(default)]
    pub ground_anchors: BTreeMap<String, u32>,
    #[serde(default)]
    pub airborne: BTreeSet<String>,
    pub cols: Option<usize>,
    pub rows_per_sheet: Option<usize>,
    pub scale: Option<u32>,
    pub pad_bottom: Option<u32>,
    pub margin_x: Option<u32>,
    pub shadow: Option<bool>,
    pub deck: Option<Vec<String>>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub loops: BTreeMap<String, u32>,
    #[serde(default)]
    pub follow: BTreeMap<String, (String, f64)>,
    #[serde(default)]
    pub required_phases: BTreeMap<String, Vec<Phase>>,
    #[serde(deserialize_with = "ordered")]
    clips: Vec<(String, Value)>,
    transition_sec: Option<f64>,
    breath: Option<Breath>,
    idle: Option<Value>,
}
#[derive(Deserialize)]
pub(super) struct Phase {
    pub id: String,
    pub clip: Option<String>,
    pub frames: Vec<String>,
}
#[derive(Deserialize)]
struct Breath {
    frames: Vec<String>,
    sec: Option<f64>,
    blink: Option<String>,
}

// Frame numbers follow first use in declaration order, including repeated steps.
fn ordered<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<(String, Value)>, D::Error> {
    struct Ordered;
    impl<'de> serde::de::Visitor<'de> for Ordered {
        type Value = Vec<(String, Value)>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("named clips")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut clips = Vec::new();
            while let Some(pair) = map.next_entry()? {
                clips.push(pair)
            }
            Ok(clips)
        }
    }
    d.deserialize_map(Ordered)
}

pub(super) struct Config {
    pub root: PathBuf,
    pub path: PathBuf,
    pub frames: PathBuf,
    pub plugin: PathBuf,
    pub hash: String,
    pub recipe: Recipe,
    pub names: Vec<String>,
    pub floor: String,
    pub clips: BTreeMap<String, Steps>,
    pub actions: Vec<String>,
}
pub(super) fn valid_frame(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}
pub(super) fn frame_file(frames: &Path, name: &str) -> Result<Option<PathBuf>> {
    if !valid_frame(name) {
        return Err(format!("Неверное имя кадра · {name}"));
    }
    for tail in ["-fixed.png", ".png"] {
        let path = frames.join(format!("{name}{tail}"));
        if exists(&path)? {
            super::regular(&path, 20 * MB as u64)?;
            return Ok(Some(path));
        }
    }
    Ok(None)
}
fn expand(seq: &Value, depth: u8) -> Result<Steps> {
    let mut steps = Vec::new();
    if depth > 10 {
        return Err("Слишком много вложенных повторов".into());
    }
    for v in seq.as_array().ok_or("Нужен список шагов")? {
        if v.is_object() {
            let sub = expand(&v["seq"], depth + 1)?;
            let n = v
                .get("times")
                .map_or(Some(1), Value::as_u64)
                .filter(|n| (1..=1024).contains(n))
                .ok_or("Неверный повтор")? as usize;
            if sub.len() * n + steps.len() > 1024 {
                return Err("Слишком длинный клип".into());
            }
            for _ in 0..n {
                steps.extend_from_slice(&sub)
            }
        } else {
            let (name, delay): (String, f64) = serde_json::from_value(v.clone()).map_err(err)?;
            if !valid_frame(&name) || !(0.001..=600.).contains(&delay) || steps.len() >= 1024 {
                return Err(format!("Недопустимый шаг · {name}"));
            }
            steps.push((name, delay))
        }
    }
    if steps.is_empty() {
        return Err("Пустой клип".into());
    }
    Ok(steps)
}
impl Config {
    pub fn open(path: &Path) -> Result<Self> {
        let parent = parent(path)?;
        directory(parent)?;
        let root = std::fs::canonicalize(parent).map_err(err)?;
        let raw = read(path, MB)?;
        let mut r: Recipe = serde_json::from_slice(&raw).map_err(err)?;
        if r.id == "host"
            || r.id.len() > 100
            || !r.id.split('-').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
            || r.name.trim().is_empty()
            || r.name.len() > 400
            || r.name.chars().any(char::is_control)
        {
            return Err("Укажите имя и корректный id маскота".into());
        }
        let frames = child(&root, &r.frames_dir)?;
        let plugin = child(&root, &r.plugin_dir)?;
        directory(&frames)?;
        if frames.starts_with(&plugin)
            || plugin.starts_with(&frames)
            || r.frames_dir.eq_ignore_ascii_case(&r.plugin_dir)
            || ["revisions", "references", "installed"]
                .iter()
                .any(|p| plugin.starts_with(root.join(p)))
        {
            return Err("Для плагина нужна отдельная папка".into());
        }
        if !(1..=4096).contains(&r.cols.unwrap_or(6))
            || !(1..=4096).contains(&r.rows_per_sheet.unwrap_or(5))
            || !(1..=4096).contains(&r.scale.unwrap_or(1))
            || r.pad_bottom.unwrap_or(48) > 4096
            || r.margin_x.unwrap_or(40) > 4096
            || r.clips.is_empty()
            || r.clips.len() > 128
            || (!r.ground_anchors.is_empty() && r.floor_y.is_none())
        {
            return Err("Неверная сетка, число клипов или высота опоры".into());
        }
        let mut order = Vec::new();
        let mut clips = BTreeMap::new();
        for (key, v) in std::mem::take(&mut r.clips) {
            let name = key
                .strip_suffix(":in")
                .or_else(|| key.strip_suffix(":out"))
                .unwrap_or(&key);
            if !valid_frame(name)
                || name == "all"
                || clips.insert(key.clone(), expand(&v, 0)?).is_some()
            {
                return Err(format!("Неверный или повторный клип · {key}"));
            }
            order.push(key)
        }
        let mut idle = r.idle.take();
        if let Some(b) = r.breath.take() {
            let mut steps = b
                .frames
                .into_iter()
                .map(|n| (n, b.sec.unwrap_or(0.45)))
                .collect::<Steps>();
            if let Some(blink) = b.blink {
                steps.insert(steps.len() / 2, (blink, 0.12))
            }
            idle = Some(json!(steps))
        }
        if let Some(v) = idle
            && clips.insert("idle".into(), expand(&v, 0)?).is_none()
        {
            order.push("idle".into())
        }
        let mains = order
            .iter()
            .filter(|key| *key != "idle" && !key.contains(':'))
            .cloned()
            .collect::<Vec<_>>();
        for action in &mains {
            for (suffix, prefix) in [("in", "to"), ("out", "from")] {
                let key = format!("{action}:{suffix}");
                let name = format!("{prefix}-{action}");
                if !clips.contains_key(&key) && frame_file(&frames, &name)?.is_some() {
                    clips.insert(
                        key.clone(),
                        expand(&json!([[name, r.transition_sec.unwrap_or(0.18)]]), 0)?,
                    );
                    order.push(key)
                }
            }
        }
        let actions = r.deck.clone().unwrap_or_else(|| mains.clone());
        if actions.len() > 1024
            || actions.iter().any(|a| !mains.contains(a))
            || clips.len() > 128
            || r.follow.values().any(|(name, p)| {
                name.contains(':') || !clips.contains_key(name) || !(0.0..=1.0).contains(p)
            })
        {
            return Err("Неизвестное действие в deck или follow".into());
        }
        let mut names = Vec::new();
        let mut seen = BTreeSet::new();
        for key in order {
            for (name, _) in &clips[&key] {
                if seen.insert(name.clone()) {
                    names.push(name.clone())
                }
            }
        }
        let floor = r.floor_frame.clone().unwrap_or_else(|| names[0].clone());
        if !valid_frame(&floor)
            || names.len() > 1024
            || r.ground_anchors.keys().any(|k| !seen.contains(k))
        {
            return Err("Неверный floor_frame, ground_anchors или число кадров".into());
        }
        Ok(Self {
            root,
            path: path.to_owned(),
            frames,
            plugin,
            hash: hash(&raw),
            recipe: r,
            names,
            floor,
            clips,
            actions,
        })
    }
    pub fn referenced(&self) -> impl Iterator<Item = &String> {
        self.names
            .iter()
            .chain((!self.names.contains(&self.floor)).then_some(&self.floor))
    }
    pub fn frame(&self, name: &str) -> Result<PathBuf> {
        directory(&self.frames)?;
        frame_file(&self.frames, name)?.ok_or_else(|| format!("Нет кадра · {name}"))
    }
    pub fn pixels(&self, name: &str) -> Result<(RgbaImage, Source)> {
        let path = self.frame(name)?;
        let bytes = read(&path, 20 * MB)?;
        let (image, _) = super::decode(&bytes, false).map_err(|e| format!("{name} · {e}"))?;
        Ok((
            image,
            Source {
                source: filename(&path),
                sha256: hash(&bytes),
            },
        ))
    }
    pub fn sources(&self) -> Result<BTreeMap<String, Source>> {
        let mut map = BTreeMap::new();
        for name in self.referenced() {
            let path = self.frame(name)?;
            map.insert(
                name.clone(),
                Source {
                    source: filename(&path),
                    sha256: digest(&path)?,
                },
            );
        }
        Ok(map)
    }
    pub fn current(&self) -> Result<()> {
        if digest(&self.path)? != self.hash
            || child(&self.root, &self.recipe.frames_dir)? != self.frames
            || child(&self.root, &self.recipe.plugin_dir)? != self.plugin
        {
            return Err("Конфигурация изменилась, обновите проект".into());
        }
        Ok(())
    }
}
fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Source {
    pub source: String,
    pub sha256: String,
}

#[derive(Default)]
pub(super) struct Bounds {
    pub rect: [u32; 4],
    pub transparent: bool,
}
pub(super) fn bounds(image: &RgbaImage) -> Bounds {
    let mut b = Bounds {
        rect: [image.width(), image.height(), 0, 0],
        transparent: false,
    };
    for (x, y, p) in image.enumerate_pixels() {
        if p[3] == 0 {
            b.transparent = true;
            continue;
        }
        let rect = &mut b.rect;
        rect[0] = rect[0].min(x);
        rect[1] = rect[1].min(y);
        rect[2] = rect[2].max(x + 1);
        rect[3] = rect[3].max(y + 1);
    }
    b
}
fn round(v: f64) -> f64 {
    (v * 1000.).round() / 1000.
}
pub(super) fn qa(cfg: &Config, approve: Option<&str>) -> Result<Value> {
    let path = cfg.frames.join("qa-report.json");
    checked_file(&path)?;
    if let Some(notes) = approve {
        if notes.trim().chars().count() < 20 {
            return Err("Опишите результат полноразмерного просмотра".into());
        }
        let mut qa = json_file(&path)?;
        check_qa(cfg, &qa, &cfg.sources()?, false)?;
        qa["visual_review"] = json!({"status":"approved","notes":notes});
        report(&path, &qa)?;
        return Ok(qa);
    }
    let mut missing = Vec::new();
    for n in cfg.referenced() {
        if frame_file(&cfg.frames, n)?.is_none() {
            missing.push(n)
        }
    }
    if !missing.is_empty() {
        report(
            &path,
            &json!({"missing":missing,"frames":[],"visual_review_required":true}),
        )?;
        return Err(format!(
            "Нет кадров · {}",
            missing.into_iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    let base = cfg.pixels(&cfg.floor)?.0;
    let [x0, y0, x1, y1] = bounds(&base).rect;
    if x1 == 0 {
        return Err("Пустой опорный кадр".into());
    }
    let mut records = Vec::new();
    let mut errors = Vec::new();
    if cfg.referenced().any(|n| n == "qa-sheet") {
        return Err("Имя qa-sheet зарезервировано для отчёта".into());
    }
    let mut contact = super::contact::Contact::new(
        cfg.referenced().count(),
        8,
        [(base.width() / 6).max(1), (base.height() / 6).max(1)],
        None,
    )?;
    for (i, name) in cfg.referenced().enumerate() {
        let (img, src) = cfg.pixels(name)?;
        contact.tile(i, &img, name.clone(), 0, [60, 55, 72]);
        let b = bounds(&img);
        let [a, bottom, c, d] = b.rect;
        let mut issues = Vec::new();
        let mut flags = Vec::new();
        let mut ratio = Value::Null;
        if base.dimensions() != img.dimensions() {
            issues.push("SIZE")
        }
        if !b.transparent {
            issues.push("BG")
        }
        if c == 0 {
            issues.push("EMPTY")
        } else {
            if a < 2 || bottom < 2 || c + 2 > img.width() || d + 2 > img.height() {
                issues.push("EDGE")
            }
            let w = round((c - a) as f64 / (x1 - x0) as f64);
            let h = round((d - bottom) as f64 / (y1 - y0) as f64);
            ratio = json!({"width":w,"height":h});
            if (w - 1.).abs() > 0.01 || (h - 1.).abs() > 0.01 {
                flags.push("Compare figure scale with the base at full resolution.".to_owned());
            }
            let offset = y1 as i32 - d as i32;
            if !cfg.recipe.airborne.contains(name) && offset.abs() > 30 {
                flags.push(format!(
                    "Visible bottom differs by {offset:+}px. Inspect supports separately."
                ))
            }
        }
        if !issues.is_empty() {
            errors.push(format!("{name} · {}", issues.join(", ")))
        }
        records.push(json!({"name":name,"source":src.source,"sha256":src.sha256,"bounds":(c!=0).then_some(b.rect),
            "size_ratio_to_base":ratio,"visual_flags":flags,"issues":issues}));
    }
    cfg.current()?;
    write(
        &cfg.frames.join("qa-sheet.png"),
        &contact.png([255, 255, 0])?,
    )?;
    let value = json!({"missing":[],"frames":records,"config_sha256":cfg.hash,"visual_review_required":true,"visual_review":{"status":"pending"}});
    report(&path, &value)?;
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(value)
}
pub(super) fn check_qa(
    cfg: &Config,
    qa: &Value,
    sources: &BTreeMap<String, Source>,
    approved: bool,
) -> Result<()> {
    cfg.current()?;
    let records = qa["frames"]
        .as_array()
        .ok_or("Не найден список проверенных кадров")?;
    if qa["config_sha256"] != cfg.hash
        || qa["missing"] != json!([])
        || records.len() != sources.len()
        || approved && qa["visual_review"]["status"] != "approved"
    {
        return Err("Повторите проверку кадров и визуальный просмотр".into());
    }
    let mut seen = BTreeSet::new();
    for row in records {
        let n = row["name"].as_str().ok_or("Нет имени кадра")?;
        let src = sources
            .get(n)
            .ok_or_else(|| format!("Лишний кадр в отчёте · {n}"))?;
        if !seen.insert(n)
            || row["issues"] != json!([])
            || row["source"] != src.source
            || row["sha256"] != src.sha256
        {
            return Err(format!("Кадр изменён или требует исправления · {n}"));
        }
    }
    Ok(())
}
