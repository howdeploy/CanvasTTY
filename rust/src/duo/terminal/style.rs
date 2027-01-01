//! Transmit only newly generated SGR codes. Raw PTY control strings, the
//! original scrollback and hyperlink destinations never leave the host.
use super::*;
use crate::screen::Palette;
use alacritty_terminal::{
    event::EventListener,
    term::cell::{Cell, Flags},
    vte::ansi::{Color, NamedColor},
};
use std::{fmt::Write, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: Option<Color32>,
    bg: Option<Color32>,
    flags: Flags,
}
impl Style {
    fn new(cell: &Cell, palette: Palette) -> Self {
        let flags = cell.flags
            & (Flags::INVERSE
                | Flags::DIM
                | Flags::BOLD
                | Flags::UNDERLINE
                | Flags::STRIKEOUT
                | Flags::ITALIC);
        let inverse = flags.contains(Flags::INVERSE);
        let fg = (inverse || cell.fg != Color::Named(NamedColor::Foreground))
            .then(|| palette.color(cell.fg));
        let bg = (inverse || cell.bg != Color::Named(NamedColor::Background))
            .then(|| palette.color(cell.bg));
        if inverse {
            Self {
                fg: bg,
                bg: fg,
                flags,
            }
        } else {
            Self { fg, bg, flags }
        }
    }
    fn sgr(self, out: &mut String) {
        out.push_str("\x1b[0");
        for (flag, code) in [
            (Flags::BOLD, ";1"),
            (Flags::DIM, ";2"),
            (Flags::ITALIC, ";3"),
            (Flags::UNDERLINE, ";4"),
            (Flags::STRIKEOUT, ";9"),
        ] {
            if self.flags.contains(flag) {
                out.push_str(code)
            }
        }
        for (code, color) in [(38, self.fg), (48, self.bg)] {
            if let Some(c) = color {
                let _ = write!(out, ";{code};2;{};{};{}", c.r(), c.g(), c.b());
            }
        }
        out.push('m');
    }
    fn format(self, font: &FontId, default: Color32) -> TextFormat {
        let mut color = self.fg.unwrap_or(default);
        if self.flags.contains(Flags::DIM) {
            color = color.gamma_multiply(0.65);
        }
        let stroke = |f| {
            if self.flags.contains(f) {
                Stroke::new(1_f32, color)
            } else {
                Stroke::NONE
            }
        };
        TextFormat {
            font_id: font.clone(),
            color,
            background: self.bg.unwrap_or_default(),
            italics: self.flags.contains(Flags::ITALIC),
            underline: stroke(Flags::UNDERLINE),
            strikethrough: stroke(Flags::STRIKEOUT),
            ..Default::default()
        }
    }
}
type Runs = Vec<(usize, Style)>;
fn runs<T: EventListener>(t: &Term<T>, safe: &str, palette: Palette) -> Runs {
    let mut spans = Runs::new();
    let mut overflow = false;
    let content = crate::session::screen_with(t, |offset, cell| {
        if overflow
            || cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            return;
        }
        while spans.last().is_some_and(|s| s.0 >= offset) {
            spans.pop();
        }
        let current = Style::new(cell, palette);
        if spans.last().is_none_or(|s| s.1 != current) {
            if spans.len() == 1024 {
                overflow = true;
                return;
            }
            spans.push((offset, current))
        }
    });
    // Any redaction or truncation invalidates the mapping of byte positions.
    if overflow || content.trim_end() != safe {
        return Vec::new();
    }
    spans.retain(|(i, _)| *i < safe.len() && safe.is_char_boundary(*i));
    if spans.len() == 1 && spans[0].1 == Style::new(&Cell::default(), palette) {
        spans.clear()
    }
    spans
}

pub(super) fn encode<T: EventListener>(
    t: &Term<T>,
    safe: &str,
    palette: Palette,
) -> Option<String> {
    let runs = runs(t, safe, palette);
    if runs.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut cursor = 0;
    for (offset, style) in runs {
        out.push_str(safe.get(cursor..offset)?);
        style.sgr(&mut out);
        cursor = offset;
    }
    out.push_str(&safe[cursor..]);
    out.push_str("\x1b[0m");
    if out.len() > safe.len() + safe.len().clamp(96, 4096)
        || out.encode_utf16().count() + safe.matches('\n').count() + CLEAR.len() > LIMIT
    {
        return None;
    }
    Some(out)
}

pub(in crate::duo) fn draw(
    p: &Painter,
    at: Pos2,
    row: &Value,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let output = &row["output"];
    let safe = row["text"].as_str().unwrap_or_default();
    let fallback = || super::super::board::text(p, at, &row["text"], font.clone(), color, width);
    if safe.len() > 65536
        || !output["buffer"]
            .as_str()
            .is_some_and(|s| s.contains("\x1b["))
    {
        return fallback();
    }
    let key = Id::new(("duo-styles", output, safe));
    let runs = p
        .ctx()
        .data_mut(|d| d.get_temp::<Arc<Runs>>(key))
        .unwrap_or_else(|| {
            let runs = Arc::new(runs(&screen(output), safe, Palette::default()));
            p.ctx().data_mut(|d| d.insert_temp(key, runs.clone()));
            runs
        });
    if runs.is_empty() {
        return fallback();
    }
    let mut job = text::LayoutJob::default();
    job.wrap.max_rows = 300; // Same upper bound as the shared terminal grid.
    job.wrap.max_width = width.max(1.);
    job.wrap.break_anywhere = true;
    for (i, (start, style)) in runs.iter().enumerate() {
        let end = runs.get(i + 1).map_or(safe.len(), |s| s.0);
        job.append(&safe[*start..end], 0., style.format(&font, color));
    }
    let line = p.layout_job(job);
    p.galley(at, line.clone(), color);
    line
}

#[test]
fn shared_color_roundtrip_preserves_wide_text_and_never_restores_hidden_or_masked_text() {
    let original = screen(
        &json!({"cols":48,"rows":5,"buffer":"\u{1b}[1;31;4m红色!\u{1b}[0m ok\r\n\u{1b}[38;2;18;127;230mwide"}),
    );
    let safe = "红色! ok\nwide";
    let data = encode(&original, safe, Palette::default()).unwrap();
    assert!(data.contains("38;2;18;127;230m"));
    let output = json!({"cols":48,"rows":5,"buffer":data.replace('\n',"\r\n")});
    assert_eq!(plain(&output), safe);
    let received = runs(&screen(&output), safe, Palette::default());
    assert!(received[0].1.flags.contains(Flags::BOLD | Flags::UNDERLINE));
    assert_eq!(
        received.last().unwrap().1.fg,
        Some(Color32::from_rgb(18, 127, 230))
    );
    for altered in ["[REDACTED]", "wide", "红色! ok"] {
        assert!(encode(&original, altered, Palette::default()).is_none())
    }
    let hidden = screen(&json!({"buffer":"\u{1b}[8mINVISIBLE\u{1b}[0m visible"}));
    let view = crate::session::screen_text(&hidden);
    assert!(!view.contains("INVISIBLE"));
    assert!(
        !encode(&hidden, view.trim_end(), Palette::default())
            .unwrap_or_default()
            .contains("INVISIBLE")
    );
}
