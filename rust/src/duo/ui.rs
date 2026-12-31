use super::*;
use crate::controls::{self, Palette, action, card, check, entry};

#[derive(Default)]
pub(super) struct Setup {
    pub accepted: bool,
    dismiss: bool,
    legacy: bool,
    lan_only: bool,
    pub demo: bool,
    view_only: bool,
    host_demo: bool,
    nickname: Option<String>,
    shade: crate::overlays::Shade,
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(fonts::strong(14.5)));
}
fn enter(ui: &Ui, r: Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

impl Duo {
    fn beta(&mut self, ui: &mut Ui, p: &mut Value, c: Palette, l: usize) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(" BETA ")
                    .background_color(Color32::from_rgb(253, 209, 112))
                    .color(crate::BASE)
                    .font(fonts::code(12.)),
            );
            heading(ui, ["Canvas Duo — бета-версия", "Canvas Duo — beta"][l]);
        });
        ui.weak(["Передавайте приглашение только тем, кому доверяете. После вашего подтверждения гость увидит заметки и выбранные терминалы. Разрешение на ввод даёт доступ к работе с терминалом на этом компьютере. Остановить сеанс можно в меню Duo.","Share the invitation only with someone you trust. Once you approve, the guest can see your notes and selected terminals. Input access lets them use the shared shell on this computer. Stop the session from the Duo menu."][l]);
        check(
            ui,
            &mut self.setup.dismiss,
            ["Не напоминать больше", "Don't remind me again"][l],
            c.accent,
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button(["Отмена", "Cancel"][l]).clicked() {
                self.open = false
            }
            if ui
                .add(action(
                    ["Понятно, продолжить", "Got it, continue"][l],
                    c.accent,
                ))
                .clicked()
            {
                self.setup.accepted = true;
                if self.setup.dismiss {
                    p["duoBetaNoticeDismissed"] = json!(true);
                    changed = true
                }
            }
        });
        changed
    }
    fn select_terminals(&mut self, ui: &mut Ui, w: &Workspace, c: Palette, l: usize) {
        self.share
            .selected
            .retain(|a| w.cards.iter().any(|card| a.matches(card)));
        if w.cards.iter().all(|card| card.session.is_none()) {
            ui.weak(["Пока нет терминалов", "No terminals yet"][l]);
            return;
        }
        ui.weak(format!(
            "{} · {} / {}",
            ["Выбрано терминалов", "Selected terminals"][l],
            self.share.selected.len(),
            self.share.terminal_limit()
        ));
        for item in &w.cards {
            let Some(pty) = item.session.as_ref() else {
                continue;
            };
            ui.push_id(("duo-share", item.id), |ui| {
                let mut selected = self.share.selected.iter().any(|a| a.matches(item));
                let label = if item.name.is_empty() {
                    crate::launcher::label(item.kind, l)
                } else {
                    &item.name
                };
                if ui
                    .add_enabled_ui(
                        selected || self.share.selected.len() < self.share.terminal_limit(),
                        |ui| check(ui, &mut selected, label, c.accent),
                    )
                    .inner
                {
                    if selected {
                        self.share.selected.push(sharing::Access {
                            guest: false,
                            card: item.id,
                            started: pty.started,
                            input: false,
                        })
                    } else {
                        self.share.selected.retain(|a| a.card != item.id)
                    }
                    if self.allowed {
                        self.grant(false)
                    }
                }
                if let Some(access) = self.share.selected.iter_mut().find(|a| a.matches(item)) {
                    let switched = ui
                        .indent("input", |ui| {
                            check(
                                ui,
                                &mut access.input,
                                [
                                    "Разрешать ввод при выдаче управления",
                                    "Allow input when control is granted",
                                ][l],
                                c.accent,
                            )
                        })
                        .inner;
                    if switched && self.allowed {
                        self.grant(false)
                    }
                }
            });
        }
        if !self.share.selected.is_empty() {
            ui.label(RichText::new(["Гость увидит вывод выбранных терминалов, включая пути и содержимое файлов.","Selected terminal output can contain file paths and private content."][l]).color(Color32::from_rgb(251,192,103)));
        }
    }
    fn choose_folders(&mut self, ui: &mut Ui, w: &Workspace, c: Palette, l: usize) {
        let changed = match self.share.folders.controls(ui, l, true) {
            Ok(v) => v,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let switched = if self.share.folders.has_roots() {
            check(
                ui,
                &mut self.share.allow_create,
                [
                    "Разрешить запуск терминалов и агентов в этих папках",
                    "Allow starting terminals and agents in these folders",
                ][l],
                c.accent,
            )
        } else {
            std::mem::take(&mut self.share.allow_create)
        };
        let permissions = if self.share.allow_create {
            self.agent_permissions(ui, w, c, l)
        } else {
            self.share.launches.clear_permits();
            false
        };
        if changed || switched || permissions {
            self.share.resources.invalidate();
            self.share.pages.clear();
            if self.allowed {
                self.grant(false)
            }
        }
    }
    fn choose_resources(&mut self, ui: &mut Ui, w: &Workspace, c: Palette, l: usize) {
        if self
            .share
            .resources
            .controls(ui, w, self.share.folders.has_roots(), l, c.accent)
        {
            self.share.pages.clear();
            if self.allowed {
                self.grant(false)
            }
        }
    }
    fn invite(&mut self, ui: &mut Ui, w: &Workspace, c: Palette, l: usize) {
        card(ui, c, |ui| {
            heading(ui, ["Пригласить гостя", "Invite a guest"][l]);
            if !self.setup.legacy {
                if let Some(index) = controls::segments(
                    ui,
                    c,
                    &[
                        ["Весь холст", "Full canvas"][l],
                        ["Терминалы", "Terminals"][l],
                    ],
                    Some(usize::from(self.share.terminals_only)),
                    2,
                ) {
                    self.share.terminals_only = index == 1;
                    self.share.selected.truncate(self.share.terminal_limit());
                    if self.share.terminals_only {
                        self.share.launches.clear_permits();
                    }
                }
                if self.share.terminals_only {
                    self.select_terminals(ui, w, c, l);
                } else {
                    ui.weak(["Общие заметки, области и курсоры. Терминалы и папки выбираются отдельно.","Shared notes, regions and cursors. Choose terminals and folders separately."][l]);
                    self.choose_folders(ui, w, c, l);
                    self.choose_resources(ui, w, c, l);
                }
            }
            if !self.setup.legacy {
                let mut manage = !self.setup.view_only;
                if check(
                    ui,
                    &mut manage,
                    ["Разрешить управление", "Allow control"][l],
                    c.accent,
                ) {
                    self.setup.view_only = !manage;
                }
                ui.small(["Действия выполняются на компьютере хоста. Подтвердите доступ при подключении гостя.","Actions run on the host. Confirm access when the guest connects."][l]);
            }
            let advanced = ["Доступ и подключение", "Access and connection"][l];
            ui.collapsing(advanced, |ui| {
                if !self.share.terminals_only && !self.setup.legacy {
                    self.select_terminals(ui, w, c, l);
                }
                if !self.share.terminals_only {
                    check(
                        ui,
                        &mut self.region,
                        [
                            "Показывать названия и размеры областей",
                            "Show region names and sizes",
                        ][l],
                        c.accent,
                    );
                }
                if cfg!(feature = "duo-p2p")
                    && !self.setup.legacy
                    && let Some(choice) = controls::segments(
                        ui,
                        c,
                        &["P2P", "LAN"],
                        Some(usize::from(self.setup.lan_only)),
                        2,
                    )
                {
                    self.setup.lan_only = choice == 1
                }
                ui.collapsing(["Совместимость", "Compatibility"][l], |ui| {
                    if check(
                        ui,
                        &mut self.setup.legacy,
                        [
                            "Rust 0.9 · только заметки и области",
                            "Rust 0.9 · notes and regions only",
                        ][l],
                        c.accent,
                    ) {
                        self.share = Default::default();
                    }
                    ui.weak(
                        [
                            "Для локального подключения к CanvasTTY 2.2.2 выберите LAN.",
                            "Choose LAN to connect to CanvasTTY 2.2.2 on your local network.",
                        ][l],
                    );
                });
            });
            let direct = cfg!(feature = "duo-p2p") && !self.setup.legacy && !self.setup.lan_only;
            if !direct {
                ui.label(["Локальный IP этого компьютера", "Local IP of this computer"][l]);
                ui.add(entry(&mut self.address, "127.0.0.1").char_limit(64));
                if self.address.trim() == "127.0.0.1" {
                    ui.weak(["Только на этом компьютере", "Only on this computer"][l]);
                }
            }
            let ready = !self.share.terminals_only || !self.share.selected.is_empty();
            if direct {
                ui.small("P2P · HyperDHT");
            }
            if ui
                .add_enabled(
                    ready,
                    action(
                        ["Создать и скопировать ссылку", "Create and copy link"][l],
                        c.accent,
                    ),
                )
                .clicked()
            {
                let ctx = ui.ctx();
                #[cfg(feature = "duo-p2p")]
                if direct {
                    match lan::peer::host(ctx, None) {
                        Ok(link) => {
                            self.host = true;
                            self.link = Some(link);
                            self.invitation.clear();
                            self.message =
                                ["Создаём приглашение…", "Creating invitation…"][l].into();
                        }
                        Err(e) => self.message = e,
                    }
                    return;
                }
                let host = if self.setup.legacy {
                    Link::host
                } else {
                    lan::host
                };
                match self
                    .address
                    .trim()
                    .parse()
                    .map_err(|_| ["Укажите IP", "Enter an IP address"][l].into())
                    .and_then(|ip| host(ctx, ip))
                {
                    Ok((link, id)) => {
                        self.link = Some(link);
                        self.host = true;
                        ctx.copy_text(id.clone());
                        self.invitation = id;
                        self.message = if self.setup.legacy {
                            [
                                "Ссылка скопирована и действует 10 минут",
                                "Invitation copied. Valid for 10 minutes.",
                            ][l]
                        } else {
                            [
                                "Ссылка скопирована и действует 1 час",
                                "Invitation copied. Valid for one hour.",
                            ][l]
                        }
                        .into();
                    }
                    Err(e) => self.message = e,
                }
            }
        });
    }
    fn join_or_demo(&mut self, ui: &mut Ui, c: Palette, l: usize) {
        card(ui, c, |ui| {
            heading(ui, ["Подключиться по ссылке", "Join with a link"][l]);
            ui.weak(["Ссылка-приглашение", "Invitation link"][l]);
            let field = ui.add(
                entry(
                    &mut self.invitation,
                    ["Вставьте ссылку-приглашение", "Paste invitation link"][l],
                )
                .char_limit(1800)
                .password(true),
            );
            crate::edit_menu::sensitive(&field);
            let ready = !self.invitation.trim().is_empty() && !self.live();
            if ui
                .add_enabled(ready, action(["Подключиться", "Connect"][l], c.accent))
                .clicked()
                || ready && enter(ui, field)
            {
                let join = if self.invitation.trim().starts_with("canvasduo://") {
                    lan::join
                } else {
                    Link::join
                };
                match join(ui.ctx(), &self.invitation) {
                    Ok(link) => {
                        self.link = Some(link);
                        self.host = false;
                        self.share = Default::default();
                        self.message = ["Подключение…", "Connecting…"][l].into()
                    }
                    Err(e) => self.message = e,
                }
            }
        });
        card(ui, c, |ui| {
            ui.horizontal_wrapped(|ui| {
                heading(ui, ["Демо-режим Duo", "Duo Demo mode"][l]);
                ui.colored_label(c.accent, "LOCAL");
            });
            ui.weak(["Проверьте свой курсор и движение курсора собеседника на локальном холсте без подключения друга.","Preview your cursor and a simulated peer on your local canvas without connecting."][l]);
            if let Some(role) = controls::segments(
                ui,
                c,
                &[["Как гость", "As guest"][l], ["Как хост", "As host"][l]],
                Some(usize::from(self.setup.host_demo)),
                2,
            ) {
                self.setup.host_demo = role == 1
            }
            if ui
                .add_enabled(
                    !self.live(),
                    action(["Запустить Демо-режим", "Start Demo mode"][l], c.accent),
                )
                .clicked()
            {
                self.host = self.setup.host_demo;
                self.setup.demo = true;
                self.approved = true;
                self.connected = true;
                self.share = Default::default();
                self.open = false;
                self.invitation.clear();
                self.message.clear();
            }
        });
    }
    fn profile(&mut self, ui: &mut Ui, p: &mut Value, c: Palette, l: usize) -> bool {
        let mut changed = false;
        card(ui, c, |ui| {
            heading(ui, ["Дизайн курсора", "Cursor design"][l]);
            ui.weak(
                [
                    "Выбранный курсор заменяет системный курсор на холсте в режиме Duo.",
                    "The selected design replaces the system cursor on the Duo canvas.",
                ][l],
            );
            ui.label(["Твой ник", "Your nickname"][l]);
            ui.horizontal(|ui| {
                let initial = p["duoCursorNickname"].as_str().unwrap_or_default();
                let value = self.setup.nickname.get_or_insert_with(|| initial.into());
                let field = ui.add(
                    entry(value, "")
                        .char_limit(24)
                        .desired_width((ui.available_width() - 126.).max(70.)),
                );
                let cleaned = cursor::nickname(value);
                let valid = cleaned != initial && (!cleaned.is_empty() || value.trim().is_empty());
                if ui
                    .add_enabled(valid, Button::new(["Сохранить", "Save"][l]))
                    .clicked()
                    || valid && enter(ui, field)
                {
                    *value = cleaned;
                    p["duoCursorNickname"] = json!(value);
                    changed = true;
                }
            });
            let guest = if self.live() {
                !self.host
            } else {
                !self.setup.host_demo
            };
            changed |= cursor::choices(ui, p, l, c, guest);
        });
        changed
    }
    fn offer_control(&mut self, ui: &mut Ui, c: Palette, l: usize) {
        let can_start =
            !self.share.terminals_only && self.share.allow_create && self.share.folders.has_roots();
        let has_input = self.share.selected.iter().any(|a| a.input) || can_start;
        if has_input && !self.share.terminals_only {
            ui.weak(["Гость сможет передать файлы в Duo Imports и увидит путь к сохранённой копии на вашем компьютере. После отключения файлы останутся у вас.","Guests can transfer files to Duo Imports and see the saved copy’s path on your computer. The files stay after disconnecting."][l]);
        }
        if can_start {
            ui.colored_label(Color32::LIGHT_RED,["Гость сможет запускать агентов и оболочки на вашем компьютере. Выбранные папки задают стартовый каталог, оболочка имеет права вашей учётной записи.","The guest can launch agents and shells on your computer. Shared folders are starting directories. The shell has your account permissions."][l]);
        }
        if !self.share.terminals_only {
            if self.share.resources.files && self.share.resources.geometry {
                ui.weak(["Гость сможет менять расположение карточек общих файлов и материалов. Сами файлы доступны только для чтения.","The guest can move and resize shared file and material cards. File contents stay read-only."][l]);
            }
            ui.weak(if self.region {
                [
                    "Гость сможет создавать, перемещать, изменять и удалять заметки и области.",
                    "The guest can add, move, change and remove notes and regions.",
                ][l]
            } else {
                [
                    "Гость сможет создавать, перемещать, изменять и удалять заметки.",
                    "The guest can add, move, change and remove notes.",
                ][l]
            });
        }
        if has_input {
            ui.colored_label(
                Color32::LIGHT_RED,
                [
                    "Гость сможет выполнять команды в отмеченных терминалах.",
                    "The guest will be able to run commands in the selected terminals.",
                ][l],
            );
        }
        if ui
            .add_enabled(
                !self.share.terminals_only || has_input,
                action(
                    if has_input {
                        [
                            "Разрешить управление на 5 минут",
                            "Allow control for 5 minutes",
                        ][l]
                    } else {
                        [
                            "Разрешить правку заметок на 5 минут",
                            "Allow note edits for 5 minutes",
                        ][l]
                    },
                    c.accent,
                ),
            )
            .clicked()
        {
            self.approved = true;
            self.grant(true)
        }
    }
    fn active(&mut self, ui: &mut Ui, w: &Workspace, c: Palette, l: usize) {
        card(ui, c, |ui| {
            ui.horizontal_wrapped(|ui| {
                heading(
                    ui,
                    if self.setup.demo {
                        ["Демо-режим", "Demo mode"][l]
                    } else if self.host {
                        ["Хост", "Host"][l]
                    } else {
                        ["Гость", "Guest"][l]
                    },
                );
                if self.connected {
                    ui.colored_label(c.accent, ["Подключено", "Connected"][l]);
                }
                if !self.presence.peer_name.is_empty() {
                    ui.label(&self.presence.peer_name);
                }
            });
            if !self.connected {
                ui.weak(if self.host && !self.invitation.is_empty() {
                    ["Ожидаем гостя", "Waiting for guest"][l]
                } else {
                    ["Подключение…", "Connecting…"][l]
                });
                if self.host
                    && !self.invitation.is_empty()
                    && ui
                        .button(["Скопировать приглашение", "Copy invitation"][l])
                        .clicked()
                {
                    ui.ctx().copy_text(self.invitation.clone())
                }
            } else if !self.approved {
                if self.host {
                    if !self.share.terminals_only {
                        ui.label(format!(
                            "{} · {}",
                            [
                                "Все заметки, включая новые",
                                "All notes including new notes"
                            ][l],
                            w.cards.iter().filter(|c| c.kind == NOTE).count()
                        ));
                        if self.region {
                            ui.weak(
                                [
                                    "Также будут видны области",
                                    "Region names and bounds will be visible",
                                ][l],
                            );
                        }
                    }
                    if self.lan_link()
                        && !self.share.terminals_only
                        && let Err(e) = self.share.folders.controls(ui, l, false)
                    {
                        self.message = e;
                    }
                    if self.lan_link() && !self.share.terminals_only {
                        self.choose_resources(ui, w, c, l);
                    }
                    if !self.share.selected.is_empty() {
                        self.select_terminals(ui, w, c, l)
                    }
                    if ui
                        .button(["Разрешить просмотр", "Allow viewing"][l])
                        .clicked()
                    {
                        self.approved = true;
                    }
                    if !self.setup.view_only && self.lan_link() {
                        self.offer_control(ui, c, l);
                    }
                } else {
                    ui.label(["Ожидание разрешения хоста", "Waiting for host approval"][l]);
                }
            } else if !self.setup.demo && self.host {
                if self.lan_link() {
                    ui.collapsing(
                        ["Доступ к терминалам", "Terminal access"][l],
                        |ui| self.select_terminals(ui, w, c, l),
                    );
                }
                if self.allowed {
                    ui.label(format!(
                        "{} {} s",
                        ["Управление разрешено ещё", "Control expires in"][l],
                        self.deadline
                            .map_or(0, |d| d.saturating_duration_since(Instant::now()).as_secs())
                    ));
                    if ui
                        .add(action(
                            ["Отозвать управление", "Revoke control"][l],
                            c.accent,
                        ))
                        .clicked()
                    {
                        self.grant(false)
                    }
                } else {
                    self.offer_control(ui, c, l);
                }
            } else if !self.setup.demo
                && self.lan_link()
                && ui
                    .button(if self.share.personal {
                        ["Перейти на общий холст", "Switch to shared canvas"][l]
                    } else {
                        ["Мой холст", "Personal canvas"][l]
                    })
                    .clicked()
            {
                self.share.personal = !self.share.personal;
                if self.share.personal
                    && let Some(view) = &mut self.share.legacy_view
                    && let Some(link) = self.link.as_ref()
                {
                    view.release(link);
                }
                self.open = false;
            }
            if ui
                .add(action(
                    ["Завершить сеанс", "End session"][l],
                    Color32::from_rgb(247, 135, 146),
                ))
                .clicked()
            {
                self.stop(["Сеанс завершён", "Session ended"][l].into())
            }
        });
        if self.approved && !self.host && !self.setup.demo {
            self.guest(ui, c, l);
            if !self.share.terminals_only
                && let Some(link) = self.link.as_ref().filter(|link| link.lan)
            {
                self.share.avatar.show(ui, link, l);
                self.share
                    .gallery
                    .show(ui, link, self.allowed, self.grant, l);
            }
            if self.allowed
                && !self.share.terminals_only
                && let Some(link) = self.link.as_ref().filter(|link| link.lan)
            {
                self.share.remarks.show(ui, link, self.grant, l);
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                self.share.data.show(ui, link, self.grant, l);
            }
            if self.share.from_home == Some(crate::FILES)
                && !self.share.folders.guest.roots.is_empty()
            {
                ui.scroll_to_cursor(Some(Align::Min));
                self.share.from_home = None;
            }
            if let Some(link) = self.link.as_ref().filter(|link| link.lan)
                && let Err(e) = self.share.folders.guest.show(link, ui, c, l)
            {
                self.message = e;
            }
        }
        if self.lan_link() && self.approved && self.host && !self.share.terminals_only {
            card(ui, c, |ui| {
                self.choose_folders(ui, w, c, l);
                self.choose_resources(ui, w, c, l);
                self.share.resources.avatar.controls(ui, w, c.accent, l);
                let edit = self.can_edit();
                self.share.themes.controls(ui, w, edit, l);
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                {
                    let edit = self.can_edit();
                    let assets = &mut self.share.resources;
                    if let Some(until) = self.deadline.filter(|_| edit) {
                        assets.navigation_controls(ui, w, until, l);
                    }
                    if assets.navigation.is_none()
                        || w.cards
                            .iter()
                            .any(|c| c.kind == crate::BROWSER && c.browser.duo_alias().is_some())
                    {
                        assets
                            .screen
                            .controls(ui, w, &assets.sites, edit, l, c.accent);
                    }
                    if edit && assets.plugins {
                        assets.service.controls(ui, w, c.accent, l);
                        if let Some(until) = self.deadline {
                            assets.data.controls(ui, w, l, until);
                        }
                    }
                }
            });
        }
        if self.lan_link() && self.approved {
            card(ui, c, |ui| {
                heading(ui, ["Чат", "Chat"][l]);
                let mut targets =
                    vec![("canvas".to_owned(), ["Весь холст", "Canvas"][l].to_owned())];
                if self.host {
                    for access in &self.share.selected {
                        if let Some(card) = w.cards.iter().find(|c| access.matches(c)) {
                            targets.push((card.id.to_string(), card.name.clone()));
                        }
                    }
                } else {
                    targets.extend(self.share.cards.iter().filter_map(|row| {
                        Some((row["id"].as_str()?.to_owned(), manage::caption(row, l)))
                    }));
                }
                let selected = &mut self.share.comment_target;
                if !targets.iter().any(|(id, _)| id == selected) {
                    *selected = "canvas".into()
                }
                if targets.len() > 1 {
                    let current = &targets.iter().find(|(id, _)| id == selected).unwrap().1;
                    ComboBox::from_id_salt("chat-card")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (id, name) in &targets {
                                ui.selectable_value(selected, id.clone(), name);
                            }
                        });
                }
                ScrollArea::vertical()
                    .id_salt("messages")
                    .stick_to_bottom(true)
                    .max_height(140.)
                    .show(ui, |ui| {
                        for msg in &self.share.comments {
                            let name = if msg["author"] == "host" {
                                ["Хост", "Host"][l]
                            } else {
                                ["Гость", "Guest"][l]
                            };
                            let context = targets
                                .iter()
                                .skip(1)
                                .find(|(id, _)| msg["cardId"] == *id)
                                .map_or(String::new(), |(_, title)| format!(" · {title}"));
                            ui.label(format!(
                                "{name}{context}  {}",
                                msg["text"].as_str().unwrap_or_default()
                            ));
                        }
                    });
                let input = ui.add(
                    entry(&mut self.share.typing, ["Сообщение", "Message"][l]).char_limit(1000),
                );
                if (ui.button(["Отправить", "Send"][l]).clicked() || enter(ui, input))
                    && !self.share.typing.trim().is_empty()
                {
                    let message = self.share.typing.trim().to_owned();
                    let target = self.share.comment_target.clone();
                    let result = if self.host {
                        self.share.comment(&message, true, &target)
                    } else {
                        self.link
                            .as_ref()
                            .unwrap()
                            .send(json!({"action":"comment","cardId":target,"text":message}))
                    };
                    match result {
                        Ok(()) => self.share.typing.clear(),
                        Err(e) => self.message = e,
                    }
                }
            });
        }
    }
    fn guest(&mut self, ui: &mut Ui, c: Palette, l: usize) {
        let mut command = None;
        if let Some(kind) = self.share.from_home {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(["Все действия Duo", "All Duo actions"][l])
                    .clicked()
                {
                    self.share.from_home = None;
                }
                if kind == 41 {
                    ui.weak(
                        [
                            "Хост должен разрешить временный браузер.",
                            "Ask the host to enable temporary browsing.",
                        ][l],
                    );
                } else if kind == crate::FILES {
                    if self.share.folders.guest.roots.is_empty() {
                        ui.weak(["Хост не выбрал общие папки.", "No folders are shared."][l]);
                    }
                } else if !self.allowed || !self.share.allow_create {
                    ui.weak(
                        [
                            "Запуск на хосте не разрешён.",
                            "The host has not enabled launches.",
                        ][l],
                    );
                } else {
                    ui.strong(crate::launcher::label(kind, l));
                }
            });
        }
        if self.allowed
            && self.share.allow_create
            && !matches!(self.share.from_home, Some(41 | crate::FILES))
        {
            card(ui, c, |ui| {
                heading(ui, ["Создать на компьютере хоста", "Create on the host"][l]);
                for (dir, name) in &self.share.folders.guest.roots {
                    ui.horizontal_wrapped(|ui|{
                        ui.label(name);
                        let offset=self.share.cards.len() as f32*32.;
                        if self.share.from_home.is_none_or(|i|i==0) && ui.button(crate::launcher::label(0,l)).clicked() {
                            command=Some(json!({"action":"create","provider":"terminal","cwd":dir,"x":48.+offset,"y":64.+offset,"grant":self.grant}));
                        }
                    });
                    for kind in self.share.providers.iter().copied().filter(|kind| {
                        self.share
                            .from_home
                            .is_none_or(|requested| requested == *kind)
                    }) {
                        let offset = self.share.cards.len() as f32 * 32.;
                        if let Some(v) = self
                            .share
                            .launches
                            .guest_picker(ui, l, kind, dir, self.grant, offset)
                        {
                            command = Some(v);
                        }
                    }
                }
                ui.weak(match self.share.launches.status["status"].as_str() {
                    Some("pending") => ["Хост рассматривает запрос", "Waiting for the host"][l],
                    Some("declined") => {
                        ["Запуск отклонён или запрос устарел", "Declined or expired"][l]
                    }
                    Some("started") => ["Хост запустил сессию", "Session started on the host"][l],
                    _ => [
                        "Запуск агента подтверждает хост",
                        "The host confirms agent launches",
                    ][l],
                });
            });
        }
        for card_row in &self.share.cards {
            card(ui, c, |ui| {
                heading(ui, &manage::caption(card_row, l));
                ScrollArea::both()
                    .id_salt(("duo-output", card_row["id"].as_str()))
                    .max_height(180.)
                    .show(ui, |ui| {
                        ui.monospace(
                            card_row["text"]
                                .as_str()
                                .or_else(|| card_row["output"]["buffer"].as_str())
                                .unwrap_or_default(),
                        );
                    });
                let id = card_row["id"].as_str().unwrap_or_default();
                if self.allowed && card_row["control"] == true {
                    if let Some((_, name)) = self
                        .share
                        .rename
                        .as_mut()
                        .filter(|(target, _)| target == id)
                    {
                        let field = ui.add(entry(name, ["Название", "Name"][l]).char_limit(160));
                        let save = (ui.button(["Сохранить", "Save"][l]).clicked()
                            || enter(ui, field))
                            && !name.trim().is_empty();
                        if save {
                            command = Some(
                                json!({"action":"rename","cardId":id,"text":name.trim(),"grant":self.grant}),
                            );
                        }
                        if save || ui.button(["Отмена", "Cancel"][l]).clicked() {
                            self.share.rename = None;
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(["Переименовать", "Rename"][l]).clicked() {
                                self.share.rename = Some((
                                    id.to_string(),
                                    card_row["title"].as_str().unwrap_or_default().to_string(),
                                ));
                            }
                            if self.share.closing.as_deref() == Some(id) {
                                if ui
                                    .button(["Закрыть на хосте", "Close on host"][l])
                                    .clicked()
                                {
                                    command = Some(
                                        json!({"action":"close","cardId":id,"grant":self.grant}),
                                    );
                                    self.share.closing = None
                                }
                                if ui.button(["Отмена", "Cancel"][l]).clicked() {
                                    self.share.closing = None
                                }
                            } else if ui.button(["Закрыть", "Close"][l]).clicked() {
                                self.share.closing = Some(id.to_owned());
                            }
                        });
                    }
                }
                if card_row["control"] == true && card_row["running"] == true {
                    if self.share.active != id {
                        if ui.button(["Ввести команду", "Type a command"][l]).clicked()
                        {
                            self.share.command.clear();
                            self.share.active = id.into()
                        }
                    } else {
                        let field = ui.add(
                            entry(&mut self.share.command, ["Команда", "Command"][l])
                                .char_limit(4095),
                        );
                        if (ui.button(["Выполнить", "Run"][l]).clicked() || enter(ui, field))
                            && !self.share.command.trim().is_empty()
                        {
                            let msg = json!({"action":"input","cardId":id,"text":format!("{}\r",self.share.command),"grant":self.grant});
                            if let Some(link) = &self.link {
                                match link.send(msg) {
                                    Ok(()) => self.share.command.clear(),
                                    Err(e) => self.message = e,
                                }
                            }
                        }
                    }
                }
            });
        }
        if let Some(msg) = command {
            self.send(msg);
        }
        if self.share.terminals_only {
            return;
        }
        card(ui, c, |ui| {
            heading(
                ui,
                if self.allowed {
                    ["Редактирование заметок", "Edit notes"][l]
                } else {
                    ["Только просмотр", "View only"][l]
                },
            );
            if let Some(regions) = self.doc["canvasRegions"].as_array() {
                for r in regions.iter().take(32) {
                    ui.strong(r["title"].as_str().unwrap_or_default());
                }
            }
            if let Some(items) = self.doc["stickyNotes"].as_array() {
                if items.is_empty() {
                    ui.weak(["Пока нет заметок", "No notes yet"][l]);
                }
                for row in items.iter().take(128) {
                    let text = row["text"].as_str().unwrap_or_default();
                    ui.add(Label::new(text).truncate());
                    if self.allowed && ui.button(["Изменить", "Edit"][l]).clicked() {
                        self.draft = Some((row.clone(), text.into()));
                    }
                }
            }
            let mut apply = false;
            let mut cancel = false;
            if let Some((_, text)) = &mut self.draft {
                ui.add(
                    TextEdit::multiline(text)
                        .desired_width(f32::INFINITY)
                        .margin(vec2(10., 7.))
                        .char_limit(crate::notes::LIMIT),
                );
                ui.horizontal(|ui| {
                    apply = ui
                        .add(action(["Применить", "Apply"][l], c.accent))
                        .clicked();
                    cancel = ui.button(["Отмена", "Cancel"][l]).clicked()
                });
            }
            if apply && let Some((row, text)) = &self.draft {
                match self.submit_note(row, text) {
                    Ok(()) => self.draft = None,
                    Err(e) => self.message = e,
                }
            }
            if cancel {
                self.draft = None
            }
        });
    }
    pub fn show(&mut self, ctx: &Context, w: &mut Workspace, scan: &[String]) -> bool {
        if self.host || self.open && !self.live() {
            self.share.launches.refresh(w, scan);
        }
        let mut changed = self.process(w, ctx, scan);
        if self.share.launches.pending.is_some() {
            self.open = true;
            return changed | self.confirm_launch(ctx, w, scan);
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if self.host && self.can_edit() && self.share.resources.data.confirm(ctx, w) {
            self.open = true;
            return changed;
        }
        if std::mem::take(&mut self.share.needs_fonts) {
            let notes = self.doc["stickyNotes"]
                .as_array()
                .into_iter()
                .flatten()
                .take(128);
            let content = notes
                .chain(&self.share.cards)
                .flat_map(|r| [&r["text"], &r["title"]])
                .filter_map(Value::as_str);
            fonts::ensure(ctx, content.flat_map(str::chars));
        }
        if !self.open {
            self.setup.shade = Default::default();
            if !self.live() {
                self.setup.accepted = false;
                self.setup.dismiss = false;
            }
            return changed;
        }
        let l = usize::from(w.prefs["locale"] == "en");
        let mut c = controls::palette(&w.prefs);
        c.soft = c.base.lerp_to_gamma(c.soft, 0.6);
        let notice =
            !self.setup.accepted && w.prefs["duoBetaNoticeDismissed"] != true && !self.live();
        let name = "duo-panel";
        if !self.setup.shade.dialog(ctx, name) {
            return changed;
        }
        let opacity = self.setup.shade.opacity;
        let screen = ctx.screen_rect().size();
        if self.address.is_empty() && self.link.is_none() {
            self.address = "127.0.0.1".into()
        }
        let width = (screen.x - 72.).clamp(220., if notice { 348. } else { 794. });
        let border = if notice {
            Color32::from_rgb(251, 192, 103).gamma_multiply(0.6)
        } else {
            c.fg.gamma_multiply(0.14)
        };
        let popup=Modal::new(name.into()).area(Modal::default_area(name.into()).fade_in(false).anchor(Align2::CENTER_CENTER,vec2(0.,16.)))
            .backdrop_color(Color32::TRANSPARENT).frame(Frame::new().fill(c.base.gamma_multiply(opacity)).stroke((1.,border.gamma_multiply(opacity))).inner_margin(18).corner_radius(13.))
            .show(ctx,|ui|{
                ui.multiply_opacity(opacity);ui.set_width(width);
                ui.spacing_mut().button_padding=vec2(11.,7.);ui.spacing_mut().interact_size.y=32.;
                ui.spacing_mut().item_spacing=vec2(10.,11.);
                ui.visuals_mut().override_text_color=Some(c.fg);
                if notice{
                    ScrollArea::vertical().max_height((screen.y-110.).max(86.)).show(ui,|ui|changed|=self.beta(ui,&mut w.prefs,c,l));
                    return
                }
                ui.horizontal(|ui|{
                    ui.label(RichText::new("Canvas Duo").font(fonts::strong(19.)));
                    ui.with_layout(Layout::right_to_left(Align::Center),|ui|if ui.add_sized([33.,33.],Button::new("×")).clicked(){self.open=false});
                });
                ui.separator();
                ScrollArea::vertical().max_height((screen.y-214.).max(90.)).auto_shrink([false,true]).show(ui,|ui|{
                    if self.live(){self.active(ui,w,c,l)}
                    else if width>=620.{
                        ui.columns(2,|columns|{self.invite(&mut columns[0],w,c,l);self.join_or_demo(&mut columns[1],c,l);});
                    }else{self.invite(ui,w,c,l);self.join_or_demo(ui,c,l);}
                    if !self.setup.legacy{changed|=self.profile(ui,&mut w.prefs,c,l)}
                    if !self.message.is_empty(){ui.label(&self.message);}
                });
                ui.separator();
                if ui.button(["Скопировать диагностику","Copy diagnostics"][l]).clicked(){
                    let info=json!({"version":env!("CARGO_PKG_VERSION"),"os":std::env::consts::OS,"live":self.live(),"host":self.host,"demo":self.setup.demo,"connected":self.connected,"approved":self.approved,"edit":self.allowed,"terminals":self.share.selected.len()});
                    ctx.copy_text(info.to_string());
                    self.message=["Скопировано","Copied"][l].into()
                }
            });
        if popup.should_close() {
            self.open = false
        }
        changed
    }
}

