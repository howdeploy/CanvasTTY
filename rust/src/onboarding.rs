use crate::{settings::text, *};
use serde_json::Value;

use crate::agents::{KINDS, choose_provider};
const THEMES: [(&str, &str, [u32; 3]); 4] = [
    (
        "sage",
        "onboardingThemeClassic",
        [0xaaa7a2, 0xb8cf99, 0x242a27],
    ),
    (
        "lilac",
        "onboardingThemeLilac",
        [0xb8adb9, 0xd5a2c9, 0x292431],
    ),
    (
        "night",
        "onboardingThemeNight",
        [0x222632, 0x7eb8da, 0x161922],
    ),
    (
        "slate",
        "onboardingThemeSlate",
        [0x262b36, 0xb8cf99, 0x1b1f27],
    ),
];

fn option(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    r: Rect,
    label: &str,
    on: bool,
    c: controls::Palette,
) -> bool {
    let hit = ui.interact(r, Id::new(id), Sense::click());
    hit.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, label));
    ui.painter().rect_filled(r, 10., c.soft);
    ui.painter().rect_stroke(
        r,
        10.,
        (
            if on { 2. } else { 1. },
            if on {
                c.accent
            } else {
                Color32::from_white_alpha(if hit.hovered() || hit.has_focus() {
                    88
                } else {
                    27
                })
            },
        ),
        StrokeKind::Inside,
    );
    hit.clicked()
}
fn caption(ui: &mut Ui, key: &str, l: usize, c: controls::Palette) {
    ui.label(
        RichText::new(text(key, l).to_uppercase())
            .font(fonts::strong(10.5))
            .color(c.muted),
    );
}
fn themes(ui: &mut Ui, p: &mut Value, l: usize, c: controls::Palette) -> bool {
    let mut changed = false;
    caption(ui, "language", l, c);
    if let Some(i) = controls::segments(ui, c, &["Русский", "English"], Some(l), 2) {
        p["locale"] = json!(["ru", "en"][i]);
        changed = true;
    }
    ui.add_space(7.);
    caption(ui, "palette", l, c);
    let columns = if ui.available_width() < 450. { 2 } else { 4 };
    let w = (ui.available_width() - 9. * (columns - 1) as f32) / columns as f32;
    for row in THEMES.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 9.;
            for &(key, label, rgb) in row {
                let (rect, _) = ui.allocate_exact_size(vec2(w, 72.), Sense::hover());
                let title = text(label, l);
                let palette = if key == "slate" { "night" } else { key };
                let on = p["palette"] == palette
                    && p["canvasColor"] == key
                    && p["canvasBackground"] == "none";
                if option(ui, ("theme", key), rect, title, on, c) {
                    p["palette"] = json!(palette);
                    p["canvasColor"] = json!(key);
                    p["canvasBackground"] = json!("none");
                    changed = true;
                }
                let colors = rect.shrink(10.).with_max_y(rect.top() + 40.);
                for (n, v) in rgb.into_iter().enumerate() {
                    let left = if n == 0 { 7 } else { 0 };
                    let right = if n == 2 { 7 } else { 0 };
                    let part = colors.width() * 0.3;
                    let r = match n {
                        0 => colors.with_max_x(colors.left() + part * 1.33),
                        1 => colors
                            .with_min_x(colors.left() + part * 1.33)
                            .with_max_x(colors.right() - part),
                        _ => colors.with_min_x(colors.right() - part),
                    };
                    ui.painter().rect_filled(
                        r,
                        CornerRadius {
                            nw: left,
                            sw: left,
                            ne: right,
                            se: right,
                        },
                        controls::rgb(v),
                    );
                }
                ui.painter().text(
                    rect.left_bottom() + vec2(10., -17.),
                    Align2::LEFT_CENTER,
                    title,
                    fonts::strong(12.),
                    c.fg,
                );
            }
        });
    }
    changed
}
fn providers(
    ui: &mut Ui,
    p: &mut Value,
    l: usize,
    c: controls::Palette,
    skin: &mut Skin,
    panel: &mut settings::Panel,
) -> bool {
    if panel.detected.is_empty() {
        panel.scan(p);
    }
    ui.horizontal(|ui| {
        caption(ui, "homeLauncherAgents", l, c);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(
                    Button::new(
                        RichText::new(text("agentCliRecheck", l))
                            .font(fonts::strong(11.5))
                            .color(c.fg),
                    )
                    .frame(false),
                )
                .clicked()
            {
                panel.scan(p);
            }
        });
    });
    let columns = if ui.available_width() < 470. { 1 } else { 2 };
    let w = (ui.available_width() - 7. * (columns - 1) as f32) / columns as f32;
    let mut changed = false;
    for row in KINDS.chunks(columns) {
        ui.horizontal(|ui|{
            ui.spacing_mut().item_spacing.x=7.;
            for &kind in row{
                let available=panel.detected.get(kind).is_some_and(|name|name!="—");
                let key=APPS[kind].to_ascii_lowercase();
                let label=launcher::label(kind,l);
                let enabled=available&&p["homeLauncherProviders"].as_array().is_some_and(|list|list.iter().any(|v|v==&key));
                let (r,_)=ui.allocate_exact_size(vec2(w,45.),Sense::hover());
                ui.scope_builder(UiBuilder::new().id_salt(("agent",kind)).max_rect(r),|ui|{
                    if !available{ui.disable();ui.set_opacity(0.52)}
                    ui.painter().rect_filled(r,9.,c.soft);
                    ui.painter().rect_stroke(r,9.,(1.,Color32::from_white_alpha(19)),StrokeKind::Inside);
                    skin.provider(ui.painter(),kind,r.left_center()+vec2(24.,0.),25.);
                    ui.painter().text(r.left_center()+vec2(46.,-6.),Align2::LEFT_CENTER,label,fonts::strong(12.),c.fg);
                    ui.painter().text(r.left_center()+vec2(46.,8.),Align2::LEFT_CENTER,text(if available{"onboardingAgentFound"}else{"onboardingAgentMissing"},l),FontId::proportional(10.),c.muted);
                    let mut v=json!({"palette":p["palette"],"appSkin":p["appSkin"],"enabled":enabled});
                    let at=Rect::from_center_size(r.right_center()-vec2(32.,0.),vec2(40.,22.));
                    ui.scope_builder(UiBuilder::new().max_rect(at),|ui|{
                        if appearance::switch(ui,&mut v,"enabled") && available{
                            choose_provider(p,&key,!enabled);changed=true;
                        }
                    });
                });
            }
        });
    }
    changed
}
fn navigation(ui: &mut Ui, p: &mut Value, l: usize, c: controls::Palette) -> bool {
    let mut changed = false;
    let width = (ui.available_width() - 10.) / 2.;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.;
        for (mouse, title, desc) in [
            (true, "onboardingNavMouseTitle", "onboardingNavMouseDesc"),
            (
                false,
                "onboardingNavTrackpadTitle",
                "onboardingNavTrackpadDesc",
            ),
        ] {
            let (r, _) = ui.allocate_exact_size(
                vec2(width, if width < 227. { 110. } else { 74. }),
                Sense::hover(),
            );
            if option(
                ui,
                title,
                r,
                text(title, l),
                p["useScrollWheelToZoom"] == mouse,
                c,
            ) {
                p["useScrollWheelToZoom"] = json!(mouse);
                changed = true;
            }
            let area = r.shrink(12.);
            let pen = ui.painter().with_clip_rect(ui.clip_rect().intersect(area));
            pen.text(
                area.min,
                Align2::LEFT_TOP,
                text(title, l),
                fonts::strong(13.),
                c.fg,
            );
            let g = pen.layout(
                text(desc, l).into(),
                FontId::proportional(11.5),
                c.muted,
                area.width(),
            );
            pen.galley(area.min + vec2(0., 19.), g, c.muted);
        }
    });
    ui.add_space(5.);
    let key = shortcuts::display(
        p["shortcuts"]["home"].as_str().unwrap_or_default(),
        cfg!(target_os = "macos"),
    );
    let home = if key.is_empty() {
        [
            "Перетаскивай пустой фон. Чтобы вернуться на HOME, нажми на домик.",
            "Drag the background. Click the house icon to return to HOME.",
        ][l]
            .to_owned()
    } else {
        [
            "Перетаскивай пустой фон. Для возврата на HOME нажми {key}.",
            "Drag the background. Press {key} to return to HOME.",
        ][l]
            .replace("{key}", &key)
    };
    for (icon, title, body) in [
        ("home", "onboardingTipMoveTitle", home.as_str()),
        (
            "terminal",
            "onboardingTipMenuTitle",
            text("onboardingTipMenuDesc", l),
        ),
    ] {
        let hint = ui.painter().layout(
            body.into(),
            FontId::proportional(10.5),
            c.muted,
            (ui.available_width() - 58.).max(1.),
        );
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), (hint.size().y + 36.).max(49.)),
            Sense::hover(),
        );
        ui.painter().rect_filled(r, 9., c.soft.gamma_multiply(0.8));
        let center = r.left_center() + vec2(24., 0.);
        ui.painter().rect_filled(
            Rect::from_center_size(center, Vec2::splat(26.)),
            7.,
            c.accent,
        );
        glyph(ui.painter(), center, icon, 15., BASE);
        ui.painter().text(
            r.min + vec2(47., 16.),
            Align2::LEFT_CENTER,
            text(title, l),
            fonts::strong(12.),
            c.fg,
        );
        ui.painter().galley(r.min + vec2(47., 26.), hint, c.muted);
    }
    changed
}

