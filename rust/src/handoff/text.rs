use super::{MAX_TEXT, Request, Subject, annotations::Anchor, package::Detail};
use std::path::Path;

fn safe(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
        .collect()
}

fn inline(text: &str) -> String {
    let mut result = String::new();
    let mut newline = false;
    for c in text.chars() {
        if matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            if !newline {
                result.push(' ')
            }
            newline = true;
        } else {
            newline = false;
            if !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                result.push(c)
            }
        }
    }
    result
}

fn fence(s: &str, min: usize) -> String {
    let mut len = 0;
    let mut max = min;
    for c in s.chars() {
        if c == '`' {
            len += 1;
            max = max.max(len + 1);
        } else {
            len = 0
        }
    }
    "`".repeat(max)
}

fn code(s: &str) -> String {
    let text = inline(s);
    let end = fence(&text, 1);
    let pad = if text.starts_with('`')
        || text.ends_with('`')
        || (text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty())
    {
        " "
    } else {
        ""
    };
    format!("{end}{pad}{text}{pad}{end}")
}

fn path(p: &Path) -> String {
    code(&p.to_string_lossy())
}

pub(super) fn excerpt(body: &str, start: usize, end: usize, lang: usize) -> Option<String> {
    if start == 0 || end < start {
        return None;
    }
    let mut lines = Vec::new();
    let mut used = 0;
    let mut cut = false;
    for line in body.split('\n').skip(start - 1).take(end - start + 1) {
        let n = line.encode_utf16().count();
        if lines.len() >= 40 || used + n > 4000 {
            if lines.is_empty() {
                let limit = line
                    .char_indices()
                    .take_while(|(_, c)| {
                        used += c.len_utf16();
                        used <= 4000
                    })
                    .last()
                    .map_or(0, |(i, c)| i + c.len_utf8());
                lines.push(&line[..limit]);
            }
            cut = true;
            break;
        }
        lines.push(line);
        used += n + 1;
    }
    if lines.is_empty() {
        return None;
    }
    let text = safe(&lines.join("\n"));
    let fence = fence(&text, 3);
    let header = ["Эти строки в той версии", "These lines in that version"][lang];
    let suffix = if cut {
        [
            "\n(фрагмент обрезан — полный текст в снимке версии)",
            "\n(excerpt cut — the full text is in the version snapshot)",
        ][lang]
    } else {
        ""
    };
    Some(format!("{header}:\n{fence}\n{text}\n{fence}{suffix}"))
}

fn description(subject: &Subject, detail: &Detail, lang: usize) -> String {
    let name = inline(&subject.version.name);
    let version = ["версия", "version"][lang];
    let point = ["точка", "point"][lang];
    let region = ["область", "area"][lang];
    let of = ["из", "of"][lang];
    let place = match subject.anchor {
        Anchor::Lines { start, end } if start == end => {
            format!("{} {start}", ["строка", "line"][lang])
        }
        Anchor::Lines { start, end } => format!("{} {start}–{end}", ["строки", "lines"][lang]),
        Anchor::Whole => ["всё целиком", "the whole file"][lang].into(),
        Anchor::Point { x, y } if detail.size.is_some() => {
            let (w, h) = detail.size.unwrap();
            format!(
                "{point} ({}, {}) {of} {w}×{h} px",
                (x * f64::from(w)).round() as u32,
                (y * f64::from(h)).round() as u32
            )
        }
        Anchor::Region { .. } if detail.size.is_some() => {
            let (w, h) = detail.size.unwrap();
            let [x, y, width, height] = super::package::pixels(&subject.anchor, (w, h));
            format!(
                "{region} x {x}–{}, y {y}–{} {of} {w}×{h} px",
                x + width,
                y + height
            )
        }
        Anchor::Page { page } => format!("{} {page}", ["страница", "page"][lang]),
        Anchor::Time { start, end } => {
            let from = super::annotations::clock(start);
            end.map_or_else(
                || format!("{} {from}", ["момент", "at"][lang]),
                |to| {
                    format!(
                        "{}{from}–{}",
                        ["отрезок ", ""][lang],
                        super::annotations::clock(to)
                    )
                },
            )
        }
        _ => subject.anchor.label(lang),
    };
    format!("{name}, {version} {} · {place}", subject.version.number)
}

