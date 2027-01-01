use crate::{controls::Palette, timers::Change, *};
use chrono::{Datelike, Local, Timelike};
use serde_json::Value;

const STATS: [(&str, [&str; 2]); 4] = [
    ("pcUptime", ["Время работы ПК", "PC uptime"]),
    (
        "canvasUptime",
        ["Время работы CanvasTTY", "CanvasTTY uptime"],
    ),
    ("activeAgents", ["Активные агенты", "Active agents"]),
    (
        "longestAgentSession",
        ["Топ длинная сессия агента", "Longest agent session"],
    ),
];

fn uptime() -> Option<u64> {
    #[cfg(windows)]
    {
        Some(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000)
    }
    #[cfg(unix)]
    {
        #[cfg(target_os = "linux")]
        let clock = libc::CLOCK_BOOTTIME;
        #[cfg(not(target_os = "linux"))]
        let clock = libc::CLOCK_MONOTONIC;
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        (unsafe { libc::clock_gettime(clock, &mut time) } == 0).then_some(time.tv_sec as u64)
    }
}
fn elapsed(sec: u64, l: usize) -> String {
    let [d, h, m, s] = [["д", "ч", "м", "с"], ["d", "h", "m", "s"]][l];
    match sec {
        86400.. => format!(
            "{}{d} {}{h} {}{m}",
            sec / 86400,
            sec / 3600 % 24,
            sec / 60 % 60
        ),
        3600.. => format!("{}{h} {:02}{m}", sec / 3600, sec / 60 % 60),
        60.. => format!("{}{m} {:02}{s}", sec / 60, sec % 60),
        _ => format!("{sec}{s}"),
    }
}
pub fn has_panel(prefs: &Value) -> bool {
    let c = &prefs["homeTime"];
    prefs["homeClockDesign"] == "new"
        && c["centerClock"] != true
        && (c["clocks"].as_array().is_some_and(|v| v.len() > 1)
            || c["rightPanel"] != "stats" && c["showTimers"] == true
            || c["rightPanel"] != "timers" && STATS.iter().any(|(key, _)| c["stats"][key] != false))
}
pub enum Action {
    Timer(Change),
    Focus(u64),
    Edit,
    Background,
    Clear,
}
pub struct Tile<'a> {
    pub bounds: Rect,
    pub zoom: f32,
    pub color: Color32,
    pub workspace: &'a Workspace,
    pub started: Instant,
}
impl Tile<'_> {
    pub fn draw(&self, ui: &mut Ui) -> Option<Action> {
        let prefs = &self.workspace.prefs;
        let c = &prefs["homeTime"];
        let l = usize::from(prefs["locale"] == "en");
        let modern = prefs["homeClockDesign"] == "new";
        let z = self.zoom;
        let r = self.bounds;
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
        let ink = self.color;
        let local = Local::now();
        let panel = has_panel(prefs);
        let face = if panel { r.with_max_x(r.center().x) } else { r };
        let now = if modern {
            timers::now_in(&c["clocks"][0], local)
        } else {
            local.naive_local()
        };
        let seconds = modern && c["showSeconds"] == true;
        let twelve = modern && c["hour12"] == true;
        let date = (!modern || c["showDate"] != false) && (panel || r.height() > 218. * z);
        let fmt = match (twelve, seconds) {
            (true, true) => "%I:%M:%S",
            (true, false) => "%I:%M",
            (false, true) => "%H:%M:%S",
            (false, false) => "%H:%M",
        };
        let (ratio, min_px, max_px) = match (panel, seconds) {
            (true, true) => (0.064, 24., 62.),
            (true, false) => (0.09, 32., 78.),
            (false, true) => (0.11, 32., 86.),
            (false, false) => (0.16, 42., 112.),
        };
        let px = (r.width() * ratio)
            .clamp(min_px * z, max_px * z)
            .min(r.height() * 0.58)
            .min(face.width() / if seconds { 4.9 } else { 3.3 });
        let mut center = face.center();
        if date {
            center.y -= if panel { 15. } else { 13.4 } * z;
        }
        if modern {
            let label = c["clocks"][0]["label"].as_str().unwrap_or_default();
            if !label.is_empty() {
                center.y += 13. * z;
                p.text(
                    center - vec2(0., px * 0.66 + 9. * z),
                    Align2::CENTER_CENTER,
                    label,
                    fonts::home(prefs, 12. * z),
                    ink,
                );
            }
        }
        fonts::clock_style(
            &p,
            center,
            &now.format(fmt).to_string(),
            px,
            &prefs["homeClockFont"],
            ink,
        );
        let period = if twelve {
            now.format("%p").to_string()
        } else {
            String::new()
        };
        if date || twelve {
            let mut text = if !date {
                String::new()
            } else if l == 0 {
                let day = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"]
                    [now.weekday().num_days_from_monday() as usize];
                let month = [
                    "января",
                    "февраля",
                    "марта",
                    "апреля",
                    "мая",
                    "июня",
                    "июля",
                    "августа",
                    "сентября",
                    "октября",
                    "ноября",
                    "декабря",
                ][now.month0() as usize];
                format!("{day}, {} {month} {} г.", now.day(), now.year())
            } else {
                now.format("%a, %-d %B %Y").to_string()
            };
            if twelve {
                if date {
                    text.push_str(" · ")
                }
                text.push_str(&period)
            }
            p.text(
                center
                    + vec2(
                        0.,
                        if panel {
                            px * 0.64 + 15. * z
                        } else {
                            px * 0.45 + 18.4 * z
                        },
                    ),
                Align2::CENTER_CENTER,
                text,
                fonts::home(prefs, if panel { 12. * z } else { 14. * z }),
                if panel { ink } else { ink.gamma_multiply(0.78) },
            );
        }
        ui.ctx().request_repaint_after(
            Duration::from_secs(if seconds || panel {
                1
            } else {
                60 - u64::from(now.second())
            })
            .saturating_sub(Duration::from_nanos(now.nanosecond().into())),
        );
        let mut action = None;
        let id = ui.make_persistent_id("clock");
        if ui.interact(face, id, Sense::click()).clicked() {
            action = Some(Action::Edit)
        }
        if panel {
            let side = r.with_min_x(face.right()).shrink2(vec2(14. * z, 16. * z));
            let mut list = ui.new_child(
                UiBuilder::new()
                    .id_salt("clock-side")
                    .max_rect(side)
                    .layout(Layout::top_down(Align::Min)),
            );
            list.set_clip_rect(side.intersect(ui.clip_rect()));
            list.spacing_mut().item_spacing = vec2(5. * z, 7. * z);
            list.spacing_mut().interact_size.y = 23. * z;
            list.spacing_mut().button_padding = vec2(6. * z, 3. * z);
            list.visuals_mut().override_text_color = Some(ink);
            list.visuals_mut().widgets.inactive.weak_bg_fill = ink.gamma_multiply(0.11);
            list.style_mut().override_font_id = Some(fonts::strong(11. * z));
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(&mut list, |ui| {
                    for clock in c["clocks"].as_array().into_iter().flatten().skip(1) {
                        let label = clock["label"]
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .or_else(|| clock["timeZone"].as_str())
                            .unwrap_or_default();
                        let time = timers::now_in(clock, local);
                        let mut value = time.format(fmt).to_string();
                        if twelve {
                            value.push_str(&time.format(" %p").to_string())
                        }
                        stat(ui, ink, z, ui.available_width(), label, &value);
                    }
                    let active = STATS.iter().filter(|(k, _)| c["stats"][*k] != false);
                    if c["rightPanel"] != "timers" && active.clone().next().is_some() {
                        ui.label(["Статистика", "Statistics"][l]);
                        let mut total = 0;
                        let mut busy = 0;
                        let mut longest = None;
                        for card in self
                            .workspace
                            .cards
                            .iter()
                            .filter(|c| agents::KINDS.contains(&c.kind))
                        {
                            total += 1;
                            if matches!(control::state(card), "working" | "needs_approval") {
                                busy += 1;
                            }
                            if let Some(session) = &card.session {
                                let entry = (session.closed(), session.started, card.id);
                                if longest.is_none_or(|current| entry < current) {
                                    longest = Some(entry)
                                }
                            }
                        }
                        let width = ((ui.available_width() - ui.spacing().item_spacing.x) * 0.5
                            - 1.)
                            .floor()
                            .max(1.);
                        ui.horizontal_wrapped(|ui| {
                            for &(key, names) in active {
                                let label = match key {
                                    "pcUptime" => ["Работа ПК", "PC uptime"][l],
                                    "canvasUptime" => "CanvasTTY",
                                    "activeAgents" => ["Агенты", "Agents"][l],
                                    _ => names[l],
                                };
                                let value = match key {
                                    "pcUptime" => uptime().map(|s| elapsed(s, l)),
                                    "canvasUptime" => {
                                        Some(elapsed(self.started.elapsed().as_secs(), l))
                                    }
                                    "activeAgents" => Some(format!("{busy} / {total}")),
                                    _ => longest
                                        .map(|(_, start, _)| elapsed(start.elapsed().as_secs(), l)),
                                };
                                let link = key == "longestAgentSession";
                                if stat(
                                    ui,
                                    ink,
                                    z,
                                    if link { 2. * width + 5. * z } else { width },
                                    label,
                                    value.as_deref().unwrap_or("—"),
                                )
                                .clicked()
                                    && link
                                    && let Some((_, _, id)) = longest
                                {
                                    action = Some(Action::Focus(id));
                                }
                            }
                        });
                    }
                    if c["rightPanel"] != "stats" && c["showTimers"] == true {
                        let timers = timers::timers(c);
                        ui.horizontal(|ui| {
                            ui.label(["Таймеры", "Timers"][l]);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                for minutes in [25, 5] {
                                    if ui
                                        .add_enabled(
                                            timers.len() < 8,
                                            Button::new(format!(
                                                "+{minutes} {}",
                                                ["мин", "min"][l]
                                            )),
                                        )
                                        .clicked()
                                    {
                                        let name = if minutes == 25 {
                                            ["Фокус", "Focus"][l]
                                        } else {
                                            ["Перерыв", "Break"][l]
                                        };
                                        action = Some(Action::Timer(Change::Add(
                                            name.into(),
                                            minutes * 60000,
                                            true,
                                        )));
                                    }
                                }
                            });
                        });
                        for (i, timer) in timers.iter().enumerate() {
                            let left = timers::remaining(timer, local.timestamp_millis());
                            let running = timer["status"] == "running" && left > 0;
                            Frame::new()
                                .fill(ink.gamma_multiply(0.06))
                                .corner_radius(10.)
                                .inner_margin((8. * z) as i8)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.set_width(
                                                (ui.available_width() - 101. * z).max(40.),
                                            );
                                            ui.label(timer["label"].as_str().unwrap_or_default());
                                            ui.label(
                                                RichText::new(timers::format_timer(left))
                                                    .font(fonts::code(27. * z)),
                                            );
                                        });
                                        ui.vertical(|ui| {
                                            ui.set_width(88. * z);
                                            let label = if running {
                                                ["Пауза", "Pause"][l]
                                            } else {
                                                ["Старт", "Start"][l]
                                            };
                                            if ui
                                                .add_sized(
                                                    [82. * z, 23. * z],
                                                    Button::new(RichText::new(label).color(BASE))
                                                        .fill(Color32::from_rgb(185, 242, 110)),
                                                )
                                                .clicked()
                                            {
                                                action = Some(Action::Timer(Change::Toggle(i)));
                                            }
                                            ui.horizontal(|ui| {
                                                for (glyph, label, change) in [
                                                    (
                                                        "rotate-ccw",
                                                        ["Сброс", "Reset"],
                                                        Change::Reset(i),
                                                    ),
                                                    ("x", ["Удалить", "Remove"], Change::Remove(i)),
                                                ] {
                                                    if ui
                                                        .add(skin::glyph_button(
                                                            glyph,
                                                            label[l],
                                                            18. * z,
                                                        ))
                                                        .clicked()
                                                    {
                                                        action = Some(Action::Timer(change))
                                                    }
                                                }
                                            });
                                        });
                                    });
                                    let duration = timer["durationMs"].as_i64().unwrap_or(1).max(1);
                                    ui.add(
                                        ProgressBar::new(1. - left as f32 / duration as f32)
                                            .desired_height(4. * z)
                                            .fill(ink),
                                    );
                                });
                        }
                    }
                });
        }
        if ui.rect_contains_pointer(r) {
            for (n, (icon, action_kind, label)) in [
                ("gear", Action::Edit, ["Настройки часов", "Clock settings"]),
                (
                    "image-plus",
                    Action::Background,
                    ["Фон часов", "Clock background"],
                ),
                ("x", Action::Clear, ["Убрать фон", "Remove background"]),
            ]
            .into_iter()
            .enumerate()
            {
                if !modern && n > 0 || n == 2 && prefs["homeClockWallpaper"].is_null() {
                    break;
                }
                let area = Rect::from_center_size(
                    r.right_top() + vec2(-26. - 34. * n as f32, 26.) * z,
                    Vec2::splat(28. * z),
                );
                p.rect_filled(area, (9. * z) as u8, Color32::from_black_alpha(128));
                skin::glyph(&p, area.center(), icon, 16. * z, WHITE);
                if ui
                    .interact(area, id.with(n), Sense::click())
                    .on_hover_text(label[l])
                    .clicked()
                {
                    action = Some(action_kind)
                }
            }
        }
        action
    }
}
fn stat(ui: &mut Ui, ink: Color32, z: f32, width: f32, label: &str, value: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 54. * z), Sense::click());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, (9. * z) as u8, ink.gamma_multiply(0.07));
    p.rect_stroke(
        rect,
        (9. * z) as u8,
        (1., ink.gamma_multiply(0.1)),
        StrokeKind::Inside,
    );
    let x = rect.left_center() + vec2(10. * z, 0.);
    p.text(
        x - vec2(0., 11. * z),
        Align2::LEFT_CENTER,
        label,
        fonts::strong(10. * z),
        ink,
    );
    p.text(
        x + vec2(0., 10. * z),
        Align2::LEFT_CENTER,
        value,
        fonts::code(18. * z),
        ink,
    );
    resp
}

