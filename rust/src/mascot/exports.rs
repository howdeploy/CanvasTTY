//! Native counterparts of preview_animation.py and reference_frames.py.
use super::{
    Deck, Path, Value,
    contact::{Contact, fit},
    files::*,
    fs, json,
    pipeline::{Config, valid_frame},
    sprites::{self, Build},
};
use image::RgbaImage;
use std::{
    collections::BTreeSet,
    io::{BufReader, Cursor, Seek, SeekFrom, Write},
};
use tempfile::NamedTempFile;

fn u24(value: u32) -> [u8; 3] {
    let [a, b, c, _] = value.to_le_bytes();
    [a, b, c]
}

// The lossless encoder emits one standard padded VP8L chunk. Preserve it verbatim.
// Each ANMF replaces the full surface, including transparent pixels.
fn begin(out: &mut impl Write, w: u32, h: u32) -> std::io::Result<()> {
    out.write_all(b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x12\0\0\0")?;
    out.write_all(&u24(w - 1))?;
    out.write_all(&u24(h - 1))?;
    out.write_all(b"ANIM\x06\0\0\0\0\0\0\0\0\0")
}
fn packet(img: &RgbaImage) -> Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    let mut chunk = Vec::new();
    image_webp::WebPEncoder::new(&mut chunk)
        .encode(img.as_raw(), w, h, image_webp::ColorType::Rgba8)
        .map_err(err)?;
    if chunk.get(8..16) != Some(b"WEBPVP8L") || !chunk.len().is_multiple_of(2) {
        return Err("Ожидался блок WebP без потерь".into());
    }
    Ok(chunk)
}
fn frame(out: &mut impl Write, w: u32, h: u32, ms: u32, chunk: &[u8]) -> std::io::Result<()> {
    let payload = &chunk[12..];
    out.write_all(b"ANMF")?;
    out.write_all(&(payload.len() as u32 + 16).to_le_bytes())?;
    out.write_all(&[0; 6])?;
    out.write_all(&u24(w - 1))?;
    out.write_all(&u24(h - 1))?;
    out.write_all(&u24(ms))?;
    out.write_all(&[2])?;
    out.write_all(payload)
}
fn finish(out: &mut (impl Write + Seek)) -> Result<()> {
    let size = out.stream_position().map_err(err)?;
    let body = u32::try_from(size - 8).map_err(err)?;
    out.seek(SeekFrom::Start(4)).map_err(err)?;
    out.write_all(&body.to_le_bytes()).map_err(err)?;
    out.flush().map_err(err)
}

#[derive(Default)]
struct Atlas {
    loaded: Option<(usize, RgbaImage)>,
}
impl Atlas {
    fn cell(
        &mut self,
        d: &Deck,
        id: usize,
        load: impl FnOnce(usize) -> Result<RgbaImage>,
    ) -> Result<RgbaImage> {
        let (sheet, local) = (id / d.per_sheet, id % d.per_sheet);
        if self.loaded.as_ref().is_none_or(|(n, _)| *n != sheet) {
            self.loaded = Some((sheet, load(sheet)?));
        }
        let [w, h] = d.cell.map(|n| n as u32);
        Ok(image::imageops::crop_imm(
            &self.loaded.as_ref().unwrap().1,
            (local % d.cols) as u32 * w,
            (local / d.cols) as u32 * h,
            w,
            h,
        )
        .to_image())
    }
}

struct Step {
    phase: &'static str,
    id: usize,
    seconds: f64,
}
fn timeline(deck: &Deck, action: &str, cycles: usize) -> Result<Vec<Step>> {
    if !valid_frame(action)
        || !deck.deck.iter().any(|n| n == action)
        || !deck.clips.contains_key(action)
        || !(1..=16_384).contains(&cycles)
    {
        return Err("Выберите действие из deck и положительное число циклов".into());
    }
    let mut steps = Vec::new();
    let mut phase = |clip: &str, label: &'static str| -> Result<()> {
        if let Some(seq) = deck.clips.get(clip) {
            if steps.len() + seq.len() > 16_384 {
                return Err("Слишком много шагов".into());
            }
            steps.extend(seq.iter().map(|&(id, seconds)| Step {
                phase: label,
                id,
                seconds,
            }));
        }
        Ok(())
    };
    phase("idle", "idle")?;
    phase(&format!("{action}:in"), "entry")?;
    phase(action, "loop 1")?;
    for _ in 1..cycles {
        phase(action, "repeat")?;
    }
    phase(&format!("{action}:out"), "exit")?;
    phase("idle", "idle")?;
    Ok(steps)
}

