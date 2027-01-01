use super::*;
use delivery::{Dispatch, ResultState, Turn};
use package::Plan;
use std::sync::mpsc;
#[cfg(test)]
#[path = "result_tests.rs"]
mod result_tests;

enum Operation {
    Preview,
    Obsolete,
    Write(bool),
}
struct Work {
    operation: Operation,
    result: mpsc::Receiver<Outcome<Plan>>,
}

pub(super) struct Dialog {
    id: String,
    number: u64,
    target: Option<(u64, Instant)>,
    numbers: BTreeSet<u64>,
    editable: BTreeSet<u64>,
    results: Option<PathBuf>,
    note: String,
    preview: Option<Plan>,
    requested: Option<Request>,
    changed: Instant,
    work: Option<Work>,
    sending: Option<Dispatch>,
    sent: Option<ResultState>,
    receipt_failed: bool,
    error: String,
    return_focus: Option<Id>,
    opened: bool,
}

fn heading(ui: &mut Ui, label: &str) {
    ui.label(
        RichText::new(label.to_uppercase())
            .font(fonts::strong(11.))
            .weak(),
    );
}

fn checkbox(ui: &mut Ui, set: &mut BTreeSet<u64>, id: u64, label: String) {
    let mut checked = set.contains(&id);
    let fill = ui.visuals().widgets.inactive.weak_bg_fill;
    let changed = Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(8, 6))
        .corner_radius(10.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.checkbox(&mut checked, RichText::new(label).size(12.))
                .changed()
        })
        .inner;
    if changed {
        if checked {
            set.insert(id);
        } else {
            set.remove(&id);
        }
    }
}

