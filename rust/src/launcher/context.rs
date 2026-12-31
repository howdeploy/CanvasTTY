use super::*;
use crate::sorting::{
    Action::{Arrange, Undo},
    Mode,
};
mod placement;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Branch {
    Agents,
    Tools,
}
#[derive(Clone, Copy, PartialEq)]
enum Item {
    Open(usize),
    More(Branch),
    Sort(sorting::Action),
    Rename,
    Delete,
    EditNote,
    Raise,
    DeleteNote,
    Pin,
    Send,
    Reveal,
    CopyPath,
    RemoveMaterial,
}

fn key_cap(p: &Painter, pos: Pos2, hint: &str, colors: controls::Palette) -> f32 {
    let g = p.layout_no_wrap(hint.into(), FontId::monospace(10.25), BASE);
    let r = Rect::from_center_size(
        pos - vec2(g.size().x * 0.5 + 6., 0.),
        g.size() + vec2(11., 4.),
    );
    p.rect_filled(r, 4., colors.secondary);
    p.galley(r.center() - g.size() * 0.5, g, BASE);
    r.width()
}

struct Rows<'a> {
    skin: &'a mut Skin,
    colors: controls::Palette,
    l: usize,
    left: bool,
}
impl Rows<'_> {
    fn heading(&self, ui: &mut Ui, k: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
        ui.painter().text(
            r.left_center() + vec2(8., 0.),
            Align2::LEFT_CENTER,
            settings::text(k, self.l).to_uppercase(),
            FontId::monospace(10.3),
            self.colors.muted,
        );
    }
    fn label(&self, action: Item, zone: bool) -> (&'static str, &'static str, &'static str) {
        let l = self.l;
        let t = |k: &'static str| settings::text(k, l);
        match action {
            Item::Open(NOTE) => (
                "sticky-note",
                t(if zone {
                    "canvasMenuNoteInRegion"
                } else {
                    "newStickyNote"
                }),
                "",
            ),
            Item::Open(51) => ("fit", t("canvasMenuCreateRegion"), ""),
            Item::Open(52) => ("image-plus", t("materialsAddFiles"), ""),
            Item::Open(54) => (
                "clipboard-paste",
                t("materialsPaste"),
                if cfg!(target_os = "macos") {
                    "⌘V"
                } else {
                    "Ctrl+V"
                },
            ),
            Item::Open(41) => ("globe", t("canvasMenuOpenBrowser"), ""),
            Item::Open(40) => ("blocks", "OpenShell · Podman", ""),
            Item::Open(FILES) => ("folder", t("files"), ""),
            Item::Open(50) => (
                "gear",
                t("settings"),
                if cfg!(target_os = "macos") {
                    "⌘,"
                } else {
                    "Ctrl+,"
                },
            ),
            Item::Open(0) => ("terminal", "Terminal", ""),
            Item::Open(n) => ("", label(n, l), ""),
            Item::More(Branch::Agents) => ("terminal", t("canvasMenuLaunchAgent"), ""),
            Item::More(Branch::Tools) => ("wrench", t("canvasMenuTools"), ""),
            Item::Sort(Undo) => ("undo-2", t("canvasAutoSortUndo"), ""),
            Item::Sort(Arrange(mode)) => (
                "",
                t(match mode {
                    Mode::Task => "canvasAutoSortTask",
                    Mode::Status => "canvasAutoSortStatus",
                    Mode::Project => "canvasAutoSortProject",
                    Mode::Grid => "canvasAutoSortGrid",
                }),
                "",
            ),
            Item::Rename => ("pencil", t("canvasMenuRenameRegion"), "R"),
            Item::Delete => ("trash-2", t("canvasMenuDeleteRegion"), ""),
            Item::EditNote => ("pencil", t("editStickyNote"), "↵"),
            Item::Raise => ("bring-to-front", t("canvasMenuBringToFront"), ""),
            Item::DeleteNote => ("trash-2", t("deleteStickyNote"), ""),
            Item::Pin => ("pin", t("materialPinVersion"), ""),
            Item::Send => ("send", t("handoffSendToAgent"), ""),
            Item::Reveal => ("folder", t("materialShowInFolder"), ""),
            Item::CopyPath => ("copy", t("materialCopyPath"), ""),
            Item::RemoveMaterial => ("trash-2", t("materialRemove"), ""),
        }
    }
    fn width(&self, p: &Painter, actions: &[Item], zone: bool) -> f32 {
        actions
            .iter()
            .map(|&item| {
                let (_, title, hint) = self.label(item, zone);
                let text = Self::title(p, title, self.colors.fg, f32::INFINITY);
                let extra = if !hint.is_empty() {
                    19. + p
                        .layout_no_wrap(hint.into(), FontId::monospace(10.25), self.colors.fg)
                        .size()
                        .x
                } else if matches!(item, Item::More(_)) {
                    20.
                } else if !zone && matches!(item, Item::Open(51 | NOTE)) {
                    8. + p
                        .layout_no_wrap(
                            settings::text("canvasMenuHere", self.l).into(),
                            FontId::proportional(12.),
                            self.colors.fg,
                        )
                        .size()
                        .x
                } else {
                    0.
                };
                67. + text.size().x + extra
            })
            .fold(247., f32::max)
            .ceil()
    }
    fn title(p: &Painter, label: &str, color: Color32, width: f32) -> std::sync::Arc<Galley> {
        card_summary::line(
            p,
            label,
            FontId::proportional(13.),
            color,
            width.max(1.),
            -0.32,
        )
    }
    fn divider(ui: &mut Ui, colors: controls::Palette) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.), Sense::hover());
        ui.painter().hline(
            r.shrink(8.).x_range(),
            r.center().y,
            (1., colors.fg.gamma_multiply(0.12)),
        );
    }
    fn item(
        &mut self,
        ui: &mut Ui,
        action: Item,
        zone: bool,
        active: bool,
        checked: bool,
    ) -> Response {
        let (icon, title, hotkey) = self.label(action, zone);
        let t = |k: &'static str| settings::text(k, self.l);
        let c = self.colors;
        let (r, res) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                if icon.is_empty() { 32. } else { 38. },
            ),
            Sense::click(),
        );
        let res = res.on_hover_cursor(CursorIcon::PointingHand);
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), title));
        if !ui.is_rect_visible(r) {
            return res;
        }
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
        if res.hovered() || active || res.has_focus() {
            p.rect_filled(r, 9., c.soft);
        }
        if active {
            p.rect_stroke(r, 9., (1.5, c.accent), StrokeKind::Inside);
        }
        let fg = match action {
            Item::Delete | Item::DeleteNote | Item::RemoveMaterial => {
                Color32::from_rgb(250, 126, 130)
            }
            Item::Open(50 | 0) => c.muted,
            _ => c.fg,
        };
        let end = r.right_center() - vec2(10., 0.);
        let indent = if action == Item::Open(0) { 10. } else { 0. };
        let mode = matches!(action, Item::Sort(Arrange(_)));
        let start = if mode { 20. } else { 44. + indent };
        let mut width = r.width() - 10. - start;
        if checked {
            glyph(&p, end - vec2(7., 0.), "check", 13., c.accent);
            width -= 20.;
        } else if !hotkey.is_empty() {
            width -= key_cap(&p, end, hotkey, c) + 8.;
        } else if matches!(action, Item::More(_)) {
            let dx = if self.left { -1. } else { 1. };
            let point = end - vec2(7., 0.);
            p.add(Shape::line(
                vec![
                    point - vec2(2. * dx, 4.),
                    point + vec2(2. * dx, 0.),
                    point - vec2(2. * dx, -4.),
                ],
                Stroke::new(1.5_f32, c.muted),
            ));
            width -= 20.;
        } else {
            let detail = if !zone && matches!(action, Item::Open(51 | NOTE)) {
                t("canvasMenuHere").to_owned()
            } else if icon.is_empty() && !mode {
                t("normal").to_lowercase()
            } else {
                String::new()
            };
            if !detail.is_empty() {
                width -= p
                    .text(
                        end,
                        Align2::RIGHT_CENTER,
                        detail,
                        FontId::proportional(12.),
                        c.muted,
                    )
                    .width()
                    + 7.;
            }
        }
        let at = r.left_center() + vec2(22. + indent, 0.);
        if let Item::Open(n) = action
            && icon.is_empty()
        {
            draw_icon(self.skin, &p, n, at + vec2(5., 0.), 14., c.secondary);
        } else if !icon.is_empty() {
            p.rect_filled(Rect::from_center_size(at, Vec2::splat(24.)), 7., c.soft);
            glyph(
                &p,
                at,
                icon,
                15.,
                if matches!(
                    action,
                    Item::Delete | Item::DeleteNote | Item::RemoveMaterial
                ) {
                    fg
                } else {
                    c.secondary
                },
            );
        }
        let text = Self::title(&p, title, fg, width);
        p.galley(
            r.left_center() + vec2(start, -text.size().y * 0.5),
            text,
            fg,
        );
        res
    }
}

