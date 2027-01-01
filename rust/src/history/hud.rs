use super::*;
use crate::{Card, Workspace, settings::text};
use eframe::egui::*;
use std::{collections::HashMap, sync::mpsc};

const PROVIDERS: [usize; 13] = [1, 5, 6, 3, 2, 7, 4, 11, 8, 12, 13, 14, 15];

// The history panel reads the default CLI stores only.
fn local_history(card: &Card) -> Option<(usize, Option<&str>, &Path)> {
    if card.target.is_some()
        || card.plugin_owner.is_some()
        || card.options.environment.is_some()
        || !card.options.account.is_empty()
        || card.kind == 5 && !matches!(card.options.hermes.as_str(), "" | "default")
    {
        return None;
    }
    if card.local_terminal()
        && let Some(nested) = &card.restart.nested_codex
    {
        return Some((1, Some(&nested.thread_id), Path::new(&nested.cwd)));
    }
    Some((card.kind, card.thread.as_deref(), &card.dir))
}

impl Record {
    fn matches_id(&self, id: &str) -> bool {
        self.id == id || self.aliases.iter().any(|alias| alias == id)
    }
    fn card(&self, cards: &[Card]) -> Option<usize> {
        cards
            .iter()
            .enumerate()
            .filter_map(|(index, card)| {
                let (kind, thread, _) = local_history(card)?;
                let id = thread?;
                (kind == self.kind && self.matches_id(id)).then_some((
                    card.session.as_ref().is_some_and(|s| !s.closed()),
                    id == self.id,
                    index,
                ))
            })
            .max()
            .map(|(_, _, index)| index)
    }
}

struct Group<'a> {
    key: String,
    path: &'a Path,
    label: String,
    active: bool,
    entries: Vec<(&'a Record, Option<bool>)>,
}

fn groups<'a>(rows: &'a [Record], cards: &'a [Card], query: &str, cutoff: i64) -> Vec<Group<'a>> {
    let mut sessions = HashMap::new();
    let mut projects = HashSet::new();
    for card in cards {
        if let Some(session) = card.session.as_ref().filter(|s| !s.closed())
            && let Some((kind, thread, dir)) = local_history(card)
        {
            projects.insert(project_key(dir));
            if let Some(id) = thread {
                sessions.insert((kind, id), (dir, session.busy()));
            }
        }
    }
    let mut map: HashMap<String, Group> = HashMap::new();
    let query = query.trim().to_lowercase();
    for row in rows.iter().filter(|r| r.updated >= cutoff) {
        let active = sessions.get(&(row.kind, row.id.as_str())).or_else(|| {
            row.aliases
                .iter()
                .find_map(|s| sessions.get(&(row.kind, s.as_str())))
        });
        let dir = active.map_or(row.cwd.as_path(), |v| v.0);
        if !query.is_empty()
            && !format!("{} {}", row.title, dir.display())
                .to_lowercase()
                .contains(&query)
        {
            continue;
        }
        let key = project_key(dir);
        map.entry(key.clone())
            .or_insert_with(|| Group {
                active: projects.contains(&key),
                key,
                path: dir,
                label: dir
                    .file_name()
                    .unwrap_or(dir.as_os_str())
                    .to_string_lossy()
                    .into_owned(),
                entries: vec![],
            })
            .entries
            .push((row, active.map(|v| v.1)));
    }
    let mut grouped: Vec<_> = map.into_values().collect();
    let mut duplicates: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, group) in grouped.iter().enumerate() {
        duplicates
            .entry(group.label.to_lowercase())
            .or_default()
            .push(i);
    }
    for bucket in duplicates.values().filter(|v| v.len() > 1) {
        let mut parts = Vec::new();
        let mut counts = HashMap::new();
        for &i in bucket {
            let mut names = Vec::new();
            let mut suffix = String::new();
            for part in grouped[i]
                .path
                .iter()
                .rev()
                .filter_map(|v| v.to_str())
                .filter(|v| !v.is_empty() && *v != "/" && *v != "\\")
            {
                suffix = if suffix.is_empty() {
                    part.to_owned()
                } else {
                    format!("{part}/{suffix}")
                };
                *counts.entry(suffix.to_lowercase()).or_insert(0) += 1;
                names.push(suffix.clone());
            }
            parts.push(names);
        }
        for (&i, names) in bucket.iter().zip(parts) {
            grouped[i].label = names
                .into_iter()
                .find(|n| counts[&n.to_lowercase()] == 1)
                .unwrap_or_else(|| grouped[i].path.display().to_string());
        }
    }
    grouped.sort_by(|a, b| {
        b.entries[0]
            .0
            .updated
            .cmp(&a.entries[0].0.updated)
            .then_with(|| a.label.cmp(&b.label))
    });
    grouped
}

