use crate::{document, element, visible};
use serde_json::Value;
use std::fmt::Write;
use vt100::{Cell, Color, Parser};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

#[derive(Default)]
pub struct Terminal {
    screen: Option<Parser>,
    pub cursor: Option<u64>,
}

fn color(value: Color, default: &str) -> String {
    match value {
        Color::Default => default.to_owned(),
        Color::Rgb(r, g, b) => format!("rgb({r},{g},{b})"),
        Color::Idx(index) => match index {
            0..=15 => [
                "#2e3436", "#cc0000", "#4e9a06", "#c4a000", "#3465a4", "#75507b", "#06989a",
                "#d3d7cf", "#555753", "#ef2929", "#8ae234", "#fce94f", "#729fcf", "#ad7fa8",
                "#34e2e2", "#eeeeec",
            ][index as usize]
                .to_owned(),
            16..=231 => {
                let i = index - 16;
                let v = |x: u8| [0, 95, 135, 175, 215, 255][(x % 6) as usize];
                format!("rgb({},{},{})", v(i / 36), v(i / 6), v(i))
            }
            _ => format!("#{0:02x}{0:02x}{0:02x}", 8 + 10 * (index - 232)),
        },
    }
}
fn style(cell: &Cell) -> String {
    let mut s = String::new();
    if cell.fgcolor() != Color::Default || cell.bgcolor() != Color::Default || cell.inverse() {
        let mut fg = color(cell.fgcolor(), "#f8f7f1");
        let mut bg = color(cell.bgcolor(), "#292a35");
        if cell.inverse() {
            std::mem::swap(&mut fg, &mut bg)
        }
        let _ = write!(&mut s, "color:{fg};background:{bg};");
    }
    if cell.bold() {
        s.push_str("font-weight:700;")
    }
    if cell.italic() {
        s.push_str("font-style:italic;")
    }
    if cell.underline() {
        s.push_str("text-decoration:underline;")
    }
    if cell.dim() {
        s.push_str("opacity:.6;")
    }
    s
}

impl Terminal {
    pub fn update(&mut self, pages: &[Value]) {
        let mut dirty = false;
        for page in pages {
            if page["gap"] == true {
                self.screen = None;
                visible("gap", true)
            }
            let rows = page["rows"].as_u64().unwrap_or(24).clamp(1, 150) as u16;
            let cols = page["cols"].as_u64().unwrap_or(80).clamp(2, 360) as u16;
            let term = self.screen.get_or_insert_with(|| {
                dirty = true;
                Parser::new(rows, cols, 1200)
            });
            if term.screen().size() != (rows, cols) {
                term.screen_mut().set_size(rows, cols);
                dirty = true;
            }
            if let Some(text) = page["data"].as_str().filter(|s| !s.is_empty()) {
                term.process(text.as_bytes());
                dirty = true;
            }
            self.cursor = page["offset"].as_u64();
        }
        if dirty && let Some(term) = self.screen.as_mut() {
            render(term);
        }
    }
}

fn render(term: &mut Parser) {
    let parent = element("terminal");
    let follow = parent.scroll_height() - parent.scroll_top() - parent.client_height() < 20;
    let output = element("screen");
    output.set_text_content(None);
    let document = document();
    let emit = |style: &str, buf: &mut String| {
        if buf.is_empty() {
            return;
        }
        let span = document
            .create_element("span")
            .unwrap()
            .unchecked_into::<HtmlElement>();
        if !style.is_empty() {
            span.style().set_css_text(style)
        }
        // Never interpret PTY output as markup, links or clipboard operations.
        span.set_text_content(Some(buf));
        let _ = output.append_child(&span);
        buf.clear();
    };
    let mut buf = String::new();
    let mut last = String::new();
    let (rows, cols) = term.screen().size();
    term.screen_mut().set_scrollback(1200);
    loop {
        let offset = term.screen().scrollback();
        let count = if offset == 0 {
            rows
        } else {
            rows.min(offset as u16)
        };
        let screen = term.screen();
        for row in 0..count {
            for col in 0..cols {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let mut css = style(cell);
                if offset == 0 && !screen.hide_cursor() && screen.cursor_position() == (row, col) {
                    css.push_str("outline:1px solid;")
                }
                if css != last {
                    emit(&last, &mut buf);
                    last = css;
                }
                if cell.has_contents() {
                    buf.push_str(cell.contents())
                } else {
                    buf.push(' ')
                }
            }
            buf.push('\n');
        }
        if offset == 0 {
            break;
        }
        term.screen_mut().set_scrollback(offset - count as usize);
    }
    emit(&last, &mut buf);
    if follow {
        parent.set_scroll_top(parent.scroll_height());
    }
}
