use crate::skin::glyph;
use crate::*;
use serde_json::Value;

#[derive(Default)]
pub struct Form {
    pub(crate) dir: Option<String>,
    pub recent: bool,
    manual: bool,
    confirm: bool,
    advanced: bool,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    plugins: crate::plugins::launch::Editor,
    pub(crate) error: String,
    error_shown: bool,
    profiles: Vec<String>,
    pub(crate) environment: Option<usize>,
    pub(crate) resume: bool,
    thread: String,
    fork_pi: bool,
    reconnect: Option<u64>,
    restart: Option<(u64, bool)>,
    pub(crate) shade: overlays::Shade,
    pub(crate) starting: Option<Box<Card>>,
    created: Option<(usize, f64)>,
    #[cfg(any(test, feature = "visual-tests"))]
    pub go: Option<Rect>,
    #[cfg(test)]
    pub overflow: f32,
    #[cfg(any(test, feature = "visual-tests"))]
    pub roles: [Option<Rect>; 2],
    #[cfg(feature = "visual-tests")]
    pub(crate) modes: Vec<(&'static str, Rect)>,
}
impl Form {
    pub(crate) fn restart(card: &Card, resume: bool) -> Self {
        Self {
            restart: Some((card.id, resume)),
            dir: Some(card.dir.display().to_string()),
            thread: card.thread.clone().unwrap_or_default(),
            ..Default::default()
        }
    }
}

pub(crate) fn mode(name: &str, l: usize) -> &'static str {
    settings::text(
        match name {
            "auto" => "autoProfile",
            "normal" => "manualProfile",
            "ask" => "askProfile",
            "askCached" => "askCachedProfile",
            "acceptEdits" => "acceptEditsProfile",
            "dontAsk" => "dontAskProfile",
            "autonomous" => "autonomousProfile",
            "plan" => "planProfile",
            "readOnly" => "readOnlyProfile",
            "yolo" => "bypassProfile",
            _ => return "",
        },
        l,
    )
}
fn help(kind: usize, name: &str, l: usize) -> &'static str {
    let key = match name {
        "auto" => match kind {
            3 => "autoNoteOpenCode",
            _ if agents::contained_auto(kind) => "autoNoteContained",
            4 => "autoNoteKimi",
            6 => "autoNoteGrok",
            15 => "autoNoteAntigravity",
            _ => "autoNoteNative",
        },
        "normal" => "manualNote",
        "ask" => "askNote",
        "askCached" => "askCachedNote",
        "acceptEdits" => "acceptEditsNote",
        "dontAsk" => "dontAskNote",
        "autonomous" => "autonomousNote",
        "plan" if kind == 1 => "planNoteCodex",
        "plan" => "planNote",
        "readOnly" => "readOnlyNote",
        "yolo" => match kind {
            1 => "dangerCodex",
            2 => "dangerClaude",
            3 => "dangerOpenCode",
            4 => "dangerKimi",
            5 => "dangerHermes",
            6 => "dangerGrok",
            7 => "dangerQwen",
            8 | 13 => "bypassChangesNothing",
            11 => "dangerOmp",
            12 => "dangerCursor",
            14 => "dangerDevin",
            15 => "dangerAntigravity",
            _ => return "",
        },
        _ => return "",
    };
    settings::text(key, l)
}
pub(crate) fn acknowledged(prefs: &Value, provider: &str) -> bool {
    prefs["acknowledgedDangerousProfiles"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|v| v == provider))
}
fn remember_warning(prefs: &mut Value, provider: &str) {
    if !acknowledged(prefs, provider) {
        if !prefs["acknowledgedDangerousProfiles"].is_array() {
            prefs["acknowledgedDangerousProfiles"] = json!([])
        }
        prefs["acknowledgedDangerousProfiles"]
            .as_array_mut()
            .unwrap()
            .push(json!(provider));
    }
}
fn note_frame(ui: &mut Ui, danger: bool, outline: u8, add: impl FnOnce(&mut Ui)) -> Rect {
    let px = ui.ctx().zoom_factor().recip();
    ui.add_space(3. * px);
    let radius = (12. * px).round() as u8;
    let frame = Frame::new()
        .inner_margin(Margin::symmetric(
            (14. * px).round() as i8,
            (12. * px).round() as i8,
        ))
        .corner_radius(radius)
        .fill(if danger {
            Color32::from_rgb(255, 215, 163)
        } else {
            Color32::from_white_alpha(87)
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = if danger { 5. } else { 8. } * px;
            ui.spacing_mut().interact_size.y = 16.2 * px;
            add(ui);
        });
    if outline != 0 {
        ui.painter().rect_stroke(
            frame.response.rect,
            radius,
            (
                2. * px,
                Color32::from_rgba_unmultiplied(227, 97, 94, outline),
            ),
            StrokeKind::Inside,
        );
    }
    frame.response.rect
}

pub(crate) const CODEX_RISK: [&str; 2] = [
    "Опасный режим «Обход». Команды выполняются без песочницы Codex и без подтверждения.",
    "Bypass is dangerous. Commands run without the Codex sandbox or approval prompts.",
];