impl Dialog {
    #[cfg(feature = "visual-tests")]
    pub(super) fn preview_ready(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| {
            p.request.items.len() == 2 && p.message.contains("Mosaic") && p.filenames().count() == 2
        })
    }

    pub(super) fn open(app: &Canvas, card: u64, selection: Selection) -> Self {
        let numbers = app
            .w
            .cards
            .iter()
            .filter(|c| matches!(selection, Selection::All) || c.id == card)
            .filter_map(|c| c.material.as_ref())
            .flat_map(|m| m.remarks.iter().enumerate())
            .filter(|(i, r)| {
                r.needs_work()
                    && match selection {
                        Selection::All | Selection::Card => true,
                        Selection::One(at) => *i == at,
                    }
            })
            .map(|(i, r)| r.number(i))
            .collect();
        let mut available = app
            .w
            .cards
            .iter()
            .filter(|c| remarks::ready(c))
            .filter_map(|c| Some((c.id, c.session.as_ref()?.started)));
        let target = available
            .clone()
            .find(|key| Some(*key) == app.handoffs.last)
            .or_else(|| available.next());
        Self {
            id: storage::id().unwrap_or_default(),
            number: app.w.last_handoff.saturating_add(1),
            target,
            numbers,
            editable: BTreeSet::new(),
            results: None,
            note: String::new(),
            preview: None,
            requested: None,
            changed: Instant::now(),
            work: None,
            sending: None,
            sent: None,
            receipt_failed: false,
            error: String::new(),
            return_focus: None,
            opened: false,
        }
    }

    fn request(&self, app: &Canvas, l: usize) -> Outcome<Request> {
        if !valid_id(&self.id) || self.number > 1_000_000_000 {
            return Err(UNAVAILABLE.into());
        }
        let target = self.target.ok_or_else(|| {
            if app.w.cards.iter().any(|c| agents::KINDS.contains(&c.kind)) {
                "handoffBlockNoSession"
            } else {
                "handoffNoAgents"
            }
        })?;
        let card = app
            .w
            .cards
            .iter()
            .find(|c| c.id == target.0 && c.session.as_ref().is_some_and(|s| s.started == target.1))
            .ok_or("handoffBlockExited")?;
        if let Some(reason) = delivery::blocked(card) {
            return Err(reason.into());
        }
        let items = selected(&app.w.cards, &self.numbers)?;
        let editable = editable_files(&items)
            .into_iter()
            .filter(|(id, _)| self.editable.contains(id))
            .map(|(_, p)| p.to_owned())
            .collect();
        let directory = app
            .path
            .parent()
            .ok_or(UNAVAILABLE)?
            .join("materials")
            .join("handoffs")
            .join(&self.id);
        Ok(Request {
            directory,
            number: self.number,
            target,
            provider: card.kind,
            items,
            editable,
            note: self.note.clone(),
            results: self.results.clone(),
            lang: l,
        })
    }

    fn run(
        &mut self,
        ctx: &Context,
        operation: Operation,
        job: impl FnOnce() -> Outcome<Plan> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::sync_channel(1);
        let wake = ctx.clone();
        match std::thread::Builder::new()
            .name("material-handoff".into())
            .spawn(move || {
                let _ = tx.send(job());
                wake.request_repaint();
            }) {
            Ok(_) => {
                self.work = Some(Work {
                    operation,
                    result: rx,
                })
            }
            Err(e) => self.error = e.to_string(),
        }
    }

    fn preview(&mut self, app: &Canvas, ctx: &Context, l: usize) {
        let next = self.request(app, l);
        if self.requested.as_ref() != next.as_ref().ok() {
            // Let an obsolete image decode finish before starting another.
            if let Some(work) = &mut self.work
                && matches!(work.operation, Operation::Preview)
            {
                work.operation = Operation::Obsolete;
            }
            self.requested = next.as_ref().ok().cloned();
            self.preview = None;
            self.error.clear();
            self.changed = Instant::now();
        }
        let request = match next {
            Ok(req) => req,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        if self.work.is_none() && self.preview.is_none() && self.error.is_empty() {
            if let Some(wait) = Duration::from_millis(220).checked_sub(self.changed.elapsed()) {
                ctx.request_repaint_after(wait);
            } else {
                self.run(ctx, Operation::Preview, move || Plan::prepare(request));
            }
        }
    }

    fn copy(&self, app: &Canvas, ctx: &Context, l: usize) {
        let mut text = String::new();
        for m in app.w.cards.iter().filter_map(|c| c.material.as_ref()) {
            let selected = m.handoff(l, Some(&self.numbers));
            if !selected.is_empty() {
                if text.is_empty() && !self.note.trim().is_empty() {
                    text.push_str(self.note.trim());
                    text.push_str("\n\n");
                }
                text.push_str(&selected);
            }
        }
        if !text.is_empty() {
            ctx.copy_text(text);
        }
    }

    fn submit(&mut self, app: &mut Canvas, ctx: &Context, l: usize, submit: bool) -> Outcome<()> {
        let current = self.request(app, l)?;
        if self.preview.as_ref().is_none_or(|p| p.request != current) {
            return Err(UNAVAILABLE.into());
        }
        let card = app
            .w
            .cards
            .iter()
            .find(|c| c.id == current.target.0)
            .ok_or("handoffBlockExited")?;
        delivery::preflight(card, current.target, submit)?;
        if current.number <= app.w.last_handoff {
            return Err("handoffBlockAlreadySent".into());
        }
        app.w.last_handoff = current.number;
        if !app.save_now() {
            app.w.last_handoff -= 1;
            return Err("handoffStateNotSaved".into());
        }
        let plan = self.preview.take().ok_or(UNAVAILABLE)?;
        let protected = app
            .handoffs
            .turns
            .iter()
            .map(|t| t.folder.clone())
            .collect();
        self.run(ctx, Operation::Write(submit), move || {
            plan.write(&protected)?;
            Ok(plan)
        });
        Ok(())
    }

    fn receipt(&self, app: &mut Canvas, ctx: &Context, state: Delivery) -> bool {
        let Some(req) = &self.requested else {
            return false;
        };
        let sent = matches!(state, Delivery::Submitted);
        let h = annotations::Handoff {
            number: self.number,
            provider: APPS[req.provider].into(),
            state,
        };
        for m in app.w.cards.iter_mut().filter_map(|c| c.material.as_mut()) {
            for (index, r) in m.remarks.iter_mut().enumerate() {
                if self.numbers.contains(&r.number(index)) {
                    r.record_delivery(h.clone(), sent)
                }
            }
        }
        if !matches!(state, Delivery::Failed) {
            app.handoffs.last = Some(req.target);
            if sent && let Some(watch) = report::Watch::new(req) {
                if app.handoffs.reports.len() >= 50 {
                    app.handoffs.reports.remove(0);
                }
                app.handoffs.reports.push(watch);
                ctx.request_repaint();
            }
            app.handoffs.turns.retain(|t| t.target != req.target);
            app.handoffs.turns.push(Turn {
                target: req.target,
                number: self.number,
                folder: self.id.clone(),
                status: state,
                at: Instant::now(),
            });
        }
        app.changed(ctx);
        app.save_now()
    }

    fn poll(&mut self, app: &mut Canvas, ctx: &Context, l: usize) {
        if let Some(work) = self.work.take() {
            match work.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.work = Some(work),
                Err(mpsc::TryRecvError::Disconnected)
                    if matches!(work.operation, Operation::Obsolete) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.error = UNAVAILABLE.into(),
                Ok(result) => match work.operation {
                    Operation::Obsolete => {}
                    Operation::Preview => match result {
                        Ok(plan) if self.requested.as_ref() == Some(&plan.request) => {
                            self.preview = Some(plan)
                        }
                        Ok(_) => {}
                        Err(e) => self.error = e,
                    },
                    Operation::Write(submit) => match result {
                        Ok(plan) if self.request(app, l).as_ref() == Ok(&plan.request) => {
                            self.sending = Some(Dispatch::start(plan, submit))
                        }
                        other => {
                            self.sent = Some(ResultState {
                                state: Delivery::Failed,
                                note: Some(other.err().unwrap_or_else(|| UNAVAILABLE.into())),
                                attached: 0,
                            });
                        }
                    },
                },
            }
        }
        if let Some(mut delivery) = self.sending.take() {
            let result = if selected(&app.w.cards, &self.numbers).as_ref()
                != Ok(&delivery.plan.request.items)
            {
                Err(UNAVAILABLE.into())
            } else {
                delivery.step(&app.w.cards, Instant::now())
            };
            let done = match result {
                Ok(Some(done)) => done,
                Err(reason) => ResultState {
                    state: Delivery::Failed,
                    note: Some(reason),
                    attached: delivery.attached,
                },
                Ok(None) => {
                    self.sending = Some(delivery);
                    ctx.request_repaint_after(Duration::from_millis(120));
                    return;
                }
            };
            self.receipt_failed = !self.receipt(app, ctx, done.state);
            self.preview = Some(delivery.plan);
            self.sent = Some(done);
        }
        if self.work.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn choices(&mut self, ui: &mut Ui, app: &mut Canvas, l: usize) {
        let t = |key: &'static str| settings::text(key, l);
        let colors = controls::palette(&app.w.prefs);
        heading(ui, t("handoffRecipient"));
        let mut agents = 0;
        for c in app
            .w
            .cards
            .iter()
            .filter(|c| agents::KINDS.contains(&c.kind))
        {
            agents += 1;
            let key = c.session.as_ref().map(|s| (c.id, s.started));
            let reason = delivery::blocked(c);
            let info = reason.map_or_else(|| files::display_path(&c.dir), |s| t(s).into());
            let selected = key.is_some() && self.target == key;
            let row = Button::new("")
                .min_size(vec2(ui.available_width(), 50.))
                .fill(colors.soft)
                .corner_radius(12.)
                .stroke(if selected {
                    Stroke::new(2_f32, colors.accent)
                } else {
                    Stroke::NONE
                });
            let response = ui.add_enabled(reason.is_none(), row);
            let r = response.rect;
            response.widget_info(|| {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    response.enabled(),
                    format!("{} · {info}", c.name),
                )
            });
            app.skin
                .provider(ui.painter(), c.kind, r.left_center() + vec2(24., 0.), 25.);
            let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            for (text, font, color, y) in [
                (&c.name, fonts::strong(13.), colors.fg, 8.),
                (&info, FontId::proportional(11.), colors.muted, 26.),
            ] {
                let line =
                    crate::card_summary::line(&p, text, font, color, (r.width() - 54.).max(1.), 0.);
                p.galley(r.min + vec2(45., y), line, color);
            }
            if response.on_hover_text(&info).clicked() {
                self.target = key;
                self.error.clear();
            }
        }
        if agents == 0 {
            ui.weak(t("handoffNoAgents"));
        }
        ui.separator();
        heading(ui, t("handoffRemarks"));
        for card in &app.w.cards {
            let Some(m) = card.material.as_ref().filter(|m| m.has_work()) else {
                continue;
            };
            ui.label(
                RichText::new(&card.name)
                    .font(fonts::strong(12.))
                    .color(colors.muted),
            );
            for (i, r) in m.remarks.iter().enumerate().filter(|(_, r)| r.needs_work()) {
                let number = r.number(i);
                ui.push_id(number, |ui| {
                    checkbox(
                        ui,
                        &mut self.numbers,
                        number,
                        format!("#{number}  {}", r.body),
                    )
                });
            }
        }
        if let Ok(rows) = selected(&app.w.cards, &self.numbers) {
            let involved = editable_files(&rows);
            self.editable.retain(|id| involved.contains_key(id));
            if !involved.is_empty() {
                ui.separator();
                heading(ui, t("handoffWorkingFiles"));
                for (id, path) in involved {
                    checkbox(
                        ui,
                        &mut self.editable,
                        id,
                        format!("{} · {}", files::display_path(path), t("handoffMayEdit")),
                    );
                }
            }
        }
        ui.separator();
        heading(ui, t("handoffResults"));
        let folder_button = |label: &str| {
            Button::new(RichText::new(label.to_owned()).font(fonts::strong(12.)))
                .min_size(vec2(150., 36.))
                .corner_radius(10.)
        };
        if let Some(folder) = &self.results {
            ui.monospace(files::display_path(folder));
            if ui.add(folder_button(t("handoffClearFolder"))).clicked() {
                self.results = None
            }
        } else if ui.add(folder_button(t("handoffPickFolder"))).clicked()
            && let Some(path) = workshop::folder()
            && path.is_absolute()
            && path.is_dir()
        {
            self.results = Some(path);
        }
        ui.label(
            RichText::new(t("handoffResultsHint"))
                .size(11.)
                .color(colors.muted),
        );
        if let Some(folder) = &self.results
            && let Some(target) = self.target
            && let Some(c) = app.w.cards.iter().find(|c| c.id == target.0)
            && !folder.starts_with(&c.dir)
        {
            ui.colored_label(Color32::LIGHT_YELLOW, t("handoffWarningResultsOutside"));
        }
        let label = ui.label(
            RichText::new(t("handoffNote").to_uppercase())
                .font(fonts::strong(11.))
                .weak(),
        );
        ui.add(
            TextEdit::multiline(&mut self.note)
                .margin(Margin::symmetric(10, 8))
                .font(FontId::proportional(12.))
                .char_limit(4000)
                .desired_width(f32::INFINITY)
                .desired_rows(3)
                .hint_text(t("handoffNotePlaceholder")),
        )
        .labelled_by(label.id);
    }

    fn details(&self, ui: &mut Ui, l: usize) {
        heading(ui, settings::text("handoffPreview", l));
        if let Some(plan) = &self.preview {
            let h = (ui.ctx().screen_rect().height() * 0.44).clamp(130., 480.);
            Frame::new()
                .fill(ui.visuals().panel_fill.lerp_to_gamma(Color32::BLACK, 0.30))
                .corner_radius(12.)
                .inner_margin(Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("content")
                        .max_height(h)
                        .show(ui, |ui| {
                            let mut layout = eframe::egui::text::LayoutJob::simple(
                                plan.message.clone(),
                                FontId::monospace(11.5),
                                ui.visuals().text_color(),
                                ui.available_width(),
                            );
                            layout.sections[0].format.line_height = Some(17.);
                            ui.add(Label::new(layout).selectable(true).wrap());
                        });
                });
            let n = plan.images.len();
            if n == 0 {
                ui.weak(settings::text("handoffNoImages", l));
            } else {
                let mode = if matches!(plan.request.provider, 1 | 2) {
                    "handoffImagesAttach"
                } else {
                    "handoffImagesPaths"
                };
                ui.label(format!(
                    "{}: {n} · {}",
                    settings::text("handoffImages", l),
                    settings::text(mode, l)
                ));
            }
            ui.label(
                RichText::new(format!(
                    "{}: handoff.md, {}",
                    settings::text("handoffFiles", l),
                    plan.filenames().collect::<Vec<_>>().join(", ")
                ))
                .size(11.)
                .weak(),
            );
        } else if self.error.is_empty() {
            ui.spinner();
        }
        if !self.error.is_empty() {
            ui.colored_label(Color32::LIGHT_RED, settings::text(&self.error, l));
        }
    }

    pub(super) fn show(&mut self, app: &mut Canvas, ctx: &Context) -> bool {
        let l = usize::from(app.w.prefs["locale"] == "en");
        let t = |key: &str| settings::text(key, l).to_owned();
        self.poll(app, ctx, l);
        let busy = self.sending.is_some()
            || self
                .work
                .as_ref()
                .is_some_and(|w| matches!(w.operation, Operation::Write(_)));
        let mut close = false;
        let mut action = None;
        let compact = ctx.screen_rect().width() <= 720.;
        let pad = if compact { 16. } else { 24. };
        let width = (ctx.screen_rect().width() - 2. * pad - 32.).clamp(180., 1094.);
        let height =
            (ctx.screen_rect().height() - if compact { 223. } else { 249. }).clamp(65., 720.);
        let initial = !self.opened;
        if initial {
            self.opened = true;
            self.return_focus = ctx.memory(|m| m.focused());
        }
        let colors = controls::palette(&app.w.prefs);
        let panel = Frame::new()
            .fill(colors.base)
            .corner_radius(15.)
            .inner_margin(pad)
            .stroke((1., colors.soft))
            .shadow(controls::popup_shadow(&app.w.prefs, 1.));
        let modal = Modal::new(Id::new("material-agent"))
            .frame(panel)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(10., 7.);
                ui.horizontal(|ui| {
                    let (icon, _) = ui.allocate_exact_size(
                        Vec2::splat(if compact { 33. } else { 42. }),
                        Sense::hover(),
                    );
                    ui.painter().rect_filled(icon, 13., colors.accent);
                    glyph(ui.painter(), icon.center(), "send", 20., BASE);
                    ui.label(
                        RichText::new(t("handoffDialogTitle"))
                            .font(fonts::strong(if compact { 16. } else { 20. }))
                            .color(colors.fg),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let response =
                            ui.add_enabled(!busy, skin::glyph_button("x", &t("close"), 34.));
                        if initial {
                            response.request_focus();
                        }
                        if response.clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(if compact { 2. } else { 9. });
                if let Some(done) = &self.sent {
                    let state = app
                        .w
                        .cards
                        .iter()
                        .filter_map(|c| c.material.as_ref())
                        .flat_map(|m| &m.remarks)
                        .find_map(|r| {
                            r.extra
                                .as_ref()?
                                .handoff
                                .as_ref()
                                .filter(|h| h.number == self.number)
                                .map(|h| h.state)
                        })
                        .unwrap_or(done.state);
                    let attached = done.attached;
                    let status = state.key();
                    ui.strong(t(status));
                    if let Some(req) = &self.requested {
                        ui.label(format!(
                            "{} #{} → {}",
                            t("handoffTitle"),
                            req.number,
                            APPS[req.provider]
                        ));
                        if let Some(plan) = &self.preview {
                            if !plan.images.is_empty() {
                                ui.label(if matches!(req.provider, 1 | 2) {
                                    format!(
                                        "{}: {} / {}",
                                        t("handoffImagesAttached"),
                                        done.attached,
                                        plan.images.len()
                                    )
                                } else {
                                    format!("{} {}", t("handoffImagePaths"), plan.images.len())
                                });
                            }
                            ui.monospace(files::display_path(&req.directory));
                        }
                    }
                    if let Some(status) = &done.note {
                        ui.label(t(status));
                    }
                    if self.receipt_failed {
                        ui.label(t("handoffStateNotSaved"));
                    }
                    ui.weak(t("handoffHonesty"));
                    ui.horizontal_wrapped(|ui| {
                        if matches!(state, Delivery::Pasted)
                            && ui
                                .button(["Отправил вручную", "I submitted it"][l])
                                .clicked()
                            && selected(&app.w.cards, &self.numbers)
                                .as_ref()
                                .is_ok_and(|rows| {
                                    self.requested
                                        .as_ref()
                                        .is_some_and(|req| req.items == *rows)
                                })
                        {
                            self.receipt_failed = !self.receipt(app, ctx, Delivery::Submitted);
                            self.sent = Some(ResultState {
                                state: Delivery::Submitted,
                                note: None,
                                attached,
                            });
                        }
                        if let Some(req) = &self.requested
                            && app.w.cards.iter().any(|c| c.id == req.target.0)
                            && ui.button(t("handoffOpenTerminal")).clicked()
                        {
                            app.full = None;
                            app.jump = Some(req.target.0);
                            close = true;
                        }
                        if ui.button(t("close")).clicked() {
                            close = true;
                        }
                    });
                } else if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t("handoffSending"));
                    });
                } else {
                    if !compact {
                        ui.spacing_mut().item_spacing.x = 24.;
                        ui.columns(2, |columns| {
                            ScrollArea::vertical()
                                .id_salt("choices")
                                .max_height(height)
                                .show(&mut columns[0], |ui| {
                                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                        ui.set_min_width(ui.available_width());
                                        self.choices(ui, app, l)
                                    });
                                });
                            self.preview(app, ctx, l);
                            ScrollArea::vertical()
                                .id_salt("preview")
                                .max_height(height)
                                .show(&mut columns[1], |ui| {
                                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                        ui.set_min_width(ui.available_width());
                                        self.details(ui, l)
                                    });
                                });
                        });
                        ui.spacing_mut().item_spacing.x = 10.;
                    } else {
                        ScrollArea::vertical()
                            .id_salt("choices")
                            .max_height(height)
                            .show(ui, |ui| {
                                self.choices(ui, app, l);
                                self.preview(app, ctx, l);
                                ui.separator();
                                self.details(ui, l);
                            });
                    }
                    ui.separator();
                    let hint = RichText::new(t("handoffHonesty"))
                        .size(11.)
                        .color(colors.muted);
                    let mut buttons = |ui: &mut Ui| {
                        let h = if compact { 36. } else { 46. };
                        ui.columns(4, |slots| {
                            let labels = [
                                t("cancel"),
                                ["Скопировать", "Copy"][l].to_string(),
                                if compact {
                                    ["Вставить", "Paste"][l].to_string()
                                } else {
                                    ["Только вставить", "Paste only"][l].to_string()
                                },
                                t("handoffSend"),
                            ];
                            for (n, slot) in slots.iter_mut().enumerate() {
                                let text = RichText::new(&labels[n])
                                    .font(fonts::strong(if compact { 11. } else { 12. }))
                                    .color(if n == 3 { BASE } else { colors.fg });
                                let button = Button::new(text)
                                    .min_size(vec2(slot.available_width(), h))
                                    .wrap()
                                    .corner_radius(11.)
                                    .fill(if n == 3 { colors.accent } else { colors.soft });
                                let enabled = match n {
                                    0 => true,
                                    1 => !self.numbers.is_empty(),
                                    _ => self.preview.is_some(),
                                };
                                if slot.add_enabled(enabled, button).clicked() {
                                    match n {
                                        0 => close = true,
                                        1 => self.copy(app, ctx, l),
                                        _ => action = Some(n == 3),
                                    }
                                }
                            }
                        });
                    };
                    if width >= 850. {
                        ui.horizontal(|ui| {
                            ui.add_sized([width - 548., 46.], Label::new(hint).wrap());
                            ui.allocate_ui_with_layout(
                                vec2(534., 46.),
                                Layout::top_down(Align::Min),
                                &mut buttons,
                            );
                        });
                    } else {
                        ui.label(hint);
                        buttons(ui);
                    }
                }
            });
        if !busy && (modal.should_close() || close) {
            if let Some(id) = self
                .return_focus
                .filter(|&id| ctx.read_response(id).is_some())
            {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            return false;
        }
        if let Some(submit) = action
            && let Err(error) = self.submit(app, ctx, l, submit)
        {
            self.error = error;
        }
        true
    }
}

