//! Contact sheets share the embedded UI font. No installed fonts or external tools are needed.
use super::files::{Result, err};
use eframe::egui::{Color32, FontId, epaint::text::Fonts};
use image::{Rgb, RgbImage, RgbaImage, imageops};
use std::io::Cursor;

const PAPER: Rgb<u8> = Rgb([30, 28, 36]);

pub(super) struct Contact {
    pixels: RgbImage,
    cols: u32,
    cell: [u32; 2],
    header: u32,
    captions: Vec<(u32, u32, u32, u32, String)>,
}
pub(super) fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> [u32; 2] {
    let scale = (max_w as f64 / w as f64)
        .min(max_h as f64 / h as f64)
        .min(1.);
    [w, h].map(|n| ((n as f64 * scale).round_ties_even() as u32).max(1))
}
impl Contact {
    pub fn new(count: usize, max_cols: u32, cell: [u32; 2], title: Option<String>) -> Result<Self> {
        if count == 0 || count > 16_384 || cell.contains(&0) {
            return Err("Пустой или слишком большой лист".into());
        }
        let cols = max_cols.min(count as u32);
        let rows = (count as u32).div_ceil(cols);
        let header = if title.is_some() { 36 } else { 0 };
        let width = cols * cell[0];
        let height = header + rows * cell[1];
        if u64::from(width) * u64::from(height) > 32_000_000 || height > 65_535 {
            return Err("Слишком много кадров для контактного листа".into());
        }
        let mut captions = Vec::new();
        if let Some(title) = title {
            captions.push((3, 3, width, header, title));
        }
        Ok(Self {
            pixels: RgbImage::from_pixel(width, height, PAPER),
            cols,
            cell,
            header,
            captions,
        })
    }
    pub fn tile(
        &mut self,
        index: usize,
        img: &RgbaImage,
        label: String,
        bar: u32,
        background: [u8; 3],
    ) {
        let [w, h] = self.cell;
        let x = (index as u32 % self.cols) * w;
        let y = self.header + index as u32 / self.cols * h;
        let rgb = RgbImage::from_fn(img.width(), img.height(), |u, v| {
            let p = img[(u, v)];
            let a = u32::from(p[3]);
            Rgb(std::array::from_fn(|i| {
                ((u32::from(p[i]) * a + u32::from(background[i]) * (255 - a) + 127) / 255) as u8
            }))
        });
        let thumb = imageops::resize(&rgb, w, h - bar, imageops::FilterType::Triangle);
        imageops::replace(&mut self.pixels, &thumb, i64::from(x), i64::from(y + bar));
        let offset = if bar == 0 { 4 } else { 3 };
        self.captions.push((
            x + offset,
            y + offset,
            x + w,
            y + if bar > 0 { bar } else { h },
            label,
        ));
    }
    fn labeled(mut self, ink: [u8; 3]) -> RgbImage {
        let fonts = Fonts::new(1., 1024, Default::default(), Default::default());
        let captions = self
            .captions
            .into_iter()
            .map(|(x, y, right, bottom, text)| {
                (
                    x,
                    y,
                    right,
                    bottom,
                    fonts.layout_no_wrap(text, FontId::monospace(10.), Color32::WHITE),
                )
            })
            .collect::<Vec<_>>();
        let atlas = fonts.image();
        for (x, y, right, bottom, galley) in captions {
            for row in &galley.rows {
                for glyph in &row.glyphs {
                    let uv = glyph.uv_rect;
                    let origin = glyph.pos + row.pos.to_vec2() + uv.offset;
                    for v in uv.min[1]..uv.max[1] {
                        let py = y as i32 + origin.y.round() as i32 + i32::from(v - uv.min[1]);
                        if !(0..bottom as i32).contains(&py) {
                            continue;
                        }
                        for u in uv.min[0]..uv.max[0] {
                            let px = x as i32 + origin.x.round() as i32 + i32::from(u - uv.min[0]);
                            if !(0..right as i32).contains(&px) {
                                continue;
                            }
                            let a = u32::from(atlas[(u as usize, v as usize)].a());
                            let pixel = &mut self.pixels[(px as u32, py as u32)];
                            for (c, fg) in pixel.0.iter_mut().zip(ink) {
                                *c = ((u32::from(*c) * (255 - a) + u32::from(fg) * a + 127) / 255)
                                    as u8;
                            }
                        }
                    }
                }
            }
        }
        self.pixels
    }
    pub fn png(self, ink: [u8; 3]) -> Result<Vec<u8>> {
        let mut bytes = Cursor::new(Vec::new());
        self.labeled(ink)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(err)?;
        Ok(bytes.into_inner())
    }
    pub fn jpeg(self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95)
            .encode_image(&self.labeled([255; 3]))
            .map_err(err)?;
        Ok(bytes)
    }
}