enum Reply {
    Loaded(Vec<Record>, Vec<usize>),
    Resume(Result<Record, &'static str>),
}
fn resolve(home: &Path, kind: usize, id: &str) -> Result<Record, &'static str> {
    let item = read(home, kind)
        .map_err(|_| "agentChatHistoryFailed")?
        .into_iter()
        .find(|row| row.matches_id(id))
        .ok_or("missing")?;
    if item.cwd.as_os_str().is_empty() {
        return Err("agentChatHistoryUnknownDirectory");
    }
    if !item.cwd.is_dir() {
        return Err("unavailable");
    }
    Ok(item)
}

#[derive(Default)]
pub struct History {
    bounds: Option<Rect>,
    count: usize,
    collapse_on_load: bool,
    pub open: bool,
    pub chosen: Option<Record>,
    kind: usize,
    rows: Vec<Record>,
    failures: Vec<usize>,
    loading: Vec<usize>,
    pending: Option<mpsc::Receiver<Reply>>,
    filter: String,
    days: u8,
    collapsed: HashMap<String, bool>,
    error: Option<&'static str>,
}
impl History {
    fn load(&mut self, ctx: &Context, kinds: Vec<usize>, resume: Option<(usize, String)>) {
        self.error = None;
        if resume.is_none() {
            self.rows.clear();
            self.failures.clear();
            self.loading.clone_from(&kinds);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let Some(base) = directories::BaseDirs::new() else {
                let _ = tx.send(Reply::Resume(Err("agentChatHistoryFailed")));
                ctx.request_repaint();
                return;
            };
            let response = if let Some((kind, id)) = resume {
                Reply::Resume(resolve(base.home_dir(), kind, &id))
            } else {
                let mut rows = Vec::new();
                let mut failures = Vec::new();
                for kind in kinds {
                    if kind == 14 {
                        failures.push(kind);
                        continue;
                    }
                    match read(base.home_dir(), kind) {
                        Ok(v) => rows.extend(v),
                        Err(_) => failures.push(kind),
                    }
                }
                rows.sort_by_key(|row| std::cmp::Reverse(row.updated));
                Reply::Loaded(rows, failures)
            };
            if tx.send(response).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    fn poll(&mut self) {
        let Some(rx) = self.pending.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Reply::Loaded(rows, failures)) => {
                self.rows = rows;
                self.failures = failures;
            }
            Ok(Reply::Resume(Ok(row))) => {
                self.chosen = Some(row);
                self.open = false;
            }
            Ok(Reply::Resume(Err(reason))) => self.error = Some(reason),
            Err(mpsc::TryRecvError::Disconnected) => self.error = Some("agentChatHistoryFailed"),
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.pending = None;
    }

    pub(crate) fn bar(&mut self, ui: &mut Ui, rect: Rect, w: &Workspace) -> bool {
        self.bounds = Some(rect);
        if self.open {
            return false;
        }
        let l = usize::from(w.prefs["locale"] == "en");
        let colors = crate::controls::palette(&w.prefs);
        surround(ui.painter(), rect, colors);
        let action = header(ui, rect, l, colors, false, self.count);
        if action == Action::Settings {
            return true;
        }
        if action == Action::Toggle
            || action == Action::Refresh
            || w.prefs["agentChatHistoryExpandMode"] == "hover" && ui.rect_contains_pointer(rect)
        {
            self.open = true;
            self.loading.clear();
        }
        if action == Action::Collapse {
            self.collapse_on_load = true;
        }
        false
    }

    pub fn show(&mut self, ctx: &Context, w: &Workspace, detected: &[String]) -> bool {
        if w.prefs["agentChatHistoryVisible"] != true {
            *self = Self::default();
            return false;
        }
        if !self.open {
            return false;
        }
        let l = usize::from(w.prefs["locale"] == "en");
        let providers: Vec<_> = PROVIDERS
            .into_iter()
            .filter(|&i| detected.get(i).is_some_and(|s| !s.is_empty() && s != "—"))
            .collect();
        if !providers.contains(&self.kind) {
            self.kind = providers.first().copied().unwrap_or(0);
        }
        self.poll();
        if self
            .chosen
            .as_ref()
            .is_some_and(|row| !providers.contains(&row.kind))
        {
            self.chosen = None;
            self.open = true;
            self.error = Some("agentChatHistoryFailed");
        }
        let Some(rect) = self.bounds.filter(|r| r.height() > 42.) else {
            if ctx.input(|i| {
                i.key_pressed(Key::Escape)
                    || i.pointer.any_pressed()
                        && i.pointer
                            .interact_pos()
                            .is_some_and(|p| self.bounds.is_some_and(|r| !r.contains(p)))
            }) {
                self.open = false;
            } else if self.open && self.bounds.is_none() {
                ctx.request_repaint();
            }
            return false;
        };
        let size = rect.size();
        let colors = crate::controls::palette(&w.prefs);
        let mut settings = false;
        if self.open {
            let closed = ctx.input(|i| {
                i.key_pressed(Key::Escape)
                    || i.pointer.any_pressed()
                        && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))
            });
            if closed {
                self.open = false;
            } else {
                Area::new(Id::new("agent-chat-history"))
                    .fixed_pos(rect.min)
                    .movable(false)
                    .order(Order::Foreground)
                    .show(ctx, |ui| {
                        ui.set_min_size(size);
                        ui.set_max_size(size);
                        let full = Rect::from_min_size(ui.min_rect().min, size);
                        surround(ui.painter(), full, colors);
                        let action = header(ui, full, l, colors, true, self.count);
                        match action {
                            Action::Settings => {
                                settings = true;
                                return;
                            }
                            Action::Toggle => {
                                self.open = false;
                                return;
                            }
                            Action::Refresh => self.loading.clear(),
                            Action::Collapse => self.collapse_on_load = true,
                            Action::None => (),
                        }
                        let body =
                            Rect::from_min_max(full.min + vec2(9., 49.), full.max - vec2(9., 9.));
                        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                            ui.set_clip_rect(body);
                            ui.set_max_size(body.size());
                            self.body(ui, w, l, colors, &providers);
                        });
                    });
            }
        }
        if !self.open || settings {
            self.open = false;
            self.rows.clear();
            self.failures.clear();
            self.loading.clear();
            self.pending = None;
            self.error = None;
        }
        settings
    }

    fn body(&mut self, ui: &mut Ui, w: &Workspace, l: usize, c: Palette, providers: &[usize]) {
        let t = |key: &'static str| text(key, l);
        ui.visuals_mut().override_text_color = Some(c.fg);
        ui.spacing_mut().item_spacing = vec2(4., 6.);
        if providers.is_empty() {
            ui.label(t("agentChatHistoryNoProviders"));
            return;
        }
        let r = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
        ui.painter().rect_filled(r, 7., c.soft);
        glyph(
            ui.painter(),
            r.left_center() + vec2(14., 0.),
            "search",
            14.,
            c.muted,
        );
        let field = Rect::from_min_max(r.min + vec2(25., 3.), r.max - vec2(25., 3.));
        ui.put(
            field,
            TextEdit::singleline(&mut self.filter)
                .frame(false)
                .hint_text(t("agentChatHistorySearchPlaceholder"))
                .desired_width(field.width())
                .char_limit(256),
        );
        if !self.filter.is_empty()
            && icon_button(
                ui,
                Rect::from_center_size(r.right_center() - vec2(13., 0.), Vec2::splat(22.)),
                "x",
                text("cancel", l),
                c,
            )
        {
            self.filter.clear();
        }
        if self.days == 0 {
            self.days = 1;
        }
        let labels = [
            "agentChatHistoryActivityDay",
            "agentChatHistoryActivityWeek",
            "agentChatHistoryActivityAll",
        ]
        .map(t);
        let outer = ui.allocate_space(vec2(ui.available_width(), 27.)).1;
        ui.painter().rect_filled(outer, 7., c.soft);
        let width = (outer.width() - 8.) / 3.;
        for (i, days) in [1, 7, u8::MAX].into_iter().enumerate() {
            let rect = Rect::from_min_size(
                outer.min + vec2(2. + i as f32 * (width + 2.), 2.),
                vec2(width, 23.),
            );
            let selected = self.days == days;
            let res = action(ui, rect, ("history-days", days), labels[i]);
            if selected {
                ui.painter().rect_filled(rect, 5., c.accent);
            }
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                labels[i],
                crate::fonts::strong(10.),
                if selected { crate::BASE } else { c.fg },
            );
            if res.clicked() {
                self.days = days;
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.);
            for &kind in providers {
                let label = crate::launcher::label(kind, l);
                let selected = self.kind == kind;
                let color = if selected { crate::BASE } else { c.fg };
                let galley =
                    ui.painter()
                        .layout_no_wrap(label.into(), crate::fonts::strong(11.), color);
                let (rect, res) =
                    ui.allocate_exact_size(vec2(34. + galley.size().x, 25.), Sense::click());
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
                ui.painter().rect_filled(
                    rect,
                    6.,
                    if selected {
                        c.accent
                    } else if res.hovered() {
                        c.rail
                    } else {
                        c.soft
                    },
                );
                let center = rect.left_center();
                crate::skin::provider_mark(ui.painter(), kind, center + vec2(14., 0.), 13.);
                let pos = center + vec2(24., -galley.size().y / 2.);
                ui.painter().galley(pos, galley, color);
                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.kind = kind;
                }
            }
        });
        let searching = !self.filter.trim().is_empty();
        let all = searching && w.prefs["agentChatHistorySearchAgents"] == "all";
        let kinds = if all {
            providers.to_vec()
        } else {
            vec![self.kind]
        };
        if self.loading != kinds {
            self.load(ui.ctx(), kinds, None);
        }
        if self.pending.is_some() {
            ui.spinner();
            return;
        }
        let cutoff = if self.days == u8::MAX
            || (searching && w.prefs["agentChatHistorySearchSessions"] == "all")
        {
            0
        } else {
            chrono::Utc::now().timestamp_millis() - i64::from(self.days) * 86_400_000
        };
        let sorted = groups(&self.rows, &w.cards, &self.filter, cutoff);
        self.count = sorted.iter().map(|g| g.entries.len()).sum();
        if self.collapse_on_load {
            for group in &sorted {
                self.collapsed.insert(group.key.clone(), true);
            }
            self.collapse_on_load = false;
        }
        let mut chosen = None;
        let list = ui.available_rect_before_wrap();
        ui.painter()
            .rect_filled(list, 8., c.soft.gamma_multiply(0.36));
        ui.painter().rect_stroke(
            list,
            8.,
            (1., Color32::from_white_alpha(20)),
            StrokeKind::Inside,
        );
        ScrollArea::vertical().id_salt(("history-list",self.kind,self.days)).max_height(list.height().max(1.)).auto_shrink([false,false]).show(ui,|ui|{
            ui.set_width((ui.available_width()-6.).max(1.));
            if let Some(reason)=self.error{
                let msg=match reason{
                    "missing"=>["Этот диалог удалён. Обновите историю.","Conversation no longer exists. Refresh history."][l],
                    "unavailable"=>["Рабочая папка недоступна.","Working directory unavailable."][l],
                    key=>t(key)
                };
                ui.colored_label(ui.visuals().error_fg_color,msg);
            }
            for &k in &self.failures{
                let msg=if k==14{["Локальная история Devin пока недоступна. Используйте список сессий CLI.","Use the Devin CLI session picker for this provider."][l]}else{t("agentChatHistoryFailed")};
                ui.label(format!("{} · {msg}",crate::launcher::label(k,l)));
            }
            if sorted.is_empty()&&self.failures.is_empty(){
                ui.add_space(9.);
                ui.weak(t(if searching||!self.rows.is_empty(){"agentChatHistoryNoMatches"}else{"agentChatHistoryEmpty"}));
            }
            for group in &sorted{
                let collapsed=self.collapsed.entry(group.key.clone()).or_insert(!group.active);
                if let Some(record)=draw_group(ui,group,collapsed,l,c,all){chosen=Some(record);}
            }
        });
        if let Some(item) = chosen {
            if item.card(&w.cards).is_some() {
                self.chosen = Some(item);
                self.open = false;
            } else {
                self.load(ui.ctx(), vec![], Some((item.kind, item.id)));
            }
        }
    }
}

