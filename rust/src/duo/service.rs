//! The guest sees a local text control, never executable plugin code.
use super::*;
pub(super) const CHANNEL: &str = "plugins:service-request";
pub(super) fn data_channel(channel: &str) -> bool {
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    {
        plugin_data::handles(channel)
    }
    #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
    {
        let _ = channel;
        false
    }
}

#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
pub(super) mod host {
    use super::*;
    use crate::plugins::{
        Pack,
        duo_plugin::{Echo, Reply},
    };
    const DENIED: &str = "Shared service unavailable";
    struct Call {
        req: lan::Request,
        base: Value,
        reply: Reply,
        until: Instant,
    }
    #[derive(Default)]
    pub(in crate::duo) struct Host {
        chosen: Option<Echo>,
        pending: Option<Call>,
        last: Option<Instant>,
    }
    fn placements(w: &Workspace) -> impl Iterator<Item = &Value> {
        w.prefs["pluginCanvas"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .filter(|v| board::bounds(v).is_some())
    }
    fn fail(req: lan::Request) {
        let _ = req.reply.try_send(Err(DENIED.into()));
    }
    impl Host {
        pub(in crate::duo) fn revoke(&mut self) {
            self.chosen = None;
            if let Some(call) = self.pending.take() {
                fail(call.req)
            }
        }
        fn live<'a>(&self, w: &'a Workspace) -> Option<&'a Pack> {
            let placed = self.chosen.as_ref()?;
            w.plugins
                .iter()
                .find(|p| placements(w).any(|row| placed.live(p, row)))
        }
        pub(in crate::duo) fn controls(
            &mut self,
            ui: &mut Ui,
            w: &Workspace,
            accent: Color32,
            l: usize,
        ) {
            for row in placements(w) {
                let Some(target) = w.plugins.iter().find_map(|p| Echo::for_placement(p, row))
                else {
                    continue;
                };
                let mut on = self.chosen.as_ref() == Some(&target);
                let label = format!(
                    "{} · {}",
                    target.plugin,
                    [
                        "Разрешить обмен текстом через Echo и обновление счётчика",
                        "Allow Echo messages and updating the counter"
                    ][l]
                );
                if ui
                    .push_id(&target.placement, |ui| {
                        crate::controls::check(ui, &mut on, &label, accent)
                    })
                    .inner
                {
                    self.revoke();
                    self.chosen = on.then_some(target)
                }
            }
        }
        pub(in crate::duo) fn decorate(&self, rows: &mut [Value], w: &Workspace) {
            if let Some(target) = &self.chosen
                && self.live(w).is_some()
                && let Some(row) = rows
                    .iter_mut()
                    .find(|v| v["id"] == target.placement && v["pluginId"] == target.plugin)
            {
                row["duoEcho"] = json!(true);
            }
        }
        pub(in crate::duo) fn request(
            &mut self,
            w: &Workspace,
            ctx: &Context,
            deadline: Instant,
            req: lan::Request,
            base: Value,
        ) {
            let until = deadline.min(req.until);
            if self.pending.is_some()
                || Instant::now() >= until
                || self
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(450))
            {
                fail(req);
                return;
            }
            self.last = Some(Instant::now());
            let Some(reply) = self
                .live(w)
                .and_then(|p| self.chosen.as_ref()?.send(p, &req.command["args"], until))
            else {
                fail(req);
                return;
            };
            self.pending = Some(Call {
                req,
                base,
                reply,
                until,
            });
            ctx.request_repaint_after(Duration::from_millis(25));
        }
        pub(in crate::duo) fn tick(&mut self, w: &Workspace, ctx: &Context, active: bool) {
            if self.chosen.is_none() {
                return;
            }
            if !active || self.live(w).is_none() {
                self.revoke();
                return;
            }
            let Some(mut call) = self.pending.take() else {
                return;
            };
            if Instant::now() >= call.until {
                fail(call.req);
                return;
            }
            match call.reply.poll() {
                Ok(None) => {
                    self.pending = Some(call);
                    ctx.request_repaint_after(Duration::from_millis(25));
                }
                Ok(Some(value)) => {
                    call.base["result"] = json!({"value":value});
                    let _ = call.req.reply.try_send(Ok(call.base));
                }
                Err(()) => fail(call.req),
            }
        }
    }
    #[cfg(test)]
    #[test]
    #[ignore = "requires Node and isolated CanvasTTY v2.2.2 example"]
    fn original_echo_over_loopback_requires_a_second_grant_and_stops_on_removal() {
        let mut room = fixture::Room::connect();
        let tick = crate::plugins::duo_plugin::fixture(&mut room.w);
        tick(&room.w, &room.ctx);
        let row = json!({"id":"canvas-1","pluginId":"com.example.service-echo","contributionId":"echo",
                    "position":{"x":0,"y":0},"size":{"width":380,"height":260}});
        room.w.prefs["pluginCanvas"] = json!([row]);
        room.host.share.resources.plugins = true;
        room.host.approved = true;
        room.host.grant(true);
        room.wait(|r| r.guest.allowed && !r.guest.share.resources.guest.is_empty());
        assert!(room.guest.share.service.plugin.is_empty());
        let target = Echo::for_placement(room.w.plugins.last().unwrap(), &row).unwrap();
        room.host.share.resources.service.chosen = Some(target);
        room.wait(|r| !r.guest.share.service.plugin.is_empty());
        let guest = &mut room.guest;
        guest.share.service.text = "Hello Duo".into();
        guest
            .share
            .service
            .send(guest.link.as_ref().unwrap(), guest.grant);
        room.wait(|r| {
            tick(&r.w, &r.ctx);
            r.guest.share.service.pending.is_none()
        });
        assert_eq!(
            room.guest.share.service.answer,
            Some((1, "Hello Duo".into()))
        );
        room.w.prefs["pluginCanvas"] = json!([]);
        room.wait(|r| {
            r.host.share.resources.service.chosen.is_none()
                && r.guest.share.service.plugin.is_empty()
        });
    }
}
#[derive(Default)]
pub(super) struct Guest {
    id: String,
    plugin: String,
    text: String,
    pending: Option<String>,
    answer: Option<(u64, String)>,
    failed: bool,
}
impl Guest {
    pub(super) fn receive(&mut self, doc: &Value, allowed: bool) {
        let selected = doc["settings"]["pluginCanvas"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .find(|v| {
                allowed
                    && board::bounds(v).is_some()
                    && (v["duoEcho"] == true
                        || v["pluginId"] == "com.example.service-echo"
                            && doc["plugins"].as_array().is_some_and(|packs| {
                                packs.iter().take(128).any(|p| {
                                    p["enabled"] == true
                                        && p["manifest"]["id"] == v["pluginId"]
                                        && p["manifest"]["services"].as_array().is_some_and(|s| {
                                            s.iter().any(|service| service["id"] == "echo")
                                        })
                                })
                            }))
            });
        let Some((id, plugin)) = selected
            .and_then(|v| Some((v["id"].as_str()?, v["pluginId"].as_str()?)))
            .filter(|(id, plugin)| {
                !id.is_empty() && id.len() <= 80 && crate::manifest::valid_id(plugin, 80)
            })
        else {
            *self = Self::default();
            return;
        };
        if self.id != id || self.plugin != plugin {
            *self = Self {
                id: id.into(),
                plugin: plugin.into(),
                ..Default::default()
            }
        }
    }
    pub(super) fn reply(&mut self, result: &Value) {
        let Some(sent) = self.pending.take() else {
            return;
        };
        self.answer = result["count"]
            .as_u64()
            .filter(|n| *n <= 9_007_199_254_740_991 && result["echo"]["text"] == sent)
            .map(|n| (n, sent));
        self.failed = self.answer.is_none();
    }
    fn send(&mut self, link: &Link, grant: u64) {
        if self.pending.is_some()
            || self.plugin.is_empty()
            || self.text.trim().is_empty()
            || self.text.encode_utf16().count() > 2048
            || self.text.chars().any(char::is_control)
        {
            return;
        }
        let cmd = json!({"action":"resource","channel":CHANNEL,"args":[self.plugin,"echo","echo",{"text":self.text}],"grant":grant});
        self.failed = link.send(cmd).is_err();
        if !self.failed {
            self.pending = Some(self.text.clone());
        }
    }
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        link: &Link,
        row: &Value,
        grant: u64,
        l: usize,
    ) {
        if self.plugin.is_empty()
            || row["id"] != self.id
            || row["label"] != self.plugin
            || rect.width() < 150.
            || rect.height() < 55.
        {
            return;
        }
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            ui.add(
                TextEdit::singleline(&mut self.text)
                    .hint_text(["Сообщение Echo", "Echo message"][l])
                    .char_limit(2048),
            );
            if ui
                .add_enabled(
                    self.pending.is_none(),
                    Button::new(["Отправить", "Send"][l]),
                )
                .clicked()
            {
                self.send(link, grant)
            }
            if self.failed {
                ui.weak(["Сервис недоступен", "Service unavailable"][l]);
            }
            if let Some((n, text)) = &self.answer {
                ui.label(format!("Echo #{n} · {text}"));
            }
        });
    }
}

#[test]
fn guest_service_requires_a_visible_selected_placement_and_reply_belongs_to_own_message() {
    let doc = json!({"settings":{"pluginCanvas":[{"id":"x","pluginId":"com.example.echo","duoEcho":true,
        "position":{"x":0,"y":0},"size":{"width":420,"height":210}}]}});
    let (link, rx) = Link::recorder();
    let mut guest = Guest::default();
    guest.receive(&doc, false);
    guest.text = "Hello".into();
    guest.send(&link, 8);
    assert!(rx.try_recv().is_err());
    guest.receive(&doc, true);
    guest.text = "Hello".into();
    guest.send(&link, 8);
    let cmd = rx.try_recv().unwrap();
    assert_eq!(
        cmd["args"],
        json!(["com.example.echo","echo","echo",{"text":"Hello"}])
    );
    assert_eq!(cmd["grant"], 8);
    guest.reply(&json!({"count":1,"echo":{"text":"private"}}));
    assert!(guest.failed && guest.answer.is_none());
    guest.receive(&doc, false);
    assert!(guest.text.is_empty());
}