impl Duo {
    fn agent_permissions(&mut self, ui: &mut Ui, w: &Workspace, c: Palette, l: usize) -> bool {
        let launch = &mut self.share.launches;
        if launch.detected.is_empty() {
            return false;
        }
        let profiles = crate::accounts::read_profiles(&w.prefs);
        let mut changed = false;
        ui.collapsing(["Агенты для гостя","Agents for the guest"][l],|ui|{
            ui.weak(["Откройте гостю только нужные варианты. Каждый запуск агента требует отдельного подтверждения.","Choose what to offer. Each agent launch needs your separate approval."][l]);
            for kind in launch.detected.clone(){
                ui.push_id(("duo-provider",kind),|ui|{
                    let mut on=launch.choices.contains_key(&kind);
                    if check(ui,&mut on,crate::launcher::label(kind,l),c.accent){
                        if on{
                            let p=launch.choices.entry(kind).or_default();
                            if manage::supported_profile(kind,"normal"){p.profiles.insert("normal".to_owned());}
                        }else{launch.remove_provider(kind);}
                        changed=true
                    }
                    if !on{return}
                    ui.indent("permissions",|ui|{
                        let permit=launch.choices.entry(kind).or_default();
                        for profile in crate::agents::profiles(kind).filter(|v|manage::supported_profile(kind,v)){
                            let mut enabled=permit.profiles.contains(profile);
                            if check(ui,&mut enabled,crate::launch_dialog::mode(profile,l),c.accent){
                                if enabled{permit.profiles.insert(profile.to_owned());}else{permit.profiles.remove(profile);}
                                changed=true;
                            }
                        }
                        if manage::orchestrator(w,kind){
                            changed|=check(ui,&mut permit.orchestrator,["Разрешить запрос роли оркестратора","Allow orchestrator requests"][l],c.accent);
                        }
                        for p in profiles.iter().filter(|p|p.launcher_enabled && p.provider.eq_ignore_ascii_case(crate::APPS[kind]) && manage::safe_name(p)){
                            let mut allowed=launch.account_enabled(&p.id);
                            let caption=format!("{} · {}",["Предложить аккаунт","Offer account"][l],p.name);
                            if ui.push_id(&p.id,|ui|check(ui,&mut allowed,&caption,c.accent)).inner{
                                if !launch.permit_account(w,kind,&p.id,allowed){
                                    self.message=["Недоступны папка или CLI аккаунта","Account directory or CLI unavailable"][l].into();
                                }
                                changed=true;
                            }
                        }
                    });
                });
            }
        });
        changed
    }
    fn confirm_launch(&mut self, ctx: &Context, w: &mut Workspace, scan: &[String]) -> bool {
        let Some(p) = self.pending_launch(w, scan) else {
            return false;
        };
        if !p.valid {
            return self.settle_launch(w, ctx, scan, &p.id, false);
        }
        let l = usize::from(w.prefs["locale"] == "en");
        let c = controls::palette(&w.prefs);
        let mut answer = None;
        let prompt=Modal::new(Id::new(("duo-agent-confirm",&p.id))).show(ctx,|ui|{
            ui.set_width(460_f32.min(ctx.screen_rect().width()-64.).max(180.));
            heading(ui,["Гость запрашивает запуск на этом компьютере","Guest requests a launch on this computer"][l]);
            let role=if p.orchestrator{["Оркестратор","Orchestrator"][l]}else{["Агент","Agent"][l]};
            ui.strong(format!("{} · {} · {}",p.provider,crate::launch_dialog::mode(&p.profile,l),role));
            ui.label(if p.account.is_empty(){["Аккаунт по умолчанию","Default account"][l]}else{&p.account});
            ui.monospace(&p.directory);
            ui.colored_label(Color32::LIGHT_RED,["Гость сможет вводить команды и видеть вывод этого сеанса с правами выбранного аккаунта. Стартовая папка не ограничивает доступ к другим файлам.","The guest can send input and see this session’s output with the chosen account’s permissions. The starting folder does not restrict file access."][l]);
            if p.orchestrator{ui.colored_label(Color32::LIGHT_RED,["Оркестратор может управлять подчинёнными агентами.","An orchestrator can control child agents."][l]);}
            let Some(request)=self.share.launches.pending.as_mut() else{return};
            check(ui,&mut request.confirmed,["Подтверждаю параметры этого запуска","I approve these launch settings"][l],c.accent);
            ui.horizontal_wrapped(|ui|{
                if ui.button(["Отклонить","Decline"][l]).clicked(){answer=Some(false)}
                if ui.add_enabled(request.confirmed,action(["Разрешить один запуск","Allow once"][l],c.accent)).clicked(){answer=Some(true)}
            });
        });
        if prompt.should_close() {
            answer = Some(false)
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        answer.is_some_and(|yes| self.settle_launch(w, ctx, scan, &p.id, yes))
    }
}

impl manage::Launches {
    fn guest_picker(
        &mut self,
        ui: &mut Ui,
        l: usize,
        kind: usize,
        dir: &str,
        grant: u64,
        offset: f32,
    ) -> Option<Value> {
        let provider = crate::APPS[kind].to_ascii_lowercase();
        let permit = self.offers.get(&kind);
        if !self.scope.is_empty() && permit.is_none() {
            return None;
        }
        let selected = self.selected.entry(kind).or_default();
        let profiles = crate::agents::profiles(kind)
            .filter(|p| permit.map_or(*p == "normal", |offers| offers.profiles.contains(*p)))
            .collect::<Vec<_>>();
        if profiles.is_empty() {
            return None;
        }
        if selected.profile.is_empty() {
            selected.profile = if profiles.contains(&"normal") {
                "normal"
            } else {
                profiles[0]
            }
            .into();
        }
        let accounts = self
            .remote
            .iter()
            .filter(|r| r["provider"] == provider)
            .collect::<Vec<_>>();
        let current = selected.account.as_ref().and_then(|(id, rev)| {
            accounts
                .iter()
                .find(|r| r["id"] == *id && r["revision"] == *rev)
        });
        let can_request = (selected.account.is_none() || current.is_some())
            && profiles.contains(&selected.profile.as_str())
            && (!selected.orchestrator || permit.is_some_and(|a| a.orchestrator))
            && self.status["status"] != "pending";
        let mut request = None;
        ui.push_id((dir,kind),|ui|ui.horizontal_wrapped(|ui|{
            ui.strong(crate::launcher::label(kind,l));
            ComboBox::from_id_salt("profile").selected_text(crate::launch_dialog::mode(&selected.profile,l)).show_ui(ui,|ui|{
                for p in profiles{ui.selectable_value(&mut selected.profile,p.into(),crate::launch_dialog::mode(p,l));}
            });
            if !accounts.is_empty()||selected.account.is_some(){
                let default=["По умолчанию","Default"][l];
                let name=if selected.account.is_none(){default}else{current.and_then(|r|r["name"].as_str()).unwrap_or(["Выберите заново","Choose again"][l])};
                ComboBox::from_id_salt("account").selected_text(name).show_ui(ui,|ui|{
                    ui.selectable_value(&mut selected.account,None,default);
                    for r in &accounts{
                        if let (Some(id),Some(rev),Some(name))=(r["id"].as_str(),r["revision"].as_str(),r["name"].as_str()){
                            ui.selectable_value(&mut selected.account,Some((id.to_owned(),rev.to_owned())),name);
                        }
                    }
                });
            }
            if permit.is_some_and(|p|p.orchestrator){
                ui.checkbox(&mut selected.orchestrator,["Оркестратор","Orchestrator"][l]);
            }else{selected.orchestrator=false}
            if ui.add_enabled(can_request,Button::new(["Запросить запуск","Request launch"][l])).clicked(){
                let mut v=json!({"action":"create","provider":provider,"profile":selected.profile,
                    "role":if selected.orchestrator{"orchestrator"}else{"agent"},"cwd":dir,"x":48.+offset,"y":64.+offset,"grant":grant});
                if !self.scope.is_empty(){v["launchScope"]=json!(self.scope);}
                if let Some((id,rev))=&selected.account{v["accountProfileId"]=json!(id);v["accountProfileRevision"]=json!(rev);}
                request=Some(v);
            }
        }));
        request
    }
}
