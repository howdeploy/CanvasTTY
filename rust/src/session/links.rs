//! Hit testing follows logical lines, but an OSC 8 display label is trusted only on one complete row.
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Point},
    term::cell::Flags,
};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Url(String),
    File(PathBuf),
}

pub(crate) struct Link {
    pub target: Target,
    pub columns: Range<usize>,
}

fn http(value: &str) -> Option<String> {
    let (scheme, _) = value.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    crate::browser::address(value)
}

fn visible_url(value: &str) -> Option<String> {
    let uri = http(value.trim())?;
    let url = url::Url::parse(&uri).ok()?;
    if let url::Host::Domain(host) = url.host()? {
        let host = host.strip_suffix('.').unwrap_or(host);
        if host != "localhost"
            && (!host.contains('.')
                || host.len() > 253
                || !host.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }))
        {
            return None;
        }
    }
    Some(uri)
}

fn location(n: &str) -> Option<()> {
    (n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<i32>().ok()? > 0).then_some(())
}

// The file opener receives only a path, never a URI, position suffix or command.
pub(crate) fn file(value: &str) -> Option<PathBuf> {
    if value.encode_utf16().count() > 4096 || value.chars().any(char::is_control) {
        return None;
    }
    let mut path = value.trim();
    let decoded;
    let mut positioned = false;
    if path
        .split_once(':')
        .is_some_and(|(s, _)| s.eq_ignore_ascii_case("file") || s.eq_ignore_ascii_case("vscode"))
    {
        let uri = url::Url::parse(path).ok()?;
        if uri.password().is_some()
            || !uri.username().is_empty()
            || uri.port().is_some()
            || uri.query().is_some()
            || !matches!(
                (uri.scheme(), uri.host_str()),
                ("file", None | Some("localhost")) | ("vscode", Some("file"))
            )
        {
            return None;
        }
        if let Some(hash) = uri.fragment().filter(|v| !v.is_empty()) {
            let body = hash.strip_prefix('L').unwrap_or(hash);
            if let Some((line, column)) = body.split_once('C') {
                location(line)?;
                location(column)?;
            } else {
                location(body)?;
            }
            positioned = true;
        }
        if uri
            .path()
            .as_bytes()
            .split(|&b| b == b'%')
            .skip(1)
            .any(|s| s.len() < 2 || !s[..2].iter().all(u8::is_ascii_hexdigit))
        {
            return None;
        }
        decoded = percent_encoding::percent_decode_str(uri.path())
            .decode_utf8()
            .ok()?
            .into_owned();
        path = &decoded;
        if matches!(path.as_bytes(), [b'/', drive, b':', b'/', ..] if drive.is_ascii_alphabetic()) {
            path = &path[1..];
        }
    }
    for _ in 0..2 {
        let Some((name, index)) = path.rsplit_once(':') else {
            break;
        };
        if !index.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        location(index)?;
        positioned = true;
        path = name;
    }
    let drive =
        matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
    if path.is_empty()
        || path.chars().any(char::is_control)
        || path[if drive { 2 } else { 0 }..].contains(':')
        || !positioned && !path.contains(['/', '\\'])
        || path.starts_with('\\')
        || path.starts_with("//")
        || path.starts_with("/\\")
    {
        return None;
    }
    Some(path.into())
}

/// Resolve only on activation. Keep canonical containment separate from display text.
pub(crate) fn resolve(path: &Path, cwd: &Path) -> Option<(PathBuf, bool)> {
    if !cwd.is_absolute() {
        return None;
    }
    let root = cwd.canonicalize().ok()?;
    let target = if let Ok(suffix) = path.strip_prefix("~") {
        directories::BaseDirs::new()?.home_dir().join(suffix)
    } else {
        root.join(path)
    };
    let file = target.canonicalize().ok()?;
    // The macOS temporary directory itself lives under /private.
    let shared = file
        .iter()
        .zip(root.iter())
        .take_while(|(a, b)| a == b)
        .count();
    if !file.is_file()
        || file
            .iter()
            .skip(shared)
            .any(|part| !crate::files::safe_name(&part.to_string_lossy()))
    {
        return None;
    }
    #[cfg(windows)]
    if !matches!(file.components().next(), Some(std::path::Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    let inside = file.starts_with(root);
    Some((file, inside))
}

fn system_document(path: &Path) -> Result<bool, String> {
    let file = crate::material_text::regular(path)?;
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return Ok(false);
    };
    if !matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "rst"
            | "log"
            | "rs"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "go"
            | "kt"
            | "java"
            | "swift"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "csv"
            | "ini"
            | "pdf"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
    ) {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if file
            .metadata()
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o111
            != 0
        {
            return Ok(false);
        }
    }
    use std::io::Read;
    let mut bytes = [0; 64];
    let len = (&file).read(&mut bytes).map_err(|e| e.to_string())?;
    let prefix = &bytes[..len];
    Ok(![b"#!" as &[u8], b"MZ", b"\x7fELF", b"[Desktop Entry]"]
        .iter()
        .any(|m| prefix.starts_with(m)))
}