#[test]
fn handoff_labels_use_readable_paths_without_changing_the_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let file = root.join("Два слова.txt");
    fs::write(&file, "test").unwrap();
    let ctx = Context::default();
    let mut app = Canvas::from_workspace(
        &ctx,
        Workspace::default(),
        root.join("workspace.json"),
        false,
        String::new(),
        false,
    );
    app.add_materials(&ctx, vec![file.clone()], None);
    let m = app.w.cards[0].material.as_mut().unwrap();
    m.rt.draft = "Review".into();
    m.add_remark(&app.path).unwrap();
    app.w.reconcile_remark_numbers();
    let mut dialog = Dialog::open(&app, app.w.cards[0].id, Selection::All);
    dialog.results = Some(root.clone());
    let output = ctx.run(RawInput::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| dialog.choices(ui, &mut app, 1));
    });
    let labels = crate::ui_tests::labels(&output);
    let plain = |path: &Path| {
        let text = path.to_string_lossy();
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    };
    let expected = format!("{} · {}", plain(&file), settings::text("handoffMayEdit", 1));
    assert!(labels.iter().any(|(text, _)| text == &expected));
    assert!(labels.iter().any(|(text, _)| text == &plain(&root)));
    assert_eq!(dialog.results.as_ref(), Some(&root));
    assert_eq!(
        app.w.cards[0].material.as_ref().unwrap().source_path(),
        Some(file.as_path())
    );
}