fn codex_warning(
    ui: &mut Ui,
    l: usize,
    px: f32,
    isolated: bool,
    acknowledged: bool,
    confirm: bool,
) -> Rect {
    let ink = controls::rgb(0x512821);
    let title = CODEX_RISK[l];
    let detail = if isolated {
        [
            "Изоляция ОС остаётся включённой. Агент может менять и удалять файлы в разрешённых папках.",
            "OS isolation stays on. The agent can change or delete files in permitted folders.",
        ]
    } else {
        [
            "Изоляция ОС выключена. Агент может изменить или удалить доступные вам файлы.",
            "OS isolation is off. The agent can change or delete files you have access to.",
        ]
    };
    note_frame(ui, true, if confirm { 185 } else { 0 }, |ui| {
        ui.label(note_text(title, ink, true, px));
        ui.label(note_text(detail[l], ink, false, px));
        if !acknowledged {
            ui.label(note_text(
                settings::text(
                    if confirm {
                        "dangerousFirstUse"
                    } else {
                        "confirmLaunch"
                    },
                    l,
                ),
                ink,
                false,
                px,
            ));
        }
    })
}

fn note_text(text: &str, color: Color32, strong: bool, px: f32) -> RichText {
    let font = if strong {
        fonts::strong(12. * px)
    } else {
        FontId::proportional(12. * px)
    };
    RichText::new(text)
        .font(font)
        .line_height(Some(16.2 * px))
        .color(color)
}

