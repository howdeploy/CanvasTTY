//! Terminal mouse protocols carry bytes, not necessarily UTF-8 text.
use alacritty_terminal::term::TermMode;
use eframe::egui::{Modifiers, MouseWheelUnit, PointerButton};

pub(crate) fn button(b: PointerButton) -> Option<u8> {
    match b {
        PointerButton::Primary => Some(0),
        PointerButton::Middle => Some(1),
        PointerButton::Secondary => Some(2),
        _ => None,
    }
}

pub(crate) fn report(
    mode: TermMode,
    code: u8,
    release: bool,
    (x, y): (usize, usize),
    mods: Modifiers,
) -> Vec<u8> {
    let flags = u8::from(mods.shift) * 4 + u8::from(mods.alt) * 8 + u8::from(mods.ctrl) * 16;
    if mode.contains(TermMode::SGR_MOUSE) {
        let suffix = if release { 'm' } else { 'M' };
        return format!("\x1b[<{};{x};{y}{suffix}", code + flags).into_bytes();
    }
    let code = if release { 3 } else { code };
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let limit = if utf8 { 2015 } else { 223 };
    if x > limit || y > limit {
        return Vec::new();
    }
    let mut seq = vec![27, b'[', b'M', 32 + code + flags];
    for n in [x, y] {
        if utf8 {
            let ch = char::from_u32(32 + n as u32).unwrap();
            seq.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            seq.push(32 + n as u8);
        }
    }
    seq
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Wheel {
    last: f64,
    remainder: f32,
}

impl Wheel {
    /// Returns scrollback lines and application mouse ticks separately.
    pub(crate) fn consume(
        &mut self,
        unit: MouseWheelUnit,
        dy: f32,
        now: f64,
        cell_height: f32,
        rows: usize,
    ) -> (i32, usize) {
        if !dy.is_finite() || dy.abs() < 0.001 {
            return (0, 0);
        }
        if now - self.last > 0.15 || self.remainder * dy < 0. {
            self.remainder = 0.;
        }
        self.last = now;
        self.remainder += match unit {
            MouseWheelUnit::Point => dy / cell_height.max(12.),
            MouseWheelUnit::Line => dy * 3.,
            MouseWheelUnit::Page => dy * rows as f32,
        };
        let lines = self.remainder.trunc().clamp(-512., 512.) as i32;
        self.remainder = self.remainder.fract();
        let ticks = match unit {
            MouseWheelUnit::Point => lines.unsigned_abs().min(3) as usize,
            MouseWheelUnit::Line => (dy.abs().round() as usize).clamp(1, 64),
            MouseWheelUnit::Page => 1,
        };
        (lines, ticks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sgr_release_and_legacy_coordinates() {
        let sgr = TermMode::SGR_MOUSE;
        assert_eq!(
            report(sgr, 0, false, (1, 1), Modifiers::NONE),
            b"\x1b[<0;1;1M"
        );
        assert_eq!(
            report(sgr, 2, true, (345, 25), Modifiers::CTRL | Modifiers::ALT),
            b"\x1b[<26;345;25m"
        );
        assert_eq!(
            report(TermMode::NONE, 0, true, (1, 1), Modifiers::NONE),
            b"\x1b[M#!!"
        );
        assert_eq!(
            report(TermMode::NONE, 0, false, (200, 1), Modifiers::NONE),
            b"\x1b[M \xe8!"
        );
        assert!(report(TermMode::NONE, 0, false, (224, 1), Modifiers::NONE).is_empty());
        assert_eq!(
            report(TermMode::UTF8_MOUSE, 0, false, (224, 1), Modifiers::NONE),
            "\x1b[M Ā!".as_bytes()
        );
    }
    #[test]
    fn wheel_distinguishes_mouse_notches_from_pixel_scroll() {
        use MouseWheelUnit::*;
        let mut w = Wheel::default();
        assert_eq!(w.consume(Line, 1., 0., 16., 24), (3, 1));
        assert_eq!(w.consume(Page, -1., 0.01, 16., 24), (-24, 1));
        assert_eq!(w.consume(Point, 8., 0.02, 16., 24), (0, 0));
        assert_eq!(w.consume(Point, 9., 0.03, 16., 24), (1, 1));
        assert_eq!(w.consume(Point, -8., 0.04, 16., 24), (0, 0));
        assert_eq!(w.consume(Point, -8., 0.50, 16., 24), (0, 0));
        assert_eq!(w.consume(Point, 8., 0.51, 16., 24), (0, 0));
        assert_eq!(w.consume(Point, 80., 0.52, 16., 24), (5, 3));
    }
}
