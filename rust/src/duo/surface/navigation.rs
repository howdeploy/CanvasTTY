//! v2.2.2 browser resource calls with an additional per-origin host grant.
use super::*;
pub(in crate::duo) fn handles(channel: &str) -> bool {
    matches!(
        channel,
        "browser:open"
            | "browser:close"
            | "browser:close-all-tabs"
            | "browser:new-tab"
            | "browser:select-tab"
            | "browser:close-tab"
            | "browser:tab-action"
            | "browser:navigate"
            | "browser:back"
            | "browser:forward"
            | "browser:reload"
    )
}
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
impl resources::Exports {
    pub(in crate::duo) fn stop_navigation(&mut self) {
        if self.navigation.take().is_some() {
            self.screen.revoke()
        }
    }
    pub(in crate::duo) fn maintain_navigation(&mut self, w: &Workspace, allowed: bool) {
        if self.navigation.as_ref().is_some_and(|n| {
            !allowed
                || !n.live()
                || !self.sites.iter().any(|site| site == n.origin())
                || !w.cards.iter().any(|c| {
                    c.id == n.card()
                        && c.kind == crate::BROWSER
                        && c.browser.duo_sites().iter().any(|site| site == n.origin())
                })
        }) {
            self.stop_navigation()
        }
    }
    pub(in crate::duo) fn navigation_controls(
        &mut self,
        ui: &mut Ui,
        w: &Workspace,
        until: Instant,
        l: usize,
    ) {
        let Some(card) = w.cards.iter().find(|c| c.kind == crate::BROWSER) else {
            return;
        };
        if let Some(origin) = self.navigation.as_ref().map(|n| n.origin()) {
            ui.weak(format!(
                "{} · {origin}",
                ["Временные вкладки гостя", "Guest temporary tabs"][l]
            ));
            if ui
                .button(["Отозвать навигацию", "Revoke browsing"][l])
                .clicked()
            {
                self.stop_navigation();
            }
        } else if !self.sites.is_empty() {
            ui.weak(["Гость сможет открывать страницы одного сайта во временных вкладках. Просмотр страницы и ввод включаются отдельно.",
                "The guest can browse one site in temporary tabs. Page sharing and input require separate approval."][l]);
            for site in card
                .browser
                .duo_sites()
                .into_iter()
                .filter(|site| self.sites.contains(site))
            {
                let label = format!("{} · {site}", ["Разрешить навигацию", "Allow browsing"][l]);
                if ui.button(label).clicked() {
                    self.screen.revoke();
                    self.navigation = crate::browser::duo::Permit::new(card.id, &site, until);
                    break;
                }
            }
        }
    }
    pub(in crate::duo) fn navigate(
        &mut self,
        w: &mut Workspace,
        command: &Value,
        manage: bool,
    ) -> Result<Value, String> {
        if !manage {
            return Err("Duo browsing is unavailable".into());
        }
        self.maintain_navigation(w, true);
        let permit = self
            .navigation
            .as_ref()
            .ok_or("Duo browsing is unavailable")?;
        let plugin_request = if command["channel"] == plugin_data::BROWSE {
            if !self.plugins {
                return Err("Plugin not shared".into());
            }
            Some(self.data.browser_request(w, command)?)
        } else {
            None
        };
        let card = w
            .cards
            .iter_mut()
            .find(|c| c.kind == crate::BROWSER && c.id == permit.card())
            .ok_or("Browser closed")?;
        permit.apply(
            &mut card.browser,
            plugin_request.as_ref().unwrap_or(command),
        )?;
        // Each page change or tab switch needs fresh permission to see or edit the page.
        self.screen.revoke();
        if command["channel"] == "browser:close" || plugin_request.is_some() {
            return Ok(Value::Null);
        }
        permit
            .snapshot(&card.browser)
            .ok_or_else(|| "Duo browsing is unavailable".to_owned())
    }
}