fn toggle(
    ui: &mut Ui,
    colors: Palette,
    options: &mut Value,
    key: &str,
    title: &str,
    hint: &str,
) -> bool {
    Frame::new()
        .fill(colors.soft)
        .stroke((1., Color32::from_white_alpha(18)))
        .corner_radius(10.)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 50.);
                    ui.label(RichText::new(title).font(fonts::strong(13.)));
                    if !hint.is_empty() {
                        ui.label(RichText::new(hint).size(11.).color(colors.muted));
                    }
                });
                appearance::themed_switch(ui, options, key, colors.accent)
            })
            .inner
        })
        .inner
}
fn segment(
    ui: &mut Ui,
    colors: Palette,
    p: &mut Value,
    k: &str,
    label: &str,
    options: &[(&str, &str)],
) -> bool {
    ui.horizontal(|ui| {
        ui.add_sized(
            [ui.available_width() * 0.39, 33.],
            Label::new(RichText::new(label).font(fonts::strong(13.))).halign(Align::Min),
        );
        ui.vertical(|ui| {
            let choices = options.iter().map(|(_, txt)| *txt).collect::<Vec<_>>();
            let active = options
                .iter()
                .position(|(v, _)| p[k] == *v)
                .unwrap_or_default();
            if let Some(idx) = controls::segments(ui, colors, &choices, Some(active), options.len())
            {
                p[k] = json!(options[idx].0);
                return true;
            }
            false
        })
        .inner
    })
    .inner
}
fn title(ui: &mut Ui, label: &str) {
    ui.add_space(4.);
    ui.label(RichText::new(label).font(fonts::strong(14.)));
    ui.add_space(3.);
}
fn new_timer(ui: &mut Ui, c: &mut Value, l: usize, colors: Palette) -> bool {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        for (i, t) in timers::timers(c).iter().enumerate() {
            let label = t["label"].as_str().unwrap_or("");
            let text = format!(
                "{label} · {}",
                timers::format_timer(t["durationMs"].as_i64().unwrap_or(0))
            );
            ui.label(RichText::new(text).font(fonts::strong(12.)));
            if ui
                .small_button("×")
                .on_hover_text(["Удалить", "Remove"][l])
                .clicked()
            {
                change = Some(Change::Remove(i))
            }
        }
    });
    if timers::timers(c).len() < 8 {
        title(ui, ["Новый таймер", "New timer"][l]);
        let id = ui.make_persistent_id("new-timer");
        let (mut name, mut minutes, mut seconds) = ui
            .data(|d| d.get_temp::<(String, i64, i64)>(id))
            .unwrap_or((String::new(), 25, 0));
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 16.) / 4.;
            ui.vertical(|ui| {
                ui.set_width(width * 2.);
                ui.label(["Название таймера", "Timer name"][l]);
                ui.add_sized(
                    [width * 2., 36.],
                    TextEdit::singleline(&mut name).char_limit(48),
                );
            });
            for (value, max, label) in [
                (&mut minutes, 10080, ["Минуты", "Minutes"][l]),
                (&mut seconds, 59, ["Секунды", "Seconds"][l]),
            ] {
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.label(label);
                    ui.add_sized([width, 36.], DragValue::new(value).range(0..=max));
                });
            }
        });
        let ms = (minutes * 60 + seconds) * 1000;
        if ui
            .add_enabled(
                (1000..=604800000).contains(&ms),
                Button::new(["Добавить таймер", "Add timer"][l])
                    .min_size(vec2(ui.available_width(), 34.))
                    .fill(colors.soft)
                    .corner_radius(8.),
            )
            .clicked()
        {
            if name.trim().is_empty() {
                name = ["Таймер", "Timer"][l].into();
            }
            change = Some(Change::Add(std::mem::take(&mut name), ms, false));
        }
        ui.data_mut(|d| d.insert_temp(id, (name, minutes, seconds)));
    }
    ui.label(RichText::new(["До 8 таймеров. Запуск и пауза — на виджете. Отсчёт продолжается при закрытом приложении. Завершение видно после открытия.","Up to 8 timers. Start or pause on the widget. Timers continue while the app is closed."][l]).size(11.5));
    change.is_some_and(|v| timers::change(c, v, Local::now().timestamp_millis()))
}

