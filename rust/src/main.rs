#![cfg_attr(
    all(windows, not(debug_assertions), not(feature = "visual-tests")),
    windows_subsystem = "windows"
)]
mod about;
mod accounts;
mod acp;
mod agents;
mod api_profiles;
mod appearance;
mod attention;
mod background;
mod border;
mod browser;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod browser_dialog;
mod card_menu;
mod card_summary;
mod catalog;
mod cli;
mod clock;
mod color_fx;
mod companion;
mod container;
mod control;
mod controls;
#[cfg(feature = "visual-tests")]
mod desktop_checks;
mod device_protocol;
mod devices;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod downloads;
mod duo;
mod duo_document;
mod easing;
mod edit_menu;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod embedded;
mod files;
mod find;
mod fonts;
mod git_review;
mod github_auth;
mod guard;
mod hermes;
mod history;
mod home;
mod ids;
mod isolation;
#[cfg(feature = "visual-tests")]
mod lab;
mod launch_dialog;
mod launcher;
mod lifecycle;
mod limits;
mod local_socket;
#[cfg(target_os = "macos")]
mod mac_menu;
mod manifest;
mod market;
mod mascot;
mod material;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod material_media;
mod material_text;
#[cfg(feature = "visual-tests")]
mod motion_checks;
#[cfg(all(
    feature = "visual-tests",
    any(not(target_os = "linux"), feature = "linux-webkit")
))]
mod navigation_checks;
mod notes;
mod onboarding;
mod openani;
mod overlays;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod page;
#[cfg(all(
    feature = "visual-tests",
    any(not(target_os = "linux"), feature = "linux-webkit")
))]
mod page_checks;
mod pairing;
mod placement;
mod plugins;
mod presets;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod preview_image;
mod profile;
mod projects;
mod regions;
mod reopen;
mod resize;
#[cfg(feature = "visual-tests")]
mod review_checks;
mod screen;
mod session;
mod settings;
mod shell_codex;
mod shortcuts;
mod skin;
mod sorting;
#[cfg(feature = "visual-tests")]
mod summary_checks;
mod surface_input;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod tab_preview;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod tablet;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit", test))]
mod tablet_input;
#[cfg(test)]
#[path = "../tests/support/provider.rs"]
mod test_provider;
mod text_diff;
mod timers;
mod titlebar;
mod transfer;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod upload;
mod usage;
mod video;
mod wallpaper;
#[cfg(target_os = "linux")]
mod wayland_frame;
#[cfg(windows)]
mod windows_cursor;
mod workshop;
mod workspace;
use eframe::egui::*;
use home::HOME;
use serde_json::json;
use skin::{Skin, glyph, icon};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use workspace::*;

const BASE: Color32 = Color32::from_rgb(9, 10, 17);
const ACCENT: Color32 = Color32::from_rgb(56, 189, 248);
const WHITE: Color32 = Color32::WHITE;

struct Canvas {
    #[cfg(target_os = "linux")]
    presentation: wayland_frame::Clock,
    field_menu: edit_menu::Menu,
    #[cfg(target_os = "macos")]
    mac_menu: mac_menu::Menu,
    w: Workspace,
    path: PathBuf,
    focus: Option<u64>,
    close: Option<u64>,
    jump: Option<u64>,
    full: Option<u64>,
    panel: settings::Panel,
    save_at: Option<Instant>,
    save_error: Option<String>,
    error: String,
    skin: Skin,
    filter: color_fx::Filter,
    launch: Option<usize>,
    launch_form: launch_dialog::Form,
    options: agents::Launch,
    duo: duo::Duo,
    companion: companion::Companion,
    control: control::Control,
    handoffs: material::handoff::State,
    openani: openani::Controller,
    preview: plugins::Preview,
    plugin_views: plugins::Surfaces,
    clock: bool,
    pick_material: bool,
    shade: overlays::Shade,
    alerts: Vec<u64>,
    notifications: attention::Notifications,
    git_reviews: git_review::Reviews,
    history: history::History,
    workshop: workshop::Workshop,
    art: [Option<workshop::Artwork>; 3],
    hints: bool,
    shortcut_reference: Option<overlays::Shade>,
    usage: bool,
    usage_data: Option<Box<usage::Panel>>,

    target: container::Editor,
    avatar: Option<skin::Motion>,