pub(super) fn preview(cfg: &Config, action: &str, cycles: usize, h: u32) -> Result<Value> {
    if !(32..=4096).contains(&h) {
        return Err("Высота WebP должна быть от 32 до 4096 px".into());
    }
    let build = Build::verify(cfg)?;
    let d = &build.deck;
    let steps = timeline(d, action, cycles)?;
    let w = (d.cell[0] as f64 * h as f64 / d.cell[1] as f64)
        .round_ties_even()
        .max(1.) as u32;
    if w > 4096 {
        return Err("Слишком большая ширина WebP".into());
    }
    let dir = child(&cfg.root, "previews")?;
    if [cfg.frames.as_path(), cfg.plugin.as_path()]
        .iter()
        .any(|p| dir.starts_with(p) || p.starts_with(&dir))
    {
        return Err("Для previews требуется отдельная папка".into());
    }
    fs::create_dir_all(&dir).map_err(err)?;
    let animation = dir.join(format!("{action}.webp"));
    let sheet = dir.join(format!("{action}-sheet.png"));
    checked_file(&animation)?;
    checked_file(&sheet)?;
    let [tw, th] = fit(w, h, 160, 220);
    let count = steps.iter().filter(|s| s.phase != "repeat").count();
    let title = format!(
        "Build {} / {action}\nOrdered atlas cells at one shared scale",
        d.build_id
    );
    let mut contact = Contact::new(count, 6, [tw, th + 66], Some(title))?;
    let mut atlas = Atlas::default();
    let mut out = NamedTempFile::new_in(&dir).map_err(err)?;
    begin(&mut out, w, h).map_err(err)?;
    let mut duration = 0u64;
    let mut index = 0;
    let mut scene = BTreeSet::new();
    let mut cache = std::collections::BTreeMap::new();
    let mut cached = 0;
    for s in &steps {
        let ms = (s.seconds * 1000.).round_ties_even().max(1.) as u32;
        duration += u64::from(ms);
        if s.phase != "idle" {
            scene.insert(s.id);
        }
        if s.phase == "repeat"
            && let Some(bytes) = cache.get(&s.id)
        {
            frame(&mut out, w, h, ms, Vec::as_slice(bytes)).map_err(err)?;
        } else {
            let raw = atlas.cell(d, s.id, |i| build.atlas(i))?;
            let img = sprites::resize(raw, w, h);
            let bytes = packet(&img)?;
            frame(&mut out, w, h, ms, &bytes).map_err(err)?;
            if s.phase == "loop 1"
                && cycles > 1
                && !cache.contains_key(&s.id)
                && cached + bytes.len() <= 64 * MB
            {
                cached += bytes.len();
                cache.insert(s.id, bytes);
            }
            if s.phase != "repeat" {
                let name = d
                    .frame_names
                    .get(s.id)
                    .cloned()
                    .unwrap_or_else(|| s.id.to_string());
                let mut label = format!("{} / cell {} / {:.2}s", s.phase, s.id, s.seconds);
                for (i, c) in name.chars().enumerate() {
                    if i % 23 == 0 {
                        label.push('\n')
                    }
                    label.push(c)
                }
                contact.tile(index, &img, label, 66, [60, 55, 72]);
                index += 1;
            }
        }
        if out.stream_position().map_err(err)? > 1024 * MB as u64 {
            return Err("WebP превышает 1 ГиБ".into());
        }
    }
    finish(&mut out)?;
    let encoded =
        image_webp::WebPDecoder::new(BufReader::new(out.reopen().map_err(err)?)).map_err(err)?;
    if !encoded.is_animated()
        || encoded.dimensions() != (w, h)
        || encoded.num_frames() as usize != steps.len()
        || encoded.loop_duration() != duration
        || encoded.loop_count() != image_webp::LoopCount::Forever
    {
        return Err("Ошибка проверки структуры WebP".into());
    }
    drop(encoded);
    let png = contact.png([255; 3])?;
    cfg.current()?;
    if json_file(&cfg.root.join("build-report.json"))? != build.report
        || cfg.sources()? != build.sources
    {
        return Err("Сборка изменилась во время экспорта".into());
    }
    directory(&dir)?;
    write(&sheet, &png)?;
    publish(out, &animation)?;
    Ok(
        json!({"build_id":d.build_id,"action":action,"steps":steps.len(),"duration_ms":duration,
        "unique_drawings":scene.len(),"clips":build.report["clips"],"animated":animation,"contact":sheet}),
    )
}

pub(super) fn reference(source: &Path, action: &str, output: &Path) -> Result<Value> {
    let path = if source.is_dir() {
        source.join("motion.json")
    } else {
        source.to_owned()
    };
    let d = Deck::read(&path)?;
    let steps = d
        .clips
        .get(action)
        .ok_or("Действие отсутствует в библиотеке")?;
    if exists(output)? {
        directory(output)?;
        if fs::read_dir(output).map_err(err)?.next().is_some() {
            return Err("Выберите пустую папку для образцов".into());
        }
    } else {
        fs::create_dir_all(output).map_err(err)?;
    }
    let dir = tempfile::tempdir_in(output).map_err(err)?;
    let [w, h] = d.cell.map(|n| n as u32);
    let mut sheet = Contact::new(steps.len(), 6, fit(w, h, 180, 260), None)?;
    let mut atlas = Atlas::default();
    let mut ids = BTreeSet::new();
    let mut total = 0;
    for (n, &(id, seconds)) in steps.iter().enumerate() {
        let cell = atlas.cell(&d, id, |i| {
            let s = &d.sheets[i];
            sprites::decode_sheet(&read(&path.with_file_name(&s.file), 32 * MB)?, &d, s)
        })?;
        if ids.insert(id) {
            let mut png = Cursor::new(Vec::new());
            cell.write_to(&mut png, image::ImageFormat::Png)
                .map_err(err)?;
            total += png.get_ref().len();
            if total > 512 * MB {
                return Err("Набор кадров превышает 512 МиБ".into());
            }
            write(
                &dir.path().join(format!("frame-{id:03}.png")),
                png.get_ref(),
            )?;
        }
        sheet.tile(n, &cell, format!("{id} / {seconds}s"), 0, [65, 62, 72]);
    }
    write(&dir.path().join("sequence.jpg"), &sheet.jpeg()?)?;
    report(&dir.path().join("timing.json"), &steps)?;
    for file in fs::read_dir(dir.path()).map_err(err)? {
        let file = file.map_err(err)?;
        let destination = output.join(file.file_name());
        if exists(&destination)? {
            return Err("Файл появился при экспорте".into());
        }
        fs::rename(file.path(), destination).map_err(err)?;
    }
    Ok(
        json!({"action":action,"unique_drawings":ids.len(),"steps":steps.len(),"seconds":steps.iter().map(|(_,s)|s).sum::<f64>(),"directory":output}),
    )
}