fn move_choice(ctx: &Context, choice: &mut Option<usize>, count: usize) {
    if count == 0 {
        return;
    }
    let current = choice.unwrap_or(0).min(count - 1);
    *choice = Some(if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
        (current + 1) % count
    } else if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
        (current + count - 1) % count
    } else {
        current
    });
}

impl Canvas {
    pub(super) fn canvas_menu(
        &mut self,
        ctx: &Context,
        at: Pos2,
        l: usize,
        colors: controls::Palette,
    ) {
        use Item::*;
        let regions = &self.w.prefs["canvasRegions"];
        if !self.menus.ready {
            let world = ((at - self.origin) / self.w.zoom).to_pos2();
            if self.menus.card.is_none() && self.menus.zone.is_none() {
                self.menus.card = self
                    .w
                    .cards
                    .iter()
                    .rev()
                    .find(|c| c.rect().contains(world))
                    .filter(|c| c.kind == NOTE || c.material.is_some())
                    .map(|c| c.id);
            }
            if self.menus.zone.is_none() && self.menus.card.is_none() {
                self.menus.zone = regions
                    .as_array()
                    .and_then(|rows| {
                        rows.iter().take(32).rev().find(|row| {
                            crate::regions::rect(row).is_some_and(|r| r.contains(world))
                        })
                    })
                    .and_then(|r| r["id"].as_str())
                    .map(String::from);
            }
            self.menus.ready = true;
        }
        let zone = self
            .menus
            .zone
            .as_ref()
            .and_then(|key| regions.as_array()?.iter().position(|r| r["id"] == *key));
        let card = self
            .menus
            .card
            .and_then(|id| self.w.cards.iter().position(|c| c.id == id));
        if (zone.is_none() && self.menus.zone.is_some())
            || (card.is_none() && self.menus.card.is_some())
        {
            self.menu = None;
            self.menus = Menus::default();
            return;
        }
        let mut normal = vec![
            More(Branch::Agents),
            Open(41),
            Open(FILES),
            Open(NOTE),
            Open(51),
            Open(52),
            Open(54),
            More(Branch::Tools),
            Open(50),
        ];
        if !self.duo.live()
            && !self.companion.live()
            && self
                .w
                .cards
                .iter()
                .any(|c| c.material.as_ref().is_some_and(|m| m.has_work()))
        {
            normal.insert(7, Send);
        }
        let inside = [
            Rename,
            Open(NOTE),
            Open(40),
            Open(52),
            More(Branch::Tools),
            Delete,
        ];
        let material = card.and_then(|i| self.w.cards[i].material.as_ref());
        let has_location = material.is_some_and(|m| m.source_path().is_some());
        let file = [Send, Pin, Reveal, CopyPath, Raise, RemoveMaterial];
        let actions: &[Item] = if let Some(m) = material {
            &file[usize::from(!m.has_work())..]
        } else if card.is_some() {
            &[EditNote, Raise, DeleteNote]
        } else if zone.is_some() {
            &inside
        } else {
            &normal
        };
        let left = ctx.input(|i| i.key_pressed(Key::ArrowLeft));
        let enter = ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space));
        let right = ctx.input(|i| i.key_pressed(Key::ArrowRight));
        if left && let Some(branch) = self.menus.branch.take() {
            self.menus.choice = actions.iter().position(|a| *a == More(branch));
        }
        let open = self.menus.branch;
        let mut sort = sorting::Menu::default();
        let children: Vec<_> = match open {
            Some(Branch::Agents) => entries(&self.w, false, &self.panel.detected)
                .into_iter()
                .filter(|n| *n == 0 || crate::agents::KINDS.contains(n))
                .chain([40])
                .map(Open)
                .collect(),
            Some(Branch::Tools) => {
                sort = self.selection.menu(&self.w, zone);
                [Mode::Task, Mode::Status, Mode::Project, Mode::Grid]
                    .into_iter()
                    .map(|mode| Sort(Arrange(mode)))
                    .chain(sort.undo.then_some(Sort(Undo)))
                    .collect()
            }
            None => Vec::new(),
        };
        let enabled = |item: &Item| match item {
            CopyPath | Reveal => has_location,
            Sort(Arrange(_)) => sort.enabled,
            _ => true,
        };
        // Arrow keys visit enabled children directly after their parent, as in the DOM.
        let mut choices = Vec::with_capacity(actions.len() + children.len());
        for item in actions.iter().filter(|a| enabled(a)) {
            choices.push(*item);
            if matches!(item, More(b) if Some(*b) == open) {
                choices.extend(children.iter().filter(|a| enabled(a)));
            }
        }
        move_choice(ctx, &mut self.menus.choice, choices.len());
        let focus = self.menus.choice.map(|i| choices[i]);
        let scroll = ctx.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp));
        let mut picked = None;
        let mut tint = None;
        let screen = ctx.screen_rect().with_min_y(crate::titlebar::height(ctx));
        let panels = self.panels(screen).visible().collect::<Vec<_>>();
        let panels = panels.as_slice();
        let mut rows = Rows {
            skin: &mut self.skin,
            colors,
            l,
            left: false,
        };
        let panel = Frame::popup(&ctx.style())
            .shadow(controls::popup_shadow(&self.w.prefs, 1.))
            .stroke(Stroke::NONE)
            .fill(colors.base)
            .corner_radius(14.)
            .inner_margin(6);
        let max_y = (screen.height() - 36.).max(80.);
        let mut anchor = None;
        let id = Id::new(("launch-menu", zone.is_some(), card.is_some(), actions.len()));
        let width = rows
            .width(
                &ctx.layer_painter(LayerId::new(Order::Foreground, id)),
                actions,
                zone.is_some(),
            )
            .min((screen.width() - 24.).max(100.));
        let normal = zone.is_none() && card.is_none();
        let height = (actions.len() as f32 * 38.
            + if normal {
                84.
            } else if zone.is_some() {
                72.
            } else {
                26.
            })
        .min(max_y + 12.);
        let size = vec2(
            width,
            ctx.memory(|m| m.area_rect(id))
                .map_or(height, |r| r.height().min(max_y + 12.)),
        );
        let root = placement::root(at, size, screen, panels, 12. / ctx.zoom_factor());
        rows.left = self
            .menus
            .submenu_left
            .unwrap_or_else(|| placement::opens_left(root, screen));
        let menu = Area::new(id)
            .default_size(size)
            .fixed_pos(root.min)
            .constrain_to(screen)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel.show(ui, |ui| {
                    ui.set_width(width - 12.);
                    ui.set_max_height(max_y);
                    ui.spacing_mut().item_spacing.y = 0.;
                    ScrollArea::vertical().max_height(max_y).show(ui, |ui| {
                        for (i, &action) in actions.iter().enumerate() {
                            if zone.is_none() && card.is_none() {
                                if i == 0 {
                                    rows.heading(ui, "canvasMenuGroupLaunch");
                                }
                                if i == 3 {
                                    Rows::divider(ui, colors);
                                    rows.heading(ui, "canvasMenuGroupCanvas");
                                }
                                if action == More(Branch::Tools) {
                                    Rows::divider(ui, colors);
                                }
                            } else if matches!(action, Delete | DeleteNote | RemoveMaterial) {
                                Rows::divider(ui, colors);
                            }
                            let marked = focus == Some(action);
                            let response = ui
                                .add_enabled_ui(enabled(&action), |ui| {
                                    rows.item(ui, action, zone.is_some(), marked, false)
                                })
                                .inner;
                            if marked && scroll {
                                response.scroll_to_me(None);
                            }
                            let hit = enabled(&action)
                                && (if enter { marked } else { response.clicked() });
                            if let More(branch) = action {
                                if hit || marked && right {
                                    self.menus.branch = if open == Some(branch) && hit {
                                        None
                                    } else {
                                        Some(branch)
                                    };
                                    self.menus.choice = Some(i + usize::from(right));
                                    ctx.request_repaint();
                                }
                                if open == Some(branch) && self.menus.branch == open {
                                    anchor = Some(response.rect);
                                }
                            } else if hit
                                || (action == Rename && ui.input(|i| i.key_pressed(Key::R)))
                            {
                                picked = Some(action);
                            }
                            if action == Rename
                                && let Some(i) = zone
                            {
                                ui.horizontal(|ui| {
                                    ui.add_space(10.);
                                    let (r, _) =
                                        ui.allocate_exact_size(Vec2::splat(24.), Sense::hover());
                                    glyph(
                                        ui.painter(),
                                        r.center(),
                                        "palette",
                                        15.,
                                        colors.secondary,
                                    );
                                    tint = regions::swatches(
                                        ui,
                                        regions[i]["color"].as_str().unwrap_or_default(),
                                        l,
                                    );
                                });
                            }
                        }
                        if zone.is_some() {
                            rows.heading(ui, "canvasMenuRegionContentsStay");
                        }
                    });
                })
            });
        let mut child = false;
        if let Some(branch) = self.menus.branch
            && let Some(row) = anchor
        {
            let tools = branch == Branch::Tools;
            let key = Id::new(("launch-submenu", tools));
            let estimate = if tools {
                210.
            } else {
                children.len() as f32 * 32. + 38.
            };
            let height = ctx
                .memory(|m| m.area_rect(key))
                .map_or(estimate, |r| r.height());
            let (place, left) =
                placement::child(row, height.min(max_y + 12.), screen, panels, tools);
            if rows.left != left {
                ctx.request_repaint();
            }
            self.menus.submenu_left = Some(left);
            let popup = Area::new(key)
                .default_size(place.size())
                .fixed_pos(place.min)
                .constrain_to(screen)
                .order(Order::Foreground)
                .show(ctx, |ui| {
                    panel.show(ui, |ui| {
                        ui.set_width((place.width() - 12.).max(1.));
                        ui.set_max_height(max_y);
                        ScrollArea::vertical().max_height(max_y).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.;
                            if tools {
                                rows.heading(ui, "canvasAutoSort");
                            }
                            for (i, &action) in children.iter().enumerate() {
                                if i != 0 && matches!(action, Open(40) | Sort(Undo)) {
                                    Rows::divider(ui, colors);
                                }
                                let active = focus == Some(action);
                                let checked = matches!(action, Sort(a) if sort.selected == Some(a));
                                let response = ui
                                    .add_enabled_ui(enabled(&action), |ui| {
                                        rows.item(ui, action, false, active, checked)
                                    })
                                    .inner;
                                if enabled(&action)
                                    && (if enter { active } else { response.clicked() })
                                {
                                    picked = Some(action);
                                }
                                if active && scroll {
                                    response.scroll_to_me(None);
                                }
                            }
                            if tools && !sort.enabled {
                                ui.horizontal(|ui| {
                                    ui.add_space(20.);
                                    ui.label(
                                        RichText::new(settings::text(
                                            "canvasAutoSortUnavailable",
                                            l,
                                        ))
                                        .size(12.)
                                        .color(colors.muted),
                                    );
                                });
                                ui.add_space(6.);
                            }
                        });
                    })
                });
            child = !popup.response.clicked_elsewhere();
        } else {
            self.menus.submenu_left = None;
        }
        if let (Some(i), Some(action)) = (card, picked) {
            let id = self.w.cards[i].id;
            match action {
                Raise | EditNote => {
                    let card = self.w.cards.remove(i);
                    self.w.cards.push(card);
                    self.focus = Some(id);
                    if action == EditNote {
                        crate::notes::request_edit(ctx, id);
                    }
                    self.changed(ctx);
                }
                DeleteNote | RemoveMaterial => self.close = Some(id),
                _ => {
                    if let Some(m) = self.w.cards[i].material.as_mut() {
                        match action {
                            Pin => match m.pin(&self.path) {
                                Ok(()) => self.changed(ctx),
                                Err(e) => self.error = e,
                            },
                            Send => m.request_handoff(),
                            Reveal | CopyPath => {
                                if let Some(path) = m.source_path() {
                                    if action == CopyPath {
                                        ctx.copy_text(path.display().to_string())
                                    } else if let Err(e) = crate::files::reveal(path) {
                                        self.error = e.into();
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        } else if let Some(Sort(action)) = picked {
            match self.selection.apply(&mut self.w, ctx, zone, action) {
                Ok(true) => self.changed(ctx),
                Ok(false) => {}
                Err(e) => self.error = e,
            }
        } else if let Some(i) = zone
            && let Some(color) = tint
        {
            self.w.prefs["canvasRegions"][i]["color"] = json!(color);
            self.changed(ctx);
        } else if picked == Some(Send) {
            self.send_all_remarks();
        } else if let Some(Open(kind)) = picked {
            self.run_menu(ctx, kind, at);
            return;
        } else if let Some(i) = zone
            && picked == Some(Rename)
        {
            self.edit_region(at, i);
        } else if let Some(i) = zone
            && picked == Some(Delete)
        {
            if let Some(rows) = self.w.prefs["canvasRegions"].as_array_mut() {
                rows.remove(i);
                self.changed(ctx);
            }
        } else if child
            || !menu.response.clicked_elsewhere()
            || ctx.input(|i| i.pointer.secondary_clicked())
        {
            return;
        }
        self.menu = None;
        self.menus = Default::default();
    }
}