    limits: limits::Monitor,
    read_limits: bool,
    menu: Option<Pos2>,
    menus: launcher::Menus,
    link: Option<session::links::Target>,
    link_shade: overlays::Shade,
    card_menu: Option<card_menu::CardMenu>,
    find: Option<u64>,
    search: find::Search,
    quitting: bool,
    approved: bool,
    hover: Option<(u64, Instant)>,
    last_size: Vec2,
    reopen: std::collections::VecDeque<(u64, bool)>,
    home_active: bool,
    home_draft: Option<home::Draft>,
    pan_drag: Option<(PointerButton, Pos2)>,
    selection: sorting::Selection,
    started: Instant,
    origin: Pos2,
    region_edit: Option<regions::Editor>,
}
impl Canvas {
    fn changed(&mut self, ctx: &Context) {
        // Keep the first deadline even while the user is typing or dragging.
        let at = self
            .save_at
            .get_or_insert_with(|| Instant::now() + Duration::from_millis(650));
        ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
    }
    fn shared_change(&mut self, ctx: &Context) {
        for target in [&mut self.focus, &mut self.full, &mut self.close] {
            if target.is_some_and(|id| !self.w.cards.iter().any(|c| c.id == id)) {
                *target = None;
            }
        }
        self.changed(ctx);
    }
    fn request_card_close(&mut self, ctx: &Context, id: u64) {
        let Some(card) = self.w.cards.iter().find(|c| c.id == id) else {
            return;
        };
        // Only a plugin-managed environment has a keep/remove decision on terminal close.
        if border::terminal(card)
            && card.material.is_none()
            && card
                .options
                .environment
                .as_ref()
                .is_none_or(|env| env["pluginId"] == "canvastty.container")
        {
            self.w.cards.retain(|c| c.id != id);
            self.shared_change(ctx);
        } else {
            self.close = Some(id);
        }
    }
    fn save_now(&mut self) -> bool {
        for c in self
            .w
            .cards
            .iter_mut()
            .chain(self.w.parked_browser.as_deref_mut())
        {
            c.poll_shell_codex();
            c.sync_session();
            if c.kind == BROWSER {
                c.urls = c.browser.saved();
                c.active_tab = c.browser.saved_active()
            }
        }
        self.save_at = None;
        if self.save_error.take().as_ref() == Some(&self.error) {
            self.error.clear();
        }
        if let Err(error) = self.w.save(&self.path) {
            self.error = error.to_string();
            self.save_error = Some(self.error.clone());
            return false;
        }
        true
    }
    fn choose(&mut self, kind: usize) {
        self.w.next_thread = None;
        self.launch_form = Default::default();
        let at = self.menu.take().unwrap_or(self.origin);
        if kind == 52 {
            self.pick_material = true;
        } else if kind == 51 {
            self.add_region(at)
        } else if kind == 41 {
            self.launch = Some(BROWSER)
        } else if kind == 40 {
            self.panel.containers = true
        } else if kind == 50 {
            self.panel.open = true
        } else {
            self.options = agents::Launch::for_dialog(kind, &self.w.prefs);
            self.launch = Some(kind)
        }
    }
    fn all(&self) -> Rect {
        sorting::layers(&self.w).fold(
            placement::grid(&self.w.prefs).union(regions::bounds(&self.w.prefs)),
            |a, (_, r)| a.union(r),
        )
    }
    fn commands(&mut self, ctx: &Context) {
        if self.panel.open && self.panel.borders.creator.is_some() {
            return;
        }
        if self.panel.open && self.panel.keyboard.capture.is_some() {
            if self.panel.keyboard.record(ctx, &mut self.w.prefs) {
                self.changed(ctx);
            }
            return;
        }
        if self.panel.open && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if Popup::is_any_open(ctx) {
                Popup::close_all(ctx);
                return;
            }
            self.panel.open = false;
            self.panel.api.clear_secret(ctx);
            self.panel.backgrounds.close();
            self.panel.borders.close();
            return;
        }
        if !self.modal()
            && let Some(files) = self
                .w
                .cards
                .iter_mut()
                .find(|c| Some(c.id) == self.focus && c.kind == FILES && c.material.is_none())
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::P))
        {
            files.files.quick_open();
            self.menu = None;
            if self.full.is_none() && self.w.zoom < 0.5 {
                self.jump = self.focus;
            }
            return;
        }
        if self.modal() || ctx.wants_keyboard_input() {
            return;
        }
        if (self.menu.is_some()
            || self.find.is_some()
            || self.hints
            || self.full.is_some()
            || self.selection.has_selection())
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            // Escape belongs to the topmost surface. Only an unhandled Escape goes to the PTY.
            if self.menu.take().is_none()
                && self.find.take().is_none()
                && !std::mem::take(&mut self.hints)
                && self.full.take().is_none()
            {
                self.selection.clear();
            }
            return;
        }
        let Some(keys) = self.w.prefs["shortcuts"].as_object() else {
            return;
        };
        let focused = self
            .w
            .cards
            .iter()
            .find(|c| Some(c.id) == self.focus)
            .filter(|c| !matches!(c.kind, NOTE | FILES | BROWSER));
        let kind = focused.map(|c| c.kind);
        let Some((action, event)) = ctx.input(|i| {
            i.events
                .iter()
                .find_map(|e| shortcuts::shortcut(keys, e, kind).map(|a| (a, e.clone())))
        }) else {
            return;
        };
        match Some(action) {
            Some(a) if a.starts_with("codex") => {
                let Some(session) = focused
                    .and_then(|c| c.session.as_ref())
                    .filter(|s| !s.closed())
                else {
                    return;
                };
                if let Some(sequence) = shortcuts::codex(a, &event) {
                    if a == "codexSelectAll" {
                        session.term.lock().selection = None;
                    }
                    session.write(sequence);
                } else {
                    return;
                }
            }
            Some("openSettings") => self.panel.open = true,
            Some("home") => {
                self.jump = Some(HOME);
                self.full = None
            }
            Some("commandPalette") => {
                self.menu = None;
                self.menus = launcher::Menus::search()
            }
            Some("renameWindow") => self.card_menu = focused.map(card_menu::CardMenu::rename),
            Some("closeWindow") => {
                if let Some(id) = self.focus {
                    self.request_card_close(ctx, id);
                }
            }
            Some("toggleFullscreen") => {
                self.full = if self.full.is_some() {
                    None
                } else {
                    focused.map(|card| card.id)
                }
            }
            Some("terminalSearch") => self.find = self.focus,
            Some("terminalPaste") => {
                if !ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Paste(_)))) {
                    if focused
                        .and_then(|c| c.session.as_ref())
                        .is_some_and(|s| !s.closed())
                    {
                        let paste = screen::clipboard_paste();
                        ctx.input_mut(|i| i.events.push(paste));
                    } else {
                        ctx.send_viewport_cmd(ViewportCommand::RequestPaste)
                    }
                }
            }
            Some(name @ ("terminalCopy" | "terminalPageUp" | "terminalPageDown")) => {
                let Some(s) = self
                    .w
                    .cards
                    .iter()
                    .find(|c| Some(c.id) == self.focus)
                    .and_then(|c| c.session.as_ref())
                else {
                    return;
                };
                let mut terminal = s.term.lock();
                if name == "terminalCopy" {
                    if let Some(value) = terminal.selection_to_string().filter(|v| !v.is_empty()) {
                        ctx.copy_text(value)
                    } else {
                        return;
                    }
                } else {
                    use alacritty_terminal::{grid::Scroll, term::TermMode};
                    if terminal.mode().contains(TermMode::ALT_SCREEN) {
                        return;
                    }
                    terminal.scroll_display(if name == "terminalPageUp" {
                        Scroll::PageUp
                    } else {
                        Scroll::PageDown
                    });
                    s.moved_viewport(&terminal, self.w.prefs["terminalEngine"] == "xterm");
                }
            }
            Some("toggleDetail") => {
                if !border::pixel(
                    self.w.prefs["terminalBorderSkin"]
                        .as_str()
                        .unwrap_or_default(),
                ) {
                    return;
                }
                let Some(card) = self
                    .w
                    .cards
                    .iter_mut()
                    .find(|card| Some(card.id) == self.focus && border::terminal(card))
                else {
                    return;
                };
                card.master_detail = !card.master_detail;
            }
            Some("momEntered") => self.panel.suspend = !self.panel.suspend,
            Some("disableDesign") => self.panel.plain = !self.panel.plain,
            Some("terminalRestart") => {
                let Some(card) = focused.filter(|c| c.session.as_ref().is_none_or(|s| s.closed()))
                else {
                    return;
                };
                self.restart_card(
                    card.id,
                    self.w.prefs["sessionRestoreMode"] == "continue",
                    ctx,
                );
            }
            Some(name @ ("focusLeft" | "focusRight" | "focusUp" | "focusDown")) => {
                let dir = match name {
                    "focusLeft" => Vec2::LEFT,
                    "focusRight" => Vec2::RIGHT,
                    "focusUp" => Vec2::UP,
                    _ => Vec2::DOWN,
                };
                let at = self
                    .w
                    .cards
                    .iter()
                    .find(|c| Some(c.id) == self.focus)
                    .map_or(placement::grid(&self.w.prefs).center(), |c| {
                        c.rect().center()
                    });
                self.jump = self
                    .w
                    .cards
                    .iter()
                    .filter_map(|c| {
                        let d = c.rect().center() - at;
                        let dot = d.dot(dir);
                        (dot > 0.).then_some((c.id, d.length_sq() / dot))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|c| c.0)
            }
            _ => return,
        }
        ctx.input_mut(|i| consume_shortcut(&mut i.events, &event));
    }
    fn modal(&self) -> bool {
        self.plugin_views.prompting() || self.other_modal()
    }
    fn other_modal(&self) -> bool {
        self.git_reviews.open()
            || self.shortcut_reference.is_some()
            || self.home_draft.is_some()
            || self.menus.palette
            || self.menus.anchor.is_some()
            || self.openani.prompting()
            || self.control.prompting()
            || self.material_prompting()
            || self.panel.open
            || self.panel.wizard.is_some()
            || self.link.is_some()
            || self.panel.clear_browser
            || self.panel.devices.busy()
            || self.panel.containers
            || self.region_edit.is_some()
            || self.launch.is_some()
            || self.close.is_some()
            || self.history.open
            || self.companion.open
            || self.duo.open
            || self.preview.active()
            || self.clock
            || self.panel.mascot.open
            || self.workshop.open
            || self.usage
            || self.card_menu.is_some()
            || self.quitting
    }
    fn board(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        let ctx = ui.ctx().clone();
        let view = ui.max_rect();
        let mut changed = false;
        if view.size() != self.last_size {
            if self.jump.is_none() && (self.home_active || self.w.home_only()) {
                self.jump = Some(HOME)
            } else if self.last_size != Vec2::ZERO {
                self.w.pan = (Vec2::from(self.w.pan) + (view.size() - self.last_size) * 0.5).into()
            }
            self.last_size = view.size();
        }
        if let Some(id) = self.jump.take() {
            if self.full != Some(id) {
                self.full = None;
            }
            let bounds = if id == HOME {
                self.focus = None;
                Some(
                    self.home_draft
                        .as_ref()
                        .map_or_else(|| placement::grid(&self.w.prefs), home::Draft::area),
                )
            } else if id == 0 {
                Some(self.all())
            } else {
                self.focus = Some(id);
                if let Some(i) = self.w.cards.iter().position(|c| c.id == id) {
                    let c = self.w.cards.remove(i);
                    let r = c.rect();
                    self.w.cards.push(c);
                    Some(r)
                } else {
                    None
                }
            };
            if let Some(r) = bounds {
                self.home_active = id == HOME;
                if self.home_active {
                    (self.w.zoom, self.w.pan) = placement::home(r, view.size(), ctx.zoom_factor())
                } else if id == 0 {
                    self.w.center(r, view.size())
                } else {
                    let preferred = (if self.w.cards.last().is_some_and(|c| c.kind == FILES) {
                        1_f32
                    } else {
                        0.92
                    }) / ctx.zoom_factor();
                    (self.w.zoom, self.w.pan) =
                        placement::focus(r, view.size(), preferred, &self.w.prefs);
                }
                changed = true
            }
        }
        let bg = ui.interact(view, Id::new("pan"), Sense::click_and_drag());
        let mut group_input = self.selection.busy();
        let mut navigating = false;
        let mut forced_hand = false;
        if self.full.is_some() || self.modal() || self.menu.is_some() {
            self.pan_drag = None;
            self.selection.cancel();
        }
        if self.full.is_none() && !self.modal() && self.menu.is_none() {
            let (pos, delta, zoom, mods) = ui.input(|i| {
                (
                    i.pointer.hover_pos(),
                    i.raw_scroll_delta,
                    i.zoom_delta(),
                    i.modifiers,
                )
            });
            let (nav, capture) = navigation_input(&self.w.prefs, mods);
            changed |= self.selection.input(ui, &mut self.w, &bg, nav, view);
            group_input |= self.selection.busy();
            navigating = nav || capture;
            forced_hand = nav && pos.is_some_and(|p| view.contains(p));
            let primary_pan = nav
                || bg.is_pointer_button_down_on()
                || bg.hovered()
                || bg.drag_stopped_by(PointerButton::Primary);
            let movement = ui.input(|i| {
                if !i.focused || group_input {
                    self.pan_drag = None;
                    return Vec2::ZERO;
                }
                let mut movement = Vec2::ZERO;
                // Keep press, motion and release in event order even on slow frames.
                for event in &i.events {
                    match *event {
                        Event::PointerButton {
                            pos,
                            button,
                            pressed: true,
                            ..
                        } if self.pan_drag.is_none()
                            && view.contains(pos)
                            && (button == PointerButton::Middle
                                || button == PointerButton::Primary && primary_pan) =>
                        {
                            self.pan_drag = Some((button, pos));
                        }
                        Event::PointerMoved(at) => {
                            if let Some((_, prior)) = &mut self.pan_drag {
                                movement += at - *prior;
                                *prior = at;
                            }
                        }
                        Event::PointerButton {
                            pos,
                            button,
                            pressed: false,
                            ..
                        } => {
                            if let Some((held, prior)) = self.pan_drag
                                && held == button
                            {
                                movement += pos - prior;
                                self.pan_drag = None;
                            }
                        }
                        Event::PointerGone => self.pan_drag = None,
                        _ => {}
                    }
                }
                if self
                    .pan_drag
                    .is_some_and(|(button, _)| !i.pointer.button_down(button))
                {
                    self.pan_drag = None;
                }
                movement
            });
            if movement != Vec2::ZERO {
                self.home_active = false;
                self.w.pan = (Vec2::from(self.w.pan) + movement).into();
                changed = true
            }
            if bg.hovered() {
                ctx.set_cursor_icon(CursorIcon::Grab);
                if !group_input
                    && self.pan_drag.is_none()
                    && self.w.prefs["edgePan"] == true
                    && ui.input(|i| i.focused && !i.pointer.any_down() && !i.pointer.any_released())
                    && let Some(at) = pos.filter(|p| view.contains(*p))
                {
                    let pan = placement::edge_pan(view, at, ctx.zoom_factor(), &self.w.prefs)
                        * ui.input(|i| i.stable_dt.min(0.05));
                    if pan != Vec2::ZERO {
                        self.home_active = false;
                        self.w.pan = (Vec2::from(self.w.pan) + pan).into();
                        changed = true;
                        ctx.request_repaint();
                    }
                }
            }
            if bg.clicked() && !group_input {
                self.focus = None
            }
            let radial = self.w.prefs["radialLauncherEnabled"] == true;
            if radial
                && (bg.hovered()
                    || bg.is_pointer_button_down_on()
                    || bg.drag_stopped_by(PointerButton::Secondary))
                && let Some(anchor) = ui.input(|i| {
                    i.events.iter().rev().find_map(|event| match event {
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Secondary,
                            pressed: true,
                            ..
                        } if view.contains(*pos) => Some(*pos),
                        _ => None,
                    })
                })
            {
                self.menus = launcher::Menus::radial(Some(anchor));
                self.menu = None
            } else if !radial && bg.secondary_clicked() {
                self.menu = bg.interact_pointer_pos();
                self.menus = Default::default();
            }
            if !group_input && let Some(at) = pos.filter(|p| view.contains(*p)) {
                let point = ((at - view.min - Vec2::from(self.w.pan)) / self.w.zoom).to_pos2();
                let on_card = self
                    .w
                    .cards
                    .iter()
                    .any(|c| Some(c.id) == self.focus && c.rect().contains(point))
                    || plugins::layers(&self.w.prefs).any(|(_, r)| r.contains(point))
                    || (self.w.prefs["homeLayout"].as_array().is_some_and(|layout| {
                        layout
                            .iter()
                            .any(|w| home::local_scroll(w, point, &self.w.prefs))
                    }) && !self.w.cards.iter().any(|c| c.rect().contains(point)));
                let prefs = &self.w.prefs;
                let invert = if prefs["invertCanvasWheel"] == true {
                    -1.
                } else {
                    1.
                };
                let speed = match prefs["zoomSensitivity"].as_str() {
                    Some("slow") => 0.55,
                    Some("fast") => 1.6,
                    _ => 1.,
                };
                if (zoom != 1. && (!on_card || navigating))
                    || (prefs["useScrollWheelToZoom"] == true
                        && (!on_card || navigating)
                        && delta.y != 0.)
                {
                    let scale = if zoom != 1. {
                        zoom
                    } else {
                        (delta.y / 320.).exp()
                    };
                    self.home_active = false;
                    self.w.zoom_at(at - view.min, scale.powf(speed * invert));
                    changed = true
                } else if !mods.command && (!on_card || navigating) && delta != Vec2::ZERO {
                    self.home_active = false;
                    self.w.pan = (Vec2::from(self.w.pan) + delta * invert).into();
                    changed = true
                }
            }
        }
        let z = self.w.zoom;
        let offset = view.min + Vec2::from(self.w.pan);
        let pause = skin::motion_paused(ui);
        if self.full.is_some() {
            self.skin.wallpaper.release();
        }
        #[cfg(target_os = "macos")]
        let native_webm = crate::video::webm::draw(
            &mut self.skin.webm,
            ui,
            frame,
            view,
            &self.w.prefs,
            self.full.is_some(),
            pause,
        );
        #[cfg(not(target_os = "macos"))]
        let native_webm = false;
        if self.full.is_none() {
            if native_webm {
                self.skin.wallpaper.release();
            } else if self.w.prefs["canvasBackground"]
                .as_str()
                .is_some_and(|v| v.starts_with("rust-art:"))
                && let Some(art) = &mut self.art[0]
            {
                self.skin.wallpaper.release();
                art.draw(
                    ui.painter(),
                    view,
                    pause || self.w.prefs["canvasBackgroundPaused"] == true,
                    1.,
                    None,
                )
            } else if self.w.prefs["canvasBackground"] != "none" {
                self.skin.wallpaper.draw(
                    ui.painter(),
                    view,
                    pause || self.w.prefs["canvasBackgroundPaused"] == true,
                    &self.w.prefs,
                    None,
                );
            } else {
                self.skin.wallpaper.release();
                appearance::canvas(ui.painter(), view, &self.w.prefs)
            }
            if self.home_draft.is_some() {
                self.edit_home(ui, frame, offset, z);
                return;
            }
            // egui keeps an existing tooltip open while the pointer stays over its owner.
            let mut backdrop;
            let tiles = if self.modal() || self.menu.is_some() {
                backdrop = ui.new_child(UiBuilder::new().max_rect(view).disabled());
                backdrop.set_opacity(ui.opacity());
                &mut backdrop
            } else {
                &mut *ui
            };
            changed |= self.regions(tiles, offset, z);
            self.home(tiles, offset, z, frame);
        }
        let mut coast_visible = false;
        let mut raise = None;
        let mut hide_browser = None;
        let mut close_card = None;
        if navigating {
            ui.input_mut(|i| i.raw_scroll_delta = Vec2::ZERO)
        }
        let block = group_input
            || self.modal()
            || self.menu.is_some()
            || self.pan_drag.is_some()
            || self.find.is_some()
            || ctx.wants_keyboard_input();
        let prefs = &self.w.prefs;
        let mut open_file = None;
        let mut terminal_file = None;
        let colors = controls::palette(&self.w.prefs);
        let mut over = false;
        let mut restart = None;
        let mut snap = None;
        for c in &mut self.w.cards {
            let full = self.full == Some(c.id);
            if self.full.is_some() && !full {
                c.motion = None;
                c.browser.hide();
                c.files.hide();
                if let Some(m) = &mut c.material {
                    m.hide();
                }
                continue;
            }
            let z = if full { 1. } else { z };
            let rect = if full {
                view
            } else {
                let rendered = self.selection.preview(&ctx, c.id, c.rect());
                Rect::from_min_size(offset + rendered.min.to_vec2() * z, rendered.size() * z)
            };
            if !rect.intersects(view) {
                c.motion = None;
                c.browser.hide();
                c.files.hide();
                if let Some(m) = &mut c.material {
                    m.hide();
                }
                continue;
            }
            let p = ui.painter().with_clip_rect(rect.intersect(view));
            let id = Id::new(("card", c.id));
            let compact = !full && z < 0.5 && c.kind != NOTE;
            let terminal = border::terminal(c);
            fonts::ensure(&ctx, c.name.chars());
            if c.kind == NOTE && !c.note_checked {
                fonts::ensure(&ctx, c.note.chars());
                c.note_checked = true;
            }
            let selected_skin = if terminal {
                prefs["terminalBorderSkin"].as_str().unwrap_or("classic")
            } else {
                ""
            };
            let frame_skin = border::custom::fallback(selected_skin);
            let detail = prefs["terminalSkinDetail"].as_str().unwrap_or("detailed");
            let pixel = if compact && !terminal {
                None
            } else {
                border::layout(
                    frame_skin,
                    detail,
                    full || c.options.orchestrator || c.master_detail,
                )
            };
            let pixel = pixel.as_deref();
            let surface = pixel.map_or(rect, |layout| layout.surface(rect));
            let files = c.kind == FILES && c.material.is_none();
            let header = Rect::from_min_size(
                surface.min,
                vec2(
                    surface.width(),
                    if full {
                        0.
                    } else if pixel.is_some() {
                        26. * z
                    } else if c.kind == NOTE {
                        notes::HEADER * z
                    } else if c.kind == FILES {
                        54. * z
                    } else {
                        HEADER * z
                    },
                ),
            );
            let custom = if border::custom::valid(selected_skin) {
                border::custom::frame(
                    &ctx,
                    selected_skin,
                    z,
                    self.focus == Some(c.id) || self.selection.selected(c.id),
                    ui.rect_contains_pointer(rect),
                    matches!(crate::control::state(c), "needs_approval" | "failed"),
                )
            } else {
                None
            };
            let header = custom.as_ref().map_or(header, |f| f.header_bounds(header));
            let mut drag = header;
            drag.max.x -= if pixel.is_some() {
                0.
            } else if c.kind == NOTE {
                42. * z
            } else if c.kind == BROWSER {
                51. * z
            } else if files {
                82. * z
            } else {
                160. * z
            };
            if terminal && !full && ui.rect_contains_pointer(header) {
                ctx.set_cursor_icon(CursorIcon::Move);
            }
            let title = ui.interact(drag, id.with("drag"), Sense::click_and_drag());
            let r = if let Some(style) = &custom {
                workspace::body(style.content(surface, header), 0., z, prefs)
            } else if terminal {
                let body = if full || pixel.is_some() {
                    surface
                } else {
                    surface.shrink(z)
                };
                workspace::body(body, header.height(), z, prefs)
            } else {
                Rect::from_min_max(
                    surface.min + vec2(1., header.height()),
                    surface.max - vec2(2., 4.) * z,
                )
            };
            let resp = ui.interact(
                if compact && terminal {
                    surface.with_min_y(header.bottom())
                } else {
                    r
                },
                id.with("body"),
                if compact {
                    Sense::click()
                } else if matches!(c.kind, NOTE | FILES) {
                    Sense::hover()
                } else {
                    Sense::click_and_drag()
                },
            );
            if !full && (c.kind == NOTE || c.material.is_some()) && title.secondary_clicked() {
                self.menu = title.interact_pointer_pos();
                self.menus = launcher::Menus::default();
                self.menus.card = Some(c.id);
            }
            if !full && !matches!(c.kind, NOTE | BROWSER | FILES) {
                let l = usize::from(prefs["locale"] == "en");
                title.context_menu(|ui| {
                    if ui.button(["Переименовать", "Rename"][l]).clicked() {
                        self.card_menu = Some(card_menu::CardMenu::rename(c));
                        ui.close();
                    }
                    if ui
                        .button(["Поиск в терминале", "Search terminal"][l])
                        .clicked()
                    {
                        self.find = Some(c.id);
                        ui.close();
                    }
                    if controls::check(
                        ui,
                        &mut c.restart.skip,
                        crate::settings::text("cardSkipRestore", l),
                        colors.accent,
                    ) {
                        changed = true;
                    }
                    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                    plugins::cards::menu(ui, &self.w.plugins, c);
                    if ui.button(["Закрыть", "Close"][l]).clicked() {
                        close_card = Some(c.id);
                        ui.close();
                    }
                });
            }
            if prefs["hoverFocus"] == true && resp.hovered() && !block {
                over = true;
                if self.hover.is_none_or(|v| v.0 != c.id) {
                    self.hover = Some((c.id, Instant::now()))
                }
                let delay = Duration::from_millis(match prefs["hoverFocusSpeed"].as_str() {
                    Some("slow") => 500,
                    Some("fast") => 80,
                    _ => 250,
                });
                let spent = self.hover.unwrap().1.elapsed();
                if spent >= delay {
                    self.focus = Some(c.id)
                } else {
                    ctx.request_repaint_after(delay - spent)
                }
            }
            if title.clicked()
                || title.dragged()
                || resp.clicked()
                || resp.dragged()
                || (!block
                    && matches!(c.kind, NOTE | FILES | BROWSER)
                    && ui.input(|i| {
                        i.pointer.any_pressed()
                            && i.pointer.interact_pos().is_some_and(|pos| r.contains(pos))
                    }))
            {
                self.focus = Some(c.id);
                raise = Some(c.id)
            }
            if !full
                && (title.double_clicked()
                    || (prefs["focusActivation"] == "double" && resp.double_clicked())
                    || (prefs["focusActivation"] == "single" && resp.clicked()))
            {
                self.jump = Some(c.id)
            }
            if !full
                && !group_input
                && self.pan_drag.is_none()
                && !forced_hand
                && let Some(mut delta) = resize::drag_delta(&title)
            {
                if title.dragged()
                    && prefs["edgePan"] == true
                    && let Some(pos) = ctx.pointer_hover_pos()
                {
                    let pan = placement::edge_pan(view, pos, ctx.zoom_factor(), prefs)
                        * ctx.input(|i| i.stable_dt.min(0.05));
                    if pan != Vec2::ZERO {
                        self.w.pan = (Vec2::from(self.w.pan) + pan).into();
                        delta -= pan;
                        ctx.request_repaint()
                    }
                }
                c.xy = (Vec2::from(c.xy) + delta / z).into();
                changed = true
            }
            if !full
                && !group_input
                && title.drag_stopped()
                && !forced_hand
                && prefs["snapToGrid"] == true
            {
                snap = Some(c.id);
                changed = true
            }
            let selected = self.focus == Some(c.id);
            let shadow = easing::state(&ctx, id.with("shadow"), !full, 0.15, easing::ease);
            let ring = easing::state(
                &ctx,
                id.with("focus-ring"),
                (selected || self.selection.selected(c.id)) && !full,
                0.15,
                easing::ease,
            );
            let radius = if full {
                0.
            } else if c.kind == NOTE {
                14. * z
            } else if c.kind == BROWSER {
                5.
            } else {
                (border::radius(frame_skin) * z).round()
            };
            let corners = if full {
                CornerRadius::ZERO
            } else {
                custom
                    .as_ref()
                    .map_or_else(|| CornerRadius::same(radius as u8), |style| style.corners())
            };
            if shadow > 0. && pixel.is_none() && custom.as_ref().is_none_or(|s| !s.shadow()) {
                let dark = matches!(prefs["appSkin"].as_str(), Some("midnight" | "graphite"));
                let classic = terminal && frame_skin == "classic";
                let tint = if classic && (dark || prefs["palette"] == "night") {
                    Color32::from_black_alpha(122)
                } else if classic {
                    Color32::from_rgba_unmultiplied(25, 25, 35, 87)
                } else if dark {
                    Color32::from_rgba_unmultiplied(4, 7, 12, 128)
                } else {
                    Color32::from_rgba_unmultiplied(3, 5, 8, 60)
                };
                let (dy, blur) = if classic { (30., 70.) } else { (6., 22.) };
                ui.painter().add(
                    epaint::Shadow {
                        offset: [0, (dy * z * shadow).round() as i8],
                        blur: (blur * z * shadow).round() as u8,
                        spread: 0,
                        color: tint.gamma_multiply(shadow),
                    }
                    .as_shape(rect, corners),
                );
            }
            if ring > 0.
                && pixel.is_none()
                && custom.as_ref().is_none_or(|s| !s.outline())
                && (!files || self.selection.selected(c.id))
            {
                ui.painter().rect_stroke(
                    rect,
                    corners,
                    (3. * z * ring, colors.accent.gamma_multiply(ring)),
                    StrokeKind::Outside,
                );
            }
            let transparency_group = match c.kind {
                NOTE => "note",
                FILES if c.material.is_some() => "material",
                FILES => "files",
                BROWSER => "browser",
                _ => "terminal",
            };
            if frame_skin == "sakura" {
                let inset = Rect::from_min_max(
                    rect.min + rect.size() * vec2(0.03, 0.06),
                    rect.max - rect.size() * 0.03,
                );
                p.rect_filled(inset, 0., controls::rgb(0x0a0a0d));
            }
            if let Some(layout) = pixel {
                let phase = match card_summary::state(c) {
                    "working" => 1,
                    "done" | "failed" => 2,
                    _ => 0,
                };
                #[cfg(feature = "visual-tests")]
                let phase = ctx
                    .data(|d| d.get_temp::<usize>(Id::new("border-check-phase")))
                    .unwrap_or(phase);
                self.skin.frames.draw(
                    &p,
                    rect,
                    c.id,
                    layout,
                    phase,
                    prefs["terminalSkinAnimationEnabled"] == false || pause,
                );
            }
            if c.kind == NOTE {
                let (edited, closed) = notes::show(ui, c, rect, header, z, id, prefs);
                changed |= edited;
                if closed {
                    self.close = Some(c.id)
                }
                if !group_input && !forced_hand && self.pan_drag.is_none() {
                    changed |= resize::handle(ui, c, rect, z);
                }
                continue;
            }
            let fill = if files {
                colors.base
            } else if terminal && frame_skin == "classic" && prefs["palette"] == "night" {
                controls::rgb(0x171a24)
            } else if terminal {
                border::surface_color(frame_skin, prefs["appSkin"].as_str().unwrap_or(""))
            } else {
                BASE
            };
            let background = controls::background(prefs, transparency_group, fill);
            if let Some(style) = &custom {
                style.background(ui.painter(), surface, header, background);
            } else {
                p.rect_filled(
                    surface,
                    if pixel.is_some() { 0. } else { radius },
                    background,
                );
            }
            if let Some(layout) = pixel {
                let accent = border::accent(frame_skin);
                if !full {
                    p.rect_filled(header, 0., Color32::from_rgba_unmultiplied(6, 6, 10, 205));
                    let icon = header.left_center() + vec2(12. * z, 0.);
                    if c.kind == 0 {
                        glyph(&p, icon, "terminal", 16. * z, WHITE);
                    } else {
                        self.skin.provider(&p, c.kind, icon, 17. * z);
                    }
                    let pen = p.with_clip_rect(header.intersect(p.clip_rect()));
                    pen.text(
                        icon + vec2(16. * z, 0.),
                        Align2::LEFT_CENTER,
                        &c.name,
                        fonts::strong(12. * z),
                        WHITE,
                    );
                }
                if let Some(n) = layout.buttons(
                    ui,
                    rect,
                    id,
                    accent,
                    full,
                    usize::from(prefs["locale"] == "en"),
                ) {
                    self.focus = Some(c.id);
                    match n {
                        0 => close_card = Some(c.id),
                        1 => self.full = (!full).then_some(c.id),
                        2 => card_menu::CardMenu::toggle(&mut self.card_menu, c.id),
                        _ => self.find = Some(c.id),
                    }
                }
            } else if !full && let Some(m) = &mut c.material {
                if !compact
                    && m.header(
                        ui,
                        header,
                        id,
                        &c.name,
                        (z, colors, usize::from(prefs["locale"] == "en")),
                    )
                {
                    self.close = Some(c.id);
                }
            } else if !full && files {
                if c.files.header(
                    ui,
                    header,
                    z,
                    id,
                    colors,
                    usize::from(prefs["locale"] == "en"),
                ) {
                    self.close = Some(c.id)
                }
            } else if !full {
                let base = if terminal && prefs["appSkin"] == "midnight" {
                    controls::rgb(0x121a2c)
                } else if terminal && frame_skin == "classic" {
                    colors.soft
                } else if terminal && frame_skin == "minimal" {
                    controls::rgb(0x292d33)
                } else {
                    Color32::from_rgb(41, 44, 52)
                };
                let cap = controls::background(prefs, transparency_group, base);
                if let Some(style) = &custom {
                    style.header(&p, header, cap);
                } else {
                    border::header(
                        &p,
                        header,
                        frame_skin,
                        z,
                        cap,
                        CornerRadius {
                            nw: radius as u8,
                            ne: radius as u8,
                            ..Default::default()
                        },
                        prefs["terminalSkinAnimationEnabled"] != false,
                    );
                }
                let center = header.left_center() + vec2(if terminal { 30. } else { 34. } * z, 0.);
                if c.kind != 0 && !matches!(c.kind, NOTE | FILES | BROWSER) {
                    self.skin.provider(&p, c.kind, center, 30. * z)
                } else {
                    glyph(
                        &p,
                        center,
                        if c.kind == BROWSER {
                            "globe"
                        } else if let Some(m) = &c.material {
                            m.icon()
                        } else if c.kind == FILES {
                            "folder"
                        } else {
                            "terminal"
                        },
                        25. * z,
                        custom.as_ref().map_or(WHITE, |s| s.foreground()),
                    )
                }
                if c.kind == BROWSER
                    && prefs["browserShowAgentPresence"] == true
                    && self
                        .control
                        .browser_event
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(8))
                {
                    p.text(
                        drag.right_center() - vec2(3., 0.),
                        Align2::RIGHT_CENTER,
                        ["MCP · АГЕНТ", "MCP · AGENT"][usize::from(prefs["locale"] == "en")],
                        fonts::code(12. * z),
                        ACCENT,
                    );
                    drag.max.x -= 94. * z;
                    ctx.request_repaint_after(Duration::from_secs(1));
                }
                let title = card_summary::title(c);
                if c.kind != 0
                    && !matches!(c.kind, NOTE | FILES | BROWSER)
                    && drag.width() > 335. * z
                {
                    let l = usize::from(prefs["locale"] == "en");
                    if c.options.orchestrator
                        && c.session.as_ref().is_some_and(|s| {
                            !s.closed()
                                && s.bridge.as_ref().is_some_and(|b| b.allows("spawn_agent"))
                        })
                        && drag.width() > 410. * z
                    {
                        let badge = Rect::from_center_size(
                            drag.right_center() - vec2(52. * z, 0.),
                            vec2(104. * z, 17. * z),
                        );
                        p.rect_filled(badge, 4., Color32::from_white_alpha(40));
                        p.text(
                            badge.center(),
                            Align2::CENTER_CENTER,
                            settings::text("roleOrchestrator", l).to_uppercase(),
                            fonts::code(10. * z),
                            WHITE,
                        );
                        drag.max.x -= 113. * z
                    }
                    if !matches!(c.options.profile.as_str(), "" | "normal")
                        && drag.width() > 382. * z
                    {
                        let mode = launch_dialog::mode(&c.options.profile, l);
                        let badge = Rect::from_center_size(
                            drag.right_center() - vec2(46. * z, 0.),
                            vec2(92. * z, 17. * z),
                        );
                        p.rect_filled(badge, 4., Color32::from_white_alpha(40));
                        p.text(
                            badge.center(),
                            Align2::CENTER_CENTER,
                            mode,
                            fonts::fit(&ctx, mode, 11. * z, badge.width() - 6. * z),
                            WHITE,
                        );
                        drag.max.x = badge.left() - 7. * z;
                    }
                    if c.session.is_some() || c.target.is_some() {
                        let label = settings::text(
                            if c.target.is_some() {
                                "isolationEnvironment"
                            } else if c.session.as_ref().is_some_and(|s| s.isolation.is_some()) {
                                "isolationOn"
                            } else {
                                "isolationOff"
                            },
                            l,
                        )
                        .to_uppercase();
                        let warning = Rect::from_center_size(
                            drag.right_center() - vec2(55. * z, 0.),
                            vec2(102. * z, 16. * z),
                        );
                        p.rect_filled(warning, 4., Color32::from_rgb(116, 90, 58));
                        p.text(
                            warning.center(),
                            Align2::CENTER_CENTER,
                            label,
                            fonts::code(10. * z),
                            WHITE,
                        );
                        drag.max.x = warning.left() - 8. * z;
                    }
                }
                if c.kind == BROWSER {
                    let l = usize::from(prefs["locale"] == "en");
                    let clipped = p.with_clip_rect(drag.intersect(view));
                    clipped.text(
                        center + vec2(25. * z, -8. * z),
                        Align2::LEFT_CENTER,
                        ["Браузер", "Browser"][l],
                        fonts::strong(14. * z),
                        WHITE,
                    );
                    clipped.text(
                        center + vec2(25. * z, 10. * z),
                        Align2::LEFT_CENTER,
                        c.browser.title(l),
                        FontId::proportional(11. * z),
                        Color32::from_white_alpha(175),
                    );
                } else if !matches!(self.card_menu, Some(card_menu::CardMenu::Rename { card, .. }) if card == c.id)
                {
                    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                    if border::terminal(c) {
                        plugins::cards::badges(ui, &self.w.plugins, c.id, &mut drag, z);
                    }
                    let at = center.x + if terminal { 23. } else { 27. } * z;
                    if let Some(style) = &custom {
                        style.heading(&p, drag.with_min_x(at), &title);
                    } else {
                        card_summary::heading(
                            &p,
                            drag.with_min_x(at),
                            &title,
                            if terminal { 12. / 14. * z } else { z },
                        );
                    }
                }
                for (n, shape) in ["close", "fit", "adjust", "find"].iter().enumerate() {
                    if n == 0 && c.kind == BROWSER {
                        let at = header.right_center() - vec2(27. * z, 0.);
                        let button = Rect::from_center_size(at, Vec2::splat(29. * z));
                        let res = ui
                            .interact(button, id.with("hide-browser"), Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(settings::text(
                                "hideBrowser",
                                usize::from(prefs["locale"] == "en"),
                            ));
                        p.rect_filled(
                            button,
                            (7. * z) as u8,
                            if res.hovered() {
                                Color32::from_rgb(189, 64, 67)
                            } else {
                                Color32::from_white_alpha(16)
                            },
                        );
                        glyph(&p, at, "close", 16. * z, Color32::LIGHT_GRAY);
                        if res.clicked() {
                            hide_browser = Some(c.id)
                        }
                        break;
                    }
                    if n == 3 && (compact || c.session.is_none()) {
                        continue;
                    }
                    let (edge, step, side) = if terminal {
                        (26., 33., 28.)
                    } else {
                        (27., 36., 31.)
                    };
                    let at = header.right_center() - vec2((edge + step * n as f32) * z, 0.);
                    let button = Rect::from_center_size(at, Vec2::splat(side * z));
                    let res = ui
                        .interact(button, id.with(n), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(settings::text(
                            ["close", "enterFullscreen", "cardOptions", "terminalSearch"][n],
                            usize::from(prefs["locale"] == "en"),
                        ));
                    let tint = if let Some(style) = &custom {
                        style.button(&p, button, res.hovered(), res.has_focus())
                    } else {
                        let hot = easing::hover(&res, 0.15);
                        let hover = if terminal && n == 0 {
                            controls::rgb(0xe3615e)
                        } else {
                            Color32::from_white_alpha(38)
                        };
                        p.rect_filled(
                            button,
                            7.,
                            Color32::from_white_alpha(16).lerp_to_gamma(hover, hot),
                        );
                        Color32::LIGHT_GRAY.lerp_to_gamma(WHITE, hot)
                    };
                    glyph(&p, at, shape, 17. * z, tint);
                    if res.clicked() {
                        self.focus = Some(c.id);
                        match n {
                            0 => close_card = Some(c.id),
                            1 => self.full = Some(c.id),
                            2 => card_menu::CardMenu::toggle(&mut self.card_menu, c.id),
                            _ => self.find = Some(c.id),
                        }
                    }
                }
            }
            if !full && !group_input && !forced_hand && self.pan_drag.is_none() {
                changed |= resize::handle(ui, c, rect, z);
            }
            if compact && !terminal {
                c.motion = None;
                c.browser.hide();
                c.files.hide();
                card_summary::other(
                    &p,
                    c,
                    surface.with_min_y(header.bottom()),
                    z,
                    usize::from(prefs["locale"] == "en"),
                    colors,
                );
                resp.on_hover_cursor(if prefs["focusActivation"] == "off" {
                    CursorIcon::PointingHand
                } else {
                    CursorIcon::ZoomIn
                });
                continue;
            }
            let bottom = if pixel.is_some() {
                CornerRadius::ZERO
            } else {
                CornerRadius {
                    sw: corners.sw,
                    se: corners.se,
                    ..Default::default()
                }
            };
            if compact && terminal {
                c.motion = None;
                if self.find == Some(c.id) {
                    self.find = None;
                }
                let name = card_summary::title(c);
                let summary = if pixel.is_some() {
                    surface
                } else {
                    surface.with_min_y(header.bottom())
                };
                if resp.hovered() {
                    p.rect_filled(summary, bottom, Color32::from_rgb(36, 41, 54));
                }
                let status = card_summary::state(c);
                if status == "working"
                    && c.session
                        .as_ref()
                        .is_some_and(|s| s.signals.phase().is_none())
                {
                    ctx.request_repaint_after(Duration::from_secs(3));
                }
                let cursor = if prefs["focusActivation"] == "off" {
                    CursorIcon::PointingHand
                } else {
                    CursorIcon::ZoomIn
                };
                let res = resp.on_hover_cursor(cursor).on_hover_text(name.as_ref());
                res.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Button, res.enabled(), name.as_ref())
                });
                card_summary::draw(
                    &p,
                    &mut self.skin,
                    (c.kind, status),
                    summary,
                    z,
                    usize::from(prefs["locale"] == "en"),
                    &name,
                );
            } else if matches!(c.kind, FILES | BROWSER) {
                ui.scope_builder(UiBuilder::new().max_rect(r).id_salt(id), |ui| {
                    ui.set_clip_rect(r.intersect(view));
                    if c.kind == BROWSER {
                        changed |= c.browser.show(
                            ui,
                            frame,
                            selected && !block && self.find.is_none() && !self.field_menu.active(),
                            usize::from(prefs["locale"] == "en"),
                            z,
                        );
                        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                        if let Some(event) = c.browser.dialog_result.take()
                            && let Some(root) = self.path.parent()
                        {
                            self.control.human_dialog(ui.ctx(), root, event);
                        }
                    } else if c.kind == FILES {
                        if let Some(m) = &mut c.material {
                            changed |= m.show(
                                ui,
                                frame,
                                &self.path,
                                selected && !block,
                                (z, colors, usize::from(prefs["locale"] == "en")),
                            )
                        } else {
                            let old = c.dir.clone();
                            if let Some(path) = c.files.show_in_frame(
                                ui,
                                &mut c.dir,
                                z,
                                colors,
                                usize::from(prefs["locale"] == "en"),
                                (selected && !block).then_some(frame),
                            ) {
                                open_file = Some(path)
                            }
                            changed |= c.files.take_view_change() || c.dir != old;
                        }
                    }
                });
            } else {
                let backdrop = crate::background::for_card(prefs, c.id);
                if backdrop["terminalBackground"] != "none" {
                    let synced = prefs["terminalBackgroundSynchronized"] == true
                        && prefs["terminalBackground"] == backdrop["terminalBackground"];
                    let motion = if synced {
                        c.motion = None;
                        coast_visible = true;
                        &mut self.skin.coast
                    } else {
                        c.motion
                            .get_or_insert_with(|| Box::new(skin::Motion::new(&[])))
                            .as_mut()
                    };
                    motion.draw(
                        &p,
                        Rect::from_min_max(header.left_bottom(), surface.max),
                        pause
                            || backdrop["terminalBackgroundPaused"] == true
                            || (!selected && prefs["terminalBackgroundPauseInactive"] == true)
                            || (backdrop["terminalBackgroundPauseOnOutput"] == true
                                && c.session.as_ref().is_some_and(|s| s.busy())),
                        backdrop,
                        Some((frame, &mut self.filter, selected, bottom)),
                    );
                } else {
                    c.motion = None;
                }
                if let Some(s) = &c.session
                    && let Some(link) = screen::draw(
                        ui,
                        s,
                        (self.w.font, z),
                        selected && !block && !s.closed(),
                        &resp,
                        (
                            prefs,
                            backdrop,
                            c.kind == 1,
                            custom.as_ref().map(|_| background),
                        ),
                        (self.find == Some(c.id)).then_some(&mut self.search),
                    )
                    && !block
                {
                    match link {
                        session::links::Target::Url(_) => self.link = Some(link),
                        session::links::Target::File(reference)
                            if c.target.is_none()
                                && s.isolation.is_none()
                                && c.options.environment.is_none()
                                && c.options.plugins.is_empty()
                                && !self.duo.live()
                                && !self.companion.live() =>
                        {
                            if let Some((path, inside)) =
                                session::links::resolve(&reference, &c.dir)
                            {
                                if inside {
                                    terminal_file = Some(path);
                                } else {
                                    self.link = Some(session::links::Target::File(path));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if c.session
                    .as_ref()
                    .is_some_and(|s| s.queued.is_some() && !s.closed())
                    && !block
                {
                    let at = Rect::from_min_size(r.right_top() + vec2(-182., 4.), vec2(140., 29.));
                    let go = ui
                        .put(
                            at,
                            Button::new(if prefs["locale"] == "en" {
                                "Send first task"
                            } else {
                                "Передать задание"
                            }),
                        )
                        .on_hover_text(
                            c.session
                                .as_ref()
                                .and_then(|s| s.queued.as_deref())
                                .unwrap_or(""),
                        )
                        .clicked();
                    let cancel = ui
                        .put(
                            Rect::from_min_size(at.right_top() + vec2(3., 0.), vec2(29., 29.)),
                            Button::new("×"),
                        )
                        .clicked();
                    if let Some(s) = &mut c.session {
                        if cancel {
                            s.queued = None
                        } else if go && let Err(e) = control::deliver_queued(c, true) {
                            self.error = e
                        }
                    }
                }
                if c.preparing.is_some() || self.reopen.iter().any(|&(id, _)| id == c.id) {
                    ui.put(
                        Rect::from_center_size(r.center(), Vec2::splat(24.)),
                        Spinner::new().color(colors.accent),
                    );
                    p.text(
                        r.center() + vec2(0., 29.),
                        Align2::CENTER_CENTER,
                        if matches!(
                            c.preparing.as_deref(),
                            Some(workspace::Starting::Container(_))
                        ) {
                            ["Запуск контейнера…", "Starting container…"]
                                [usize::from(prefs["locale"] == "en")]
                        } else {
                            ["Подготовка запуска…", "Preparing launch…"]
                                [usize::from(prefs["locale"] == "en")]
                        },
                        fonts::strong(14.),
                        colors.fg,
                    );
                } else if c.session.as_ref().is_none_or(|s| s.closed()) {
                    let l = usize::from(prefs["locale"] == "en");
                    let has_conversation = c.kind != 0 && c.target.is_none()
                        || c.local_terminal() && c.restart.nested_codex.is_some();
                    let restart_label = ["Перезапустить", "Restart"][l];
                    let text_width = p
                        .layout_no_wrap(
                            restart_label.into(),
                            TextStyle::Button.resolve(ui.style()),
                            WHITE,
                        )
                        .size()
                        .x;
                    let width =
                        (text_width.ceil() + 2. * ui.spacing().button_padding.x + 2.).max(122.);
                    let icons = (if has_conversation {
                        width * 2. + 8.
                    } else {
                        width
                    }) > r.width();
                    let mut height = 34.;
                    let error = (!c.error.is_empty()).then(|| {
                        let font = fonts::strong(13.);
                        let row = ui.fonts(|f| f.row_height(&font));
                        height = (r.height() - 6. - 2. * row).clamp(22., 34.);
                        let mut job = text::LayoutJob::simple(
                            c.error.clone(),
                            font,
                            Color32::LIGHT_RED,
                            r.width().max(1.),
                        );
                        job.halign = Align::Center;
                        job.wrap.max_rows = ((r.height() - height - 6.) / row).max(1.) as usize;
                        p.layout_job(job)
                    });
                    let width = if icons { height } else { width };
                    let center =
                        r.center() - vec2(0., error.as_ref().map_or(0., |g| g.size().y * 0.5 + 3.));
                    let shift = vec2(
                        if has_conversation {
                            width * 0.5 + 4.
                        } else {
                            0.
                        },
                        0.,
                    );
                    let mut action = |at, label, icon| {
                        let rect = Rect::from_center_size(at, vec2(width, height));
                        let res = if icons {
                            ui.put(rect, skin::glyph_button(icon, label, height))
                        } else {
                            ui.put(rect, Button::new(label))
                        };
                        res.on_hover_cursor(CursorIcon::PointingHand).clicked()
                    };
                    if action(center - shift, restart_label, "rotate-cw") {
                        restart = Some((c.id, false));
                        self.focus = Some(c.id);
                    }
                    if has_conversation
                        && action(center + shift, ["Продолжить", "Continue"][l], "arrow-right")
                    {
                        restart = Some((c.id, true));
                        self.focus = Some(c.id);
                    }
                    if let Some(message) = error {
                        let at = center + vec2(0., height * 0.5 + 6.);
                        if message.elided {
                            ui.interact(
                                message.rect.translate(at.to_vec2()),
                                id.with("restart-error"),
                                Sense::hover(),
                            )
                            .on_hover_text(&c.error);
                        }
                        p.galley(at, message, Color32::LIGHT_RED);
                    }
                }
            }
            if self.find == Some(c.id)
                && let Some(session) = c.session.as_ref()
                && !self.search.show(
                    ui,
                    c.id,
                    session,
                    prefs,
                    // The hidden non-pixel header still offsets search below the F11 control.
                    surface.with_min_y(if full && pixel.is_none() {
                        surface.top() + HEADER * z
                    } else {
                        header.bottom()
                    }),
                    z,
                )
            {
                self.find = None;
            }
            if full && pixel.is_none() {
                let button =
                    Rect::from_min_size(rect.right_top() + vec2(-52., 16.), Vec2::splat(36.));
                let res = ui.interact(button, id.with("restore"), Sense::click());
                p.rect_filled(
                    button,
                    8.,
                    Color32::from_black_alpha((153.+51.*easing::hover(&res,0.2)).round()as u8),
                );
                glyph(
                    &p,
                    button.center(),
                    "close",
                    18.,
                    if res.hovered() {
                        WHITE
                    } else {
                        Color32::from_white_alpha(204)
                    },
                );
                if res
                    .on_hover_text(if prefs["locale"] == "en" {
                        "Exit fullscreen"
                    } else {
                        "Свернуть из полноэкранного режима"
                    })
                    .clicked()
                {
                    self.full = None;
                }
            } else if let Some(style) = &custom {
                style.edge(ui.painter(), rect);
            } else if pixel.is_none() {
                p.rect_stroke(
                    rect,
                    radius,
                    if files {
                        Stroke::new(1_f32, Color32::from_white_alpha(30))
                    } else {
                        border::edge(frame_skin, z)
                    },
                    StrokeKind::Inside,
                );
            }
        }
        self.skin.frames.finish(&ctx);
        if let Some(id) = snap {
            sorting::snap_card(&mut self.w, id);
        }
        if let Some((id, resume)) = restart {
            self.restart_card(id, resume, &ctx);
        }
        if let Some(path) = open_file {
            self.add_materials(&ctx, vec![path], None)
        }
        if let Some(path) = terminal_file {
            self.open_terminal_file(&ctx, path);
        }
        if !coast_visible {
            self.skin.coast.release()
        }
        if !over {
            self.hover = None
        }
        if let Some(id) = close_card {
            self.request_card_close(&ctx, id);
        }
        if let Some(id) = hide_browser {
            self.w.hide_browser(id);
            self.focus = None;
            self.full = None;
            changed = true;
        }
        if let Some(id) = raise
            && let Some(i) = self.w.cards.iter().position(|c| c.id == id)
            && i + 1 < self.w.cards.len()
        {
            let c = self.w.cards.remove(i);
            self.w.cards.push(c);
            changed = true
        }
        if self.full.is_none() {
            changed |= self.plugin_cards(ui, offset, z);
            for (i, m) in self.w.mascots.iter_mut().enumerate() {
                changed |= m.show(ui, offset, z, i, &self.selection, &self.w.prefs)
            }
            self.selection.draw(ui.painter(), colors.accent);
            self.overlays(ui, view, Rect::NOTHING)
        }
        if self.pan_drag.is_some() {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        } else if forced_hand {
            ctx.set_cursor_icon(CursorIcon::Grab);
        }
        if changed {
            self.changed(&ctx)
        }
    }
    fn dialogs(&mut self, ctx: &Context, frame: &eframe::Frame) {
        if !self.panel.open {
            self.panel.entered = false;
        }
        let l = usize::from(self.w.prefs["locale"] == "en");
        if let Some(session::links::Target::File(path)) = self.link.clone() {
            let m = Modal::new("open-file".into()).show(ctx, |ui| {
                ui.set_width(460.);
                ui.heading(
                    [
                        "Открыть файл за пределами проекта терминала?",
                        "Open a file outside this terminal’s project?",
                    ][l],
                );
                ui.label(path.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button(["Отмена", "Cancel"][l]).clicked() {
                        self.link = None;
                    }
                    if ui.button(["Открыть файл", "Open file"][l]).clicked() {
                        self.link = None;
                        self.open_terminal_file(ctx, path);
                    }
                });
            });
            if m.should_close() {
                self.link = None;
            }
        }
        self.terminal_url(ctx, l);
        if self.history.show(ctx, &self.w, &self.panel.detected) {
            self.panel.destination("agentChatHistoryPlacement");
        }
        if let Some(item) = self.history.chosen.take() {
            self.resume_history(item, ctx);
        }
        let ready = self
            .shade
            .settings(ctx, self.panel.open || self.panel.wizard.is_some());
        let was_pixel = border::pixel(
            self.w.prefs["terminalBorderSkin"]
                .as_str()
                .unwrap_or_default(),
        );
        if ready
            && self.panel.wizard.is_none()
            && self.panel.show(
                ctx,
                &mut self.w,
                self.shade.opacity,
                Some(clock::ClockSample {
                    frame,
                    art: &mut self.art[2],
                    filter: &mut self.filter,
                }),
            )
        {
            self.limits.invalidate();
            if !was_pixel
                && border::pixel(
                    self.w.prefs["terminalBorderSkin"]
                        .as_str()
                        .unwrap_or_default(),
                )
                && border::expand(&mut self.w.cards, self.focus)
                && !self.home_active
            {
                self.jump = self.focus;
            }
            if self.home_active {
                self.jump = Some(HOME)
            }
            appearance::theme(ctx, &self.w.prefs);
            browser::policy(&self.w.prefs);
            if std::mem::take(&mut self.panel.font_changed) {
                fonts::apply(ctx, &self.w.prefs)
            }
            self.changed(ctx)
        }
        if std::mem::take(&mut self.panel.reset_avatar) {
            self.art[1] = None;
            self.avatar = None;
        }
        if std::mem::take(&mut self.panel.edit_home) {
            self.start_home_editor();
        }
        self.load_preset(ctx);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(job) = self.panel.clearing.as_mut()
            && let Some(ok) = job.poll(ctx)
        {
            self.panel.clearing = None;
            self.panel.clear_browser = false;
            if !ok {
                self.error = settings::text("browserDataClearFailed", l).into();
            }
        }
        if self.panel.clear_browser {
            let mut confirm = false;
            let dialog=Modal::new("clear-web".into()).show(ctx,|ui|{
                ui.set_width((ctx.screen_rect().width()-56.).clamp(210.,440.));
                ui.heading(settings::text("browserDataClear",l));
                #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                if self.panel.clearing.is_some(){
                    ui.horizontal(|ui|{ ui.spinner();ui.label(settings::text("browserDataClearing",l));});
                    return;
                }
                ui.label(settings::text("browserDataDescription",l));
                ui.label(["Вкладки будут закрыты. Для входа на сайты снова потребуются учётные данные. Загруженные файлы и журнал команд останутся на диске.","Tabs will close and you will need to sign in again. Downloaded files and the command audit log will stay on disk."][l]);
                ui.horizontal_wrapped(|ui|{
                    if ui.button(settings::text("cancel",l)).clicked(){self.panel.clear_browser=false}
                    confirm=ui.button(settings::text("browserDataClearConfirm",l)).clicked();
                });
            });
            if dialog.should_close() {
                self.panel.clear_browser = false
            } else if confirm {
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                match browser::storage::start(&mut self.w, ctx, frame) {
                    Ok(job) => {
                        self.panel.clearing = Some(job);
                        self.changed(ctx);
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        self.error =
                            format!("{} · {e}", settings::text("browserDataClearFailed", l));
                        self.panel.clear_browser = false;
                    }
                }
                #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
                {
                    self.error = [
                        "Для очистки данных сайтов нужна сборка с linux-webkit",
                        "Build with linux-webkit to clear site data",
                    ][l]
                        .into();
                    self.panel.clear_browser = false;
                }
            }
        }
        self.containers(ctx);

        if ready {
            self.wizard(ctx);
        }
        if std::mem::take(&mut self.panel.import)
            && let Some(dir) = settings::original_dir()
        {
            match self.w.import(&dir.join("terminal-sessions.json")) {
                Ok(count) => {
                    self.error = if self.w.prefs["locale"] == "en" {
                        format!("Cards added: {count}")
                    } else {
                        format!("Добавлено карточек: {count}")
                    };
                    self.jump = Some(0);
                    self.changed(ctx)
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        self.region_editor(ctx);
        if self.menu.is_some() || self.menus.palette || self.menus.anchor.is_some() {
            self.launcher(ctx)
        }
        if self.launch.is_none() && !self.pick_material {
            self.menus.drop_at = None;
        }
        if std::mem::take(&mut self.pick_material) {
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if let Some(paths) = workshop::pick_files(None) {
                let at = self
                    .menus
                    .drop_at
                    .take()
                    .map(|p| self.origin + p.to_vec2() * self.w.zoom);
                self.add_materials(ctx, paths, at)
            }
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            {
                self.error = "Перетащите файл на холст".into();
            }
        }
        if self.launch == Some(BROWSER) {
            self.launch = None;
            if self.w.parked_browser.is_some() || self.w.cards.iter().any(|c| c.kind == BROWSER) {
                self.menus.drop_at = None;
            }
            self.jump = self.w.add(BROWSER, ctx);
            self.focus = self.jump;
            self.apply_drop();
            self.changed(ctx)
        }
        self.launch_dialog(ctx);
        self.card_options(ctx);
        if self.find.is_some_and(|id| {
            !self
                .w
                .cards
                .iter()
                .any(|c| c.id == id && c.session.is_some())
        }) {
            self.find = None;
        }
        self.search.sync_owner(self.find, &self.w.cards);
        if let Some(shade) = self.shortcut_reference.as_mut() {
            let editor = self
                .w
                .cards
                .iter()
                .any(|c| Some(c.id) == self.full.or(self.focus) && c.kind == 1);
            if shortcuts::reference(ctx, &self.w.prefs, editor, shade) {
                self.shortcut_reference = None;
                ctx.memory_mut(|m| m.request_focus(Id::new("hints-more")));
            }
        }
        if self.clock {
            self.clock_editor(ctx, frame);
        }
        if self.usage {
            let l = usize::from(self.w.prefs["locale"] == "en");
            let panel = self.usage_data.get_or_insert_with(Default::default);
            self.usage = panel.show(
                ctx,
                l,
                controls::palette(&self.w.prefs),
                self.limits.weekly(),
            );
        } else {
            self.usage_data = None;
        }
        self.workshop(ctx);
        self.mascot_dialog(ctx);
        if !self.quitting
            && let Some(id) = self.close
            && self
                .w
                .cards
                .iter()
                .any(|c| c.id == id && c.kind == FILES && c.material.is_none())
        {
            self.w.cards.retain(|c| c.id != id);
            if self.focus == Some(id) {
                self.focus = None;
            }
            if self.full == Some(id) {
                self.full = None;
            }
            self.close = None;
            self.changed(ctx);
        }
        if self.close.is_some() || self.quitting {
            let colors = controls::palette(&self.w.prefs);
            let l = usize::from(self.w.prefs["locale"] == "en");
            let m = Modal::new("remove".into())
                .frame(
                    Frame::new()
                        .fill(colors.base)
                        .inner_margin(23)
                        .corner_radius(20.)
                        .stroke((1., colors.fg.gamma_multiply(0.13))),
                )
                .show(ctx, |ui| {
                    ui.set_width(406_f32.min(ctx.screen_rect().width() - 80.));
                    ui.spacing_mut().item_spacing.y = 13.;
                    ui.visuals_mut().override_text_color = Some(colors.fg);
                    ui.label(
                        RichText::new(if self.quitting {
                            ["Закрыть CanvasTTY?", "Close CanvasTTY?"][l]
                        } else {
                            ["Закрыть карточку?", "Close card?"][l]
                        })
                        .font(fonts::strong(21.)),
                    );
                    let unsaved = self.dirty_materials_for_close();
                    if unsaved {
                        ui.colored_label(
                            Color32::LIGHT_RED,
                            if self.quitting && self.w.prefs["persistMaterials"] != false {
                                ["Сохранённые текстовые черновики можно восстановить. Черновики замечаний будут потеряны.", "Saved text drafts can be recovered. Unsubmitted remarks will be lost."][l]
                            } else {
                                ["Несохранённые правки и черновики замечаний будут потеряны.", "Unsaved edits and remark drafts will be lost."][l]
                            },
                        );
                    }
                    if self.quitting
                        || self
                            .w
                            .cards
                            .iter()
                            .any(|c| Some(c.id) == self.close && c.session.is_some())
                    {
                        ui.label(
                            [
                                "Активные процессы будут остановлены.",
                                "Running processes will stop.",
                            ][l],
                        );
                    }
                    let env = self
                        .w
                        .cards
                        .iter()
                        .find(|c| !self.quitting && Some(c.id) == self.close)
                        .and_then(|c| c.options.environment.as_ref())
                        .filter(|v| v.get("ref").is_some());
                    let placed = env.is_some();
                    if let Some(v) = env {
                        ui.strong(["Сохранить данные среды?", "Keep environment data?"][l]);
                        ui.label(v["label"].as_str().unwrap_or_default());
                        ui.label(
                            [
                                "При удалении плагин удалит среду вместе с её данными.",
                                "Remove asks the plugin to delete this environment and its data.",
                            ][l],
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().button_padding = vec2(15., 9.);
                        if ui
                            .add_sized([126., 36.], Button::new(["Отмена", "Cancel"][l]))
                            .clicked()
                        {
                            self.close = None;
                            self.quitting = false
                        }
                        let keep = placed
                            && ui
                                .add_sized(
                                    [108., 36.],
                                    controls::action(["Сохранить", "Keep"][l], colors.accent),
                                )
                                .clicked();
                        let close = ui
                            .add_sized(
                                [ui.available_width(), 36.],
                                controls::action(
                                    if placed {
                                        ["Удалить", "Remove"][l]
                                    } else if unsaved {
                                        ["Закрыть без сохранения", "Close without saving"][l]
                                    } else {
                                        ["Закрыть", "Close"][l]
                                    },
                                    Color32::from_rgb(248, 116, 124),
                                ),
                            )
                            .clicked();
                        if close || keep {
                            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                            if close
                                && placed
                                && let Some(id) = self.close
                            {
                                self.remove_environment_on_close(id);
                            }
                            if self.quitting {
                                if self.save_now() {
                                    self.approved = true;
                                    ctx.send_viewport_cmd(ViewportCommand::Close)
                                }
                            } else {
                                if self.close.is_some_and(|id| !self.close_material(id)) {
                                    return;
                                }
                                self.w.cards.retain(|c| Some(c.id) != self.close);
                                self.close = None;
                                self.full = None;
                                self.focus = None;
                                self.changed(ctx)
                            }
                        }
                    });
                });
            if m.should_close() {
                self.close = None;
                self.quitting = false
            }
        }
        if !self.error.is_empty() {
            Window::new("CanvasTTY").show(ctx, |ui| {
                ui.label(&self.error);
                if ui.button("OK").clicked() {
                    self.error.clear()
                }
            });
        }
    }
}
fn consume_shortcut(events: &mut Vec<Event>, shortcut: &Event) {
    let Some(index) = events.iter().position(|event| event == shortcut) else {
        return;
    };
    events.remove(index);
    // Only the matching text emitted by this press belongs to this shortcut.
    if let Event::Key {
        key, pressed: true, ..
    } = shortcut
        && matches!(events.get(index),Some(Event::Text(text)) if key.name().eq_ignore_ascii_case(text))
    {
        events.remove(index);
    }
}

#[test]
fn shortcut_preserves_other_input_in_the_same_frame() {
    let key = Event::Key {
        key: Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let text = Event::Text("a".into());
    let mut events = vec![
        text.clone(),
        key.clone(),
        text.clone(),
        key.clone(),
        text.clone(),
    ];
    consume_shortcut(&mut events, &key);
    assert_eq!(events, vec![text.clone(), key, text]);
}

fn navigation_input(prefs: &serde_json::Value, mods: Modifiers) -> (bool, bool) {
    let nav = match prefs["canvasNavigationOverride"].as_str() {
        Some("Ctrl") => mods.ctrl,
        Some("Meta") => mods.mac_cmd,
        Some("Shift") => mods.shift,
        _ => mods.alt,
    };
    let capture = match prefs["canvasWheelCaptureMode"].as_str() {
        Some("always") => true,
        Some("key") => match prefs["canvasWheelOverride"].as_str() {
            Some("Ctrl") => mods.ctrl,
            Some("Meta") => mods.mac_cmd,
            Some("Alt") => mods.alt,
            Some("Shift") => mods.shift,
            _ => mods.command,
        },
        _ => false,
    };
    (nav, capture)
}
impl eframe::App for Canvas {
    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut RawInput) {
        #[cfg(any(windows, all(target_os = "linux", feature = "linux-webkit")))]
        shortcuts::native_meta(raw);
        #[cfg(target_os = "macos")]
        self.native_commands(ctx, raw);
        #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
        embedded::input(raw, &self.w.prefs);
        titlebar::drag_border(ctx, raw);
        // Handle the local keyboard before remote device events are merged.
        let clipboard = Id::new("canvas-paste");
        if raw.focused
            && self.focus.is_none()
            && self.full.is_none()
            && !self.modal()
            && self.menu.is_none()
            && !self.duo.shared()
            && !ctx.wants_keyboard_input()
        {
            let paste = ctx.data_mut(|d| {
                let state = d.get_temp_mut_or_default::<session::keyboard::Paste>(clipboard);
                if raw.modifiers.shift || raw.modifiers.alt {
                    *state = Default::default();
                    return false;
                }
                state.gestures(&raw.events, raw.modifiers).count() != 0
            });
            if paste {
                let view = ctx.screen_rect().with_min_y(titlebar::height(ctx));
                let at = ctx
                    .input(|i| i.pointer.latest_pos())
                    .filter(|p| view.contains(*p))
                    .unwrap_or(view.center());
                if let Err(error) = self.clipboard_material(ctx, at) {
                    self.error = error;
                }
                raw.events.retain(|e| !matches!(e, Event::Paste(_)));
            }
        } else {
            ctx.data_mut(|d| d.remove::<session::keyboard::Paste>(clipboard));
        }
        let blocked = self.control.prompting()
            || self.panel.devices.busy()
            || self.companion.open
            || self.duo.open
            || self.quitting;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.panel.devices.input(
            ctx,
            raw,
            blocked || self.panel.open || self.openani.prompting(),
        );
        self.openani.input(ctx, raw, blocked || self.panel.open);
    }
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        self.presentation.update(ctx, frame);
        if self.panel.backgrounds.downloads.tick(ctx, frame) {
            self.skin.wallpaper.retry_missing();
            self.skin.coast.retry_missing();
            self.skin.frames.retry_missing();
            for card in &mut self.w.cards {
                if let Some(motion) = card.motion.as_mut() {
                    motion.retry_missing();
                }
            }
        }
        self.field_menu.begin(ctx);
        if self.git_reviews.tick(&mut self.w, ctx) {
            self.changed(ctx);
        }
        fonts::ensure_input(ctx);
        // Desktop buttons fire on release. A delayed frame between down and up is
        // not a long touch. Keep egui's movement threshold and touch gestures.
        let click_timeout = ctx.input(|i| {
            // Wayland seats can send pointer events without keyboard focus.
            // Cancel a held click on a real focus loss, not on every such event.
            if i.pointer.any_down() && i.events.contains(&Event::WindowFocused(false)) {
                Some(0.)
            } else if i.pointer.any_pressed() {
                Some(if i.any_touches() {
                    InputOptions::default().max_click_duration
                } else {
                    f64::INFINITY
                })
            } else {
                None
            }
        });
        if let Some(timeout) = click_timeout {
            ctx.options_mut(|o| o.input_options.max_click_duration = timeout);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.request_exit(ctx, true)
        }
        if !cfg!(target_os = "macos")
            && self.last_size == Vec2::ZERO
            && ctx.input(|i| {
                i.viewport().monitor_size.is_some_and(|m| {
                    i.screen_rect().width() >= m.x - 1. || i.screen_rect().height() >= m.y - 1.
                })
            })
        {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
        let time = &mut self.w.prefs["homeTime"];
        if time["timers"]
            .as_array()
            .is_some_and(|items| items.iter().any(|t| t["status"] == "running"))
        {
            let done = timers::complete(time, chrono::Utc::now().timestamp_millis());
            if !done.is_empty() {
                self.error = format!("Таймер · {}", done.join(", "));
                self.save_at = Some(Instant::now());
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                    UserAttentionType::Informational,
                ));
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if let Some(at) = self.save_at {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.save_now();
            } else {
                // egui discards a delayed repaint if an earlier frame was requested.
                ctx.request_repaint_after(left);
            }
        }
        self.limits.poll(
            ctx,
            &self.w.prefs,
            &self.panel.detected,
            self.usage,
            self.read_limits,
        );
        let scale = self.w.prefs["uiScale"]
            .as_f64()
            .unwrap_or(1.)
            .clamp(0.85, 1.25) as f32;
        #[cfg(target_os = "macos")]
        let scale = scale * self.mac_menu.factor();
        if (ctx.zoom_factor() - scale).abs() > 0.001 {
            ctx.set_zoom_factor(scale);
            if self.w.home_only() {
                self.jump = Some(HOME)
            }
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if self.w.poll_plugin_launches(ctx) {
            self.changed(ctx);
        }
        if self.w.poll_containers(ctx) {
            self.changed(ctx);
        }
        self.restore_next(ctx);
        if !self.duo.shared() {
            self.material_drop(ctx);
            self.commands(ctx);
        }
        let backup = appearance::suspend(&mut self.w.prefs, self.panel.suspend, self.panel.plain);
        self.title_bar(ctx);
        CentralPanel::default()
            .frame(Frame::NONE.fill(BASE))
            .show(ctx, |ui| {
                if self.duo.shared() {
                    for c in &mut self.w.cards {
                        c.browser.hide();
                        c.files.hide();
                        if let Some(m) = &mut c.material {
                            m.hide();
                        }
                    }
                    let blocked = self.modal();
                    self.duo.guest_canvas(ui, &self.w, &mut self.skin, blocked);
                } else {
                    let corner = ui.max_rect().min;
                    self.board(ui, frame);
                    if self.duo.live() && !self.modal() && self.full.is_none() {
                        self.duo.cursors_on_canvas(
                            ui,
                            &self.w,
                            corner + Vec2::from(self.w.pan),
                            self.w.zoom,
                        );
                    }
                }
            });
        appearance::restore(&mut self.w.prefs, backup);
        if !self.w.prefs["canvasBackground"]
            .as_str()
            .is_some_and(|v| v.starts_with(workshop::PREFIX))
        {
            self.art[0] = None;
        }
        self.process_material_actions(ctx);
        if self.duo.show(ctx, &mut self.w, &self.panel.detected) {
            self.shared_change(ctx)
        }
        self.shared_material_request(ctx);
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.duo.media(ctx, frame);
        if !self.quitting {
            let mut changed = false;
            for card in &mut self.w.cards {
                changed |= card.poll_shell_codex();
            }
            if changed {
                self.changed(ctx);
            }
        }
        if std::mem::take(&mut self.panel.about.restart_requested) {
            if self.dirty_materials() {
                self.error = [
                    "Сохраните материалы перед обновлением.",
                    "Save edited materials before updating.",
                ][usize::from(self.w.prefs["locale"] == "en")]
                .into();
            } else if self.save_now() && self.panel.about.prepare_restart() {
                self.approved = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        self.attention(ctx);
        if self.git_reviews.show(&mut self.w, ctx) {
            self.changed(ctx);
        }
        if !self.openani.live()
            && self.panel.about.update_notice(
                ctx,
                usize::from(self.w.prefs["locale"] == "en"),
                self.started.elapsed(),
                self.modal() || self.full.is_some(),
            )
        {
            self.panel.destination("updates")
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        {
            let mut changed = false;
            for card in self
                .w
                .cards
                .iter_mut()
                .chain(self.w.parked_browser.as_deref_mut())
            {
                if card.kind == BROWSER {
                    changed |= card.browser.maintain(
                        ctx,
                        &self.w.plugins,
                        self.w.prefs["browserAgentAccess"] == true,
                    );
                }
            }
            if changed {
                self.changed(ctx);
            }
        }
        self.control(ctx);
        self.dialogs(ctx, frame);
        #[cfg(target_os = "macos")]
        self.mac_menu.inspect(ctx);
        self.plugins(ctx, frame);
        if let Some(route) = self.panel.companion.take() {
            self.companion.open_route(route);
            self.panel.open = false
        }
        if self.companion.show(ctx, &mut self.w, &self.panel.detected) {
            self.shared_change(ctx);
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        let cast_blocked = self.control.prompting()
            || self.panel.open
            || self.openani.prompting()
            || self.companion.open
            || self.duo.open
            || self.quitting;
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.panel.devices.cast(ctx, frame, cast_blocked);
        self.devices(ctx);
        if let Some(folder) = self.path.parent()
            && let Err(e) = self.openani.sync(
                folder,
                ctx,
                self.w.prefs["openAniOsEnabled"] == true && !self.panel.devices.tablet_active(),
            )
        {
            self.error = format!("OpenANI · {e}");
        }
        let blocked = self.control.prompting()
            || self.panel.devices.busy()
            || self.companion.open
            || self.duo.open
            || self.quitting;
        self.openani
            .update(ctx, blocked, usize::from(self.w.prefs["locale"] == "en"));
        self.field_menu
            .show(ctx, usize::from(self.w.prefs["locale"] == "en"));
        controls::pointer_cursor(ctx);
        titlebar::cursor(ctx);
        #[cfg(windows)]
        windows_cursor::sync(ctx, frame);
        if self.companion.live() && !self.companion.open {
            Area::new("companion-indicator".into())
                .anchor(Align2::CENTER_TOP, vec2(0., 37.))
                .show(ctx, |ui| {
                    if ui
                        .button(
                            ["● Веб-компаньон · Управление", "● Web companion · Manage"]
                                [usize::from(self.w.prefs["locale"] == "en")],
                        )
                        .clicked()
                    {
                        self.companion.open = true
                    }
                });
        }
    }
    #[cfg(not(target_os = "linux"))]
    fn on_exit(&mut self) {
        self.close_plugins();
        self.save_now();
    }
    #[cfg(target_os = "linux")]
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.presentation = Default::default();
        self.close_plugins();
        if let Some(gl) = gl {
            self.filter.destroy(gl)
        }
        self.save_now();
    }
}
#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
fn use_x11(
    display: bool,
    wayland: bool,
    backend: Option<&str>,
    probe: impl FnOnce() -> bool,
) -> bool {
    // Some Wayland compositors leave DISPLAY in the user manager after
    // Xwayland exits. Only try the X connection if the choice is ambiguous.
    display && (!wayland || backend != Some("wayland") && probe())
}

#[cfg(all(target_os = "linux", feature = "linux-webkit"))]
fn linux_backend() -> Option<bool> {
    let configured = |key| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    let wayland = configured("WAYLAND_DISPLAY") || configured("WAYLAND_SOCKET");
    let display = configured("DISPLAY");
    (display || wayland).then(|| {
        use_x11(
            display,
            wayland,
            std::env::var("GDK_BACKEND").ok().as_deref(),
            || x11rb::connect(None).is_ok(),
        )
    })
}

#[cfg(all(test, target_os = "linux", feature = "linux-webkit"))]
#[test]
fn desktop_backend_honors_wayland_and_skips_stale_xwayland() {
    assert!(use_x11(true, false, None, || unreachable!()));
    assert!(!use_x11(false, true, None, || unreachable!()));
    assert!(!use_x11(true, true, Some("wayland"), || unreachable!()));
    assert!(!use_x11(true, true, None, || false));
    assert!(use_x11(true, true, None, || true));
}

fn launcher_suppresses_color(term: Option<&str>, no_color: bool, codex_ci: bool) -> bool {
    no_color && (term == Some("dumb") || codex_ci)
}

#[test]
fn only_a_noninteractive_launcher_loses_its_inherited_color_override() {
    assert!(launcher_suppresses_color(Some("dumb"), true, false));
    assert!(!launcher_suppresses_color(Some("dumb"), false, false));
    let xterm = Some("xterm-256color");
    assert!(launcher_suppresses_color(xterm, true, true));
    assert!(!launcher_suppresses_color(xterm, false, true));
    for term in [None, xterm, Some("alacritty")] {
        assert!(!launcher_suppresses_color(term, true, false));
    }
}

fn main() -> eframe::Result {
    if let Some(status) = shell_codex::dispatch() {
        std::process::exit(status)
    }
    let command = std::env::args_os().nth(1);
    if command.as_deref() == Some(std::ffi::OsStr::new("--mascot")) {
        mascot::command(std::env::args_os().skip(2));
        return Ok(());
    }
    #[cfg(any(windows, all(target_os = "linux", feature = "linux-webkit")))]
    if command.as_deref() == Some(std::ffi::OsStr::new("--canvastty-window-host")) {
        plugins::desktop::run_host();
        return Ok(());
    }
    if control::gateway::command(command.as_deref().and_then(|v| v.to_str())) {
        control::gateway::run();
        return Ok(());
    }
    #[cfg(all(windows, feature = "visual-tests"))]
    if command.as_deref() == Some(std::ffi::OsStr::new("--provider-argv-checks")) {
        println!("{}", json!(std::env::args().skip(2).collect::<Vec<_>>()));
        return Ok(());
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--claude-channel")) {
        if let Err(e) = control::channel::serve() {
            eprintln!("Task channel · {e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--canvastty-opencode")) {
        if let Err(e) = guard::opencode::run() {
            eprintln!("OpenCode · {e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--canvastty-acp")) {
        let recipe = std::env::args_os()
            .nth(2)
            .and_then(|s| s.into_string().ok())
            .unwrap_or_default();
        if let Err(message) = acp::run(&recipe) {
            eprintln!("ACP · {message}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--canvastty-event")) {
        // A notification must not block normal provider work on disconnect.
        let _ = lifecycle::serve();
        return Ok(());
    }
    if let Some(mode @ ("--canvastty-guard" | "--canvastty-review")) =
        command.as_ref().and_then(|s| s.to_str())
    {
        let mut args = std::env::args_os().skip(2);
        let review = (mode == "--canvastty-review").then(|| {
            args.next()
                .and_then(|s| s.to_str()?.parse().ok())
                .unwrap_or(0)
        });
        if guard::serve(args.next().map(PathBuf::from), review).is_err() {
            std::process::exit(2)
        }
        return Ok(());
    }
    if let Some(mode @ ("--mcp-agents" | "--mcp-browser")) =
        command.as_ref().and_then(|s| s.to_str())
    {
        if let Err(e) = control::bridge::serve(mode == "--mcp-browser") {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return Ok(());
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(isolation::ISOLATE_ARG)) {
        if let Err(e) = isolation::child(std::env::args_os().skip(2)) {
            eprintln!("{e}");
            std::process::exit(126)
        }
        return Ok(());
    }
    // A non-interactive launcher can suppress color for its own logs. Codex
    // treats even an empty NO_COLOR as a request to disable the TUI palette.
    if launcher_suppresses_color(
        std::env::var("TERM").ok().as_deref(),
        std::env::var_os("NO_COLOR").is_some(),
        std::env::var("CODEX_CI").is_ok_and(|value| value == "1"),
    ) {
        // SAFETY: the desktop entry point is still single-threaded, before
        // setup_env, the windowing toolkit, PTYs and background services.
        unsafe { std::env::remove_var("NO_COLOR") };
    }
    alacritty_terminal::tty::setup_env();
    #[cfg(feature = "visual-tests")]
    if let Some(mode @ ("--session-checks" | "--opencode-checks")) =
        command.as_ref().and_then(|s| s.to_str())
    {
        let result = if mode == "--session-checks" {
            control::checks::run()
        } else {
            control::checks::opencode()
        };
        if let Err(e) = result {
            eprintln!("Session check failed · {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    #[cfg(feature = "visual-tests")]
    let capture = if cfg!(target_os = "macos")
        && std::env::args().nth(1).as_deref() == Some("--menu-checks")
        || matches!(
            std::env::args().nth(1).as_deref(),
            Some(
                "--visual-checks"
                    | "--review-checks"
                    | "--summary-checks"
                    | "--theme-checks"
                    | "--motion-checks"
                    | "--navigation-checks"
                    | "--author-checks"
                    | "--border-checks"
                    | "--workflow-checks"
                    | "--mascot-checks"
                    | "--media-checks"
                    | "--browser-checks"
                    | "--page-checks"
                    | "--mobile-checks"
                    | "--download-checks"
                    | "--service-checks"
                    | "--extension-checks"
                    | "--plugin-checks"
                    | "--cast-checks"
                    | "--filter-checks"
            )
        ) {
        Some(PathBuf::from(
            std::env::args_os().nth(2).expect("output directory"),
        ))
    } else {
        None
    };
    // A test runner using the wrong build must never fall through to a real workspace.
    #[cfg(feature = "visual-tests")]
    let test_mode = capture.is_some();
    #[cfg(not(feature = "visual-tests"))]
    let test_mode = false;
    if !test_mode
        && command
            .as_deref()
            .and_then(|c| c.to_str())
            .is_some_and(|name| name.starts_with("--") && name.ends_with("-checks"))
    {
        eprintln!("Unsupported diagnostic command");
        std::process::exit(2);
    }
    let profile = profile::config();
    let _workspace_lock = if test_mode {
        None
    } else if let Some(dir) = &profile {
        match Workspace::lock_profile(dir) {
            Ok(lock) => Some(lock),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                eprintln!("CanvasTTY Rust is already open.");
                return Ok(());
            }
            Err(e) => return Err(eframe::Error::AppCreation(Box::new(e))),
        }
    } else {
        None
    };
    let mut viewport = ViewportBuilder::default()
        .with_app_id("canvastty-rs")
        .with_inner_size([1620., 1000.])
        .with_decorations(cfg!(target_os = "macos"))
        .with_min_inner_size([620., 420.]);
    #[cfg(feature = "visual-tests")]
    if capture.is_some() {
        viewport = viewport.with_inner_size(
            if matches!(
                std::env::args().nth(1).as_deref(),
                Some(
                    "--workflow-checks"
                        | "--mascot-checks"
                        | "--motion-checks"
                        | "--navigation-checks"
                        | "--browser-checks"
                        | "--page-checks"
                        | "--mobile-checks"
                        | "--download-checks"
                        | "--service-checks"
                        | "--extension-checks"
                        | "--plugin-checks"
                        | "--cast-checks"
                        | "--filter-checks"
                )
            ) {
                [860., 590.]
            } else {
                [1440., 968.]
            },
        );
    }
    if cfg!(target_os = "macos") {
        viewport = viewport
            .with_titlebar_shown(false)
            .with_fullsize_content_view(true)
            .with_title_shown(false)
    }
    // In an .app an explicit empty icon keeps the native multi-resolution ICNS.
    // Leaving the option unset makes eframe install its own "e" on the first frame.
    #[cfg(target_os = "macos")]
    if std::env::current_exe().is_ok_and(|exe| {
        exe.parent().is_some_and(|dir| {
            dir.ends_with("Contents/MacOS") && dir.join("../Resources/icon.icns").is_file()
        })
    }) {
        viewport = viewport.with_icon(IconData::default());
    }
    if viewport.icon.is_none()
        && let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/icon-64.png"
        )))
    {
        viewport = viewport.with_icon(icon)
    }
    #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
    let x11 = linux_backend();
    let opts = eframe::NativeOptions {
        viewport,
        centered: true,
        // EGL can wait indefinitely for the compositor to present a hidden
        // Wayland surface. The UI thread must remain free to dispatch pings.
        #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
        vsync: x11 != Some(false),
        #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
        vsync: !["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty())),
        #[cfg(all(target_os = "linux", feature = "linux-webkit"))]
        event_loop_builder: Some(Box::new(move |builder| {
            // Select one backend for the host and its WebKit child.
            if x11 == Some(true) {
                use winit::platform::x11::EventLoopBuilderExtX11;
                gtk::gdk::set_allowed_backends("x11");
                builder.with_x11();
            } else if x11 == Some(false) {
                use winit::platform::wayland::EventLoopBuilderExtWayland;
                gtk::gdk::set_allowed_backends("wayland");
                builder.with_wayland();
            }
        })),
        #[cfg(not(target_os = "linux"))]
        wgpu_options: {
            use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
            let mut config = WgpuSetupCreateNew {
                power_preference: wgpu::PowerPreference::LowPower,
                ..Default::default()
            };
            #[cfg(windows)]
            {
                config.instance_descriptor.backends = wgpu::Backends::DX12;
            }
            let defaults = config.device_descriptor.clone();
            config.device_descriptor = std::sync::Arc::new(move |adapter| wgpu::DeviceDescriptor {
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..defaults(adapter)
            });
            WgpuConfiguration {
                desired_maximum_frame_latency: Some(1),
                wgpu_setup: WgpuSetup::CreateNew(config),
                ..Default::default()
            }
        },
        ..Default::default()
    };
    let result = eframe::run_native(
        "CanvasTTY",
        opts,
        Box::new(|cc| {
            let ctx = &cc.egui_ctx;
            ctx.options_mut(|o| o.zoom_with_keyboard = false);
            fonts::configure(ctx);
            ctx.set_visuals(Visuals::dark());
            #[cfg(feature = "visual-tests")]
            if let Some(dir) = capture {
                return Ok(Box::new(lab::Lab::new(ctx, dir)?));
            }
            let profile = profile.ok_or("Нет папки профиля")?;
            let journal = about::journal::Journal::start(profile.join("logs"));
            let (mut w, path, first) = Workspace::open_profile(&profile)?;
            if first && *profile::TESTING {
                let base = profile::root().ok_or("Нет папки профиля")?;
                profile::initialize_test(
                    &mut w,
                    base.config_dir(),
                    settings::original_dir().as_deref(),
                );
            }
            if *profile::TESTING {
                w.imported = true
            }
            let importing = !w.imported && w.cards.is_empty();
            let import_error = settings::original_dir()
                .and_then(|dir| {
                    w.inherit_profile(&dir, first.then_some(profile.as_path()))
                        .err()
                })
                .map(|e| e.to_string())
                .unwrap_or_default();
            let mut app =
                Canvas::from_workspace(ctx, w, path, first || importing, import_error, true);
            if !first {
                app.reopen = app.w.plan();
            }
            if first && app.w.prefs["onboardingCompleted"] != true {
                app.panel.wizard = Some(0);
            }
            app.panel.scan(&app.w.prefs);
            app.openani.enabled = true;
            journal.record(about::journal::Event::Ready);
            app.panel.about.journal = journal;
            Ok(Box::new(app))
        }),
    );
    #[cfg(windows)]
    session::tty::finish_sessions();
    drop(_workspace_lock);
    if result.is_ok()
        && let Err(e) = about::update::restart()
    {
        eprintln!("CanvasTTY restart failed: {e}");
    }
    result
}

impl Canvas {
    fn from_workspace(
        ctx: &Context,
        mut w: Workspace,
        path: PathBuf,
        recenter: bool,
        import_error: String,
        read_limits: bool,
    ) -> Self {
        timers::normalize(&mut w.prefs["homeTime"]);
        w.reconcile_remark_numbers();
        fonts::apply(ctx, &w.prefs);
        appearance::theme(ctx, &w.prefs);
        if !cfg!(test) && easing::reduced() {
            ctx.style_mut(|s| s.animation_time = 0.);
        }
        browser::policy(&w.prefs);
        let art = workshop::Workshop::restore(&path.with_file_name("wallpapers"), &w.prefs);
        let media_path = w.prefs["mediaPath"].as_str().unwrap_or_default().to_owned();
        let avatar = if media_path.is_empty() {
            None
        } else {
            wallpaper::home_image(&media_path).ok()
        };
        let jump = (recenter
            || w.home_only()
            || w.cards.iter().all(|c| c.session.is_none()) && w.pan == [16., 16.])
        .then_some(HOME);
        Canvas {
            #[cfg(target_os = "linux")]
            presentation: Default::default(),
            field_menu: Default::default(),
            #[cfg(target_os = "macos")]
            mac_menu: Default::default(),
            w,
            path,
            focus: None,
            close: None,
            jump,
            full: None,
            panel: Default::default(),
            save_at: None,
            save_error: None,
            error: import_error,
            skin: Skin::new(ctx),
            filter: Default::default(),
            launch: None,
            launch_form: Default::default(),
            options: Default::default(),
            duo: Default::default(),
            companion: Default::default(),
            control: Default::default(),
            handoffs: Default::default(),
            openani: Default::default(),
            preview: Default::default(),
            plugin_views: Default::default(),
            clock: false,
            pick_material: false,
            shade: Default::default(),
            alerts: vec![],
            notifications: Default::default(),
            git_reviews: Default::default(),
            history: Default::default(),
            workshop: Default::default(),
            art,
            hints: false,
            shortcut_reference: None,
            usage: false,
            usage_data: None,

            target: Default::default(),
            avatar,

            limits: limits::Monitor::default(),
            read_limits,
            menu: None,
            menus: Default::default(),
            link: None,
            link_shade: Default::default(),
            card_menu: None,
            find: None,
            search: Default::default(),
            quitting: false,
            approved: false,
            hover: None,
            last_size: Vec2::ZERO,
            reopen: Default::default(),
            home_draft: None,
            home_active: false,
            pan_drag: None,
            selection: Default::default(),
            started: Instant::now(),
            origin: Pos2::ZERO,
            region_edit: None,
        }
    }
}
#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod qa_regressions;
