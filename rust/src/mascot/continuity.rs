//! Compare declared supports in source pixels and in actual decoded sprite cells.
use super::{
    BTreeMap, Deserialize, Serialize, Value, files::*, json, pipeline::Config, sprites::Build,
};
use image::RgbaImage;

#[derive(Serialize, Deserialize)]
struct Limits {
    support_px: f64,
    landmark_px: f64,
    size_fraction: f64,
}
#[derive(Deserialize)]
struct Annotation {
    source_sha256: String,
    anatomy: String,
    contact: String,
    face: String,
    supports: Vec<Region>,
    support_note: Option<String>,
    landmarks: BTreeMap<String, [f64; 2]>,
    sizes: BTreeMap<String, f64>,
}
#[derive(Deserialize)]
struct Region {
    name: String,
    region: [u32; 4],
    alpha_threshold: u8,
    grounded: bool,
}
#[derive(Serialize)]
struct Support {
    source_y: u32,
    built_y: u32,
    grounded: bool,
    region: [u32; 4],
    alpha_threshold: u8,
}
#[derive(Serialize)]
struct Frame {
    source: String,
    shift_y: i32,
    supports: BTreeMap<String, Support>,
    landmarks: BTreeMap<String, [f64; 2]>,
    built_landmarks: BTreeMap<String, [f64; 2]>,
    sizes: BTreeMap<String, f64>,
    anatomy: String,
    contact: String,
    face: String,
}

