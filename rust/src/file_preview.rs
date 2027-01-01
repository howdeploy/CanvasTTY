//! Inert code and Markdown previews. No paths or remote media go to the parser.
use eframe::egui::*;
use pulldown_cmark::{Event as Md, Options, Parser, Tag, TagEnd};
use std::{
    path::Path,
    sync::{Arc, LazyLock, mpsc},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, ThemeSet},
    parsing::SyntaxSet,
};

const MAX_BYTES: usize = 250 * 1024;
const MAX_LINES: usize = 5_000;
const MAX_COLUMN: usize = 4_096;
const MAX_TOKENS: usize = 20_000;

pub(crate) fn size_label(size: u64) -> String {
    if size < 1024 {
        return format!("{size} B");
    }
    let mut value = size as f64 / 1024.;
    for unit in ["KB", "MB", "GB", "TB"] {
        if value < 1024. || unit == "TB" {
            let rounded = if value >= 100. {
                value.round()
            } else {
                (value * 10.).round() / 10.
            };
            return format!("{rounded} {unit}");
        }
        value /= 1024.;
    }
    unreachable!()
}

fn bounded(text: &str) -> bool {
    text.len() <= MAX_BYTES
        && text
            .split('\n')
            .enumerate()
            .all(|(i, s)| i < MAX_LINES && s.encode_utf16().count() <= MAX_COLUMN)
}

fn syntax(extension: &str) -> &str {
    match extension {
        "ts" | "tsx" | "jsx" | "mjs" | "cjs" => "js",
        "jsonc" => "json",
        "html" | "htm" => "html",
        "svg" => "xml",
        "bash" | "zsh" => "sh",
        "mdown" | "mkd" | "markdown" => "md",
        "kt" => "java",
        "toml" => "ini",
        "patch" => "diff",
        "scss" => "css",
        _ => extension,
    }
}

struct Span {
    end: usize,
    color: Color32,
    bold: bool,
    italic: bool,
}

fn highlight(text: &str, extension: &str) -> Option<Vec<Vec<Span>>> {
    static SYNTAX: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
    static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);
    if !bounded(text) {
        return None;
    }
    let grammar = SYNTAX
        .find_syntax_by_extension(extension)
        .or_else(|| SYNTAX.find_syntax_by_extension(syntax(extension)))?;
    let mut highlighter = HighlightLines::new(grammar, THEMES.themes.get("base16-ocean.dark")?);
    let mut available = MAX_TOKENS;
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        let tokens = highlighter.highlight_line(line, &SYNTAX).ok()?;
        available = available.checked_sub(tokens.len())?;
        let mut offset = 0;
        let mut parts = vec![];
        for (style, token) in tokens {
            offset += token.len();
            let c = style.foreground;
            parts.push(Span {
                end: offset,
                color: Color32::from_rgb(c.r, c.g, c.b),
                bold: style.font_style.contains(FontStyle::BOLD),
                italic: style.font_style.contains(FontStyle::ITALIC),
            });
        }
        lines.push(parts);
    }
    Some(lines)
}

#[derive(Clone, Default)]
struct Style {
    heading: u8,
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    url: Option<String>,
}
#[derive(Default)]
struct Paragraph {
    text: String,
    styles: Vec<(std::ops::Range<usize>, Style)>,
}
impl Paragraph {
    fn push(&mut self, s: &str, style: &Style) {
        let start = self.text.len();
        self.text.push_str(s);
        self.styles.push((start..self.text.len(), style.clone()));
    }
    fn show(&self, ui: &mut Ui, z: f32, c: crate::controls::Palette) {
        let mut job = text::LayoutJob::default();
        let mut links = vec![];
        let mut chars = 0;
        for (r, style) in &self.styles {
            let value = &self.text[r.clone()];
            let n = value.chars().count();
            let size = match style.heading {
                1 => 22.,
                2 => 19.,
                3.. => 16.,
                _ => 13.,
            } * z;
            let color = if style.url.is_some() { c.accent } else { c.fg };
            let font = if style.code {
                FontId::monospace(size)
            } else if style.bold || style.heading != 0 {
                crate::fonts::strong(size)
            } else {
                FontId::proportional(size)
            };
            let mut format = TextFormat::simple(font, color);
            format.italics = style.italic;
            if style.code {
                format.background = c.soft
            }
            if style.strike {
                format.strikethrough = Stroke::new(1_f32, color)
            }
            if let Some(url) = &style.url {
                format.underline = Stroke::new(1_f32, color);
                links.push((chars..chars + n, url));
            }
            chars += n;
            job.append(value, 0., format);
        }
        if links.is_empty() {
            ui.add(Label::new(job).wrap().selectable(true));
        } else {
            job.wrap.max_width = ui.available_width().max(1.);
            let galley = ui.painter().layout_job(job);
            let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
            if let Some(pos) = resp.hover_pos() {
                let i = galley.cursor_from_pos(pos - rect.min).index;
                if let Some((_, url)) = links.iter().find(|(r, _)| r.contains(&i)) {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    if resp.clicked() {
                        ui.ctx().open_url(OpenUrl::new_tab(url.as_str()))
                    }
                }
            }
            ui.painter().galley(rect.min, galley, c.fg);
        }
    }
}