fn role_note(ui: &mut Ui, prefs: &Value, kind: usize, l: usize, colors: controls::Palette) -> bool {
    let px = ui.ctx().zoom_factor().recip();
    let ink = colors.contrast();
    let off = prefs["agentControlEnabled"] != true;
    let mut enable = false;
    note_frame(ui, false, if off { 89 } else { 0 }, |ui| {
        if !crate::control::bridge::supports(kind) {
            ui.label(note_text(["Роль поддерживается для Codex, Claude Code, Qwen Code, Kimi, OpenCode и Hermes.", "Supported for Codex, Claude Code, Qwen Code, Kimi, OpenCode and Hermes."][l], ink, false, px));
            return;
        }
        ui.label(note_text(
            settings::text("orchestratorRoleNote", l),
            ink,
            false,
            px,
        ));
        for (setting, message) in [
            ("claudeCodeMcpEnabled", "orchestratorClaudeMcpOff"),
            ("grokAcpEnabled", "orchestratorGrokAcpOff"),
            ("kimiAcpEnabled", "orchestratorKimiAcpOff"),
            ("agentControlEnabled", "orchestratorEndpointOff"),
        ] {
            if prefs[setting] != true {
                ui.label(note_text(settings::text(message, l), ink, true, px));
            }
        }
        if off {
            ui.spacing_mut().button_padding = vec2(14., 8.) * px;
            enable = ui
                .add(
                    Button::new(note_text(
                        settings::text("enableAgentControl", l),
                        Color32::WHITE,
                        true,
                        px,
                    ))
                    .corner_radius((10. * px).round() as u8)
                    .fill(colors.base)
                    .stroke(Stroke::NONE),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked();
        }
    });
    enable
}

fn button(
    ui: &mut Ui,
    width: f32,
    height: f32,
    title: &str,
    selected: bool,
    c: controls::Palette,
    busy: bool,
) -> Response {
    let px = ui.ctx().zoom_factor().recip();
    // A fallback font can be wider than the reference. Wrap between words, never inside one.
    let mut font = fonts::strong(16. * px);
    let mut width = width;
    if !title.is_empty() && width < 180. * px {
        let longest = title
            .split_whitespace()
            .map(|word| {
                ui.painter()
                    .layout_no_wrap(word.into(), font.clone(), WHITE)
                    .size()
                    .x
            })
            .fold(1., f32::max);
        font.size *= ((width - 16. * px) / longest).clamp(0.75, 1.);
        width = width.max(longest * 0.75 + 16. * px);
    }
    let (rect, response) = ui.allocate_exact_size(vec2(width, height * px), Sense::click());
    let enabled = response.enabled();
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !enabled && response.contains_pointer() {
        ui.ctx().set_cursor_icon(CursorIcon::Wait);
    }
    let submit = title.is_empty() || title == "Открыть терминал" || title == "Open terminal";
    response.widget_info(|| {
        if submit {
            WidgetInfo::labeled(
                WidgetType::Button,
                enabled,
                if title.is_empty() { "Start" } else { title },
            )
        } else {
            WidgetInfo::selected(WidgetType::RadioButton, enabled, selected, title)
        }
    });
    // CSS moves the painted face by 2px. Keep the hit rectangle still to avoid
    // bouncing out of hover when the pointer is near the bottom of the button.
    let lift = easing::state(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.15,
        easing::ease,
    );
    let active = easing::state(
        ui.ctx(),
        response.id.with("selected"),
        selected,
        0.15,
        easing::ease,
    );
    let face = rect.translate(vec2(0., -2. * lift * px));
    let bg = Color32::from_white_alpha(97).lerp_to_gamma(c.base, active);
    let fg = c.contrast().lerp_to_gamma(WHITE, active);
    let pen = ui.painter();
    let corner = (16. * px).round() as u8;
    pen.rect_filled(face, corner, bg);
    if response.has_focus() {
        pen.rect_stroke(face, corner, (1.5 * px, fg), StrokeKind::Inside);
    }
    if busy {
        let radius = 10.5 * px;
        let center = face.center();
        pen.circle_stroke(center, radius, (3. * px, WHITE.gamma_multiply(0.3)));
        let phase = easing::cycle(pen, center, radius, 0.8);
        let arc = (0..=12)
            .map(|i| {
                let angle = std::f32::consts::TAU * (phase - 0.375 + i as f32 / 48.);
                center + Vec2::angled(angle) * radius
            })
            .collect();
        pen.add(Shape::line(arc, (3. * px, WHITE)));
    } else if title.is_empty() {
        glyph(pen, face.center(), "arrow-right", 33. * px, fg);
    } else {
        let mut job = text::LayoutJob::simple(title.into(), font, fg, (width - 12. * px).max(1.));
        job.halign = Align::Center;
        let label = pen.layout_job(job);
        pen.with_clip_rect(face.intersect(ui.clip_rect())).galley(
            face.center() - vec2(0., label.size().y * 0.5),
            label,
            fg,
        );
    }
    response
}
fn project_picker(
    ui: &mut Ui,
    form: &mut Form,
    projects: &mut Value,
    l: usize,
    colors: controls::Palette,
) -> bool {
    let mut star = None;
    let Some(rows) = projects.as_array() else {
        return false;
    };
    let local = |v: &Value| v.get("environment").is_none() && v["path"].is_string();
    if !rows.iter().any(local) {
        return false;
    }
    ui.horizontal_wrapped(|ui| {
        for (i, v) in rows
            .iter()
            .enumerate()
            .filter(|(_, v)| local(v) && v["favorite"] == true)
        {
            let path = v["path"].as_str().unwrap_or_default();
            let title = path
                .rsplit(['/', '\\'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(path);
            let size = vec2((title.chars().count() as f32 * 9. + 63.).min(244.), 35.);
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            let area = r.with_max_x(r.max.x - 35.);
            if ui
                .put(
                    area,
                    Button::new(RichText::new(title).font(fonts::strong(15.)).color(BASE))
                        .fill(Color32::from_white_alpha(112))
                        .corner_radius(CornerRadius {
                            nw: 10,
                            sw: 10,
                            ..Default::default()
                        }),
                )
                .on_hover_text(path)
                .clicked()
            {
                form.dir = Some(path.into());
                form.error.clear();
            }
            if ui
                .put(
                    r.with_min_x(area.right()),
                    Button::new(RichText::new("☆").size(20.).color(WHITE))
                        .fill(colors.base)
                        .corner_radius(CornerRadius {
                            ne: 10,
                            se: 10,
                            ..Default::default()
                        }),
                )
                .clicked()
            {
                star = Some((i, false))
            }
        }
    });
    if rows.iter().any(|r| local(r) && r["favorite"] != true) {
        let title = ["Недавние проекты", "Recent projects"][l];
        let text = ui
            .painter()
            .layout_no_wrap(title.into(), fonts::strong(15.), BASE);
        let (rect, recent) = ui.allocate_exact_size(vec2(text.size().x + 43., 33.), Sense::click());
        recent.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
        let anchor = rect.left_center() + vec2(8., -text.size().y * 0.5);
        ui.painter().galley(anchor, text, BASE);
        glyph(
            ui.painter(),
            rect.right_center() - vec2(17., 0.),
            if form.recent {
                "chevron-up"
            } else {
                "chevron-down"
            },
            16.,
            BASE,
        );
        if recent.clicked() {
            form.recent = !form.recent
        }
        if form.recent {
            ScrollArea::vertical()
                .max_height(146.)
                .id_salt("projects")
                .show(ui, |ui| {
                    for (i, r) in rows
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| local(r) && r["favorite"] != true)
                    {
                        let path = r["path"].as_str().unwrap();
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 43.).max(50.);
                            let select = ui.add_sized(
                                [width, 33.],
                                Button::new("").fill(Color32::from_white_alpha(86)),
                            );
                            select.widget_info(|| {
                                WidgetInfo::labeled(WidgetType::Button, true, path)
                            });
                            ui.painter()
                                .with_clip_rect(select.rect.shrink(4.).intersect(ui.clip_rect()))
                                .text(
                                    select.rect.left_center() + vec2(12., 0.),
                                    Align2::LEFT_CENTER,
                                    path,
                                    fonts::strong(14.),
                                    BASE,
                                );
                            if select.on_hover_text(path).clicked() {
                                form.dir = Some(path.into());
                                form.error.clear();
                            }
                            let favorite = ui.add_sized(
                                [33., 33.],
                                Button::new("").fill(Color32::from_white_alpha(86)),
                            );
                            glyph(ui.painter(), favorite.rect.center(), "star", 18., BASE);
                            if favorite
                                .on_hover_text(crate::settings::text("addProjectFavorite", l))
                                .clicked()
                            {
                                star = Some((i, true))
                            }
                        });
                    }
                });
        }
    }
    star.is_some_and(|(index, on)| projects::favorite(projects, index, on))
}
impl Canvas {
    fn direct(&mut self, ctx: &Context, kind: usize) {
        self.launch = None;
        if kind == FILES
            && self.menus.drop_at.is_none()
            && let Some(card) = self
                .w
                .cards
                .iter()
                .find(|c| c.kind == FILES && c.material.is_none())
        {
            self.focus = Some(card.id);
            self.jump = self.focus;
            return;
        }
        if let Some(id) = self.w.add(kind, ctx) {
            if kind == 0 && self.w.cards.last().is_some_and(|c| c.session.is_some()) {
                self.launch_form.created = Some((kind, ctx.input(|i| i.time)));
                ctx.request_repaint();
            }
            if kind == FILES {
                let c = self.w.cards.last_mut().unwrap();
                c.dir = directories::BaseDirs::new()
                    .map(|d| d.home_dir().to_owned())
                    .unwrap_or_default();
                c.name = if self.w.prefs["locale"] == "en" {
                    "Files"
                } else {
                    "Файлы"
                }
                .into();
                c.wh = [780., 520.];
                c.xy = [placement::grid(&self.w.prefs).right() + 160., 20.];
            }
            self.focus = Some(id);
            self.jump = Some(id);
            self.apply_drop();
            self.changed(ctx)
        }
    }
    fn session_created(&mut self, ctx: &Context, card: Card) {
        let created = card
            .session
            .is_some()
            .then(|| (card.kind, ctx.input(|i| i.time)));
        self.w.directory = card.dir.display().to_string();
        self.w.next_thread = None;
        let id = self.w.insert_card(card);
        self.launch = None;
        self.launch_form = Form {
            created,
            ..Default::default()
        };
        self.options = Default::default();
        self.jump = Some(id);
        self.focus = Some(id);
        self.apply_drop();
        self.changed(ctx);
        ctx.request_repaint();
    }

