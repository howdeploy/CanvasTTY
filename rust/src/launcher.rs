mod context;
use crate::*;
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Default)]
pub struct Menus {
    pub anchor: Option<Pos2>,
    pub zone: Option<String>,
    pub card: Option<u64>,
    branch: Option<context::Branch>,
    submenu_left: Option<bool>,
    pub palette: bool,
    pub choice: Option<usize>,
    // Store canvas coordinates before a launch dialog can change the viewport.
    pub drop_at: Option<Pos2>,
    query: String,
    ready: bool,
}
impl Menus {
    #[cfg(feature = "visual-tests")]
    pub fn has_query(&self, text: &str) -> bool {
        self.query == text
    }
    pub fn search() -> Self {
        Self {
            palette: true,
            ..Default::default()
        }
    }
    pub fn radial(anchor: Option<Pos2>) -> Self {
        Self {
            anchor,
            ..Default::default()
        }
    }
}
fn sector(anchor: Pos2, pos: Pos2, n: usize) -> Option<usize> {
    let d = pos - anchor;
    if d.length() < 28. || n == 0 {
        return None;
    }
    let angle = (d.angle() + FRAC_PI_2).rem_euclid(TAU);
    Some((angle / TAU * n as f32).round() as usize % n)
}
fn entries(w: &Workspace, radial: bool, scan: &[String]) -> Vec<usize> {
    let prefs = &w.prefs;
    let mut out = vec![];
    let k = if radial {
        "radialLauncherItems"
    } else {
        "canvasLauncherItems"
    };
    let items = prefs[k]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str());
    for item in items {
        let kind = match item {
            "settings" if radial => 50,
            "browser" if radial => 41,
            "note" if radial => NOTE,
            _ => {
                let Some(i) = APPS.iter().position(|s| s.eq_ignore_ascii_case(item)) else {
                    continue;
                };
                if matches!(i, BROWSER | FILES | NOTE) {
                    continue;
                }
                i
            }
        };
        if !out.contains(&kind) {
            out.push(kind)
        }
    }
    if out.is_empty() {
        out.extend([1, 2, 7, 3, 0]);
    }
    out.retain(|k| crate::agents::routes(prefs, scan, &w.targets, *k).0);
    if radial {
        out.truncate(8);
    }
    if out.is_empty() {
        out.push(0)
    }
    if !radial {
        out.extend([40, NOTE, 52, 54, 51, 41, FILES, 50]);
    }
    out
}
pub(crate) fn label(kind: usize, l: usize) -> &'static str {
    match kind {
        0 => ["Терминал", "Terminal"][l],
        6 => "Grok Build",
        7 => "Qwen Code",
        13 => "MiniMax Code",
        NOTE => ["Заметка", "Note"][l],
        40 => "OpenShell",
        41 | BROWSER => ["Браузер", "Browser"][l],
        FILES => ["Файлы", "Files"][l],
        50 => ["Настройки", "Settings"][l],
        51 => ["Создать область", "Create region"][l],
        52 => ["Добавить файлы", "Add files"][l],
        53 => crate::settings::text("fitCanvas", l),
        55 => [
            "Импортировать раскладку CanvasTTY",
            "Import CanvasTTY layout",
        ][l],
        54 => ["Вставить материал", "Paste material"][l],
        _ => APPS[kind],
    }
}
fn palette_commands(
    w: &Workspace,
    l: usize,
    scan: &[String],
    q: &str,
) -> Vec<(Option<u64>, usize, String)> {
    let t = |k: &'static str| settings::text(k, l);
    let provider = |kind| {
        if kind == 0 {
            "Terminal"
        } else {
            label(kind, l)
        }
    };
    let mut rows = Vec::new();
    for c in &w.cards {
        let session = border::terminal(c);
        if !session && q.is_empty() {
            continue;
        }
        let title = card_summary::title(c);
        let name = provider(c.kind);
        if q.is_empty()
            || format!("{title} {name} {}", c.dir.display())
                .to_lowercase()
                .contains(q)
        {
            let text = if session {
                format!("{} · {title}", name.to_lowercase())
            } else {
                title.into_owned()
            };
            rows.push((Some(c.id), c.kind, text));
        }
    }
    let launch = entries(w, false, scan);
    let providers = launch
        .into_iter()
        .filter(|&id| id == 0 || crate::agents::KINDS.contains(&id));
    let actions = [51, 53, NOTE, 52, 54]
        .into_iter()
        .chain(providers)
        .chain([41, FILES, 50]);
    for kind in actions.chain([40, 55].into_iter().filter(|_| !q.is_empty())) {
        let title = match kind {
            51 => t("canvasMenuCreateRegion"),
            53 => t("fitCanvas"),
            NOTE => t("newStickyNote"),
            52 => t("materialsAddFiles"),
            54 => t("materialsPaste"),
            41 => t("canvasMenuOpenBrowser"),
            FILES => t("files"),
            50 => t("settings"),
            _ => provider(kind),
        };
        let agent = crate::agents::KINDS.contains(&kind);
        let detail = if agent || kind == 0 {
            t("canvasMenuLaunchAgent")
        } else {
            t("canvasMenuActions")
        };
        let name = if agent {
            format!("{detail} · {title}")
        } else {
            title.to_owned()
        };
        if q.is_empty()
            || format!("{name} {detail} {}", label(kind, l))
                .to_lowercase()
                .contains(q)
        {
            rows.push((None, kind, name))
        }
    }
    rows
}
fn settings_hint(prefs: &serde_json::Value) -> String {
    let key = prefs["shortcuts"]["openSettings"]
        .as_str()
        .unwrap_or_default();
    if cfg!(target_os = "macos") && key == "Meta+Comma" {
        "⌘,".into()
    } else {
        shortcuts::display(key, cfg!(target_os = "macos"))
    }
}