enum Block {
    Paragraph(Paragraph),
    Rule,
    Image(ColorImage),
}

fn embedded_image(uri: &str) -> Option<ColorImage> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (prefix, data) = uri.split_once(',')?;
    if !matches!(
        prefix,
        "data:image/png;base64"
            | "data:image/jpeg;base64"
            | "data:image/webp;base64"
            | "data:image/gif;base64"
    ) {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    let limit = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = limit.into_dimensions().ok()?;
    if w == 0 || h == 0 || w.max(h) > 4096 || w as u64 * h as u64 > 4_194_304 {
        return None;
    }
    let rgba = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &rgba,
    ))
}
fn markdown(text: &str) -> Option<Vec<Block>> {
    if !bounded(text) {
        return None;
    }
    let mut blocks = vec![];
    let mut paragraph = Paragraph::default();
    let flush = |p: &mut Paragraph, b: &mut Vec<Block>| {
        if !p.text.is_empty() {
            b.push(Block::Paragraph(std::mem::take(p)))
        }
    };
    let mut styles = vec![Style::default()];
    let mut image = false;
    let mut image_budget = 8_388_608usize;
    let mut numbers = vec![];
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    for (index, event) in Parser::new_ext(text, options).enumerate() {
        if index >= MAX_TOKENS || styles.len() > 96 {
            return None;
        }
        let mut style = styles.last()?.clone();
        match event {
            Md::Start(tag) => {
                match tag {
                    Tag::Heading { level, .. } => style.heading = level as u8,
                    Tag::Strong | Tag::TableHead => style.bold = true,
                    Tag::Strikethrough => style.strike = true,
                    Tag::Emphasis => style.italic = true,
                    Tag::CodeBlock(_) => style.code = true,
                    Tag::BlockQuote(_) => paragraph.push("│ ", &style),
                    Tag::List(number) => numbers.push(number),
                    Tag::Item => {
                        let marker = if let Some(Some(n)) = numbers.last_mut() {
                            let label = format!("{n}. ");
                            *n = n.saturating_add(1);
                            label
                        } else {
                            "• ".to_owned()
                        };
                        paragraph.push(&marker, &style)
                    }
                    Tag::Link { dest_url, .. }
                        if dest_url.starts_with("https://") || dest_url.starts_with("http://") =>
                    {
                        style.url = crate::browser::address(&dest_url);
                    }
                    Tag::Image { dest_url, .. } => {
                        image = true;
                        if let Some(picture) = embedded_image(&dest_url) {
                            image_budget = image_budget.checked_sub(picture.pixels.len())?;
                            flush(&mut paragraph, &mut blocks);
                            blocks.push(Block::Image(picture));
                        }
                    }
                    _ => {}
                }
                styles.push(style);
            }
            Md::End(tag) => {
                match tag {
                    TagEnd::Item
                    | TagEnd::Paragraph
                    | TagEnd::Heading(_)
                    | TagEnd::BlockQuote(_)
                    | TagEnd::TableRow
                    | TagEnd::TableHead
                    | TagEnd::CodeBlock => flush(&mut paragraph, &mut blocks),
                    TagEnd::Image => image = false,
                    TagEnd::List(_) => {
                        numbers.pop();
                    }
                    TagEnd::TableCell => paragraph.push("    ", &style),
                    _ => {}
                }
                styles.pop();
            }
            Md::Text(value) if !image => paragraph.push(&value, &style),
            Md::Code(value) if !image => {
                style.code = true;
                paragraph.push(&value, &style)
            }
            Md::SoftBreak => paragraph.push(" ", &style),
            Md::HardBreak => paragraph.push("\n", &style),
            Md::Rule => {
                flush(&mut paragraph, &mut blocks);
                blocks.push(Block::Rule);
            }
            Md::TaskListMarker(done) => paragraph.push(if done { "☑ " } else { "☐ " }, &style),
            _ => {}
        }
    }
    flush(&mut paragraph, &mut blocks);
    Some(blocks)
}
enum Rich {
    Code(Vec<Vec<Span>>),
    Markdown(Vec<Block>),
}