#[derive(Default)]
pub(in crate::duo) struct Guest {
    origin: String,
    scope: String,
    open: bool,
    tabs: Vec<String>,
    current: Option<usize>,
    previous: bool,
    next: bool,
    address: String,
    waiting: Option<Instant>,
    failed: bool,
    information: Option<[&'static str; 2]>,
    confirm_all: bool,
}
impl Guest {
    pub(in crate::duo) fn receive(&mut self, state: &Value, manage: bool) {
        let grant = &state["duoNavigation"];
        let Some(scope) = grant["id"]
            .as_str()
            .filter(|s| manage && crate::pairing::valid(s, 16))
        else {
            *self = Self::default();
            return;
        };
        let Some(origin) = grant["origin"].as_str().filter(|url| {
            url.len() <= 2048 && !url.is_empty() && crate::browser::public_url(url) == *url
        }) else {
            *self = Self::default();
            return;
        };
        if self.scope != scope || self.origin != origin {
            *self = Self {
                scope: scope.to_owned(),
                origin: origin.to_owned(),
                ..Default::default()
            };
        }
        let active = state["activeTabId"].as_str();
        let before = self.current.and_then(|i| self.tabs.get(i)).cloned();
        self.open = state["visible"] == true;
        self.tabs.clear();
        self.previous = false;
        self.next = false;
        self.current = None;
        self.information = None;
        for row in state["tabs"].as_array().into_iter().flatten().take(24) {
            let Some(id) = row["id"]
                .as_str()
                .filter(|s| crate::pairing::valid(s, 16) && row["url"] == origin)
            else {
                continue;
            };
            if active == Some(id) {
                self.current = Some(self.tabs.len());
                self.previous = row["canGoBack"] == true;
                self.next = row["canGoForward"] == true;
                self.information = if row["status"] == "error" {
                    Some(["Не удалось открыть страницу", "Unable to load this page"])
                } else if row["loading"] == true {
                    Some([
                        "Ожидание загрузки страницы у владельца",
                        "Waiting for the page to load on the host",
                    ])
                } else if state["duoFrameAvailable"] != true {
                    Some([
                        "Показ страницы требует отдельного разрешения владельца",
                        "The host needs to allow viewing this page separately",
                    ])
                } else {
                    None
                };
            }
            self.tabs.push(id.to_owned());
        }
        if before.as_deref() != active {
            self.address.clear();
            self.confirm_all = false
        }
    }
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub(in crate::duo) fn open_from_home(&mut self, link: &Link, grant: u64) -> bool {
        if self.scope.is_empty() {
            return false;
        }
        if !self.open {
            self.request(link, "browser:open", json!([]), grant);
        }
        !self.failed
    }
    fn request(&mut self, link: &Link, channel: &str, args: Value, grant: u64) {
        if self.scope.is_empty() || self.waiting.is_some() || !handles(channel) {
            return;
        }
        let cmd = json!({"action":"resource","channel":channel,"args":args,"grant":grant,"duoNavigationId":self.scope});
        self.failed = link.send(cmd).is_err();
        if !self.failed {
            self.waiting = Some(Instant::now());
        }
    }
    pub(in crate::duo) fn reply(&mut self, value: Option<&Value>, manage: bool) {
        if self.waiting.take().is_none() {
            return;
        }
        if !manage {
            *self = Self::default();
            return;
        }
        self.failed = value.is_none();
        if let Some(data) = value {
            if data.is_null() {
                self.open = false;
                self.address.clear();
            } else if data["duoNavigation"]["id"] == self.scope {
                self.receive(data, manage)
            } else {
                self.failed = true;
            }
        }
    }
    fn shortcuts(&self, ui: &Ui, grant: u64) -> Option<(&'static str, Value)> {
        let active = self.tabs.get(self.current?)?;
        let address = Id::new(("duo-browser-address", &self.scope));
        let view = Id::new(("duo-browser", active, grant));
        if !ui.memory(|m| m.has_focus(address) || m.has_focus(view)) {
            return None;
        }
        let mods = ui.input(|i| i.modifiers);
        if !(mods.ctrl || mods.command) || mods.alt {
            return None;
        }
        if !mods.shift && ui.input_mut(|input| input.consume_key(mods, Key::L)) {
            ui.memory_mut(|m| m.request_focus(address));
            return None;
        }
        ui.input_mut(|input| {
            let action = if input.consume_key(mods, Key::Tab) {
                if mods.shift { "previous" } else { "next" }
            } else if input.consume_key(mods, Key::T) {
                if mods.shift { "reopen" } else { "new" }
            } else if !mods.shift && input.consume_key(mods, Key::W) {
                "close"
            } else {
                return None;
            };
            Some(("browser:tab-action", json!([action])))
        })
    }
    fn controls(&mut self, ui: &mut Ui, l: usize) -> Option<(&'static str, Value)> {
        let mut command = None;
        if !self.open {
            if ui
                .button(["Открыть временную вкладку", "Open temporary tab"][l])
                .clicked()
            {
                command = Some(("browser:open", json!([])));
            }
            return command;
        }
        let current = self.current.and_then(|i| self.tabs.get(i)).cloned();
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("+")
                .on_hover_text(["Новая вкладка", "New tab"][l])
                .clicked()
            {
                command = Some(("browser:new-tab", json!([])));
            }
            if ui.button(["Вернуть", "Reopen"][l]).clicked() {
                command = Some(("browser:tab-action", json!(["reopen"])));
            }
            if let Some(index) = self.current {
                let name = |i: usize| format!("{} {}", ["Вкладка", "Tab"][l], i + 1);
                ComboBox::from_id_salt("duo-tabs")
                    .selected_text(name(index))
                    .show_ui(ui, |ui| {
                        for (i, id) in self.tabs.iter().enumerate() {
                            if ui.selectable_label(i == index, name(i)).clicked() {
                                command = Some(("browser:select-tab", json!([id])));
                            }
                        }
                    });
                for (symbol, action, caption) in [
                    ("‹", "previous", ["Предыдущая вкладка", "Previous tab"]),
                    ("›", "next", ["Следующая вкладка", "Next tab"]),
                ] {
                    if ui
                        .add_enabled(self.tabs.len() > 1, Button::new(symbol))
                        .on_hover_text(caption[l])
                        .clicked()
                    {
                        command = Some(("browser:tab-action", json!([action])));
                    }
                }
                if ui
                    .button("×")
                    .on_hover_text(["Закрыть вкладку", "Close tab"][l])
                    .clicked()
                {
                    command = Some(("browser:close-tab", json!([current])));
                }
                if self.confirm_all {
                    if ui
                        .button(crate::settings::text("closeAllTabsShort", l))
                        .clicked()
                    {
                        command = Some(("browser:close-all-tabs", json!([])));
                        self.confirm_all = false;
                    }
                    if ui.button(["Отмена", "Cancel"][l]).clicked() {
                        self.confirm_all = false;
                    }
                } else if ui.button(["Закрыть все…", "Close all…"][l]).clicked() {
                    self.confirm_all = true;
                }
            }
            if ui.button(["Свернуть", "Hide"][l]).clicked() {
                command = Some(("browser:close", json!([])));
            }
        });
        if let Some(id) = current {
            ui.horizontal_wrapped(|ui| {
                for (enabled, symbol, action, labels) in [
                    (self.previous, "←", "browser:back", ["Назад", "Back"]),
                    (self.next, "→", "browser:forward", ["Вперёд", "Forward"]),
                    (true, "↻", "browser:reload", ["Обновить", "Reload"]),
                ] {
                    if ui
                        .add_enabled(enabled, Button::new(symbol))
                        .on_hover_text(labels[l])
                        .clicked()
                    {
                        command = Some((action, json!([id])));
                    }
                }
                let input = ui.add(
                    TextEdit::singleline(&mut self.address)
                        .id(Id::new(("duo-browser-address", &self.scope)))
                        .hint_text(&self.origin)
                        .desired_width((ui.available_width() - 78.).max(100.))
                        .char_limit(2048),
                );
                if ui.button(["Перейти", "Go"][l]).clicked()
                    || input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                {
                    let value = if self.address.trim().is_empty() {
                        "/"
                    } else {
                        self.address.trim()
                    };
                    command = Some(("browser:navigate", json!([id, value])));
                }
            });
        }
        command
    }
    pub(in crate::duo) fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        link: &Link,
        grant: u64,
        l: usize,
    ) -> Rect {
        if self.scope.is_empty() || area.width() < 160. || area.height() < 60. {
            return area;
        }
        if self
            .waiting
            .is_some_and(|t| t.elapsed() > Duration::from_secs(8))
        {
            self.waiting = None;
            self.failed = true;
        }
        let r = ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(area));
            if self.waiting.is_none()
                && let Some((channel, args)) = self.shortcuts(ui, grant)
            {
                self.request(link, channel, args, grant);
            }
            let waiting = self.waiting.is_some();
            if let Some((channel, args)) =
                ui.add_enabled_ui(!waiting, |ui| self.controls(ui, l)).inner
            {
                self.request(link, channel, args, grant);
            }
            if self.failed {
                ui.weak(["Переход недоступен", "Navigation unavailable"][l]);
            } else if self.open
                && let Some(info) = self.information
            {
                ui.weak(info[l]);
            }
        });
        area.with_min_y((r.response.rect.bottom() + 6.).min(area.bottom()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ORIGIN: &str = "https://demo.invalid";
    #[test]
    fn temporary_tab_toolbar_keeps_room_for_the_page_and_shortcuts_follow_focus() {
        let state = json!({"duoNavigation":{"origin":ORIGIN,"id":"a".repeat(32)},
            "visible":true,"activeTabId":"b".repeat(32),
            "tabs":[{"id":"b".repeat(32),"url":ORIGIN,"canGoBack":true}]});
        let mut nav = Guest::default();
        nav.receive(&state, true);
        let (link, rx) = Link::recorder();
        let ctx = Context::default();
        for (focus, key) in [(false, Key::W), (true, Key::L), (true, Key::W)] {
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120., 680.))),
                focused: true,
                modifiers: Modifiers::CTRL,
                ..Default::default()
            };
            raw.events.push(eframe::egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL,
            });
            let _ = ctx.run(raw, |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    if focus {
                        ui.memory_mut(|m| {
                            m.request_focus(Id::new(("duo-browser", &nav.tabs[0], 7u64)))
                        });
                    }
                    let rect = Rect::from_min_size(pos2(50., 70.), vec2(880., 465.));
                    let remaining = nav.show(ui, rect, &link, 7, 1);
                    assert!(remaining.height() > 290. && remaining.top() > rect.top());
                });
            });
            if focus && key == Key::W {
                let command = rx.try_recv().unwrap();
                assert_eq!(command["channel"], "browser:tab-action");
                assert_eq!(command["args"], json!(["close"]));
            } else {
                assert!(rx.try_recv().is_err());
            }
        }
    }
    #[test]
    fn browser_guest_needs_explicit_navigation_capability_and_a_live_grant() {
        let mut state = Guest::default();
        let (link, rx) = Link::recorder();
        let mut meta =
            json!({"visible":true,"activeTabId":"site-0","tabs":[{"id":"site-0","url":ORIGIN}]});
        state.receive(&meta, true);
        state.request(&link, "browser:open", json!([]), 2);
        assert!(rx.try_recv().is_err());
        meta["duoNavigation"] = json!({"origin":ORIGIN,"id":"a".repeat(32)});
        state.receive(&meta, false);
        state.request(&link, "browser:open", json!([]), 2);
        assert!(rx.try_recv().is_err());
        state.receive(&meta, true);
        state.request(&link, "browser:execute", json!([]), 2);
        assert!(rx.try_recv().is_err());
        state.request(&link, "browser:open", json!([]), 2);
        let cmd = rx.try_recv().unwrap();
        assert_eq!(cmd["grant"], 2);
        assert_eq!(cmd["duoNavigationId"], meta["duoNavigation"]["id"]);
        state.reply(Some(&meta), false);
        assert!(state.scope.is_empty() && state.tabs.is_empty());
    }

    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    #[test]
    fn two_rust_peers_cover_navigation_and_revocation_without_host_tab_or_path_disclosure() {
        let mut room = fixture::Room::connect();
        let card = room.w.add(crate::BROWSER, &room.ctx).unwrap();
        let b = &mut room.w.cards[0].browser;
        b.restore(&[
            "https://demo.invalid/private-owner".into(),
            "https://unrelated.invalid/private".into(),
        ]);
        let saved = b.saved();
        let owner = b.current_page().unwrap();
        let owner_id = owner.0.to_string();
        room.host.share.resources.sites = vec![ORIGIN.into()];
        room.host.approved = true;
        room.host.grant(true);
        room.wait(|p| p.guest.allowed);
        assert!(room.guest.share.navigation.scope.is_empty());
        let test = json!({"channel":"browser:open","args":[]});
        assert!(
            room.host
                .share
                .resources
                .navigate(&mut room.w, &test, true)
                .is_err()
        );
        room.host.share.resources.navigation =
            crate::browser::duo::Permit::new(card, ORIGIN, room.host.deadline.unwrap());
        room.wait(|p| !p.guest.share.navigation.scope.is_empty());
        let visit = |room: &mut fixture::Room, channel: &str, args: Value, ok: bool| {
            let guest = &mut room.guest;
            let nav = &mut guest.share.navigation;
            nav.request(guest.link.as_ref().unwrap(), channel, args, guest.grant);
            assert!(nav.waiting.is_some(), "{channel}");
            room.wait(|p| p.guest.share.navigation.waiting.is_none());
            assert_eq!(room.guest.share.navigation.failed, !ok, "{channel}");
            let response = room.host.snapshot(&room.w, false).unwrap();
            let data = response["document"].to_string();
            for sensitive in [
                "private-owner",
                "/guest-page",
                "unrelated.invalid",
                "/temporary",
                "/second",
            ] {
                assert!(!data.contains(sensitive));
            }
            assert_eq!(response["document"]["browser"]["duoFrameAvailable"], false);
            assert_eq!(response["document"]["browser"]["duoInputAllowed"], false);
            assert!(room.guest.share.surface.id.is_empty());
            assert_eq!(room.w.cards[0].browser.current_page().unwrap(), owner);
            assert_eq!(room.w.cards[0].browser.saved(), saved);
        };
        visit(&mut room, "browser:open", json!([]), true);
        let first = room.guest.share.navigation.tabs[0].clone();
        visit(
            &mut room,
            "browser:navigate",
            json!([first, "/guest-page"]),
            true,
        );
        assert!(room.guest.share.navigation.previous);
        visit(&mut room, "browser:back", json!([first]), true);
        assert!(room.guest.share.navigation.next);
        visit(&mut room, "browser:forward", json!([first]), true);
        visit(&mut room, "browser:reload", json!([first]), true);
        visit(&mut room, "browser:new-tab", json!(["/second"]), true);
        let second = room.guest.share.navigation.tabs[1].clone();
        visit(&mut room, "browser:close-tab", json!([owner_id]), false);
        visit(
            &mut room,
            "browser:navigate",
            json!([first, "https://unrelated.invalid"]),
            false,
        );
        visit(&mut room, "browser:select-tab", json!([first]), true);
        for op in ["next", "previous", "new", "close", "reopen"] {
            visit(&mut room, "browser:tab-action", json!([op]), true);
        }
        visit(&mut room, "browser:close-tab", json!([second]), true);
        visit(&mut room, "browser:close", json!([]), true);
        assert!(!room.guest.share.navigation.open);
        visit(&mut room, "browser:open", json!(["/temporary"]), true);
        visit(&mut room, "browser:close-all-tabs", json!([]), true);
        assert!(room.guest.share.navigation.tabs.is_empty());
        let old = room.guest.share.navigation.scope.clone();
        room.host.grant(false);
        room.wait(|p| !p.guest.allowed);
        assert!(room.guest.share.navigation.scope.is_empty());
        assert!(room.host.share.resources.navigation.is_none());
        room.host.grant(true);
        room.host.share.resources.navigation =
            crate::browser::duo::Permit::new(card, ORIGIN, room.host.deadline.unwrap());
        room.wait(|p| p.guest.allowed && !p.guest.share.navigation.scope.is_empty());
        let stale = json!({"channel":"browser:open","args":[],"duoNavigationId":old});
        assert!(
            room.host
                .share
                .resources
                .navigate(&mut room.w, &stale, true)
                .is_err()
        );
        room.host.share.resources.sites.clear();
        room.wait(|p| p.guest.share.navigation.scope.is_empty());
        assert!(room.host.share.resources.navigation.is_none());
    }
}