pub struct ClockSample<'a> {
    pub frame: &'a eframe::Frame,
    pub art: &'a mut Option<workshop::Artwork>,
    pub filter: &'a mut color_fx::Filter,
}
pub fn clock_appearance(
    ui: &mut Ui,
    p: &mut Value,
    l: usize,
    mut sample: Option<&mut ClockSample<'_>>,
    workshop: &mut Option<usize>,
) -> bool {
    let colors = controls::palette(p);
    let mut changed = false;
    let loaded = sample.as_ref().is_some_and(|s| s.art.is_some());
    ui.horizontal_wrapped(|ui| {
        ui.add_sized(
            [ui.max_rect().width() * 0.39, 32.],
            Label::new(
                RichText::new(["Фон часов", "Clock background"][l]).font(fonts::strong(12.5)),
            )
            .halign(Align::Min),
        );
        if ui
            .add(controls::action(
                ["Выбрать изображение", "Choose image"][l],
                colors.accent,
            ))
            .clicked()
        {
            *workshop = Some(2)
        }
        if ui
            .add_enabled(
                !p["homeClockWallpaper"].is_null(),
                controls::action(["Сбросить", "Reset"][l], colors.accent),
            )
            .clicked()
        {
            if let Some(s) = sample.as_mut() {
                *s.art = None
            }
            p["homeClockWallpaper"] = Value::Null;
            changed = true;
        }
    });
    ui.separator();
    changed |= segment(
        ui,
        colors,
        p,
        "homeClockFont",
        ["Шрифт часов", "Clock font"][l],
        &[
            ("mono", ["Моно", "Mono"][l]),
            ("sans", "Sans"),
            ("serif", "Serif"),
            ("pixel", ["Пиксельный", "Pixel"][l]),
        ],
    );
    let (preview, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 97.), Sense::click());
    let fill = crate::appearance::home_accents(p)["clock"]
        .as_str()
        .and_then(|v| Color32::from_hex(v).ok())
        .unwrap_or(Color32::from_rgb(215, 224, 194));
    let mut ink = crate::appearance::home_ink(p, "clock", fill);
    ui.painter().rect_filled(preview, 14., fill);
    if let Some(s) = sample
        && let Some(art) = s.art
    {
        if ui.is_rect_visible(preview) {
            art.draw(
                ui.painter(),
                preview,
                true,
                p["homeClockBackgroundBrightness"].as_f64().unwrap_or(100.) as f32 / 100.,
                Some((
                    s.frame,
                    s.filter,
                    p["homeClockBackgroundContrast"].as_f64().unwrap_or(100.) as f32 / 100.,
                )),
            );
        }
        ink = WHITE;
    }
    fonts::clock_style(
        ui.painter(),
        preview.center(),
        "12:34",
        55.,
        &p["homeClockFont"],
        ink,
    );
    if resp
        .on_hover_text(["Фон часов", "Clock background"][l])
        .clicked()
    {
        *workshop = Some(2);
    }
    for (k, range, labels) in [
        (
            "homeClockBackgroundBrightness",
            10.0..=100.0,
            ["Яркость фона часов", "Clock brightness"],
        ),
        (
            "homeClockBackgroundContrast",
            0.0..=200.0,
            ["Контраст фона часов", "Clock contrast"],
        ),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized(
                [ui.available_width() * 0.39, 32.],
                Label::new(RichText::new(labels[l]).font(fonts::strong(12.))).halign(Align::Min),
            );
            let mut n = p[k].as_f64().unwrap_or(100.);
            let label = format!("{n:.0}%");
            if ui
                .add_enabled_ui(loaded, |ui| {
                    controls::slider(ui, &mut n, range, 1., &label, colors).changed()
                })
                .inner
            {
                p[k] = json!(n);
                changed = true;
            }
        });
    }
    if !loaded {
        ui.label(
            RichText::new(
                [
                    "Выберите изображение для настройки фона часов.",
                    "Choose an image to configure the clock background.",
                ][l],
            )
            .size(11.)
            .color(colors.muted),
        );
    }
    changed
}
impl Canvas {
    pub fn clock_editor(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let p = &mut self.w.prefs;
        let l = usize::from(p["locale"] == "en");
        let colors = controls::palette(p);
        let size =
            (ctx.screen_rect().size() - vec2(32., 80.)).clamp(vec2(290., 200.), vec2(778., 980.));
        let mut changed = false;
        let mut time_changed = false;
        let mut close = false;
        let modal=Modal::new("clock-editor".into()).backdrop_color(Color32::from_black_alpha(140)).frame(Frame::new().fill(colors.base).stroke((1.,colors.soft)).corner_radius(10.)).show(ctx,|ui|{
            ui.set_width(size.x);
            ui.set_height(size.y);
            ui.visuals_mut().override_text_color=Some(colors.fg);
            ui.visuals_mut().widgets.inactive.weak_bg_fill=colors.soft;
            ui.visuals_mut().extreme_bg_color=colors.soft;
            Frame::new().fill(colors.rail).inner_margin(Margin::symmetric(24,17)).corner_radius(CornerRadius{nw:10,ne:10,..Default::default()}).show(ui,|ui|{
                ui.set_width(ui.available_width());
                ui.horizontal(|ui|{
                    ui.vertical(|ui|{
                        ui.label(RichText::new(["Настройки · Home","Settings · Home"][l]).size(11.).color(colors.muted));
                        ui.label(RichText::new(["Настройки часов","Clock settings"][l]).font(fonts::strong(21.)));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                        close=ui.add_sized([33.,35.],Button::new("×").corner_radius(8.)).clicked();
                    });
                });
            });
            ScrollArea::vertical().id_salt("clock-scroll").max_height((size.y-85.).max(100.)).auto_shrink([false,false]).show(ui,|ui|{
                Frame::new().inner_margin(Margin::symmetric(24,14)).show(ui,|ui|{
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing=vec2(8.,8.);
                    title(ui,["Отображение и компоновка","Display and layout"][l]);
                    for (key,names,hint) in [
                        ("hour12",["12-часовой формат","12-hour format"],["",""]),
                        ("showSeconds",["Показывать секунды","Show seconds"],["",""]),
                        ("showDate",["Показывать дату","Show date"],["",""]),
                        ("centerClock",["Поставить часы по центру","Center the clock"],["Скрывает правую колонку и центрирует циферблат","Hide the right panel and center the time"]),
                        ("showTimers",["Показывать таймеры","Show timers"],["Включает блок таймеров справа и добавление новых таймеров ниже","Show timers on the right and add new timers below"])]{
                        time_changed|=toggle(ui,colors,&mut p["homeTime"],key,names[l],hint[l]);
                    }
                    ui.add_space(8.);
                    changed|=clock_appearance(ui,p,l,Some(&mut ClockSample{frame,art:&mut self.art[2],filter:&mut self.filter}),&mut self.panel.workshop);
                    if self.panel.workshop.is_some(){close=true}
                    ui.separator();
                    let c=&mut p["homeTime"];
                    if c["centerClock"]!=true{
                        title(ui,["Правая панель","Right panel"][l]);
                        time_changed|=segment(ui,colors,c,"rightPanel",["Что показывать справа","Show on the right"][l],&[("timers",["Таймеры","Timers"][l]),("stats",["Статистика","Statistics"][l]),("both",["Оба","Both"][l])]);
                        if c["rightPanel"]!="timers"{
                            for (key,labels) in STATS {time_changed|=toggle(ui,colors,&mut c["stats"],key,labels[l],"");}
                        }
                        ui.separator();
                    }
                    title(ui,["Часовые пояса","Time zones"][l]);
                    ui.label(RichText::new(["До 6 часовых поясов. Первые часы — основные. Переходы на летнее время учитываются автоматически.","Up to 6 time zones. The first clock is the main one. Daylight saving time is automatic."][l]).size(12.).color(colors.muted));
                    time_changed|=timers::clocks(ui,c,l);
                    if c["showTimers"]==true{
                        ui.separator();
                        time_changed|=new_timer(ui,c,l,colors);
                    }
                });
            });
        });
        if time_changed {
            p["homeClockDesign"] = json!("new")
        }
        if changed || time_changed {
            self.changed(ctx)
        }
        if close || modal.should_close() {
            self.clock = false
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classic_is_local_and_dashboard_honors_panel_options() {
        let mut p = settings::defaults();
        timers::normalize(&mut p["homeTime"]);
        p["homeTime"]["centerClock"] = json!(false);
        p["homeTime"]["rightPanel"] = json!("stats");
        p["homeClockDesign"] = json!("classic");
        assert!(!has_panel(&p));
        p["homeClockDesign"] = json!("new");
        assert!(has_panel(&p));
        for (key, _) in STATS {
            p["homeTime"]["stats"][key] = json!(false)
        }
        assert!(!has_panel(&p));
        p["homeTime"]["rightPanel"] = json!("both");
        p["homeTime"]["showTimers"] = json!(true);
        assert!(has_panel(&p));
        assert_eq!(elapsed(90181, 0), "1д 1ч 3м");
        assert_eq!(elapsed(7260, 1), "2h 01m");
        assert_eq!(elapsed(92, 1), "1m 32s");
        assert!(uptime().is_some());
    }
}