pub(crate) struct Source {
    body: Arc<str>,
    lines: Vec<usize>,
    rich: Option<Rich>,
    task: Option<mpsc::Receiver<Option<Rich>>>,
    images: std::collections::HashMap<usize, TextureHandle>,
}
impl Source {
    pub(crate) fn new(ctx: &Context, path: &Path, text: String, render_markdown: bool) -> Self {
        let extension = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let lines = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let body: Arc<str> = text.into();
        let mut task = None;
        if bounded(&body) && !extension.is_empty() {
            let (tx, rx) = mpsc::channel();
            let data = body.clone();
            let ctx = ctx.clone();
            if std::thread::Builder::new()
                .name("file-preview".into())
                .spawn(move || {
                    let rich = if render_markdown
                        && matches!(extension.as_str(), "md" | "markdown" | "mdown" | "mkd")
                    {
                        markdown(&data).map(Rich::Markdown)
                    } else {
                        highlight(&data, &extension).map(Rich::Code)
                    };
                    if tx.send(rich).is_ok() {
                        ctx.request_repaint()
                    }
                })
                .is_ok()
            {
                task = Some(rx)
            }
        }
        Self {
            body,
            lines,
            rich: None,
            task,
            images: Default::default(),
        }
    }
    pub(crate) fn text(&self) -> &str {
        &self.body
    }
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        id: Id,
        raw: bool,
        z: f32,
        colors: crate::controls::Palette,
        anchor: Option<[usize; 2]>,
    ) -> Option<usize> {
        if let Some(task) = &self.task {
            match task.try_recv() {
                Ok(value) => {
                    self.rich = value;
                    self.task = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.task = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !raw && let Some(Rich::Markdown(blocks)) = &self.rich {
            ScrollArea::vertical()
                .id_salt((id, "markdown"))
                .show(ui, |ui| {
                    for (idx, block) in blocks.iter().enumerate() {
                        match block {
                            Block::Paragraph(p) => p.show(ui, z, colors),
                            Block::Rule => {
                                ui.separator();
                            }
                            Block::Image(image) => {
                                let t = self.images.entry(idx).or_insert_with(|| {
                                    ui.ctx().load_texture(
                                        "embedded-image",
                                        image.clone(),
                                        Default::default(),
                                    )
                                });
                                ui.add(
                                    Image::new(&*t)
                                        .max_width(ui.available_width())
                                        .shrink_to_fit(),
                                );
                            }
                        }
                    }
                });
            return None;
        }
        let mut click = None;
        let font = FontId::monospace((12. * z).max(9.));
        let height = ui.fonts(|f| f.row_height(&font)).max(17. * z);
        ScrollArea::both().id_salt((id, "source")).show_rows(
            ui,
            height,
            self.lines.len(),
            |ui, range| {
                for i in range {
                    let begin = self.lines[i];
                    let end = self.lines.get(i + 1).copied().unwrap_or(self.body.len());
                    let line = self.body[begin..end].trim_end_matches(['\r', '\n']);
                    ui.horizontal(|ui| {
                        let selected = anchor.is_some_and(|[a, b]| (a..=b).contains(&(i + 1)));
                        let number = RichText::new(format!("{:>4}", i + 1))
                            .font(font.clone())
                            .color(if selected {
                                colors.accent
                            } else {
                                colors.muted
                            });
                        if ui.add(Label::new(number).sense(Sense::click())).clicked() {
                            click = Some(i + 1)
                        }
                        let mut job = text::LayoutJob::default();
                        let mut cursor = 0;
                        if !raw
                            && let Some(Rich::Code(rows)) = &self.rich
                            && let Some(parts) = rows.get(i)
                        {
                            for part in parts {
                                let end = part.end.min(line.len());
                                if end > cursor {
                                    let mut format = TextFormat::simple(
                                        if part.bold {
                                            crate::fonts::code(font.size)
                                        } else {
                                            font.clone()
                                        },
                                        part.color,
                                    );
                                    format.italics = part.italic;
                                    job.append(&line[cursor..end], 0., format);
                                    cursor = end
                                }
                            }
                        }
                        if cursor < line.len() {
                            let end = line.floor_char_boundary(line.len().min(MAX_COLUMN * 4));
                            job.append(
                                &line[cursor..end],
                                0.,
                                TextFormat::simple(font.clone(), colors.fg),
                            );
                            if end < line.len() {
                                job.append(
                                    " …",
                                    0.,
                                    TextFormat::simple(font.clone(), colors.muted),
                                );
                            }
                        }
                        ui.add(Label::new(job).extend().selectable(true));
                    });
                }
            },
        );
        click
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_common_sources_and_keeps_line_bytes() {
        let input = "/* Привет\nпродолжение */\n\nfn main() {}\n";
        let code = highlight(input, "rs").unwrap();
        assert_eq!(code.len(), 4);
        for (row, text) in code.iter().zip(input.split_inclusive('\n')) {
            assert_eq!(row.last().unwrap().end, text.len());
        }
        assert!(highlight(&"x".repeat(MAX_COLUMN + 1), "rs").is_none());
        assert!(highlight(&"x\n".repeat(MAX_LINES), "rs").is_none());
        assert!(highlight("unknown", "unrecognized-language").is_none());
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(1536), "1.5 KB");
        assert_eq!(size_label(1024 * 1024), "1 MB");
    }
    #[test]
    fn markdown_never_executes_html_or_fetches_remote_images() {
        let data=markdown("# Header\n\n<script>alert('x')</script>\n\n[denied](javascript:noop) [ok](https://example.org) ![not fetched](https://example.org/1.png)").unwrap();
        let mut links = vec![];
        for block in data {
            assert!(!matches!(block, Block::Image(_)));
            if let Block::Paragraph(p) = block {
                assert!(!p.text.contains("alert("));
                links.extend(p.styles.into_iter().filter_map(|(_, style)| style.url))
            }
        }
        assert_eq!(links, vec!["https://example.org/"]);
    }
}