fn draw_icon(skin: &mut Skin, p: &Painter, kind: usize, at: Pos2, size: f32, fg: Color32) {
    match kind {
        0 => glyph(p, at, "terminal", size, fg),
        NOTE => glyph(p, at, "sticky-note", size, fg),
        FILES => glyph(p, at, "folder", size, fg),
        50 => glyph(p, at, "gear", size, fg),
        41 | BROWSER => glyph(p, at, "globe", size, fg),
        51 | 53 => glyph(p, at, "fit", size, fg),
        52 => glyph(p, at, "media", size, fg),
        55 => glyph(p, at, "download", size, fg),
        54 => glyph(p, at, "clipboard-paste", size, fg),
        40 => glyph(p, at, "blocks", size, fg),
        _ => skin.provider(p, kind, at, size),
    }
}
impl Canvas {
    pub(crate) fn apply_drop(&mut self) {
        if let Some(at) = self.menus.drop_at.take()
            && let Some(c) = self.w.cards.last_mut()
            && self.jump == Some(c.id)
        {
            c.xy = (at - c.rect().size() * 0.5).into();
        }
    }
    fn run_menu(&mut self, ctx: &Context, kind: usize, at: Pos2) {
        let zone = self.menus.zone.take();
        self.menus = Menus::default();
        self.menu = None;
        let point = ((at - self.origin) / self.w.zoom).to_pos2();
        match kind {
            NOTE => {
                if let Some(id) = self.w.add(NOTE, ctx) {
                    let size = Vec2::from(self.w.cards.last().unwrap().wh);
                    let region = zone.as_ref().and_then(|id| {
                        self.w.prefs["canvasRegions"]
                            .as_array()?
                            .iter()
                            .find(|v| v["id"] == id.as_str())
                            .and_then(regions::rect)
                    });
                    let (position, size) = if let Some(region) = region {
                        let occupied: Vec<_> = sorting::layers(&self.w)
                            .filter(|(key, _)| *key != id)
                            .map(|(_, r)| r)
                            .collect();
                        regions::note_in_region(region, point, size, &occupied)
                    } else {
                        (point - size * 0.5, size)
                    };
                    let c = self.w.cards.last_mut().unwrap();
                    c.xy = position.into();
                    c.wh = size.into();
                    self.full = None;
                    crate::notes::request_edit(ctx, id);
                    c.name = label(NOTE, usize::from(self.w.prefs["locale"] == "en")).into();
                    self.focus = Some(id);
                    self.changed(ctx)
                }
            }
            51 => {
                self.full = None;
                self.add_region(at);
                ctx.request_repaint()
            }
            53 => self.jump = Some(0),
            55 => {
                self.panel.import = true;
                ctx.request_repaint()
            }
            54 => {
                if let Err(e) = self.clipboard_material(ctx, at) {
                    self.error = e
                }
            }
            _ => {
                self.menus.drop_at = Some(point);
                self.choose(kind);
            }
        }
    }
    pub fn launcher(&mut self, ctx: &Context) {
        let l = usize::from(self.w.prefs["locale"] == "en");
        let colors = controls::palette(&self.w.prefs);
        let key = |k| ctx.input(|i| i.key_pressed(k));
        if key(Key::Escape) {
            self.menu = None;
            self.menus = Menus::default();
            return;
        }
        if let Some(anchor) = self.menus.anchor {
            let items = entries(&self.w, true, &self.panel.detected);
            let n = items.len();
            // The original uses client pixels for both the dead zone and radius,
            // but scales labels and buttons with the interface.
            let scale = ctx.zoom_factor();
            let release = ctx.input(|i| resize::release_pos(i, PointerButton::Secondary));
            if let Some(pos) = release.or_else(|| {
                ctx.input(|i| {
                    i.events.iter().rev().find_map(|e| match e {
                        Event::PointerMoved(pos) => Some(*pos),
                        _ => None,
                    })
                })
            }) {
                self.menus.choice = sector(anchor, anchor + (pos - anchor) * scale, n);
            }
            if key(Key::ArrowRight) || key(Key::ArrowDown) {
                self.menus.choice = Some(self.menus.choice.map_or(0, |n| n + 1) % n)
            }
            if key(Key::ArrowLeft) || key(Key::ArrowUp) {
                self.menus.choice = Some((self.menus.choice.unwrap_or_default() + n - 1) % n)
            }
            let mut selected = None;
            let painter =
                ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("radial-center")));
            let radius = 36.4;
            let shadow = epaint::Shadow {
                offset: [0, 14],
                blur: 29,
                spread: 0,
                color: colors.base.gamma_multiply(0.48),
            };
            painter.add(shadow.as_shape(
                Rect::from_center_size(anchor, Vec2::splat(radius * 2.)),
                36.,
            ));
            painter.circle_filled(anchor, radius, colors.base.gamma_multiply(0.93));
            painter.circle_stroke(anchor, radius, (0.8, colors.fg.gamma_multiply(0.18)));
            painter.text(
                anchor,
                Align2::CENTER_CENTER,
                ["Отпустите\nдля\nзапуска", "Release to\nlaunch"][l],
                fonts::code(9.1),
                colors.muted,
            );
            let mut inside = ctx.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|p| p.distance(anchor) <= radius)
            });
            for (i, &kind) in items.iter().enumerate() {
                let active = self.menus.choice == Some(i);
                let center =
                    anchor + Vec2::angled(TAU * i as f32 / n as f32 - FRAC_PI_2) * (126. / scale);
                let phase =
                    easing::state(ctx, Id::new(("radial-hover", i)), active, 0.1, easing::ease);
                let extent = vec2(6.6 + 0.65 * phase, 5.4 + 0.45 * phase) * 9.1;
                let bg = colors
                    .soft
                    .gamma_multiply(0.94)
                    .lerp_to_gamma(colors.accent, phase);
                let fg = colors.fg.lerp_to_gamma(BASE, phase);
                inside |= ctx.input(|input| {
                    input
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| Rect::from_center_size(center, extent).contains(pos))
                });
                Area::new(Id::new(("radial-choice", i)))
                    .order(Order::Foreground)
                    .fixed_pos(center - extent * 0.5)
                    .default_size(extent)
                    .movable(false)
                    .fade_in(false)
                    .constrain(false)
                    .show(ctx, |ui| {
                        let (r, response) = ui.allocate_exact_size(extent, Sense::click());
                        let response = response.on_hover_cursor(CursorIcon::PointingHand);
                        let title = if kind == 0 {
                            "Terminal"
                        } else {
                            label(kind, l)
                        };
                        response.widget_info(|| {
                            WidgetInfo::selected(WidgetType::Button, true, active, title)
                        });
                        ui.painter().add(shadow.as_shape(r, 13.));
                        if phase > 0. {
                            ui.painter().rect_stroke(
                                r,
                                13.,
                                (2.73 * phase, colors.fg.gamma_multiply(0.18)),
                                StrokeKind::Outside,
                            );
                        }
                        ui.painter().rect_filled(r, 13., bg);
                        ui.painter().rect_stroke(
                            r,
                            13.,
                            (0.8, colors.fg.gamma_multiply(0.13)),
                            StrokeKind::Inside,
                        );
                        draw_icon(
                            &mut self.skin,
                            ui.painter(),
                            kind,
                            r.center() - vec2(0., 7.),
                            if agents::KINDS.contains(&kind) {
                                17.
                            } else {
                                20.
                            },
                            fg,
                        );
                        ui.painter().text(
                            r.center() + vec2(0., 13.),
                            Align2::CENTER_CENTER,
                            title,
                            fonts::fit(ctx, title, 9.1, r.width() - 7.),
                            fg,
                        );
                        if response.clicked() {
                            selected = Some(kind);
                        }
                    });
            }
            if !inside && ctx.input(|i| i.pointer.button_pressed(PointerButton::Primary)) {
                self.menus = Default::default();
                return;
            }
            if release.is_some()
                || self.menus.choice.is_some() && (key(Key::Enter) || key(Key::Space))
            {
                selected = self.menus.choice.and_then(|i| items.get(i).copied());
                self.menus.anchor = None;
                if selected.is_none() {
                    self.menu = Some(anchor);
                }
            }
            if let Some(kind) = selected {
                self.run_menu(ctx, kind, anchor)
            }
            return;
        }
        if self.menus.palette {
            let mut picked = None;
            let screen = ctx.screen_rect();
            let top = (screen.height() * 0.09).min(88.) + crate::titlebar::height(ctx);
            let height =
                (screen.height() - top.max(crate::titlebar::height(ctx) + 65.)).clamp(172., 650.);
            let align = match self.w.prefs["systemWindowPosition"].as_str() {
                Some("left") => Align2::LEFT_TOP,
                Some("right") => Align2::RIGHT_TOP,
                _ => Align2::CENTER_TOP,
            };
            let side = if align == Align2::LEFT_TOP {
                24.
            } else if align == Align2::RIGHT_TOP {
                -24.
            } else {
                0.
            };
            let response = Modal::new("commands".into())
                .area(Modal::default_area("commands".into()).anchor(align, vec2(side, top)))
                .backdrop_color(colors.base.gamma_multiply(0.32))
                .frame(
                    Frame::popup(&ctx.style())
                        .shadow(controls::popup_shadow(&self.w.prefs, 1.))
                        .fill(colors.base)
                        .inner_margin(6)
                        .stroke(Stroke::NONE)
                        .corner_radius(15.),
                )
                .show(ctx, |ui| {
                    ui.set_width(560_f32.min(screen.width() - 51.).max(1.));
                    ui.set_height((height - 12.).max(1.));
                    ui.spacing_mut().item_spacing.y = 3.;
                    let (header, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 37.), Sense::hover());
                    glyph(
                        ui.painter(),
                        header.left_center() + vec2(22., 0.),
                        "find",
                        17.,
                        colors.muted,
                    );
                    let esc = header
                        .with_min_x(header.right() - 37.)
                        .shrink2(vec2(3., 8.));
                    ui.painter().rect_filled(esc, 5., colors.secondary);
                    ui.painter().text(
                        esc.center(),
                        Align2::CENTER_CENTER,
                        "Esc",
                        FontId::monospace(10.2),
                        crate::BASE,
                    );
                    let search = ui.put(
                        header
                            .shrink2(vec2(0., 4.))
                            .with_min_x(header.left() + 37.)
                            .with_max_x(esc.left() - 8.),
                        TextEdit::singleline(&mut self.menus.query)
                            .hint_text(settings::text("commandPalettePlaceholder", l))
                            .char_limit(256)
                            .font(FontId::proportional(13.65))
                            .frame(false)
                            .margin(vec2(3., 5.)),
                    );
                    ui.separator();
                    if !self.menus.ready {
                        search.request_focus();
                        self.menus.ready = true;
                    }
                    let q = self.menus.query.trim().to_lowercase();
                    let commands = palette_commands(&self.w, l, &self.panel.detected, &q);
                    if search.changed() {
                        self.menus.choice = None;
                    }
                    if commands.is_empty() && search.lost_focus() && key(Key::Enter) {
                        search.request_focus();
                    }
                    let n = commands.len().max(1);
                    let mut index = self.menus.choice.unwrap_or(0).min(n - 1);
                    let next = key(Key::ArrowDown);
                    let prev = key(Key::ArrowUp);
                    if next {
                        index = (index + 1) % n;
                    } else if prev {
                        index = (index + n - 1) % n;
                    }
                    let enter = key(Key::Enter);
                    let results = ui.cursor().top();
                    let available = (height - 93.).max(52.);
                    let mut results_area = ScrollArea::vertical().id_salt("command-results");
                    if search.changed() {
                        results_area = results_area.vertical_scroll_offset(0.);
                    }
                    results_area
                        .auto_shrink([false, true])
                        .max_height(available)
                        .show(ui, |ui| {
                            ui.set_clip_rect(ui.clip_rect().intersect(Rect::from_min_max(
                                pos2(ui.min_rect().left(), results),
                                pos2(ui.max_rect().right(), results + available),
                            )));
                            if commands.is_empty() {
                                ui.add_sized(
                                    [ui.available_width(), 75.],
                                    Label::new(
                                        RichText::new(settings::text("commandPaletteEmpty", l))
                                            .color(colors.muted),
                                    ),
                                );
                            }
                            let mut group = None;
                            for (i, (session, kind, title)) in commands.into_iter().enumerate() {
                                let is_session = session.is_some();
                                if group != Some(is_session) {
                                    if group.is_some() {
                                        ui.separator();
                                    }
                                    group = Some(is_session);
                                    ui.add_space(1.);
                                    let section = if is_session {
                                        "canvasMenuSessions"
                                    } else {
                                        "canvasMenuActions"
                                    };
                                    ui.horizontal(|ui| {
                                        ui.add_space(8.);
                                        ui.label(
                                            RichText::new(
                                                settings::text(section, l).to_uppercase(),
                                            )
                                            .font(FontId::monospace(10.2))
                                            .extra_letter_spacing(1.2)
                                            .color(colors.muted),
                                        );
                                    });
                                }
                                let provider =
                                    is_session || kind == 0 || crate::agents::KINDS.contains(&kind);
                                let (r, row) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), if provider { 29. } else { 35. }),
                                    Sense::click(),
                                );
                                let row = row.on_hover_cursor(CursorIcon::PointingHand);
                                row.widget_info(|| {
                                    WidgetInfo::selected(
                                        WidgetType::Button,
                                        true,
                                        i == index,
                                        &title,
                                    )
                                });
                                if row.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                                    index = i
                                }
                                if i == index || row.hovered() {
                                    ui.painter().rect_filled(r, 9., colors.soft);
                                    if i == index && (next || prev) {
                                        row.scroll_to_me(None);
                                    }
                                }
                                if ui.is_rect_visible(r) {
                                    let pen =
                                        ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                                    let center = r.left_center()
                                        + vec2(if provider { 27. } else { 22. }, 0.);
                                    if !provider {
                                        pen.rect_filled(
                                            Rect::from_center_size(center, Vec2::splat(24.)),
                                            7.,
                                            colors.soft,
                                        );
                                    }
                                    draw_icon(
                                        &mut self.skin,
                                        &pen,
                                        kind,
                                        center,
                                        if provider { 14. } else { 15. },
                                        colors.secondary,
                                    );
                                    let hint = if is_session {
                                        settings::text("canvasMenuFocus", l).to_owned()
                                    } else if kind == 50 {
                                        settings_hint(&self.w.prefs)
                                    } else if provider && kind != 0 {
                                        settings::text("normal", l).to_lowercase()
                                    } else {
                                        String::new()
                                    };
                                    let mut width = r.width() - 56.;
                                    if !hint.is_empty() {
                                        let binding = kind == 50;
                                        let font = if binding {
                                            FontId::monospace(10.2)
                                        } else {
                                            FontId::proportional(12.)
                                        };
                                        let color =
                                            if binding { crate::BASE } else { colors.muted };
                                        let right = pen.layout_no_wrap(hint, font, color);
                                        let pos = r.right_center()
                                            - vec2(right.size().x + 15., right.size().y * 0.5);
                                        if binding {
                                            pen.rect_filled(
                                                Rect::from_min_size(pos, right.size())
                                                    .expand2(vec2(5., 3.)),
                                                4.,
                                                colors.secondary,
                                            );
                                        }
                                        width -= right.size().x + 14.;
                                        pen.galley(pos, right, color);
                                    }
                                    let ink = if is_session || provider && kind != 0 {
                                        colors.fg
                                    } else {
                                        colors.muted
                                    };
                                    let copy = card_summary::line(
                                        &pen,
                                        &title,
                                        FontId::proportional(13.),
                                        ink,
                                        width,
                                        0.,
                                    );
                                    pen.galley(
                                        r.left_center() + vec2(44., -copy.size().y * 0.5),
                                        copy,
                                        ink,
                                    );
                                }
                                // Apply Enter to the selection after this frame's pointer movement.
                                if row.clicked() || (enter && i == index) {
                                    picked = Some((session, kind));
                                }
                            }
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{}    {}",
                                settings::text("canvasMenuChoose", l),
                                settings::text("canvasMenuExecute", l)
                            ))
                            .font(FontId::monospace(10.2))
                            .color(colors.muted),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(settings::text("canvasMenuSharedModel", l))
                                    .font(FontId::monospace(10.2))
                                    .color(colors.muted),
                            );
                        });
                    });
                    self.menus.choice = Some(index);
                });
            if response.should_close() {
                self.menus = Menus::default();
            }
            if let Some((session, kind)) = picked {
                self.menus = Menus::default();
                if let Some(id) = session {
                    self.full = None;
                    self.jump = Some(id)
                } else {
                    let at = ctx
                        .screen_rect()
                        .with_min_y(crate::titlebar::height(ctx))
                        .center();
                    self.run_menu(ctx, kind, at);
                    if let Some(edit) = self.region_edit.as_mut() {
                        edit.center_menu(at)
                    }
                }
            }
            return;
        }
        let Some(at) = self.menu else { return };
        self.canvas_menu(ctx, at, l, colors);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn canvas(ctx: &Context, dir: &tempfile::TempDir) -> Canvas {
        Canvas::from_workspace(
            ctx,
            Workspace::default(),
            dir.path().join("workspace.json"),
            false,
            String::new(),
            false,
        )
    }
    #[test]
    fn home_browser_uses_sessions_and_plugins_only_for_the_default_slot() {
        let mut w = Workspace::default();
        let ctx = Context::default();
        w.prefs["homeGridSize"] = json!({"columns":20,"rows":16});
        let start = placement::grid(&w.prefs).right() + 160.;
        w.add(NOTE, &ctx).unwrap();
        w.add(FILES, &ctx).unwrap();
        w.add(BROWSER, &ctx).unwrap();
        assert_eq!(w.cards.pop().unwrap().xy, [start, 20.]);
        w.cards[0].kind = 0;
        w.add(BROWSER, &ctx).unwrap();
        assert_eq!(w.cards.pop().unwrap().xy, [start + 760., 20.]);
        w.prefs["pluginCanvas"] = json!([{"id":"demo","pluginId":"demo","contributionId":"app","title":"Demo","position":{"x":45,"y":60},"size":{"width":420,"height":620}}]);
        w.add(BROWSER, &ctx).unwrap();
        assert_eq!(w.cards.pop().unwrap().xy, [start, 520.]);
    }
    #[test]
    fn ordinary_note_remains_centered_even_over_home() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = canvas(&ctx, &dir);
        let center = placement::grid(&app.w.prefs).center();
        app.run_menu(&ctx, NOTE, app.origin + center.to_vec2() * app.w.zoom);
        assert_eq!(app.w.cards[0].rect().center(), center);
    }
    #[test]
    fn canvas_menu_creates_a_centered_explorer_even_when_home_already_has_one() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = canvas(&ctx, &dir);
        app.choose(FILES);
        app.launch_dialog(&ctx);
        let home = app.w.cards[0].rect();
        assert_eq!(
            home.min,
            pos2(placement::grid(&app.w.prefs).right() + 160., 20.)
        );
        app.origin = pos2(120., 40.);
        app.w.zoom = 0.5;
        app.run_menu(&ctx, FILES, pos2(105., 224.));
        app.w.zoom = 1.25;
        app.origin = Pos2::ZERO;
        app.launch_dialog(&ctx);
        assert_eq!(app.w.cards.len(), 2);
        assert_eq!(app.w.cards[0].rect(), home);
        assert_eq!(app.w.cards[1].rect().center(), pos2(-30., 368.));
        assert_eq!(app.focus, Some(app.w.cards[1].id));
    }
    #[test]
    fn browser_menu_centers_new_window_and_keeps_visible_and_parked_positions() {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let mut app = canvas(&ctx, &dir);
        app.origin = pos2(40., 20.);
        app.w.zoom = 0.5;
        let frame = eframe::Frame::_new_kittest();
        for x in [140., 340., 540.] {
            app.run_menu(&ctx, 41, pos2(x, 160.));
            let _ = ctx.run(RawInput::default(), |ctx| app.dialogs(ctx, &frame));
            assert_eq!(app.w.cards.len(), 1);
            let card = &app.w.cards[0];
            assert_eq!(card.rect().center(), pos2(200., 280.));
            if x == 340. {
                app.w.hide_browser(card.id);
            }
        }
    }
    #[test]
    fn eight_sectors_and_dead_zone() {
        let p = pos2(140., 100.);
        for n in 1..=8 {
            for i in 0..n {
                let dir = Vec2::angled(TAU * i as f32 / n as f32 - FRAC_PI_2);
                assert_eq!(sector(p, p + 126. * dir, n), Some(i));
                assert_eq!(sector(p, p + 27. * dir, n), None);
            }
        }
        assert_eq!(sector(p, p + vec2(0., -28.), 8), Some(0));
    }
    #[test]
    fn unavailable_routes_do_not_push_the_terminal_out_of_the_wheel() {
        let mut w = Workspace::default();
        w.prefs["radialLauncherItems"] = json!([
            "codex", "claude", "qwen", "opencode", "grok", "kimi", "hermes", "note", "browser",
            "terminal"
        ]);
        let scan = vec!["—".into(); APPS.len()];
        assert_eq!(entries(&w, true, &scan), vec![NOTE, 41, 0]);
    }
    #[test]
    fn order_persists_and_duplicates_do_not_repeat() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("workspace.json");
        let mut w = Workspace::default();
        w.prefs["radialLauncherItems"] = json!(["browser", "note", "terminal", "note", "settings"]);
        w.prefs["canvasLauncherItems"] = json!(["qwen", "codex", "terminal", "files", "qwen"]);
        w.save(&profile).unwrap();
        let saved = Workspace::load(&profile).unwrap();
        assert_eq!(entries(&saved, true, &[]), vec![41, NOTE, 0, 50]);
        let items = entries(&saved, false, &[]);
        assert_eq!(&items[..3], &[7, 1, 0]);
        assert_eq!(items.iter().filter(|&&k| k == FILES).count(), 1);
    }
}