#[cfg(unix)]
fn open_system(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    let mut child = std::process::Command::new(opener)
        .arg(path)
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn open_system(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // The canonical local path lives through the call, and no command line is supplied.
    let code = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::core::w!("open"),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if code <= 32 {
        return Err(format!("ShellExecuteW ({code})"));
    }
    Ok(())
}

impl crate::Canvas {
    pub(crate) fn terminal_url(&mut self, ctx: &eframe::egui::Context, l: usize) {
        use crate::{BROWSER, controls, fonts, settings::text, skin};
        use eframe::egui::*;
        let Some(Target::Url(url)) = self.link.as_ref() else {
            return;
        };
        let mut action = self.w.prefs["terminalLinkOpenMode"]
            .as_str()
            .filter(|value| crate::settings::options("terminalLinkOpenMode").contains(value))
            .unwrap_or("ask");
        if action == "ask" {
            let id = "open-link";
            if !self.link_shade.dialog(ctx, id) {
                return;
            }
            let c = controls::palette(&self.w.prefs);
            let opacity = self.link_shade.opacity;
            let screen = ctx.screen_rect();
            let narrow = screen.width() < 560.;
            let pad = if narrow { 14 } else { 28 };
            let modal = Modal::new(id.into())
                .area(Modal::default_area(id.into()).fade_in(false).anchor(
                    Align2::CENTER_CENTER,
                    vec2(0., crate::titlebar::height(ctx) * 0.5),
                ))
                .backdrop_color(Color32::TRANSPARENT)
                .frame(
                    Frame::new()
                        .fill(c.base.gamma_multiply(opacity))
                        .inner_margin(pad)
                        .corner_radius(24.)
                        .stroke((1., c.fg.gamma_multiply(0.11 * opacity)))
                        .shadow(controls::popup_shadow(&self.w.prefs, opacity)),
                )
                .show(ctx, |ui| {
                    ui.multiply_opacity(opacity);
                    let width = (screen.width() - 32.).min(520.) - 2. * pad as f32;
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(10., 10.);
                    let (head, _) = ui.allocate_exact_size(vec2(width, 52.), Sense::hover());
                    let icon = Rect::from_min_size(head.min, Vec2::splat(52.));
                    ui.painter().rect_filled(icon, 15., c.accent);
                    skin::glyph(ui.painter(), icon.center(), "globe", 28., c.contrast());
                    let title = head.min + vec2(66., 1.);
                    ui.painter().text(
                        title,
                        Align2::LEFT_TOP,
                        text("terminalLinkTitle", l),
                        fonts::strong(21.),
                        c.fg,
                    );
                    ui.painter().text(
                        title + vec2(0., 30.),
                        Align2::LEFT_TOP,
                        text("terminalLinkDescription", l),
                        FontId::proportional(12.),
                        c.muted,
                    );
                    for (offset, symbol, key) in [
                        (17., "close", "close"),
                        (59., "settings", "terminalLinkOpenMode"),
                    ] {
                        let area = Rect::from_center_size(
                            head.right_center() - vec2(offset, 0.),
                            Vec2::splat(34.),
                        );
                        if ui
                            .place(area, skin::glyph_button(symbol, text(key, l), 34.))
                            .clicked()
                        {
                            action = key;
                        }
                    }
                    Frame::new()
                        .fill(c.soft)
                        .inner_margin(Margin::symmetric(12, 10))
                        .corner_radius(9.)
                        .show(ui, |ui| {
                            ui.set_width(width - 24.);
                            ui.add(
                                Label::new(RichText::new(url).font(fonts::code(11.)).color(c.fg))
                                    .truncate()
                                    .selectable(true),
                            );
                        });
                    let mut choice = |ui: &mut Ui, key, symbol, value| {
                        let primary = value == "canvas";
                        let ink = if primary { c.contrast() } else { c.fg };
                        let icon = Id::new(symbol);
                        let height = if narrow {
                            40.
                        } else if value == "copy" {
                            46.
                        } else {
                            54.
                        };
                        let button = Button::new((
                            Atom::grow(),
                            Atom::custom(icon, Vec2::splat(19.)),
                            RichText::new(text(key, l))
                                .font(fonts::strong(13.))
                                .color(ink),
                            Atom::grow(),
                        ))
                        .fill(if primary { c.accent } else { c.soft })
                        .min_size(vec2(ui.available_width(), height))
                        .corner_radius(13.)
                        .atom_ui(ui);
                        if let Some(rect) = button.rect(icon) {
                            skin::glyph(ui.painter(), rect.center(), symbol, 19., ink);
                        }
                        if button.response.clicked() {
                            action = value;
                        }
                    };
                    if narrow {
                        choice(ui, "terminalLinkCanvas", "app-window", "canvas");
                        choice(ui, "terminalLinkExternal", "globe", "external");
                    } else {
                        ui.columns(2, |cols| {
                            choice(&mut cols[0], "terminalLinkCanvas", "app-window", "canvas");
                            choice(&mut cols[1], "terminalLinkExternal", "globe", "external");
                        });
                    }
                    choice(ui, "terminalLinkCopy", "copy", "copy");
                });
            if modal.should_close() {
                action = "close";
            }
            if action == "ask" {
                return;
            }
            self.link_shade = Default::default();
        }
        let Some(Target::Url(url)) = self.link.take() else {
            return;
        };
        match action {
            "external" => ctx.open_url(OpenUrl::new_tab(url)),
            "canvas" => {
                self.full = None;
                if let Some(id) = self.w.add(BROWSER, ctx)
                    && let Some(card) = self.w.cards.iter_mut().find(|c| c.id == id)
                {
                    card.browser.navigate(url);
                    self.jump = Some(id);
                    self.changed(ctx);
                }
            }
            "copy" => ctx.copy_text(url),
            "terminalLinkOpenMode" => self.panel.destination("terminalLinkOpenMode"),
            _ => {}
        }
    }

    pub(crate) fn open_terminal_file(&mut self, ctx: &eframe::egui::Context, path: PathBuf) {
        if self.duo.live() || self.companion.live() || !path.canonicalize().is_ok_and(|p| p == path)
        {
            return;
        }
        // Do not pass executable types or unknown file associations to the desktop shell.
        match system_document(&path) {
            Ok(true) => {
                if let Err(e) = open_system(&path) {
                    self.error = e
                }
            }
            Ok(false) => self.add_materials(ctx, vec![path], None),
            Err(e) => self.error = e,
        }
    }
}

fn plain(text: &str, offset: usize) -> Option<(Target, Range<usize>)> {
    for (start, _) in text.match_indices("http") {
        if start > offset
            || text[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        let end = text[start..]
            .find(|c: char| c.is_whitespace() || "<>\"'`)]".contains(c))
            .map_or(text.len(), |i| start + i);
        let raw = text[start..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let range = start..start + raw.len();
        if range.contains(&offset)
            && let Some(url) = http(raw)
        {
            return Some((Target::Url(url), range));
        }
    }
    let mut pos = 0;
    while pos < text.len() && pos <= offset {
        let c = text[pos..].chars().next()?;
        if matches!(c, '\'' | '"' | '`') {
            let begin = pos + 1;
            if let Some(i) = text[begin..].find(c) {
                let closing = begin + i;
                let mut end = closing + 1;
                for _ in 0..2 {
                    let Some(suffix) = text[end..].strip_prefix(':') else {
                        break;
                    };
                    let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
                    if digits == 0 {
                        break;
                    }
                    end += digits + 1;
                }
                if offset < end {
                    let raw = format!("{}{}", &text[begin..closing], &text[closing + 1..end]);
                    return Some((Target::File(file(&raw)?), pos..end));
                }
                pos = end;
                continue;
            }
        }
        let end = text[pos..]
            .find(|ch: char| ch.is_whitespace() || "<>\"'`()[]{}".contains(ch))
            .map_or(text.len(), |i| pos + i);
        if end == pos {
            pos += c.len_utf8();
            continue;
        }
        if offset < end {
            let raw = text[pos..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            if offset >= pos + raw.len() {
                return None;
            }
            return Some((Target::File(file(raw)?), pos..pos + raw.len()));
        }
        pos = end;
    }
    None
}

pub(crate) fn shared_reference(text: &str, offset: usize) -> Option<&str> {
    let (Target::File(_), range) = plain(text, offset)? else {
        return None;
    };
    text.get(range)
}

pub(crate) fn hit<T: EventListener>(t: &Term<T>, at: Point) -> Option<Link> {
    let grid = t.grid();
    let row = &grid[at.line];
    if let Some(label) = row[at.column].hyperlink() {
        let mut start = at.column.0;
        let mut end = start + 1;
        while start > 0 && row[Column(start - 1)].hyperlink().as_ref() == Some(&label) {
            start -= 1
        }
        while end < t.columns() && row[Column(end)].hyperlink().as_ref() == Some(&label) {
            end += 1
        }
        let target = if let Some(path) = file(label.uri()) {
            Target::File(path)
        } else {
            let wrapped = at.line > t.topmost_line()
                && grid[at.line - 1i32][t.last_column()]
                    .flags
                    .contains(Flags::WRAPLINE);
            let mut visible = String::new();
            if !wrapped && end < t.columns() {
                for column in start..end {
                    super::append_visible(&mut visible, &row[Column(column)]);
                }
            }
            Target::Url(visible_url(&visible).or_else(|| http(label.uri()))?)
        };
        return Some(Link {
            target,
            columns: start..end,
        });
    }
    let first = t.line_search_left(at).line;
    let last = t.line_search_right(at).line;
    if (last - first).0 >= 100 {
        return None;
    }
    let mut text = String::new();
    let mut offsets = Vec::with_capacity(t.columns());
    for line in first.0..=last.0 {
        let line = alacritty_terminal::index::Line(line);
        for column in 0..t.columns() {
            let cell = &grid[line][Column(column)];
            if line == at.line {
                let offset = if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    offsets.last().copied().unwrap_or(text.len())
                } else {
                    text.len()
                };
                offsets.push(offset);
            }
            super::append_visible(&mut text, cell);
        }
    }
    let (target, range) = plain(&text, offsets[at.column.0])?;
    let start = offsets.partition_point(|&i| i < range.start);
    let end = offsets.partition_point(|&i| i < range.end);
    Some(Link {
        target,
        columns: start..end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{
        event::VoidListener,
        index::Line,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    fn terminal(input: &str, cols: usize) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(cols, 5), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut t, input.as_bytes());
        t
    }

    #[test]
    fn positions_are_validated_and_stripped_before_opening() {
        for reference in [
            "/Users/runner/main.go:42:7",
            "file:///Users/runner/main.go#L42C7",
            "vscode://file/Users/runner/main.go:42:7",
        ] {
            assert_eq!(file(reference), Some("/Users/runner/main.go".into()));
        }
        assert_eq!(
            file("file:///C:/Users/My%20Project/name.txt:2"),
            Some("C:/Users/My Project/name.txt".into())
        );
        assert_eq!(
            file(r"C:\Users\runner\src\file.rs:12"),
            Some(r"C:\Users\runner\src\file.rs".into())
        );
        assert_eq!(file("main.go:3"), Some("main.go".into()));
        for invalid in [
            "plainword",
            "javascript:alert(1)",
            "http://example.com/a:5",
            "file://remote/path/main.go:2",
            "vscode://command/workbench.action.openSettings",
            "file:///tmp/a?cmd=run",
            "file:///tmp/a%00",
            "file:///tmp/b%zz",
            "/tmp/a:0",
            "/tmp/a:2:0",
            "/tmp/a:99999999999",
            "/tmp/a:4#bad",
            "C:main.go:4",
            r"\\server\file.go",
            r"\root\a.go",
            "//remote/file.go",
            "/tmp/a\0.go",
            &"/".repeat(4097),
        ] {
            assert_eq!(file(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn wrapped_links_keep_cell_coordinates_and_quoted_paths() {
        let text = "Код 界 /Users/runner/project/src/example.go:42:7";
        let t = terminal(text, 32);
        for (y, x) in [(0, 7), (1, 9)] {
            let link = hit(&t, Point::new(Line(y), Column(x))).unwrap();
            assert_eq!(
                link.target,
                Target::File("/Users/runner/project/src/example.go".into())
            );
            if y == 0 {
                assert_eq!(link.columns, 7..32)
            }
        }
        let t = terminal("/tmp/1234界.go:9", 10);
        assert_eq!(
            hit(&t, Point::new(Line(1), Column(1))).unwrap().target,
            Target::File("/tmp/1234界.go".into())
        );
        let quoted = r#"See [source](/tmp/file.go:4), "My Project/main.go":12."#;
        let (path, range) = plain(quoted, quoted.find("main.go").unwrap()).unwrap();
        assert_eq!(path, Target::File("My Project/main.go".into()));
        assert_eq!(&quoted[range], r#""My Project/main.go":12"#);
        let (path, range) = plain(quoted, quoted.find("file.go").unwrap()).unwrap();
        assert_eq!(path, Target::File("/tmp/file.go".into()));
        assert_eq!(&quoted[range], "/tmp/file.go:4");
        let t = terminal(&format!("/tmp/{}", "a".repeat(1020)), 10);
        assert!(hit(&t, Point::new(Line(4), Column(1))).is_none());
    }

    #[test]
    fn osc_uses_complete_visible_urls_only() {
        let osc = |label: &str, cols| {
            terminal(
                &format!("\x1b]8;;https://safe.example/\x1b\\{label}\x1b]8;;\x1b\\"),
                cols,
            )
        };
        let target =
            |t: &Term<VoidListener>, row| hit(t, Point::new(Line(row), Column(0))).unwrap().target;
        assert_eq!(
            target(&osc("https://label.example", 80), 0),
            Target::Url("https://label.example/".into())
        );
        assert_eq!(
            target(&osc("https://evil.com.trusted.com", 16), 0),
            Target::Url("https://safe.example/".into())
        );
        assert_eq!(
            target(&osc("https://evil.com.trusted.com", 16), 1),
            Target::Url("https://safe.example/".into())
        );
        for label in [
            "Open docs",
            "https://invalid",
            "https://a:b@example.com",
            "https://foo../",
            "javascript:alert(1)",
        ] {
            assert_eq!(
                target(&osc(label, 80), 0),
                Target::Url("https://safe.example/".into())
            );
        }
        let t = terminal("See https://example.com/test.", 12);
        assert_eq!(
            target(&t, 1),
            Target::Url("https://example.com/test".into())
        );
    }

    #[test]
    fn system_handoff_excludes_scripts_launchers_and_disguised_binaries() {
        let root = tempfile::tempdir().unwrap();
        for (name, content, safe) in [
            ("read me (1).TXT", "hello", true),
            ("file.rs", "fn main() {}", true),
            ("app.sh", "echo hi", false),
            ("run.cmd", "start", false),
            ("run.txt", "#!/bin/sh", false),
            ("link.txt", "[Desktop Entry]", false),
            ("link.lnk", "link", false),
            ("a.md", "MZ", false),
        ] {
            let path = root.path().join(name);
            std::fs::write(&path, content).unwrap();
            assert_eq!(system_document(&path).unwrap(), safe, "{name}");
        }
        std::fs::write(root.path().join(".env"), "example").unwrap();
        assert!(resolve(Path::new(".env"), root.path()).is_none());
    }

    #[test]
    fn only_canonical_regular_files_pass_and_external_paths_need_confirmation() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("project");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("input.rs"), "text").unwrap();
        std::fs::write(tmp.path().join("outside.txt"), "text").unwrap();
        assert!(resolve(Path::new("input.rs"), &dir).unwrap().1);
        assert!(!resolve(Path::new("../outside.txt"), &dir).unwrap().1);
        assert!(resolve(Path::new("unknown"), &dir).is_none());
        assert!(resolve(&dir, &dir).is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("outside.txt"), dir.join("indirect"))
                .unwrap();
            assert!(!resolve(Path::new("indirect"), &dir).unwrap().1);
            assert!(resolve(Path::new("/dev/null"), &dir).is_none());
        }
    }
}