    fn launch_notice(&mut self, ctx: &Context) {
        let Some((kind, at)) = self.launch_form.created else {
            return;
        };
        let elapsed = (ctx.input(|i| i.time) - at) as f32;
        let animate = ctx.style().animation_time > 0.;
        let fade = if animate { 0.2 } else { 0. };
        if elapsed >= 2.6 + fade {
            self.launch_form.created = None;
            return;
        }
        let opacity = if elapsed < fade {
            easing::ease(elapsed / fade)
        } else if elapsed < 2.6 {
            1.
        } else {
            1. - easing::ease((elapsed - 2.6) / fade)
        };
        if (fade..2.6).contains(&elapsed) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(2.6 - elapsed));
        } else {
            ctx.request_repaint()
        }
        let l = usize::from(self.w.prefs["locale"] == "en");
        let label = if kind == 0 {
            settings::text("terminalStarted", l).to_owned()
        } else {
            format!(
                "{}: {}",
                settings::text("sessionStarted", l),
                APPS[kind].to_lowercase()
            )
        };
        let px = ctx.zoom_factor().recip();
        let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("session-created")));
        let text = p.layout_no_wrap(label, fonts::strong(14. * px), WHITE);
        let rect = Rect::from_center_size(
            ctx.screen_rect().center_bottom() - vec2(0., 36. * px + text.size().y * 0.5),
            text.size() + vec2(34., 24.) * px,
        );
        p.rect_filled(
            rect,
            (11. * px) as u8,
            Color32::from_rgba_unmultiplied(37, 38, 48, 240).gamma_multiply(opacity),
        );
        p.galley_with_override_text_color(
            rect.min + vec2(17., 12.) * px,
            text,
            WHITE.gamma_multiply(opacity),
        );
    }

    pub fn launch_dialog(&mut self, ctx: &Context) {
        let Some(kind) = self.launch else {
            self.launch_notice(ctx);
            return;
        };
        if matches!(kind, NOTE | FILES)
            || (kind == 0 && !self.w.targets.iter().any(|t| t.kind == 0))
        {
            self.direct(ctx, kind);
            return;
        }
        let l = usize::from(self.w.prefs["locale"] == "en");
        let colors = controls::palette(&self.w.prefs);
        let form = &mut self.launch_form;
        let busy = form.starting.is_some();
        if !form.shade.dialog(ctx, "launch") {
            return;
        }
        if form.dir.is_none() {
            form.dir = Some(self.w.directory.clone());
            if kind == 5 {
                form.profiles = hermes::names();
            }
        }
        let mut cancelled = false;
        let mut start = false;
        let mut update = false;
        let provider = APPS[kind].to_lowercase();
        let warned = acknowledged(&self.w.prefs, &provider);
        let screen = ctx.screen_rect();
        let px = ctx.zoom_factor().recip();
        let compact = screen.width() < 690. * px || screen.height() < 610. * px;
        let margin = ((if compact { 14. } else { 28. }) * px).round() as i8;
        let vertical = ((if compact { 14. } else { 26. }) * px).round() as i8;
        let size = (screen.width() - margin as f32 * 2. - 42. * px).min(804. * px);
        let ink = colors.contrast();
        let align = match self.w.prefs["systemWindowPosition"].as_str() {
            Some("left") => Align2::LEFT_CENTER,
            Some("right") => Align2::RIGHT_CENTER,
            _ => Align2::CENTER_CENTER,
        };
        let popup=Modal::new("launch".into()).area(Modal::default_area("launch".into()).fade_in(false).anchor(align,vec2(0.,crate::titlebar::height(ctx)*0.5)))
            .backdrop_color(Color32::TRANSPARENT).frame(Frame::new().fill(colors.accent.gamma_multiply(form.shade.opacity)).corner_radius((27.*px).round() as u8).inner_margin(Margin::symmetric(margin,vertical)).shadow(controls::popup_shadow(&self.w.prefs,form.shade.opacity)))
            .show(ctx,|ui|{
            ui.multiply_opacity(form.shade.opacity);
            ui.set_width(size);
            ui.set_max_height((screen.height()-2.*margin as f32-38.).max(180.));
            ui.visuals_mut().override_text_color=Some(ink);
            ui.spacing_mut().item_spacing=vec2(9.,9.)*px;
            ui.visuals_mut().extreme_bg_color=Color32::from_white_alpha(140);
            ui.visuals_mut().widgets.inactive.weak_bg_fill=Color32::from_white_alpha(84);
            ui.visuals_mut().widgets.hovered.weak_bg_fill=Color32::from_white_alpha(138);
            let close=Rect::from_min_size(ui.cursor().min+vec2(size-26.*px,-8.*px),Vec2::splat(34.*px));
            let quit = ui.interact(close,ui.id().with("launch-close"),Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let hot=easing::hover(&quit,0.15);
            ui.painter().rect_filled(close,(10.*px).round() as u8,Color32::from_white_alpha((44.+84.*hot) as u8));
            glyph(ui.painter(),close.center(),"close",16.*px,ink.gamma_multiply(0.72+0.28*hot));
            if quit.clicked(){cancelled=true;}
            if busy {
                ui.visuals_mut().disabled_alpha=1.;
                ui.disable();
            }
            ui.add_space(36.*px);
            let _scroll=ScrollArea::vertical().max_height((screen.height()-89.-2.*margin as f32).max(180.)).auto_shrink([false,true]).show(ui,|ui|{
                let (row,_)=ui.allocate_exact_size(vec2(ui.available_width(),72.*px),Sense::hover());
                let logo=Rect::from_min_size(row.min,Vec2::splat(72.*px));
                ui.painter().rect_filled(logo,18.,Color32::from_white_alpha(130));
                if kind==0{glyph(ui.painter(),logo.center(),"terminal",40.,BASE);}
                else{self.skin.provider(ui.painter(),kind,logo.center(),52.*px);}
                let folder=row.with_min_x(logo.right()+14.*px);
                if let Some((_, resume)) = form.restart {
                    let title = if resume { ["Продолжить диалог","Continue conversation"][l] } else { ["Перезапустить","Restart"][l] };
                    let mut label = title.to_owned();
                    if resume && !form.thread.is_empty() {
                        label.push_str(&format!(" · {}", form.thread));
                    }
                    let path = form.dir.as_deref().unwrap_or_default();
                    ui.painter().rect_filled(folder,18.,Color32::from_white_alpha(156));
                    for (y,text) in [(-12.,label.as_str()),(12.,path)] {
                        let line=card_summary::line(ui.painter(),text,fonts::strong(15.*px),ink,(folder.width()-32.*px).max(1.),0.);
                        ui.painter().galley(folder.left_center()+vec2(16.,y-9.)*px,line,ink);
                    }
                    ui.interact(folder,ui.id().with("restart-folder"),Sense::hover()).on_hover_text(format!("{label}\n{path}"));
                } else {
                let paste=folder.with_min_x(folder.max.x-124.*px);
                let select=folder.with_max_x(paste.left());
                ui.painter().rect_filled(folder,18.,Color32::from_white_alpha(156));
                let action=ui.interact(select,ui.id().with("folder"),Sense::click()).on_hover_text(["Выбрать папку","Choose a folder"][l]);
                ui.painter().rect_filled(select,CornerRadius{nw:18,sw:18,..Default::default()},Color32::from_white_alpha((84.*easing::hover(&action,0.15)) as u8));
                glyph(ui.painter(),select.left_center()+vec2(27.,0.)*px,"folder",28.*px,ink);
                glyph(ui.painter(),select.right_center()-vec2(23.,0.)*px,"chevron-down",17.*px,ink);
                let field=select.shrink2(vec2(60.,6.)*px);
                let draw=ui.painter().with_clip_rect(select.shrink2(vec2(48.,3.)).intersect(ui.clip_rect()));
                draw.text(field.min+vec2(3.,14.)*px,Align2::LEFT_CENTER,["ПАПКА ПРОЕКТА","PROJECT FOLDER"][l],fonts::strong(10.*px),ink.gamma_multiply(0.58));
                let edit_path=action.secondary_clicked()||ui.input(|i|i.modifiers.command&&i.key_pressed(Key::L));
                if edit_path{form.manual=true;}
                if form.manual{
                    let edit=ui.put(field.with_min_y(field.top()+24.),TextEdit::singleline(form.dir.as_mut().unwrap()).frame(false).char_limit(4096));
                    if edit_path{edit.request_focus();}
                    if edit.gained_focus(){form.error.clear();}
                    if edit.lost_focus(){form.manual=false;}
                }else{
                    draw.text(field.left_center()+vec2(3.,10.)*px,Align2::LEFT_CENTER,form.dir.as_deref().unwrap_or_default(),fonts::strong(18.*px),ink);
                    if action.clicked()&&let Some(path)=workshop::folder(){form.dir=Some(path.display().to_string());form.error.clear();}
                }
                let paste_btn=ui.interact(paste,ui.id().with("paste"),Sense::click());
                ui.painter().rect_filled(paste,CornerRadius{ne:18,se:18,..Default::default()},Color32::from_white_alpha((68.+74.*easing::hover(&paste_btn,0.15)) as u8));
                glyph(ui.painter(),paste.center()-vec2(0.,10.)*px,"copy",19.*px,ink);
                ui.painter().text(paste.center()+vec2(0.,14.)*px,Align2::CENTER_CENTER,["ВСТАВИТЬ ПУТЬ","PASTE PATH"][l],fonts::strong(10.*px),ink);
                if paste_btn.clicked(){
                    let value=arboard::Clipboard::new().ok().and_then(|mut c|c.get_text().ok());
                    if let Some(path)=value.and_then(|v|projects::clipboard(&v)){form.dir=Some(path);form.error.clear()}
                    else{form.error=settings::text("clipboardPathMissing",l).into();}
                }
                update|=project_picker(ui,form,&mut self.w.prefs["projectHistory"],l,colors);
                if let Some(thread)=&self.w.next_thread{ui.label(format!("{} · {thread}",["Продолжить диалог","Resume"][l]));}
                if self.w.targets.iter().any(|t|t.kind==kind){
                    let current=form.environment.and_then(|n|self.w.targets.get(n)).map_or(["На этом компьютере","Local"][l],|t|t.label());
                    let previous=form.environment;
                    ui.add_enabled_ui(!form.resume,|ui|ComboBox::from_id_salt("launch-target").selected_text(current).show_ui(ui,|ui|{
                        ui.selectable_value(&mut form.environment,None,["На этом компьютере","Local"][l]);
                        for(i,t)in self.w.targets.iter().enumerate().filter(|(_,t)|t.kind==kind){
                            if ui.selectable_value(&mut form.environment,Some(i),t.label()).changed() && !t.cwd.is_empty(){
                                form.dir=Some(t.cwd.clone());form.error.clear();
                            }
                        }
                    }));
                    if previous!=form.environment {
                        form.confirm=false;
                        form.thread.clear();form.fork_pi=false;form.reconnect=None;
                    }
                    if form.environment.is_some() && !matches!(kind,0|14){
                        ui.label(["ID диалога в контейнере","Container conversation ID"][l]);
                        let field=ui.add(TextEdit::singleline(&mut form.thread).hint_text(if form.resume{["Введите ID диалога","Enter a conversation ID"][l]}else{["Новый диалог","Start a new conversation"][l]}).char_limit(128).desired_width(ui.available_width()));
                        if form.resume && form.thread.is_empty() && !field.has_focus() && !ui.ctx().wants_keyboard_input(){field.request_focus();}
                        if form.thread.trim().is_empty(){
                            form.fork_pi=false;form.reconnect=None;
                        }else if let Some(t)=form.environment.and_then(|i|self.w.targets.get(i)){
                            if kind==8 {
                                if ui.checkbox(&mut form.fork_pi,["Открыть копию диалога","Open a copy of the conversation"][l]).changed(){form.reconnect=None;}
                                ui.label(RichText::new(["Выбери копию, если прежний Pi ещё работает. У копии будет свой ID.","Choose a copy if the original Pi is still running. The copy gets its own ID."][l]).size(13.).color(colors.muted));
                            }
                            if !form.fork_pi {
                                let stopped=self.w.cards.iter().filter(|c|t.can_reconnect(c)).collect::<Vec<_>>();
                                if !stopped.is_empty(){
                                    let new=["Новая карточка","New card"][l];
                                    let label=stopped.iter().find(|c|Some(c.id)==form.reconnect).map_or(new,|c|c.name.as_str());
                                    ui.label(["Карточка","Card"][l]);
                                    ComboBox::from_id_salt("reconnect-container").selected_text(label).show_ui(ui,|ui|{
                                        ui.selectable_value(&mut form.reconnect,None,new);
                                        for c in stopped {
                                            ui.selectable_value(&mut form.reconnect,Some(c.id),format!("{} · {}",["Восстановить","Reconnect"][l],c.name));
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
                #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                if form.environment.is_none() && !form.resume {
                    crate::plugins::environment::editor(ui,&self.w.plugins,kind,&mut self.options.environment,l);
                }
                if kind==5{
                    ui.horizontal(|ui|{
                        ui.strong(["Профиль Hermes","Hermes profile"][l]);
                        ComboBox::from_id_salt("hermes-profile").selected_text(&self.options.hermes).show_ui(ui,|ui|{
                            for name in &form.profiles{ui.selectable_value(&mut self.options.hermes,name.clone(),name);}
                        });
                    });
                }
                }
                if kind>0&&form.environment.is_none(){
                    if matches!(kind,1|2)&&accounts::has_profiles(&self.w.prefs,&provider){
                        ui.add_enabled_ui(form.restart.is_none(),|ui|accounts::choose(ui,&self.w.prefs,&provider,&mut self.options.account,l));
                    }
                    ui.add_space(4.*px);
                    ui.horizontal(|ui|{
                        let half=(ui.available_width()-9.*px)*0.5;
                        for(i,title)in [["Агент","Agent"][l],["Оркестратор","Orchestrator"][l]].iter().enumerate(){
                            let control=button(ui,half,48.,title,self.options.orchestrator==(i==1),colors,false);
                            #[cfg(any(test,feature="visual-tests"))]{form.roles[i]=Some(control.rect);}
                            if control.clicked(){
                                self.options.orchestrator=i==1;form.error.clear();form.confirm=false;
                            }
                        }
                    });
                }
                let isolation=crate::isolation::enabled(&self.w.prefs);
                let profiles=if kind==0||form.environment.is_some(){vec![]}else{agents::available_profiles(kind,isolation).collect::<Vec<_>>()};
                let enabled=!self.options.orchestrator||crate::control::bridge::supports(kind)&&self.w.prefs["agentControlEnabled"]==true;
                ui.add_space(4.*px);
                let was_bypass=self.options.profile=="yolo";
                let buttons=ui.horizontal_wrapped(|ui|{
                    let width=ui.available_width();let n=profiles.len().max(1);
                    let w=((width-(64.+n as f32*9.)*px)/n as f32).max(76.*px);
                    #[cfg(feature="visual-tests")]form.modes.clear();
                    for profile in profiles{
                        let option=button(ui,w,70.,mode(profile,l),self.options.profile==profile,colors,false);
                        #[cfg(feature="visual-tests")]form.modes.push((profile,option.rect));
                        if option.clicked(){
                            self.options.profile=profile.into();form.confirm=false;form.error.clear();
                        }
                    }
                    let submit=ui.add_enabled_ui(enabled && !busy,|ui|{
                        if busy {ui.multiply_opacity(0.55);}
                        button(ui,if kind==0{width}else{64.*px},70.,if kind==0{["Открыть терминал","Open terminal"][l]}else{""},true,colors,busy)
                    }).inner;
                    #[cfg(any(test,feature="visual-tests"))]{form.go=Some(submit.rect);}
                    if submit.clicked(){start=true}
                });
                if enabled&&self.options.profile!="yolo"&&ui.input(|i|i.key_pressed(Key::Enter)&&!i.modifiers.any())&&!ctx.wants_keyboard_input()&&!form.confirm{start=true}
                let codex_bypass = kind == 1 && form.environment.is_none() && self.options.profile == "yolo";
                let mut feedback = buttons.response.rect;
                if codex_bypass {
                    feedback = feedback.union(codex_warning(ui, l, px, isolation, warned, form.confirm));
                }
                if !form.error.is_empty() {
                    let error = ui.label(RichText::new(&form.error)
                        .font(fonts::strong(13. * px))
                        .color(Color32::from_rgb(89, 23, 20)));
                    feedback = feedback.union(error.rect);
                }
                if (codex_bypass && !was_bypass) || (!form.error.is_empty() && !form.error_shown) {
                    ui.scroll_to_rect(feedback, None);
                }
                form.error_shown = !form.error.is_empty();
                if kind>0{
                    if form.environment.is_none(){
                        if self.options.orchestrator && role_note(ui,&self.w.prefs,kind,l,colors) {
                            self.w.prefs["agentControlEnabled"]=json!(true);
                            update=true;
                        }
                        let profile=self.options.profile.as_str();
                        let warning=self.options.needs_confirmation(kind);
                        let danger=profile=="yolo";
                        if !codex_bypass && (!danger || !warned) {
                            let title=if danger { controls::rgb(0x5c3730) } else { ink };
                            let detail=if danger {title.gamma_multiply(0.75)} else {title};
                            note_frame(ui,danger,if warning && form.confirm{140}else{0},|ui|{
                                ui.label(note_text(help(kind,profile,l),title,danger,px));
                                if profile!="normal" && !(danger && matches!(kind,8|13)) {
                                    let note=if danger {
                                        settings::text(if isolation{"bypassInsideIsolation"}else{"bypassWithoutIsolation"},l)
                                    }else if isolation{
                                        settings::text("isolationNoteOn",l)
                                    }else{settings::text("isolationNoteOff",l)};
                                    ui.label(note_text(note,detail,false,px));
                                }
                                if danger && kind==4 {
                                    ui.label(note_text(settings::text("bypassNoteKimi",l),detail,false,px));
                                }
                                if warning {
                                    ui.label(note_text(settings::text(if form.confirm{"dangerousFirstUse"}else{"confirmLaunch"},l),detail,false,px));
                                }
                            });
                        }
                    }
                    if ui.interact(logo,ui.id().with("options"),Sense::click()).on_hover_text(["Параметры запуска","Launch options"][l]).clicked(){form.advanced = !form.advanced;}
                    if form.advanced {self.options.controls(ui,kind,l);}
                    #[cfg(any(not(target_os="linux"),feature="linux-webkit"))]
                    if form.environment.is_none(){
                        form.plugins.show(ui,&self.w.plugins,&mut self.options,kind,l,colors);
                    }
                }
            });
            #[cfg(test)]{form.overflow=_scroll.content_size.y-_scroll.inner_rect.height();}
        });
        if update {
            self.changed(ctx);
        }
        if cancelled || popup.should_close() {
            self.launch_form = Default::default();
            self.launch = None;
            self.w.next_thread = None;
            self.options = Default::default();
            return;
        }
        let form = &mut self.launch_form;
        if let Some(card) = form.starting.as_deref_mut() {
            let Some(Starting::Local(rx, since)) = card.preparing.as_deref() else {
                unreachable!()
            };
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(std::io::Error::other(
                    ["Запуск прерван", "Session launch interrupted"][l],
                )),
            };
            let since = *since;
            let mut card = *form.starting.take().unwrap();
            card.preparing = None;
            card.finish_start(result, since);
            if card.session.is_some() {
                self.session_created(ctx, card);
            } else {
                form.error = card.error;
                form.confirm = false;
                ctx.request_repaint();
            }
            return;
        }
        if !start {
            return;
        }
        form.error_shown = false;
        let Some(path) = form.dir.as_deref().and_then(projects::normalize_directory) else {
            form.error = ["Папка недоступна", "Folder unavailable"][l].into();
            return;
        };
        if let Some((id, _)) = form.restart
            && !self.w.cards.iter().any(|card| {
                card.id == id
                    && card.kind == kind
                    && card.dir == path
                    && card.options.account == self.options.account
                    && card.options.hermes == self.options.hermes
                    && card.thread.as_deref().unwrap_or_default() == form.thread
                    && card.preparing.is_none()
                    && card.session.as_ref().is_none_or(|s| s.closed())
            })
        {
            form.error = [
                "Карточка изменилась. Откройте её заново.",
                "Card changed. Open it again.",
            ][l]
                .into();
            return;
        }
        let local_warning = form.environment.is_none() && self.options.needs_confirmation(kind);
        if local_warning {
            if self.openani.live()
                || self.panel.devices.tablet_active()
                || self.options.initial.is_some()
                || self.options.lineage.is_some()
                || self.options.controlled
                || self.options.environment.is_some()
            {
                form.error = [
                    "Доступно только для самостоятельного локального запуска.",
                    "Requires an independent local launch.",
                ][l]
                    .into();
                return;
            }
            if !form.confirm && (self.options.profile != "yolo" || !warned) {
                form.confirm = true;
                return;
            }
            self.options.confirmed = true;
        }
        let target = form
            .environment
            .and_then(|i| self.w.targets.get(i))
            .cloned();
        if form.environment.is_some() && target.as_ref().is_none_or(|t| t.kind != kind) {
            form.error = [
                "Профиль контейнера недоступен",
                "Container profile unavailable",
            ][l]
                .into();
            return;
        }
        if target.is_some()
            && (!self.options.plugins.is_empty() || self.options.environment.is_some())
        {
            form.error=["Параметры плагина выбраны для локального запуска. Вернитесь в «Этот компьютер» или отключите их.","Plugin options apply to local launches. Choose This computer or deselect them."][l].into();
            return;
        }
        if let Some(t) = &target
            && !form.fork_pi
            && !form.thread.trim().is_empty()
        {
            if t.thread_in_use(&self.w.cards, form.thread.trim()) {
                form.error = [
                    "Этот диалог уже открыт в другой карточке.",
                    "This conversation is already open in another card.",
                ][l]
                    .into();
                return;
            }
            if let Some(id) = form.reconnect {
                if !t.host_path(&path)
                    || self.w.reconnect_target(id, t, form.thread.trim()).is_err()
                {
                    form.error = [
                        "Проверьте ID диалога и выберите остановленную карточку в том же проекте.",
                        "Check the conversation ID and choose a stopped card in the same project.",
                    ][l]
                        .into();
                    return;
                }
                self.launch = None;
                self.launch_form = Default::default();
                self.w.next_thread = None;
                self.options = Default::default();
                self.restart_card(id, true, ctx);
                self.jump = Some(id);
                self.focus = Some(id);
                return;
            }
        }
        let previous = self.w.next_thread.clone();
        if target.is_some() && (form.resume || !form.thread.trim().is_empty()) {
            let id = form.thread.trim();
            if crate::history::resume_args(kind, id).is_none() {
                form.error = [
                    "Укажите действительный ID диалога",
                    "Enter a valid conversation ID",
                ][l]
                    .into();
                return;
            }
            self.w.next_thread = Some(id.to_owned());
        }
        if let Some(t) = &target
            && !t.host_path(&path)
        {
            form.error = [
                "Папка не совпадает с профилем контейнера",
                "Project folder does not match the container profile",
            ][l]
                .into();
            self.w.next_thread = previous;
            return;
        }
        let mut options = if target.is_some() {
            self.options.for_container()
        } else {
            self.options.clone()
        };
        self.options.confirmed = false;
        options.fork_pi =
            target.is_some() && kind == 8 && form.fork_pi && !form.thread.trim().is_empty();
        options.local_client = target.is_none() && options.environment.is_none();
        // The user acknowledges this CLI on the second explicit submit, independently of its role.
        let first_use = local_warning && self.options.profile == "yolo" && !warned && form.confirm;
        if first_use {
            remember_warning(&mut self.w.prefs, &provider);
        }
        if let Some((id, resume)) = form.restart {
            self.launch = None;
            self.launch_form = Default::default();
            self.options = Default::default();
            self.restart_with(id, resume, ctx, reopen::Request::Selected(&options));
            self.jump = Some(id);
            self.focus = Some(id);
            return;
        }
        let old_dir = std::mem::replace(&mut self.w.directory, path.display().to_string());
        let card = self.w.prepare_target(kind, ctx, target, options);
        self.w.directory = old_dir;
        self.w.next_thread = previous;
        match card {
            Some(card) if matches!(card.preparing.as_deref(), Some(Starting::Local(..))) => {
                form.error.clear();
                form.starting = Some(Box::new(card));
            }
            Some(card) if card.session.is_some() || card.preparing.is_some() => {
                self.session_created(ctx, card);
                return;
            }
            other => {
                form.error = other.map_or_else(
                    || ["Нет места на холсте", "Canvas full"][l].into(),
                    |c| c.error,
                );
                form.confirm = false;
            }
        }
        if first_use {
            self.changed(ctx)
        }
    }
}

#[test]
fn all_offered_profiles_have_localized_titles_and_notes() {
    for i in 1..APPS.len() {
        for name in agents::available_profiles(i, true) {
            assert_ne!(mode(name, 0), mode(name, 1), "{name}");
            assert_ne!(help(i, name, 0), help(i, name, 1), "{name}");
            assert!(!help(i, name, 0).is_empty());
            assert!(!help(i, name, 1).is_empty());
        }
    }
}

#[test]
fn provider_notices_do_not_change_default_profiles_or_authorize_automatic_launch() {
    let mut prefs = settings::defaults();
    assert!(!acknowledged(&prefs, "codex"));
    remember_warning(&mut prefs, "codex");
    remember_warning(&mut prefs, "codex");
    assert!(acknowledged(&prefs, "codex"));
    assert!(!acknowledged(&prefs, "claude"));
    assert_eq!(prefs["acknowledgedDangerousProfiles"], json!(["codex"]));
    prefs["defaultLaunchProfile"] = json!("plan");
    prefs["defaultLaunchProfiles"]["codex"] = json!("yolo");
    assert_eq!(agents::Launch::for_kind(1, &prefs).profile, "normal");
    assert_eq!(agents::Launch::for_dialog(1, &prefs).profile, "plan");
    let launch: agents::Launch =
        serde_json::from_value(json!({"profile":"yolo","confirmed":true})).unwrap();
    assert!(launch.args(1).is_err());
    let saved = serde_json::to_value(&launch).unwrap();
    assert!(saved.get("confirmed").is_none());
}