pub(super) fn support(img: &RgbaImage, [x0, y0, x1, y1]: [u32; 4], threshold: u8) -> Result<u32> {
    if x0 >= x1 || y0 >= y1 || x1 > img.width() || y1 > img.height() || threshold == 255 {
        return Err("Опора за пределами кадра".into());
    }
    (y0..y1)
        .rev()
        .find(|&y| (x0..x1).any(|x| img[(x, y)][3] > threshold))
        .ok_or_else(|| "В области опоры нет видимых пикселей".into())
}
fn pairs(cfg: &Config) -> Vec<(String, &String, &String)> {
    let mut pairs = Vec::new();
    for (clip, seq) in &cfg.clips {
        for (i, steps) in seq.windows(2).enumerate() {
            pairs.push((
                format!("{clip}:{i}->{clip}:{}", i + 1),
                &steps[0].0,
                &steps[1].0,
            ));
        }
        if !clip.contains(':') {
            pairs.push((format!("{clip}:seam"), &seq[seq.len() - 1].0, &seq[0].0));
        }
    }
    for a in &cfg.actions {
        let mut prev: Option<(String, &String)> = None;
        for key in [
            "idle".to_owned(),
            format!("{a}:in"),
            a.clone(),
            format!("{a}:out"),
            "idle".to_owned(),
        ] {
            if let Some(seq) = cfg.clips.get(&key) {
                if let Some((k, last)) = prev {
                    pairs.push((format!("{k}:end->{key}:start"), last, &seq[0].0));
                }
                prev = Some((key, &seq[seq.len() - 1].0))
            }
        }
    }
    pairs
}
pub(super) fn measure(cfg: &Config, build: &Build) -> Result<Value> {
    let raw = read(&cfg.root.join("continuity.json"), 8 * MB)?;
    #[derive(Deserialize)]
    struct Manifest {
        limits: Limits,
        frames: BTreeMap<String, Annotation>,
    }
    let Manifest { limits, mut frames } = serde_json::from_slice(&raw).map_err(err)?;
    if [limits.support_px, limits.landmark_px, limits.size_fraction]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.)
    {
        return Err("Неверные пороги continuity.json".into());
    }
    let placement = &build.report["placement"];
    let deck = &build.deck;
    let [cw, ch] = deck.cell.map(|v| v as u32);
    let field = |k: &str| {
        placement[k]
            .as_u64()
            .filter(|n| *n <= 8192)
            .map(|n| n as f64)
            .ok_or("Неверное размещение кадра")
    };
    let crop = field("crop_x")?;
    let sx = cw as f64 / field("crop_width")?;
    let sy = ch as f64 / field("padded_height")?;
    if !sx.is_finite() || !sy.is_finite() {
        return Err("Неверный масштаб".into());
    }
    let mut records = BTreeMap::new();
    let mut sheet = RgbaImage::default();
    for (index, name) in cfg.names.iter().enumerate() {
        let a = frames
            .remove(name)
            .ok_or_else(|| format!("Добавьте разметку опор · {name}"))?;
        let (img, src) = cfg.pixels(name)?;
        if src != build.sources[name]
            || a.source_sha256 != src.sha256
            || [&a.anatomy, &a.face, &a.contact]
                .iter()
                .any(|s| s.trim().is_empty())
            || a.landmarks.is_empty()
            || a.sizes.is_empty()
            || a.sizes.values().any(|x| *x <= 0. || !x.is_finite())
            || a.landmarks.len() > 128
            || a.sizes.len() > 128
            || a.supports.len() > 64
            || a.supports.is_empty() && a.support_note.as_ref().is_none_or(|v| v.trim().is_empty())
        {
            return Err(format!("Устаревшая или неполная разметка · {name}"));
        }
        let local = index % deck.per_sheet;
        if local == 0 {
            sheet = build.atlas(index / deck.per_sheet)?
        }
        let cell = image::imageops::crop_imm(
            &sheet,
            (local % deck.cols) as u32 * cw,
            (local / deck.cols) as u32 * ch,
            cw,
            ch,
        )
        .to_image();
        let transform = &placement["frames"][name];
        let shift = transform["shift_y"]
            .as_i64()
            .filter(|v| (-4096..=4096).contains(v))
            .ok_or("Неверный сдвиг")? as i32;
        let airborne = transform["airborne"]
            .as_bool()
            .ok_or("Нет признака airborne")?;
        if transform["source"] != src.source || airborne != cfg.recipe.airborne.contains(name) {
            return Err(format!("Неверная привязка · {name}"));
        }
        let tx = |x: f64| (x - crop) * sx;
        let ty = |y: f64| (y + shift as f64) * sy;
        let mut supports = BTreeMap::new();
        for r in a.supports {
            if r.name.trim().is_empty() || supports.contains_key(&r.name) {
                return Err(format!("Неверная опора · {name}"));
            }
            let [x0, y0, x1, y1] = r.region.map(f64::from);
            let region = [
                tx(x0).floor() as u32,
                ty(y0).floor() as u32,
                (tx(x1).ceil() as u32).min(cw),
                (ty(y1).ceil() as u32).min(ch),
            ];
            let source_y = support(&img, r.region, r.alpha_threshold)?;
            let built_y = support(&cell, region, r.alpha_threshold)?;
            supports.insert(
                r.name,
                Support {
                    source_y,
                    built_y,
                    grounded: r.grounded && !airborne,
                    region: r.region,
                    alpha_threshold: r.alpha_threshold,
                },
            );
        }
        let built_landmarks = a
            .landmarks
            .iter()
            .map(|(k, [x, y])| (k.clone(), [tx(*x), ty(*y)]))
            .collect();
        records.insert(
            name.to_owned(),
            Frame {
                source: src.source,
                shift_y: shift,
                supports,
                landmarks: a.landmarks,
                built_landmarks,
                sizes: a.sizes,
                anatomy: a.anatomy,
                contact: a.contact,
                face: a.face,
            },
        );
    }
    let mut flags = Vec::new();
    let pairs = pairs(cfg);
    for (boundary, left, right) in &pairs {
        let (a, b) = (&records[*left], &records[*right]);
        let mut flag = |kind: &str, key: &str, v: f64, limit: f64| {
            if v > limit {
                flags.push(json!({"id":format!("{boundary}/{kind}/{key}"),"previous":left,"current":right,"kind":kind,
                    "landmark":key,"change":(v*1e4).round()/1e4,"limit":limit}))
            }
        };
        for (key, s) in &a.supports {
            if let Some(t) = b.supports.get(key)
                && s.grounded
                && t.grounded
            {
                flag(
                    "support",
                    key,
                    s.built_y.abs_diff(t.built_y) as f64 / sy,
                    limits.support_px,
                )
            }
        }
        for (key, [x, y]) in &a.built_landmarks {
            if let Some([u, v]) = b.built_landmarks.get(key) {
                flag(
                    "trajectory",
                    key,
                    ((x - u) / sx).hypot((y - v) / sy),
                    limits.landmark_px,
                )
            }
        }
        for (key, size) in &a.sizes {
            if let Some(next) = b.sizes.get(key) {
                flag("size", key, (next / size - 1.).abs(), limits.size_fraction)
            }
        }
        if flags.len() > 16_384 {
            return Err("Слишком много расхождений".into());
        }
    }
    let result = json!({"build_id":deck.build_id,"manifest_sha256":hash(&raw),"limits":limits,
        "placement":placement,"frames":records,"compared_boundaries":pairs.iter().map(|p|&p.0).collect::<Vec<_>>(),"flags":flags});
    if serde_json::to_vec_pretty(&result).map_err(err)?.len() >= 8 * MB {
        return Err("Слишком большой отчёт".into());
    }
    report(&cfg.root.join("continuity-report.json"), &result)?;
    Ok(result)
}
