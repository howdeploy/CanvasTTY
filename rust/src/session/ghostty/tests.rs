use super::vt::*;
use alacritty_terminal::{
    event::WindowSize,
    term::cell::Flags,
    vte::ansi::{Color, CursorShape, Rgb},
};
fn dims(cols: u16, rows: u16) -> WindowSize {
    WindowSize {
        num_cols: cols,
        num_lines: rows,
        cell_width: 8,
        cell_height: 17,
    }
}
fn text(screen: &Frame, idx: usize) -> String {
    screen.rows[idx]
        .iter()
        .filter(|c| {
            !c.flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        })
        .map(|c| {
            let mut t = c.c.to_string();
            if let Some(v) = c.zerowidth() {
                t.extend(v)
            }
            t
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}
#[test]
fn libghostty_receives_split_utf8_and_caches_unmodified_rows() {
    let mut term = Vt::new(dims(40, 5), 200).unwrap();
    let sequence = "Привет, e\u{301}界!";
    for b in sequence.as_bytes() {
        term.write(&[*b]).unwrap();
    }
    let first = term.frame(0).unwrap();
    assert_eq!(text(&first, 0), sequence);
    assert!(first.rows[0][9].flags.contains(Flags::WIDE_CHAR));
    assert!(first.rows[0][10].flags.contains(Flags::WIDE_CHAR_SPACER));
    assert_eq!(first.cursor.point.column.0, 12);
    term.write(b"\r\nnext").unwrap();
    let next = term.frame(0).unwrap();
    assert_eq!(text(&next, 0), sequence);
    assert_eq!(text(&next, 1), "next");
    assert!(std::sync::Arc::ptr_eq(&first.rows[3], &next.rows[3]));
}
#[test]
fn ghostty_style_and_cursor_records_follow_the_bundled_abi() {
    let mut term = Vt::new(dims(24, 6), 20).unwrap();
    term.write(b"\x1b[1;3;4;9;31;48;2;2;5;9mR\x1b[0m\x1b[38;2;88;99;111mZ\x1b[0m\x1b[6 q")
        .unwrap();
    let view = term.frame(0).unwrap();
    let c = &view.rows[0][0];
    assert!(
        c.flags
            .contains(Flags::BOLD | Flags::ITALIC | Flags::UNDERLINE | Flags::STRIKEOUT),
        "{:?}",
        c.flags
    );
    assert_eq!(c.fg, Color::Indexed(9));
    assert_eq!(c.bg, Color::Spec(Rgb { r: 2, g: 5, b: 9 }));
    assert_eq!(
        view.rows[0][1].fg,
        Color::Spec(Rgb {
            r: 88,
            g: 99,
            b: 111
        })
    );
    assert_eq!(view.cursor.shape, CursorShape::Beam);
    assert!(!view.blink);
    term.write(b"\x1b[?25l").unwrap();
    assert_eq!(term.frame(0).unwrap().cursor.shape, CursorShape::Hidden);
}
#[test]
fn ghostty_history_resize_and_alternate_screen_are_private() {
    let mut term = Vt::new(dims(20, 5), 100).unwrap();
    for i in 0..10 {
        term.write(format!("row-{i}\r\n").as_bytes()).unwrap();
    }
    let upper = term.frame(4).unwrap();
    assert_eq!(text(&upper, 0), "row-2");
    assert_eq!(upper.cursor.shape, CursorShape::Hidden);
    let normal = term.frame(0).unwrap();
    assert_eq!(text(&normal, 0), "row-6");
    term.write(b"\x1b[?1049h\x1b[Halternate").unwrap();
    assert_eq!(text(&term.frame(0).unwrap(), 0), "alternate");
    term.write(b"\x1b[?1049l").unwrap();
    assert_eq!(text(&term.frame(0).unwrap(), 0), "row-6");
    term.resize(dims(43, 7)).unwrap();
    let larger = term.frame(0).unwrap();
    assert_eq!(larger.rows.len(), 7);
    assert_eq!(larger.rows[0].len(), 43);
    assert_eq!(text(&larger, 0), "row-4");
    assert!(term.frame(5000).is_err());
    let mut other = Vt::new(dims(20, 5), 10).unwrap();
    assert_eq!(text(&other.frame(0).unwrap(), 0), "");
}
#[test]
fn ghostty_wrap_rows_and_multiplexed_frames() {
    let mut term = Vt::new(dims(20, 5), 100).unwrap();
    term.write(b"123456789012345678901").unwrap();
    let view = term.frame(0).unwrap();
    assert_eq!(text(&view, 1), "1");
    assert!(view.rows[0][19].flags.contains(Flags::WRAPLINE));
    term.write(b"\x1b[?2026h\rtest").unwrap();
    assert!(term.synchronized().unwrap());
    term.write(b"\x1b[?2026l").unwrap();
    assert!(!term.synchronized().unwrap());
    assert_eq!(text(&term.frame(0).unwrap(), 1), "test");
}