#[test]
fn palette_order_provider_names_and_action_filter_match_v222() {
    let mut w = Workspace::default();
    w.prefs["canvasLauncherItems"] = json!(["terminal"]);
    let ctx = Context::default();
    w.add(NOTE, &ctx).unwrap();
    w.cards[0].kind = 0;
    w.cards[0].name = "Motion fixture".into();
    w.add(NOTE, &ctx).unwrap();
    let rows = palette_commands(&w, 0, &[], "");
    assert_eq!(
        rows.iter().map(|v| v.1).collect::<Vec<_>>(),
        [0, 51, 53, NOTE, 52, 54, 0, 41, FILES, 50]
    );
    assert_eq!(rows[0].2, "terminal · Motion fixture");
    assert_eq!(rows[3].2, "Новая заметка");
    assert_eq!(rows[6].2, "Terminal");
    assert_eq!(palette_commands(&w, 0, &[], "вставить из буфера")[0].1, 54);
    assert_eq!(
        palette_commands(&w, 1, &[], "motion fixture")[0].0,
        Some(w.cards[0].id)
    );
    assert!(palette_commands(&w, 1, &[], "no matches with this name").is_empty());
    assert_eq!(
        (label(6, 0), label(7, 0), label(13, 1)),
        ("Grok Build", "Qwen Code", "MiniMax Code")
    );
}

#[test]
fn profiles_and_containers_keep_launch_actions_without_local_cli() {
    let mut w = Workspace::default();
    let scan = vec!["—".into(); APPS.len()];
    w.prefs["agentAccountProfiles"] = json!([
        {"id":"p","name":"one","provider":"codex","binaryPath":"/custom/codex","executableOnly":true},
        {"id":"q","name":"two","provider":"claude","binaryPath":"/custom/claude","homePath":"/qa","launcherEnabled":false,"limitsEnabled":true}
    ]);
    let mut t = crate::container::Target::default();
    t.kind = 7;
    w.targets.push(t);
    let check = |k| agents::routes(&w.prefs, &scan, &w.targets, k);
    assert_eq!(check(1), (true, false));
    assert_eq!(check(2), (false, true));
    assert_eq!(check(7), (true, false));
    assert_eq!(check(3), (false, false));
    assert_eq!(entries(&w, true, &scan), [1, 7, NOTE, 0, 41, 50]);
    assert!(entries(&w, false, &scan).starts_with(&[1, 7, 0]));
    let raw = w.prefs["radialLauncherItems"].clone();
    assert!(!entries(&w, true, &scan).contains(&2));
    assert_eq!(raw, w.prefs["radialLauncherItems"]);
}