pub(super) fn compose(
    req: &Request,
    details: &[(Detail, Option<Detail>)],
    images: &[String],
) -> (String, String) {
    let l = req.lang;
    let mut lines = vec![
        format!(
            "CanvasTTY · {} #{} · {}: {}",
            ["передача", "handoff"][l],
            req.number,
            ["замечаний", "remarks"][l],
            req.items.len()
        ),
        String::new(),
        [
            "Файлы передачи (снимки версий и выделения) лежат в папке:",
            "Handoff files (version snapshots and highlights) are in:",
        ][l]
            .into(),
        path(&req.directory),
        String::new(),
    ];
    if req.editable.is_empty() {
        lines.push(
            [
                "Исходные файлы не меняй — новые варианты сохраняй отдельными файлами.",
                "Do not change the source files — save new variants as separate files.",
            ][l]
                .into(),
        );
    } else {
        lines.push(
            [
                "Эти рабочие файлы можно менять:",
                "You may change these working files:",
            ][l]
                .into(),
        );
        lines.extend(req.editable.iter().map(|p| format!("- {}", path(p))));
        lines.push(
            [
                "Остальные файлы — только для справки, их не меняй.",
                "The other files are for reference only — do not change them.",
            ][l]
                .into(),
        );
    }
    let snapshot = ["Снимок версии", "Version snapshot"][l];
    let crop = ["Фрагмент крупно", "Close-up"][l];
    for (item, (detail, linked)) in req.items.iter().zip(details) {
        lines.push(String::new());
        lines.push(format!(
            "#{} · {}",
            item.number,
            description(&item.subject, detail, l)
        ));
        if let Some(location) = &item.subject.version.location {
            lines.push(format!(
                "{}: {}",
                ["Исходный файл", "Source file"][l],
                path(location)
            ));
        }
        lines.push(format!("{snapshot}: {}", code(&detail.file)));
        if let Some(name) = &detail.marked {
            lines.push(format!(
                "{}: {}",
                ["Кадр с выделением", "Frame with the highlight"][l],
                code(name)
            ))
        }
        if let Some(name) = &detail.crop {
            lines.push(format!("{crop}: {}", code(name)))
        }
        if let Some(block) = &detail.excerpt {
            lines.push(block.clone())
        }
        if let (Some(reference), Some(view)) = (&item.reference, linked) {
            let (label, name) = view
                .crop
                .as_ref()
                .map_or((snapshot, &view.file), |f| (crop, f));
            lines.push(format!(
                "{}: {} · {label}: {}",
                ["Референс", "Reference"][l],
                description(reference, view, l),
                code(name)
            ));
            if let Some(block) = &view.excerpt {
                lines.push(block.clone())
            }
        }
        lines.push(format!(
            "{}: {}",
            ["Требование", "Requirement"][l],
            item.body
        ));
    }
    if !req.note.trim().is_empty() {
        lines.push(format!(
            "\n{}: {}",
            ["Дополнительно", "Also"][l],
            req.note.trim()
        ));
    }
    let numbers = req
        .items
        .iter()
        .map(|r| format!("#{}", r.number))
        .collect::<Vec<_>>()
        .join(", ");
    lines.push(if l==0 {format!("\nКогда закончишь, ответь, какие замечания ({numbers}) считаешь исправленными и что изменил.")}
    else {format!("\nWhen you are done, reply which remarks ({numbers}) you consider fixed and what you changed.")});
    if let Some(folder) = &req.results {
        let report = path(&folder.join(format!("canvastty-report-{}.json", req.number)));
        let folder = path(folder);
        if l == 0 {
            lines.push(format!(
                "Новые файлы результата сохраняй в папку {folder} для проверки."
            ));
            lines.push(format!(
                "Отчёт запиши в {report} в виде {{\"fixed\":[номера],\"note\":\"что сделано\"}}."
            ));
        } else {
            lines.push(format!("Save new result files into {folder} for review."));
            lines.push(format!("Write the report to {report} as {{\"fixed\":[numbers],\"note\":\"what was done\"}}."));
        }
    }
    let mut block = String::new();
    if !images.is_empty() {
        if matches!(req.provider, 1 | 2) {
            block.push_str(
                [
                    "\n\nПриложенные изображения по порядку:",
                    "\n\nAttached images, in order:",
                ][l],
            );
            for (i, name) in images.iter().enumerate() {
                block.push_str(&format!(" {}) {}", i + 1, code(name)));
            }
            if req.provider == 2 {
                for name in images {
                    block.push_str(&format!("\n{}", req.directory.join(name).display()));
                }
            }
        } else {
            block.push_str(["\n\nИзображения (открой их):", "\n\nImages (open them):"][l]);
            for name in images {
                block.push_str(&format!("\n- {}", path(&req.directory.join(name))));
            }
        }
    }
    let full = safe(&(lines.join("\n") + &block));
    let short = if full.encode_utf16().count() <= MAX_TEXT {
        full.clone()
    } else {
        let file = path(&req.directory.join("handoff.md"));
        let pointer = if l == 0 {
            format!(
                "CanvasTTY · передача #{}: полный текст замечаний в файле {file} — прочитай его целиком.",
                req.number
            )
        } else {
            format!(
                "CanvasTTY · handoff #{}: the full remarks are in {file} — read it completely.",
                req.number
            )
        };
        safe(&(pointer + &block))
    };
    (full, short)
}

#[test]
fn markdown_keeps_a_filename_with_leading_and_trailing_spaces() {
    assert_eq!(code(" file "), "`  file  `");
    assert_eq!(code("   "), "`   `");
}
