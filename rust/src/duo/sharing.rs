use super::*;
use crate::{
    pairing,
    workspace::{APPS, Card},
};

#[derive(Default)]
pub(super) struct Share {
    pub terminals_only: bool,
    pub allow_create: bool,
    pub from_home: Option<usize>,
    pub launches: manage::Launches,
    pub providers: Vec<usize>,
    pub rename: Option<(String, String)>,
    pub closing: Option<String>,
    pub drag_preview: Option<(Value, Instant)>,
    pub last_drag: Option<Instant>,
    pub focused: Option<String>,
    pub folders: folders::Folders,
    pub resources: resources::Exports,
    pub surface: surface::Guest,
    pub legacy_view: Option<surface::legacy::Viewer>,
    pub navigation: surface::navigation::Guest,
    pub service: service::Guest,
    #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
    pub data: plugin_data::Guest,
    pub remarks: remarks::Guest,
    pub avatar: avatar::Guest,
    pub themes: themes::Host,
    pub gallery: themes::Guest,
    pub background: Option<(&'static str, crate::skin::Motion)>,
    pub pages: pages::Published,
    pub drag: Option<board::Drag>,
    pub menu_at: Option<Pos2>,
    pub regions_allowed: bool,
    pub selected: Vec<Access>,
    pub cards: Vec<Value>,
    pub output: terminal::Output,
    pub needs_fonts: bool,
    pub received: u64,
    pub comments: Vec<Value>,
    pub comment_target: String,
    pub typing: String,
    pub command: String,
    pub composing: String,
    pub active: String,
    pub personal: bool,
    pub origin: Option<Vec2>,
    pub zoom: f32,
    pub created: Option<i64>,
    pub workspace: String,
    pub sequence: u64,
}
pub(super) struct Access {
    pub guest: bool,
    pub card: u64,
    pub started: Instant,
    pub input: bool,
}
impl Access {
    pub fn matches(&self, c: &Card) -> bool {
        self.card == c.id
            && c.session
                .as_ref()
                .is_some_and(|s| s.started == self.started)
    }
}

impl Share {
    pub(super) fn refresh_resources(&mut self, w: &Workspace) {
        let mut assets = self.resources.snapshot(w, &self.folders);
        self.themes.snapshot(w, &mut assets);
        self.pages.set_resources(assets);
    }
    pub fn comment(&mut self, text: &str, host: bool, id: &str) -> Result<(), String> {
        let body = text.trim();
        if body.is_empty() || body.encode_utf16().count() > 1000 {
            return Err("Введите от 1 до 1000 символов".into());
        }
        if self.comments.len() >= 100 {
            self.comments.remove(0);
        }
        self.comments.push(json!({"id":pairing::id(16)?,"author":if host{"host"}else{"guest"},"cardId":id,"at":lan::now(),"text":body}));
        Ok(())
    }
}
fn selected_card(
    c: &Card,
    access: &Access,
    allowed: bool,
    w: &Workspace,
    private: &[String],
    limit: usize,
) -> Option<Value> {
    if !access.matches(c) {
        return None;
    }
    let s = c.session.as_ref()?;
    let size = crate::screen::size(
        crate::workspace::body(c.rect(), crate::workspace::HEADER, 1., &w.prefs),
        w.font,
    );
    let text = manage::scrub(s.visible_text(limit), private);
    let title = manage::scrub(crate::control::redact::masked_tail(&c.name, 160), private);
    Some(json!({
        "id":c.id.to_string(),"provider":APPS.get(c.kind)?.to_lowercase(),
        "title":title,"participant":if access.guest{"guest"}else{"host"},"focusedBy":[],"running":!s.closed(),
        "status":crate::card_summary::state(c),"role":if c.options.orchestrator{"orchestrator"}else{"agent"},
        "control":allowed && access.input && !s.closed(),
        "position":{"x":c.xy[0],"y":c.xy[1]},"size":{"width":c.wh[0],"height":c.wh[1]},
        "grid":{"cols":size.num_cols,"rows":size.num_lines},"text":text,
    }))
}
impl Duo {
    pub(super) fn lan_link(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.lan)
    }
    pub(super) fn can_edit(&self) -> bool {
        self.approved && self.allowed && self.deadline.is_some_and(|at| at > Instant::now())
    }
    pub(super) fn snapshot(&mut self, w: &Workspace, partial: bool) -> Result<Value, String> {
        self.snapshot_for(w, partial, None, &Value::Null)
    }
    fn snapshot_for(
        &mut self,
        w: &Workspace,
        partial: bool,
        version: Option<&str>,
        offsets: &Value,
    ) -> Result<Value, String> {
        let shared = self.approved && !self.share.terminals_only;
        let allowed = self.can_edit();
        let share = &mut self.share;
        if share.workspace.is_empty() {
            share.workspace = pairing::id(16)?
        }
        let expires = *share.created.get_or_insert_with(lan::now) + 3600000;
        let mut out = json!({
            "workspaceId":share.workspace,"expiresAt":expires,
            "cards":[],"comments":[],"cursors":[],"drags":[],
            "waiting":!self.approved,"fullCanvas":shared,"documentSync":shared,
            "manage":allowed,"grant":self.grant,"partial":partial
        });
        if !self.approved {
            return Ok(out);
        }
        out["participants"] = self.presence.participants(&w.prefs);
        out["cursors"] = self.presence.cursors();
        if let Some((drag, at)) = &share.drag_preview
            && at.elapsed() < Duration::from_secs(2)
            && allowed
        {
            out["drags"] = json!([drag]);
        }
        if partial {
            return Ok(out);
        }
        share.sequence = share.sequence.wrapping_add(1);
        out["sequence"] = json!(share.sequence);
        out["comments"] = json!(share.comments);
        let mut cards = vec![];
        share
            .selected
            .retain(|a| w.cards.iter().any(|c| a.matches(c)));
        share.selected.truncate(share.terminal_limit());
        let can_create = allowed && share.can_create(w);
        if can_create {
            share
                .launches
                .publish(w, &share.workspace, self.grant, &mut out)?;
        }
        let private = manage::redactions(w);
        // Full snapshots carry both viewport text and output deltas under a fixed wire budget.
        let limit = 16384.min(100_000 / share.selected.len().max(1));
        share.output.retain(&share.selected);
        for access in &share.selected {
            if let Some(card) = w.cards.iter().find(|c| access.matches(c))
                && let Some(mut row) = selected_card(card, access, allowed, w, &private, limit)
            {
                if manage::supported_profile(card.kind, &card.options.profile) {
                    row["profile"] = json!(card.options.profile);
                }
                if can_create && let Some(profile) = share.launches.descriptor(w, card) {
                    row["accountProfile"] = profile;
                }
                if shared {
                    share
                        .output
                        .fill(card.id, &mut row, offsets, card.session.as_ref());
                }
                if share.focused.as_deref() == row["id"].as_str() {
                    row["focusedBy"] = json!(["guest"])
                }
                cards.push(row)
            }
        }
        out["cards"] = Value::Array(cards);
        if shared {
            out["sharedFolders"] = share.folders.descriptors();
            out["canCreate"] = json!(can_create);
            if !can_create {
                out["availableProviders"] = json!([]);
            }
            out["shareRegions"] = json!(self.region);
            out["fileBoundsControl"] =
                json!(allowed && share.resources.files && share.resources.geometry);
            out["remarkControl"] =
                json!(allowed && share.resources.files && share.resources.annotate);
            out["materialControl"] =
                json!(allowed && share.resources.files && share.resources.material_control);
            share.refresh_resources(w);
            share.pages.publish(w, self.region, version, &mut out)?;
        }
        Ok(out)
    }
    pub(super) fn handle_request(
        &mut self,
        w: &mut Workspace,
        ctx: &Context,
        scan: &[String],
        command: Value,
    ) -> Result<(Value, bool), String> {
        let action = command["action"].as_str().ok_or("Действие не указано")?;
        if !self.host || !self.connected {
            return Err("Сеанс завершён".into());
        }
        if matches!(action, "heartbeat" | "leave") {
            return Ok((self.snapshot(w, true)?, false));
        }
        if matches!(action, "snapshot" | "updates") {
            let version = command["documentVersion"]
                .as_str()
                .filter(|s| action == "updates" && pairing::valid(s, 32));
            let mut v = self.snapshot_for(w, false, version, &command["outputOffsets"])?;
            if action == "updates" {
                v["incremental"] = json!(true);
            }
            return Ok((v, false));
        }
        if !self.approved {
            return Err("Хост ещё не разрешил просмотр".into());
        }
        if action == "document-page" && !self.share.terminals_only {
            self.share.refresh_resources(w);
            let result = self.share.pages.current_part(w, self.region, &command)?;
            let mut out = self.snapshot(w, true)?;
            out["result"] = Value::String(result);
            return Ok((out, false));
        }
        let edit =
            self.can_edit() && (command.get("grant").is_none() || command["grant"] == self.grant);
        let mut changed = false;
        match action {
            "focus" | "cursor" => {
                if action == "focus" {
                    if let Some(id) = command["cardId"].as_str() {
                        self.share.selected_card(w, id, false)?;
                        self.share.focused = Some(id.to_owned());
                    } else {
                        self.share.focused = None;
                    }
                }
                self.presence.receive(&command);
                let mut out = self.snapshot(w, true)?;
                out["cursorUpdate"] = json!(true);
                return Ok((out, false));
            }
            "comment" => {
                let id = command["cardId"].as_str().ok_or("Missing shared card")?;
                if id != "canvas" {
                    self.share.selected_card(w, id, false)?;
                }
                self.share
                    .comment(command["text"].as_str().unwrap_or_default(), false, id)?;
            }
            "file-can-open" | "file-open" if edit && !self.share.terminals_only => {
                let opening = action == "file-open";
                let value =
                    self.share
                        .terminal_file(w, ctx, &command, opening, self.deadline.unwrap())?;
                let mut out = self.snapshot(w, true)?;
                out["result"] = value;
                return Ok((out, opening));
            }
            "document-edit" if edit && !self.share.terminals_only => {
                if command["ops"]
                    .as_array()
                    .is_some_and(|ops| ops.iter().any(|op| op["key"] == "fileCards"))
                {
                    self.share.resources.move_cards(
                        w,
                        &self.share.folders,
                        &command,
                        self.deadline.unwrap(),
                    )?;
                } else {
                    edits::apply_edits(
                        w,
                        &command["ops"],
                        self.region,
                        &mut self.share.pages.names,
                    )?;
                }
                changed = true;
            }
            "resource"
                if edit && !self.share.terminals_only && remarks::handles(&command["channel"]) =>
            {
                let value = self.share.resources.remark(
                    w,
                    &self.share.folders,
                    &command,
                    self.deadline.unwrap(),
                )?;
                let mut ack = self.snapshot(w, true)?;
                ack["result"] = json!({"value":value});
                return Ok((ack, true));
            }
            "resource"
                if edit
                    && !self.share.terminals_only
                    && matches!(
                        command["channel"].as_str(),
                        Some("materials:set-bounds" | "materials:set-bounds-batch")
                    ) =>
            {
                self.share.resources.move_cards(
                    w,
                    &self.share.folders,
                    &command,
                    self.deadline.unwrap(),
                )?;
                let mut ack = self.snapshot(w, true)?;
                ack["result"] = json!({"value":null});
                return Ok((ack, true));
            }
            "create" if edit => {
                let id = self.request_session(w, ctx, scan, &command)?;
                let mut out = self.snapshot(w, false)?;
                if let Some(id) = id {
                    out["createdId"] = json!(id.to_string());
                }
                return Ok((out, id.is_some()));
            }
            "bounds" | "rename" | "close" | "drag" | "resize" if edit => {
                changed = self.share.manage_terminal(w, action, &command)?;
                if !changed {
                    let mut out = self.snapshot(w, true)?;
                    if action == "drag" {
                        out["dragUpdate"] = json!(true)
                    }
                    return Ok((out, false));
                }
            }
            "input" if edit => {
                let id = command["cardId"].as_str().ok_or("Неверная карточка")?;
                let session = self
                    .share
                    .selected_card(w, id, true)?
                    .session
                    .as_ref()
                    .filter(|s| !s.closed())
                    .ok_or("Терминал завершён")?;
                let text = command["text"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 4096)
                    .ok_or("Неверный ввод")?;
                session.write(text.into());
                return Ok((self.snapshot(w, true)?, false));
            }
            _ => return Err("Нет разрешения на это действие".into()),
        }
        Ok((self.snapshot(w, false)?, changed))
    }
    pub(super) fn accept_snapshot(&mut self, mut v: Value) {
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(ticket) = v["_player"].as_u64()
            && v["error"].is_string()
        {
            self.share.folders.guest.player.reply(ticket, &Value::Null);
            self.share.data.player.reply(ticket, &Value::Null);
            return;
        }
        let route = v["_channel"]
            .as_str()
            .filter(|s| matches!(*s, "browser-frame" | "browser-input"))
            .map(str::to_owned);
        if let Some(msg) = v["error"].as_str() {
            if materials::handles(&v["_channel"]) {
                self.share.folders.guest.edits.reply(&v["_channel"], None);
                return;
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if let Some(channel) = v["_channel"].as_str().filter(|s| plugin_data::handles(s)) {
                self.share.data.reply(channel, None);
                return;
            }
            if v["_channel"]
                .as_str()
                .is_some_and(surface::navigation::handles)
            {
                self.share.navigation.reply(None, self.allowed);
                return;
            }
            if let Some(ch) = v["_channel"].as_str().filter(|ch| themes::handles(ch)) {
                self.share.gallery.reply(ch, &Value::Null);
                return;
            }
            if v["_channel"] == avatar::CHANNEL {
                self.share.avatar.reply(&Value::Null);
                return;
            }
            if remarks::handles(&v["_channel"]) {
                self.share.remarks.reply(None);
                return;
            }
            if v["_channel"] == service::CHANNEL {
                self.share.service.reply(&Value::Null);
                return;
            }
            if let Some(route) = route {
                self.share.surface.reply(&route, &Value::Null, false);
                return;
            }
            self.share.folders.guest.fail();
            self.message = msg.chars().take(360).collect();
            return;
        }
        if v["waiting"] == true {
            self.share.legacy_view = None;
            self.share.launches.revoke();
            self.share.providers.clear();
            self.share.allow_create = false;
            self.share.navigation = Default::default();
            self.share.avatar = Default::default();
            self.share.remarks = Default::default();
            self.share.surface = Default::default();
            self.share.service = Default::default();
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                self.share.data = Default::default();
            }
            self.approved = false;
            self.allowed = false;
            self.share.resources.guest.clear();
            self.share.folders.guest = Default::default();
            self.share.cards.clear();
            self.doc = Value::Null;
            self.dropping = None;
            return;
        }
        let partial = v["partial"] == true;
        if !partial && let Some(seq) = v["sequence"].as_u64() {
            if seq < self.share.received {
                return;
            }
            self.share.received = seq
        }
        if let Some(workspace) = v["workspaceId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 160)
            && self.share.workspace != workspace
        {
            self.share.legacy_view = None;
            self.dropping = None;
            self.share.workspace = workspace.to_owned();
            self.share.launches.revoke();
            self.share.providers.clear();
            self.share.allow_create = false;
            self.share.navigation = Default::default();
            self.share.avatar = Default::default();
            self.share.remarks = Default::default();
            self.share.surface = Default::default();
            self.share.service = Default::default();
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                self.share.data = Default::default();
            }
            self.share.resources.guest.clear();
            self.share.folders.guest = Default::default();
            self.doc = Value::Null;
        }
        self.presence.observe(&v);
        if let Some(allow) = v["manage"].as_bool() {
            let grant = v["grant"].as_u64().unwrap_or(self.grant);
            if !allow || grant != self.grant {
                if let Some(view) = &mut self.share.legacy_view {
                    view.revoke();
                }
                self.share.folders.guest.revoke_edits();
                self.share.launches.revoke();
                self.share.allow_create = false;
                self.share.providers.clear();
                self.share.remarks = Default::default();
                self.share.surface.revoke_input();
                self.share.navigation = Default::default();
                self.share.service = Default::default();
                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                {
                    self.share.data = Default::default();
                }
                self.dropping = None;
                self.draft = None;
                self.share.drag = None;
                self.share.menu_at = None;
                self.share.command.clear();
                self.share.composing.clear();
                self.share.rename = None;
                self.share.closing = None;
                self.share.active.clear();
            }
            self.allowed = allow;
            self.grant = grant;
            if !allow && partial {
                for card in &mut self.share.cards {
                    if card.is_object() {
                        card["control"] = json!(false);
                        if let Some(fields) = card.as_object_mut() {
                            fields.remove("accountProfile");
                        }
                    }
                }
            }
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(ticket) = v["_player"].as_u64() {
            self.share.data.player.reply(ticket, &v["result"]["value"]);
            self.share
                .folders
                .guest
                .player
                .reply(ticket, &v["result"]["value"]);
            if partial {
                return;
            }
        }
        if let Some(ch) = v["_channel"].as_str().filter(|ch| themes::handles(ch)) {
            self.share.gallery.reply(ch, &v["result"]["value"]);
            if partial {
                return;
            }
        }
        if v["_channel"] == avatar::CHANNEL {
            self.share.avatar.reply(&v["result"]["value"]);
            if partial {
                return;
            }
        }
        if materials::handles(&v["_channel"]) {
            self.share
                .folders
                .guest
                .edits
                .reply(&v["_channel"], v["result"].get("value"));
            if partial {
                return;
            }
        }
        if remarks::handles(&v["_channel"]) {
            self.share.remarks.reply(v["result"].get("value"));
            if partial {
                return;
            }
        }
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if let Some(channel) = v["_channel"].as_str().filter(|s| plugin_data::handles(s)) {
            self.share.data.reply(channel, v["result"].get("value"));
            if partial {
                return;
            }
        }
        if v["_channel"] == service::CHANNEL {
            self.share.service.reply(&v["result"]["value"]);
            if partial {
                return;
            }
        }
        if v["_channel"]
            .as_str()
            .is_some_and(surface::navigation::handles)
        {
            self.share
                .navigation
                .reply(v["result"].get("value"), self.allowed);
            self.share.surface = Default::default();
            if partial {
                return;
            }
        }
        if let Some(route) = route
            && self.approved
            && !self.share.terminals_only
        {
            self.share.surface.reply(
                &route,
                &v["result"]["value"],
                v["result"].get("value").is_some(),
            );
            if partial {
                return;
            }
        }
        if v["partial"] == true {
            if let Some(result) = v["result"].get_mut("value")
                && !result.is_null()
                && let Some(link) = &self.link
                && let Err(e) = self.share.folders.guest.result(link, result.take())
            {
                self.message = e;
            }
            return;
        }
        self.share.folders.guest.refresh(&v);
        let first = !self.approved;
        self.approved = true;
        self.share.terminals_only = v["documentSync"] != true;
        if self.share.terminals_only && v["fullCanvas"] == true && !self.host {
            self.share
                .legacy_view
                .get_or_insert_with(Default::default)
                .receive(&v["surface"]);
        } else {
            self.share.legacy_view = None;
        }
        self.share.resources.geometry =
            self.allowed && !self.share.terminals_only && v["fileBoundsControl"] != false;
        self.share.allow_create = self.allowed
            && !self.share.terminals_only
            && v["canCreate"] != false
            && !self.share.folders.guest.roots.is_empty();
        self.share.providers.clear();
        if self.share.allow_create {
            self.share.launches.receive(&v);
        } else {
            self.share.launches.clear_guest();
        }
        if let Some(available) = v["availableProviders"].as_array() {
            self.share
                .providers
                .extend(crate::agents::KINDS.into_iter().filter(|&i| {
                    available.iter().any(|s| {
                        s.as_str()
                            .is_some_and(|id| id.eq_ignore_ascii_case(APPS[i]))
                    })
                }));
        }
        self.share.regions_allowed = v["shareRegions"] != false && !self.share.terminals_only;
        let mut cards = v["cards"]
            .take()
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        self.share.needs_fonts |= cards
            .iter()
            .any(|c| c["output"].is_object() || c["text"].is_string());
        terminal::merge(&mut self.share.cards, &mut cards, v["incremental"] == true);
        self.share.cards = cards;
        self.share.comments = v["comments"]
            .take()
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        if self.share.terminals_only {
            self.share.navigation = Default::default();
            self.share.avatar = Default::default();
            self.share.remarks = Default::default();
            self.share.surface = Default::default();
            self.share.service = Default::default();
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            {
                self.share.data = Default::default();
            }
            self.share.resources.guest.clear();
            self.share.folders.guest = Default::default();
            self.doc = Value::Null;
        } else if v["document"]["settings"].is_object() {
            self.share.avatar.receive(&v["document"]);
            self.share.gallery.receive(&v["document"]);
            if self.allowed && v["materialControl"] != false {
                self.share
                    .folders
                    .guest
                    .edits
                    .receive(&v["document"], self.grant);
            } else {
                self.share.folders.guest.revoke_edits();
            }
            self.share
                .remarks
                .receive(&v["document"], self.allowed && v["remarkControl"] != false);
            self.share.surface.receive(&v["document"]["browser"]);
            self.share
                .navigation
                .receive(&v["document"]["browser"], self.allowed);
            self.share.service.receive(&v["document"], self.allowed);
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            self.share.data.receive(&v["document"], self.allowed);
            self.share.needs_fonts = true;
            self.share.resources.receive(&v["document"]);
            self.share
                .folders
                .guest
                .retain_preview(&self.share.resources.guest);
            self.doc = v["document"]["settings"].take()
        }
        if first {
            self.share.personal = false;
            self.open = false;
        }
    }
    pub(super) fn submit_note(&self, row: &Value, text: &str) -> Result<(), String> {
        let mut after = row.clone();
        after["text"] = json!(text);
        self.submit_object("stickyNotes", row, &after)
    }
    pub(super) fn submit_object(
        &self,
        key: &str,
        before: &Value,
        after: &Value,
    ) -> Result<(), String> {
        if !self.approved
            || !self.allowed
            || self.share.terminals_only
            || key == "canvasRegions" && !self.share.regions_allowed
        {
            return Err("Управление недоступно".into());
        }
        let values = |row: &Value| {
            let mut data = json!({});
            data[key] = if row.is_null() {
                json!([])
            } else {
                json!([row])
            };
            data
        };
        let ops = diff(&values(before), &values(after))?;
        if ops != json!([]) {
            let request = json!({"action":"document-edit","grant":self.grant,"ops":ops});
            let link = self.link.as_ref().ok_or("Нет соединения")?;
            if link.lan && serde_json::to_vec(&request).map_or(true, |b| b.len() > 48000) {
                return Err("Правка слишком велика для одного сообщения".into());
            }
            link.send(request)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn share_is_explicit_no_input_after_expiry_or_in_a_new_session() {
        let ctx = Context::default();
        let mut w = Workspace::default();
        w.add(NOTE, &ctx);
        w.cards[0].note = "not public".into();
        let mut d = Duo {
            host: true,
            connected: true,
            ..Default::default()
        };
        let capture = json!({"action":"snapshot"});
        let (before, _) = d
            .handle_request(&mut w, &ctx, &[], capture.clone())
            .unwrap();
        assert!(before["waiting"] == true && !before.to_string().contains("not public"));
        d.approved = true;
        d.share.terminals_only = true;
        let (only_terminals, _) = d.handle_request(&mut w, &ctx, &[], capture).unwrap();
        assert!(only_terminals["document"].is_null());
        d.grant(true);
        let input = json!({"action":"input","cardId":w.cards[0].id.to_string(),"text":"ignored"});
        assert!(d.handle_request(&mut w, &ctx, &[], input.clone()).is_err());
        d.deadline = Some(Instant::now());
        assert!(!d.can_edit());
        assert!(d.handle_request(&mut w, &ctx, &[], input).is_err());
    }
}

#[cfg(test)]
#[test]
fn shared_terminal_files_and_comments_are_bound_to_the_selected_session() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let cwd = root.join("folder");
    std::fs::create_dir_all(cwd.join("src")).unwrap();
    std::fs::write(cwd.join("src/Тест.md"), "Duo data").unwrap();
    std::fs::write(root.join("private.txt"), "outside").unwrap();
    std::fs::write(cwd.join(".env"), "not shared").unwrap();
    let ctx = Context::default();
    let mut w = Workspace {
        directory: cwd.display().to_string(),
        ..Default::default()
    };
    let id = w.add(0, &ctx).unwrap();
    let mut host = Duo {
        host: true,
        connected: true,
        approved: true,
        ..Default::default()
    };
    host.share.selected.push(Access {
        card: id,
        guest: false,
        input: true,
        started: w.cards[0].session.as_ref().unwrap().started,
    });
    host.share.folders.add(cwd).unwrap();
    host.grant(true);
    let request =
        |action: &str, text: &str| json!({"action":action,"cardId":id.to_string(),"text":text});
    let check = request("file-can-open", "src/Тест.md:7:2");
    let open = request("file-open", "src/Тест.md:7:2");
    assert_eq!(
        host.handle_request(&mut w, &ctx, &[], check.clone())
            .unwrap()
            .0["result"],
        false
    );
    host.share.resources.files = true;
    assert_eq!(
        host.handle_request(&mut w, &ctx, &[], check).unwrap().0["result"],
        true
    );
    for value in [
        "../private.txt",
        "./.env",
        "file://remote/tmp/notes",
        "--help",
        "src/not-here.md",
    ] {
        assert!(
            host.handle_request(&mut w, &ctx, &[], request("file-open", value))
                .is_err()
        );
    }
    assert_eq!(w.cards.len(), 1);
    assert!(
        host.handle_request(&mut w, &ctx, &[], open.clone())
            .unwrap()
            .1
    );
    assert_eq!(w.cards.len(), 2);
    assert_eq!(w.cards[1].kind, crate::FILES);
    assert_eq!(w.cards[1].wh, [780., 520.]);
    let snapshot = host.snapshot(&w, false).unwrap();
    let shared = &snapshot["document"]["settings"]["fileCards"][0];
    assert_eq!(shared["activeFile"], "Тест.md");
    assert!(!shared.to_string().contains(root.to_str().unwrap()));
    host.handle_request(&mut w, &ctx, &[], request("comment", "Check this file"))
        .unwrap();
    assert_eq!(host.share.comments[0]["cardId"], id.to_string());
    host.grant(false);
    assert!(host.handle_request(&mut w, &ctx, &[], open).is_err());
    assert!(
        host.handle_request(
            &mut w,
            &ctx,
            &[],
            json!({"action":"comment","cardId":"not-shared","text":"x"})
        )
        .is_err()
    );
}

#[test]
fn terminal_access_requires_current_session_consent_and_unexpired_input_grant() {
    use crate::session::{Session, tty};
    let ctx = Context::default();
    let mut w = Workspace::default();
    let id = w.add(NOTE, &ctx).unwrap();
    w.cards[0].kind = 0;
    let size = crate::screen::size(w.cards[0].rect(), 14.);
    let spawn = || {
        #[cfg(windows)]
        let shell = tty::Shell::new("cmd.exe".into(), vec!["/D".into(), "/Q".into()]);
        #[cfg(unix)]
        let shell = tty::Shell::new("/bin/sh".into(), vec![]);
        Session::start(
            &ctx,
            tty::Options {
                shell: Some(shell),
                ..Default::default()
            },
            size,
            64,
        )
        .unwrap()
    };
    let session = spawn();
    let mut host = Duo {
        host: true,
        connected: true,
        ..Default::default()
    };
    host.share.selected.push(Access {
        guest: false,
        card: id,
        started: session.started,
        input: false,
    });
    w.cards[0].session = Some(session);
    let snapshot = json!({"action":"snapshot"});
    assert_eq!(
        host.handle_request(&mut w, &ctx, &[], snapshot.clone())
            .unwrap()
            .0["cards"],
        json!([])
    );
    host.approved = true;
    let state = host
        .handle_request(&mut w, &ctx, &[], snapshot.clone())
        .unwrap()
        .0;
    assert_eq!(state["cards"][0]["control"], false);
    let command = |grant: u64| {
        #[cfg(windows)]
        let text = "echo CT_GUEST_%OS%\r";
        #[cfg(unix)]
        let text = "printf 'CT_GUEST_%s\\n' Unix\r";
        json!({"action":"input","cardId":id.to_string(),"text":text,"grant":grant})
    };
    host.grant(true);
    assert!(
        host.handle_request(&mut w, &ctx, &[], command(host.grant))
            .is_err()
    );
    host.share.selected[0].input = true;
    let grant = host.grant;
    assert!(
        host.handle_request(&mut w, &ctx, &[], command(grant))
            .is_ok()
    );
    let start = Instant::now();
    let marker = if cfg!(windows) {
        "CT_GUEST_Windows_NT"
    } else {
        "CT_GUEST_Unix"
    };
    loop {
        let state = host
            .handle_request(&mut w, &ctx, &[], snapshot.clone())
            .unwrap()
            .0;
        if state["cards"][0]["text"].as_str().unwrap().contains(marker) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(22),
            "Input marker was not visible"
        );
        std::thread::sleep(Duration::from_millis(40));
    }
    host.grant(false);
    host.grant(true);
    assert!(
        host.handle_request(&mut w, &ctx, &[], command(grant))
            .is_err()
    );
    w.cards[0].session = Some(spawn());
    assert!(
        host.handle_request(&mut w, &ctx, &[], command(host.grant))
            .is_err()
    );
    assert_eq!(
        host.handle_request(&mut w, &ctx, &[], snapshot).unwrap().0["cards"],
        json!([])
    );
    #[cfg(windows)]
    {
        let events = w.cards[0].session.as_ref().unwrap().events.clone();
        drop(w);
        let start = Instant::now();
        while !events.closed.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "replacement ConPTY did not close"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