use crate::{controls::Palette, skin::glyph};
#[derive(PartialEq, Eq)]
enum Action {
    None,
    Settings,
    Refresh,
    Collapse,
    Toggle,
}

fn surround(p: &Painter, r: Rect, c: Palette) {
    p.rect_filled(r, 10., c.base);
    p.rect_stroke(
        r,
        10.,
        (1., Color32::from_white_alpha(28)),
        StrokeKind::Inside,
    );
}
fn action(ui: &Ui, rect: Rect, id: impl std::hash::Hash, label: &str) -> Response {
    let response = ui.interact(rect, ui.id().with(id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    response.on_hover_cursor(CursorIcon::PointingHand)
}
fn icon_button(ui: &Ui, rect: Rect, name: &str, label: &str, c: Palette) -> bool {
    let res = action(ui, rect, ("history-action", name), label);
    ui.painter()
        .rect_filled(rect, 6., if res.hovered() { c.rail } else { c.soft });
    glyph(
        ui.painter(),
        rect.center(),
        name,
        14.,
        if res.hovered() { c.accent } else { c.muted },
    );
    res.on_hover_text(label).clicked()
}
fn header(ui: &Ui, full: Rect, l: usize, c: Palette, open: bool, count: usize) -> Action {
    let top = Rect::from_min_size(full.min + vec2(9., 7.), vec2(full.width() - 18., 28.));
    let area = top.with_max_x(top.right() - 101.);
    let label = text("agentChatHistory", l);
    let toggle = action(ui, area, "history-open", label);
    let p = ui.painter();
    if toggle.hovered() {
        p.rect_filled(area, 6., c.soft);
    }
    crate::skin::turned(
        p,
        area.left_center() + vec2(10., 0.),
        "chevron-down",
        13.,
        c.muted,
        if open {
            0.
        } else {
            -std::f32::consts::FRAC_PI_2
        },
    );
    let title = crate::card_summary::line(
        p,
        label,
        crate::fonts::strong(12.5),
        c.fg,
        area.width() - 50.,
        0.,
    );
    let left = area.left() + 21.;
    let at = pos2(left, area.center().y - title.size().y / 2.);
    let end = left + title.size().x;
    p.galley(at, title, c.fg);
    if count > 0 && area.right() - end >= 32. {
        let badge = Rect::from_center_size(pos2(end + 20., top.center().y), vec2(28., 17.));
        p.rect_filled(badge, 8., c.soft);
        p.text(
            badge.center(),
            Align2::CENTER_CENTER,
            count.to_string(),
            FontId::monospace(10.),
            c.fg,
        );
    }
    if open {
        p.hline(
            top.x_range(),
            top.bottom() + 6.,
            (1., Color32::from_white_alpha(28)),
        );
    }
    for (i, (icon, key, click)) in [
        ("settings", "agentChatHistorySettings", Action::Settings),
        ("rotate-cw", "agentChatHistoryRefresh", Action::Refresh),
        ("minus", "agentChatHistoryCollapseAll", Action::Collapse),
    ]
    .into_iter()
    .enumerate()
    {
        let slot = Rect::from_min_size(
            top.right_top() + vec2(-96. + i as f32 * 34., 0.),
            Vec2::splat(28.),
        );
        if icon_button(ui, slot, icon, text(key, l), c) {
            return click;
        }
    }
    if toggle.clicked() {
        Action::Toggle
    } else {
        Action::None
    }
}
fn draw_group(
    ui: &mut Ui,
    group: &Group,
    collapsed: &mut bool,
    l: usize,
    c: Palette,
    all: bool,
) -> Option<Record> {
    let label = if group.label.is_empty() {
        text("agentChatHistoryUnknownProject", l)
    } else {
        &group.label
    };
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if res.hovered() {
            p.rect_filled(rect, 6., c.soft);
        }
        let at = rect.left_center();
        crate::skin::turned(
            p,
            at + vec2(12., 0.),
            "chevron-down",
            12.,
            c.muted,
            if *collapsed {
                -std::f32::consts::FRAC_PI_2
            } else {
                0.
            },
        );
        glyph(
            p,
            at + vec2(31., 0.),
            if *collapsed { "folder" } else { "folder-open" },
            14.,
            c.muted,
        );
        let title = crate::card_summary::line(
            p,
            label,
            crate::fonts::strong(11.5),
            c.fg,
            rect.width() - 83.,
            0.,
        );
        p.galley(at + vec2(44., -title.size().y / 2.), title, c.fg);
        p.text(
            rect.right_center() - vec2(13., 0.),
            Align2::RIGHT_CENTER,
            group.entries.len().to_string(),
            FontId::monospace(11.),
            c.muted,
        );
    }
    if res
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(group.path.display().to_string())
        .clicked()
    {
        *collapsed = !*collapsed;
    }
    for &(row, live) in &group.entries {
        if *collapsed && live.is_none() {
            continue;
        }
        let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 43.), Sense::click());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &row.title));
        let p = ui.painter();
        let rect = rect.shrink2(vec2(4., 0.));
        p.rect_filled(
            rect,
            7.,
            if live.is_some() {
                c.rail
            } else if res.hovered() {
                c.soft
            } else {
                c.base
            },
        );
        let title = crate::card_summary::line(
            p,
            &row.title,
            crate::fonts::strong(12.),
            c.fg,
            rect.width() - if live.is_some() { 100. } else { 18. },
            0.,
        );
        p.galley(rect.min + vec2(9., 5.), title, c.fg);
        let time =
            chrono::DateTime::from_timestamp_millis(row.updated).map_or_else(String::new, |d| {
                let date = d.with_timezone(&chrono::Local);
                date.format(if date.date_naive() == chrono::Local::now().date_naive() {
                    "%H:%M"
                } else {
                    "%d.%m %H:%M"
                })
                .to_string()
            });
        let mut meta = if all {
            format!("{time}  ·  {}", crate::launcher::label(row.kind, l))
        } else {
            time
        };
        if group.key.is_empty() {
            meta.push_str("  ·  ");
            meta.push_str(text("agentChatHistoryUnknownDirectory", l));
        }
        let info = crate::card_summary::line(
            p,
            &meta,
            FontId::proportional(11.),
            c.muted,
            rect.width() - 18.,
            0.,
        );
        p.galley(rect.min + vec2(9., 23.), info, c.muted);
        if let Some(busy) = live {
            p.text(
                rect.right_top() + vec2(-8., 7.),
                Align2::RIGHT_TOP,
                text(
                    if busy {
                        "agentChatHistoryWorking"
                    } else {
                        "agentChatHistoryOpen"
                    },
                    l,
                ),
                crate::fonts::strong(11.),
                c.accent,
            );
        }
        let verb = text(
            if live.is_some() {
                "agentChatHistoryFocus"
            } else {
                "agentChatHistoryResume"
            },
            l,
        );
        if res
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("{verb} · {} · {}", group.path.display(), row.id))
            .clicked()
        {
            return Some(row.clone());
        }
    }
    None
}
impl crate::Canvas {
    pub(crate) fn resume_history(&mut self, item: Record, ctx: &Context) {
        self.full = None;
        if let Some(index) = item.card(&self.w.cards) {
            let card = &mut self.w.cards[index];
            let id = card.id;
            self.jump = Some(id);
            if card.preparing.is_none() && card.session.as_ref().is_none_or(|s| s.closed()) {
                if card.kind == 5 {
                    card.thread = Some(item.id);
                }
                self.restart_card(id, true, ctx);
            }
            return;
        }
        let old_dir = std::mem::replace(&mut self.w.directory, item.cwd.display().to_string());
        let previous = self.w.next_thread.replace(item.id);
        let mut options = crate::agents::Launch::default();
        options.profile = "normal".into();
        let id = self.w.add_target(item.kind, ctx, None, options);
        self.w.directory = old_dir;
        self.w.next_thread = previous;
        if let Some(id) = id
            && let Some(card) = self.w.cards.last_mut().filter(|c| c.id == id)
        {
            card.name = item.title;
            card.title_customized = true;
            self.jump = Some(id);
            self.changed(ctx);
        } else {
            self.error = if self.w.prefs["locale"] == "en" {
                "Canvas full"
            } else {
                "Нет места на холсте"
            }
            .into();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grouping_uses_time_and_search_filters_and_disambiguates_projects() {
        // The full path is searchable, and macOS temporary paths contain "folders".
        let dir = Path::new("workspace");
        let make = |folder: &str, name: &str, updated| Record {
            kind: 1,
            id: name.into(),
            title: name.into(),
            updated,
            cwd: dir.join(folder),
            aliases: vec![],
        };
        let rows = [
            make("alpha/src", "Свежая", 30),
            make("beta/src", "Other", 20),
            make("alpha/src/.", "Old", 10),
        ];
        let all = groups(&rows, &[], "", 0);
        assert_eq!(
            all.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
            ["alpha/src", "beta/src"]
        );
        assert_eq!(all[0].entries.len(), 2);
        assert_eq!(groups(&rows, &[], "СВЕЖАЯ", 0).len(), 1);
        assert_eq!(groups(&rows, &[], "alpha", 20)[0].entries.len(), 1);
        assert!(groups(&rows, &[], "Old", 20).is_empty());
    }

    #[test]
    fn audit_history_finds_codex_inside_a_live_local_terminal() {
        let mut card = crate::session::tests::agent_card(0);
        let row = make(
            1,
            "12345678-1111-4222-aaaa-123456789012",
            &Value::Null,
            "Nested",
            1,
        )
        .unwrap();
        card.restart.nested_codex = Some(crate::shell_codex::Nested {
            thread_id: row.id.clone(),
            cwd: "/nested".into(),
        });
        let mut cards = [card];
        assert_eq!(row.card(&cards), Some(0));
        let rows = groups(std::slice::from_ref(&row), &cards, "", 0);
        assert!(rows[0].entries[0].1.is_some());
        assert_eq!(rows[0].path, Path::new("/nested"));
        cards[0].restart.shared_terminal = true;
        assert!(row.card(&cards).is_none());
    }

    #[test]
    fn audit_history_resumes_current_hermes_id_in_a_stopped_precompression_card() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let cli = crate::test_provider::fixture(dir.path());
        let mut w = Workspace {
            directory: dir.path().display().to_string(),
            ..Default::default()
        };
        w.prefs["agentLifecycleHooksEnabled"] = false.into();
        w.prefs["browserAgentAccess"] = false.into();
        w.prefs["providerCliOverrides"] = serde_json::json!({"hermes":cli});
        assert_eq!(
            crate::cli::provider_program(&w.prefs, "hermes", None),
            Some(cli)
        );
        w.add(crate::NOTE, &ctx).unwrap();
        let old = "20260928_120000_aaaaaa01";
        let new = "20260928_130000_aaaaaa02";
        w.cards[0].kind = 5;
        w.cards[0].wh = [700., 430.];
        w.cards[0].thread = Some(old.into());
        let mut row = make(5, new, &Value::Null, "Compressed", 1).unwrap();
        row.aliases.push(old.into());
        let path = dir.path().join("workspace.json");
        let mut app = crate::Canvas::from_workspace(&ctx, w, path, false, String::new(), false);
        app.resume_history(row, &ctx);
        assert_eq!(app.w.cards.len(), 1);
        crate::session::tests::assert_resume(&app.w.cards[0], &format!("--resume {new}"));
    }

    #[test]
    fn audit_default_codex_history_does_not_reuse_a_different_profile_with_the_same_uuid() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        let row = make(
            1,
            "12345678-1111-4222-aaaa-123456789012",
            &Value::Null,
            "Default",
            1,
        )
        .unwrap();
        for account in ["", "copy"] {
            w.add(crate::NOTE, &ctx).unwrap();
            let c = w.cards.last_mut().unwrap();
            c.kind = row.kind;
            c.thread = Some(row.id.clone());
            c.options.account = account.into();
        }
        assert_eq!(row.card(&w.cards), Some(0));
        assert!(row.card(&w.cards[1..]).is_none());
        w.cards[0].options.profile = "yolo".into();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("workspace.json");
        let mut app = crate::Canvas::from_workspace(&ctx, w, path, false, String::new(), false);
        app.resume_history(row.clone(), &ctx);
        assert_eq!(app.launch, Some(1));
        assert_eq!(app.jump, Some(app.w.cards[0].id));
        assert!(app.options.account.is_empty());
        assert!(app.w.cards[0].session.is_none());
        assert_eq!(app.w.cards[0].thread, Some(row.id));
    }
}
