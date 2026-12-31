use super::*;
use crate::{
    controls::{self, Palette},
    fonts, skin,
};
use report::Report;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const NAMES: [[&str; 2]; 5] = [
    ["Условная оценка", "Conditional estimate"],
    ["Квоты", "Quotas"],
    ["Агенты", "Agents"],
    ["Токены из локальных логов", "Local token logs"],
    ["Состояние источников", "Source status"],
];
const ICONS: [&str; 5] = [
    "sliders-horizontal",
    "blocks",
    "square-terminal",
    "file-text",
    "circle-help",
];
fn format_date(ms: i64) -> String {
    if ms == 0 {
        return "—".into();
    }
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|v| {
            v.with_timezone(&Local)
                .format("%d.%m.%Y, %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}
fn number(n: u64) -> String {
    let s = n.to_string();
    let mut text = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i != 0 && (s.len() - i).is_multiple_of(3) {
            text.push(' ')
        }
        text.push(c)
    }
    text
}
fn provider(name: &str) -> &str {
    match name {
        "codex" => "Codex",
        "claude" => "Claude",
        _ => name,
    }
}
fn weight_rows(ui: &mut Ui, window: &report::Window, c: Palette, l: usize) {
    let mut apps = std::collections::BTreeMap::new();
    let mut profiles = std::collections::BTreeMap::new();
    for ((app, profile, _), (_, points)) in &window.weights {
        *apps.entry(app).or_insert(0.) += points;
        *profiles.entry((app, profile)).or_insert(0.) += points;
    }
    let mut previous = None;
    let mut draw = |depth: usize, label: &str, points: String, count: String| {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
        if !ui.is_rect_visible(r) {
            return;
        }
        let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        if depth == 0 {
            p.rect_filled(r, 4., c.soft);
        }
        let fg = if depth == 3 { c.muted } else { c.fg };
        let font = if depth == 2 {
            fonts::code(11.)
        } else {
            fonts::strong(12.)
        };
        let x = r.left() + 5. + if depth == 3 { 0. } else { depth as f32 * 16. };
        let mid = r.left() + r.width() * 0.68;
        let mut job = text::LayoutJob::simple_singleline(label.to_owned(), font.clone(), fg);
        job.wrap = text::TextWrapping::truncate_at_width((mid - 42. - x).max(1.));
        let title = p.layout_job(job);
        if title.elided {
            resp.on_hover_text(label);
        }
        p.galley(pos2(x, r.center().y - title.size().y / 2.), title, fg);
        p.text(
            pos2(mid, r.center().y),
            Align2::RIGHT_CENTER,
            points,
            font.clone(),
            if depth <= 1 {
                Color32::LIGHT_YELLOW
            } else {
                fg
            },
        );
        p.text(
            r.right_center() - vec2(4., 0.),
            Align2::RIGHT_CENTER,
            count,
            font,
            fg,
        );
    };
    draw(
        3,
        ["Сеанс", "Session"][l],
        ["п. п.", "pp"][l].into(),
        ["Вес", "Weight"][l].into(),
    );
    for ((app, profile, session), (tokens, points)) in window.weights.iter().take(200) {
        if previous.is_none_or(|(a, _)| a != app) {
            draw(0, app, format!("≈ {:.2}", apps[app]), String::new())
        }
        if previous != Some((app, profile)) {
            draw(
                1,
                profile,
                format!("≈ {:.2}", profiles[&(app, profile)]),
                String::new(),
            )
        }
        draw(2, session, format!("≈ {points:.2}"), number(*tokens));
        previous = Some((app, profile));
    }
}
pub struct Panel {
    shade: crate::overlays::Shade,
    pending: Option<mpsc::Receiver<History>>,
    stop: Arc<AtomicBool>,
    updated: Option<Instant>,
    data: Option<History>,
    report: Report,
    section: usize,
    period: usize,
    all: bool,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            shade: Default::default(),
            pending: None,
            stop: Default::default(),
            updated: None,
            data: None,
            report: Default::default(),
            section: 0,
            period: 1,
            all: false,
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}
impl Panel {
    #[cfg(any(feature = "visual-tests", test))]
    pub fn fixture(section: usize) -> Self {
        let mut p = Self::default();
        p.put(report::fixture(Local::now().timestamp_millis()));
        p.stop.store(true, Ordering::Relaxed);
        p.section = section;
        p
    }
    fn put(&mut self, data: History) {
        self.report = data.report(Local::now().timestamp_millis(), self.period, self.all);
        self.data = Some(data);
        self.updated = Some(Instant::now());
    }
    fn load(&mut self, ctx: &Context) {
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(h) => {
                    self.pending = None;
                    self.put(h);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.put(History {
                        partial: true,
                        ..Default::default()
                    })
                }
                Err(_) => {}
            }
        }
        if self.pending.is_none()
            && self
                .updated
                .is_none_or(|v| v.elapsed() >= Duration::from_secs(60))
        {
            let stop = self.stop.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            self.pending = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                if let (Some(dirs), Some(mut source)) =
                    (directories::BaseDirs::new(), crate::profile::data())
                {
                    if !*crate::profile::TESTING
                        && !cfg!(test)
                        && !source.join("usage-history.json").exists()
                        && let Some(original) = crate::settings::original_dir()
                    {
                        source = original;
                    }
                    let history = History::load(dirs.home_dir(), &source, &stop);
                    let _ = tx.send(history);
                }
                ctx.request_repaint()
            });
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }
    pub fn show(
        &mut self,
        ctx: &Context,
        l: usize,
        colors: Palette,
        limit: Option<(u8, i64)>,
    ) -> bool {
        self.load(ctx);
        if !self.shade.dialog(ctx, "usage-history") {
            return true;
        }
        let opacity = self.shade.opacity;
        let size =
            (ctx.screen_rect().size() - vec2(30., 62.)).clamp(vec2(320., 220.), vec2(1238., 908.));
        let mut close = false;
        let mut rebuild = false;
        let id = Id::new("usage-history");
        let modal=Modal::new(id).area(Modal::default_area(id).fade_in(false).anchor(Align2::CENTER_CENTER,vec2(0.,crate::titlebar::height(ctx)*0.5))).backdrop_color(Color32::TRANSPARENT)
            .frame(Frame::new().fill(colors.base.gamma_multiply(opacity)).corner_radius(26.).stroke((1.,Color32::from_white_alpha(26).gamma_multiply(opacity)))).show(ctx,|ui|{
                ui.multiply_opacity(opacity);
                ui.set_min_size(size);ui.set_max_size(size);
                ui.visuals_mut().override_text_color=Some(colors.fg);
                ui.visuals_mut().widgets.inactive.weak_bg_fill=colors.soft;
                ui.spacing_mut().item_spacing=vec2(8.,7.);
                Frame::new().inner_margin(Margin::symmetric(19,16)).show(ui,|ui|{
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui|{
                        ui.label(RichText::new(["История использования","Usage history"][l]).font(fonts::strong(22.)));
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                            close=ui.add_sized([33.,32.],Button::new("×").corner_radius(9.)).clicked();
                            if ui.add_enabled(self.pending.is_none(),Button::new(RichText::new(["Обновить","Refresh"][l]).color(crate::BASE).font(fonts::strong(12.))).fill(colors.accent).corner_radius(9.).min_size(vec2(106.,32.))).clicked(){
                                self.updated=None;ctx.request_repaint()
                            }
                        });
                    });
                    ui.label(RichText::new(["Измеренные изменения квот, их автоматическая условная оценка по локальным сеансам и сами свидетельства токенов. Атрибуция не доказана.","Measured quota changes, conditional estimates by local session and token evidence. Attribution is unproven."][l]).color(colors.muted).size(12.));
                    ui.horizontal_wrapped(|ui|{
                        ui.vertical(|ui|{
                            ui.set_width(282.);
                            if let Some(n)=controls::segments(ui,colors,&[["1 ч","1 h"][l],["24 ч","24 h"][l],["7 дней","7 days"][l],["30 дней","30 days"][l]],Some(self.period),4){self.period=n;rebuild=true}
                        });
                        if self.data.is_some(){
                            ui.vertical(|ui|{
                                ui.label(RichText::new(format!("{} — {}",format_date(self.report.from),format_date(self.report.to))).font(fonts::strong(12.)));
                                ui.small(format!("{} · UTC{}",["Часовой пояс","Time zone"][l],Local::now().format("%:z")));
                            });
                            if ui.available_width()>275.{
                                ui.vertical(|ui|{
                                    ui.small(["Обновляется раз в минуту, пока окно открыто.","Refreshes once a minute while open."][l]);
                                    ui.small(format!("{} {}",["Получено","Received"][l],format_date(self.report.to)));
                                });
                            }
                        }
                        if self.pending.is_some(){ui.spinner();}
                    });
                });
                ui.separator();
                let left=if size.x<800.{140.}else{204.};
                let height=ui.available_height();
                ui.horizontal_top(|ui|{
                    Frame::new().fill(colors.rail).inner_margin(10).corner_radius(CornerRadius{sw:22,..Default::default()}).show(ui,|ui|{
                        ui.set_width(left-20.);
                        ui.set_height((height-20.).max(48.));
                        let mut nav=ui.new_child(UiBuilder::new().max_rect(ui.max_rect()).layout(Layout::top_down(Align::Min)));
                        nav.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                        ScrollArea::vertical().id_salt("usage-nav").show(&mut nav,|ui|{
                            #[cfg(test)]let mut previous:Option<Rect>=None;
                            for (i,names) in NAMES.iter().enumerate(){
                                let (row,res)=ui.allocate_exact_size(vec2(ui.available_width(),if left<170.{46.}else{39.}),Sense::click());
                                #[cfg(test)]{
                                    if let Some(last)=previous{
                                        assert!(last.bottom()<=row.top()&&(last.left()-row.left()).abs()<1.,"Usage tabs overlap: {last:?} {row:?}");
                                    }
                                    previous=Some(row);
                                }
                                let selected=self.section==i;
                                if res.clicked(){self.section=i}
                                if selected||res.hovered(){ui.painter().rect_filled(row,8.,colors.soft);}
                                let center=row.left_center()+vec2(18.,0.);
                                ui.painter().rect_filled(Rect::from_center_size(center,Vec2::splat(24.)),7.,if selected{colors.accent}else{colors.base});
                                skin::glyph(ui.painter(),center,ICONS[i],15.,if selected{crate::BASE}else{colors.muted});
                                let text=ui.painter().layout(names[l].into(),fonts::strong(11.5),if selected{colors.fg}else{colors.muted},(row.width()-42.).max(45.));
                                ui.painter().galley(row.left_center()+vec2(38.,-0.5*text.size().y),text,colors.fg);
                                res.widget_info(||WidgetInfo::selected(WidgetType::RadioButton,true,selected,names[l]));
                            }
                        });
                    });
                    ui.vertical(|ui|{
                        ui.set_width((ui.available_width()-16.).max(110.));
                        ui.add_space(8.);
                        ScrollArea::vertical().id_salt(("usage-page",self.section)).max_height((height-18.).max(40.)).show(ui,|ui|{
                            if let Some(data)=&self.data{
                                let label=if self.section==0{["Условная оценка: приложения → профили → сеансы","Conditional estimate: apps → profiles → sessions"][l]}else{NAMES[self.section][l]};
                                ui.label(RichText::new(label).font(fonts::strong(15.)));
                                if data.partial{ui.colored_label(Color32::LIGHT_YELLOW,["Показана часть записей. Предел чтения или ошибка источника.","Partial results. A source was unavailable or the read limit was reached."][l]);}
                                let report=&self.report;
                                match self.section{
                                    0|1=>{
                                        let estimate=self.section==0;
                                        ui.label(RichText::new(if estimate{
                                            ["Пункты распределяются между локальными сеансами по весу токенов только при полном покрытии. Логи не доказывают, с какого аккаунта шла оплата.","Points are split by token weight only with full evidence. Local logs cannot identify the paying account."][l]
                                        }else{
                                            ["Сравниваются только соседние замеры одного аккаунта и окна до сброса. Допустимый интервал до 5 минут.","Only consecutive observations of the same account and quota window before a reset, up to five minutes apart, are compared."][l]
                                        }).size(12.).color(colors.muted));
                                        if report.windows.is_empty(){ui.label(["Нет сопоставимых замеров квоты за период.","No comparable quota observations in this period."][l]);}
                                        for ((name,window,scope),w) in &report.windows{
                                            Frame::new().fill(colors.base.lerp_to_gamma(colors.soft,0.14)).stroke((1.,if estimate{colors.secondary.gamma_multiply(0.36)}else{colors.muted.gamma_multiply(0.25)})).inner_margin(12).corner_radius(12.).show(ui,|ui|{
                                                ui.set_width(ui.available_width());
                                                ui.label(RichText::new(format!("{} · {} · {}",provider(name),window,if scope.is_empty(){"—".into()}else{scope.chars().take(10).collect::<String>()})).font(fonts::strong(12.)).color(colors.fg));
                                                if w.comparable>0{ui.label(format!("{} +{:.2} {} · {} {}",["Измерено","Measured"][l],w.points,["п. п.","pp"][l],w.comparable,["интервалов","intervals"][l]));}
                                                if estimate{
                                                    if w.estimated>0.{
                                                        ui.colored_label(Color32::LIGHT_YELLOW,format!("{} ≈ {:.2} {}",["Условно на локальные сеансы","Conditional local share"][l],w.estimated,["п. п.","pp"][l]));
                                                        weight_rows(ui,w,colors,l);
                                                    }else{ui.label(["Недостаточно данных для условной оценки.","Insufficient evidence for a conditional estimate."][l]);}
                                                }else{
                                                    ui.label(format!("{} · {:.2}%",format_date(w.at),w.last));
                                                    ui.add(ProgressBar::new((w.last/100.)as f32).fill(colors.accent));
                                                    for (reason,n) in &w.gaps {ui.small(format!("{reason} × {n}"));}
                                                }
                                            });
                                        }
                                        if estimate{
                                            ui.label(["Вес токенов","Token weight"][l]);
                                            if let Some(i)=controls::segments(ui,colors,&[["без чтений кэша (вход − кэш + выход)","uncached input + output"][l],["все токены (вход с кэшем + выход)","full input + output"][l]],Some(usize::from(self.all)),2){
                                                self.all=i==1;rebuild=true
                                            }
                                            ui.collapsing(["Метод и допущения","Method and assumptions"][l],|ui|{
                                                ui.label(["Оценивается только изменение между последовательными замерами одной квоты до сброса. Доли сеансов пропорциональны выбранному весу токенов. Интервалы с неполными локальными данными не распределяются.","Only changes between consecutive readings of one quota before reset are compared. Session shares are proportional to the selected token weight. Periods without complete local evidence are excluded."][l]);
                                            });
                                        }
                                        if let Some((percent,reset))=limit{
                                            ui.label(format!("Codex · {percent}% · {} {}",crate::settings::text("limitResetsAt",l),format_date(reset.saturating_mul(1000))));
                                        }
                                    }
                                    2|3=>{
                                        if report.totals.is_empty(){ui.label(["Нет записей за выбранный период.","No records for the selected period."][l]);}
                                        for (agent,total) in &report.totals{
                                            ui.label(RichText::new(provider(agent)).font(fonts::strong(13.)).color(colors.fg));
                                            ScrollArea::horizontal().id_salt(agent).show(ui,|ui|{
                                                Grid::new(("tokens",agent)).striped(true).spacing(vec2(17.,7.)).show(ui,|ui|{
                                                    for names in [["Приложение","App"],["Вход","Input"],["В т. ч. кэш","Cached"],["Выход","Output"],["Всего","Total"]]{ui.small(names[l]);}
                                                    ui.end_row();
                                                    let mut row=|label:&str,[input,output,cached]:[u64;3]|{
                                                        ui.label(label);
                                                        for count in [input,cached,output,input.saturating_add(output)]{ui.monospace(number(count));}
                                                        ui.end_row();
                                                    };
                                                    for ((_,app),counts) in report.apps.iter().filter(|((id,_),_)|id==agent){row(app,*counts);}
                                                    row(["Всего","Total"][l],*total)
                                                });
                                            });
                                            if self.section==3{
                                                ui.collapsing(["Сеансы","Sessions"][l],|ui|{
                                                    let events:Vec<_>=data.events.iter().filter(|e|e.provider==*agent&&e.to>=report.from&&e.to<=report.to).collect();
                                                    ScrollArea::vertical().id_salt(("log",agent)).max_height(195.).show_rows(ui,20.,events.len(),|ui,range|{
                                                        for e in &events[range]{ui.label(format!("{} · {} · {} · {} · {}",format_date(e.to),e.app,e.profile,e.session,number(e.input.saturating_add(e.output))));}
                                                    });
                                                });
                                            }
                                        }
                                    }
                                    _=>{
                                        ui.label(format!("{} {}",["Прочитано файлов CLI","CLI files read"][l],data.files));
                                        ui.label(format!("{} {}",["Записей о токенах","Token events"][l],number(data.events.len()as u64)));
                                        ui.label(format!("{} {}",["Замеров квоты","Quota samples"][l],data.samples.len()));
                                        ui.label(format!("{} {}",["Снимок CanvasTTY","CanvasTTY snapshot"][l],format_date(data.at)));
                                        ui.weak(["Используются локальные счётчики Codex, Claude Code и Hermes. Тексты бесед в отчёт не входят.","Uses local Codex, Claude Code and Hermes counters. Chat content is excluded."][l]);
                                        for source in &data.coverage { ui.small(source); }
                                    }
                                }
                            }
                        });
                    });
                });
            });
        if rebuild && let Some(h) = &self.data {
            self.report = h.report(Local::now().timestamp_millis(), self.period, self.all);
        }
        !close && !modal.should_close()
    }
}
#[cfg(test)]
#[test]
fn all_usage_tabs_work_in_both_languages() {
    let ctx = Context::default();
    let prefs = crate::settings::defaults();
    crate::fonts::apply(&ctx, &prefs);
    for l in 0..=1 {
        for section in 0..5 {
            let mut p = Panel::fixture(section);
            for width in [1440., 800., 620.] {
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 680.))),
                    ..Default::default()
                };
                for frame in 0..6 {
                    let out = ctx.run(raw.clone(), |ctx| {
                        assert!(p.show(ctx, l, controls::palette(&prefs), None))
                    });
                    if frame == 5 {
                        assert!(out.shapes.len() > 10);
                    }
                }
            }
        }
    }
}