impl Canvas {
    pub fn wizard(&mut self, ctx: &Context) {
        let Some(step) = self.panel.wizard else {
            return;
        };
        let c = controls::palette(&self.w.prefs);
        let l = usize::from(self.w.prefs["locale"] == "en");
        let width = (ctx.screen_rect().width() - 78.).clamp(290., 662.);
        let mut changed = false;
        let mut finish = false;
        let area = Modal::default_area("onboarding".into()).anchor(
            Align2::CENTER_CENTER,
            vec2(0., crate::titlebar::height(ctx) * 0.5),
        );
        let r = Modal::new("onboarding".into())
            .area(area)
            .backdrop_color(Color32::TRANSPARENT)
            .frame(
                Frame::new()
                    .fill(c.base)
                    .corner_radius(17.)
                    .inner_margin(Margin::symmetric(20, 14))
                    .stroke((1., Color32::from_white_alpha(28))),
            )
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.visuals_mut().override_text_color = Some(c.fg);
                ui.spacing_mut().item_spacing = vec2(8., 7.);
                ui.horizontal(|ui| {
                    Frame::new()
                        .fill(c.accent)
                        .corner_radius(14.)
                        .inner_margin(Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(text("onboardingWelcomeBadge", l).to_uppercase())
                                    .font(fonts::strong(10.))
                                    .color(BASE),
                            );
                        });
                    ui.label(
                        RichText::new(
                            text("onboardingStepLabel", l)
                                .replace("{current}", &(step + 1).to_string())
                                .replace("{total}", "4"),
                        )
                        .color(c.muted)
                        .size(11.),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(text("onboardingSkip", l))
                                        .font(fonts::strong(11.))
                                        .color(c.muted),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            finish = true
                        }
                    });
                });
                let (r, _) = ui.allocate_exact_size(vec2(width, 4.), Sense::hover());
                let slot = (r.width() + 6.) / 4.;
                for i in 0..4 {
                    ui.painter().rect_filled(
                        Rect::from_min_size(r.min + vec2(i as f32 * slot, 0.), vec2(slot - 6., 4.)),
                        2.,
                        if i == step {
                            c.accent
                        } else if i < step {
                            c.accent.gamma_multiply(0.55)
                        } else {
                            Color32::from_white_alpha(36)
                        },
                    );
                }
                ui.add_space(9.);
                ScrollArea::vertical()
                    .id_salt(("wizard", step))
                    .max_height((ctx.screen_rect().height() - 210.).max(100.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let title = [
                            "onboardingStep1Title",
                            "onboardingStep2Title",
                            "defaultLaunchProfile",
                            "onboardingStep3Title",
                        ][step as usize];
                        ui.label(RichText::new(text(title, l)).font(fonts::strong(19.)));
                        ui.add_space(6.);
                        changed |= match step {
                            0 => themes(ui, &mut self.w.prefs, l, c),
                            1 => providers(
                                ui,
                                &mut self.w.prefs,
                                l,
                                c,
                                &mut self.skin,
                                &mut self.panel,
                            ),
                            2 => agents::defaults(ui, &mut self.w.prefs, false),
                            _ => navigation(ui, &mut self.w.prefs, l, c),
                        }
                    });
                ui.add_space(10.);
                let (foot, _) = ui.allocate_exact_size(vec2(width, 40.), Sense::hover());
                let bg = foot.expand2(vec2(20., 14.));
                ui.painter().rect_filled(
                    bg,
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: 17,
                        se: 17,
                    },
                    Color32::from_white_alpha(7),
                );
                ui.painter()
                    .hline(bg.x_range(), bg.top(), (1., Color32::from_white_alpha(24)));
                if step > 0
                    && nav_button(
                        ui,
                        "wizard-back",
                        foot.with_max_x(foot.left() + 65.).shrink2(vec2(0., 4.)),
                        text("onboardingBack", l),
                        c.soft,
                        c.fg,
                    )
                {
                    self.panel.wizard = Some(step - 1)
                }
                let next = if step == 3 {
                    "onboardingFinish"
                } else {
                    "onboardingNext"
                };
                if nav_button(
                    ui,
                    "wizard-next",
                    foot.with_min_x(foot.right() - if step == 3 { 113. } else { 65. })
                        .shrink2(vec2(0., 4.)),
                    text(next, l),
                    c.accent,
                    BASE,
                ) {
                    if step == 3 {
                        finish = true
                    } else {
                        self.panel.wizard = Some(step + 1)
                    }
                }
            });
        if finish || r.should_close() {
            self.panel.wizard = None;
            self.w.prefs["onboardingCompleted"] = json!(true);
            self.jump = Some(HOME);
            changed = true
        }
        if changed {
            appearance::theme(ctx, &self.w.prefs);
            self.changed(ctx)
        }
    }
}
fn nav_button(ui: &mut Ui, id: &str, rect: Rect, title: &str, bg: Color32, fg: Color32) -> bool {
    let r = ui.interact(rect, Id::new(id), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
    ui.painter().rect_filled(
        rect,
        9.,
        if r.hovered() || r.has_focus() {
            bg.gamma_multiply(0.87)
        } else {
            bg
        },
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        title,
        fonts::strong(12.),
        fg,
    );
    r.clicked()
}
#[test]
fn launcher_selection_updates_both_lists() {
    let mut prefs = settings::defaults();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("workspace-v2.json");
    choose_provider(&mut prefs, "codex", false);
    for key in ["homeLauncherProviders", "canvasLauncherItems"] {
        assert!(!prefs[key].as_array().unwrap().contains(&json!("codex")));
    }
    choose_provider(&mut prefs, "codex", true);
    choose_provider(&mut prefs, "codex", true);
    Workspace {
        prefs,
        ..Default::default()
    }
    .save(&path)
    .unwrap();
    let w = Workspace::load(&path).unwrap();
    for key in ["homeLauncherProviders", "canvasLauncherItems"] {
        assert_eq!(
            w.prefs[key]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| *v == "codex")
                .count(),
            1
        );
    }
}
