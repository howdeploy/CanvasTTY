mod avatar;
mod board;
mod cursor;
mod edits;
#[cfg(test)]
mod fixture;
mod folders;
mod home;
mod manage;
mod materials;
pub(crate) use manage::Approval;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod media;
mod net;
mod pages;
#[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
mod plugin_data;
mod remarks;
mod resources;
mod service;
mod sharing;
mod surface;
mod terminal;
pub(crate) mod themes;
mod transfer;
mod ui;
use crate::{
    duo_document::{apply, diff},
    fonts,
    workspace::{NOTE, Workspace},
};
use eframe::egui::*;
use net::lan;
use net::{Event, Link};
use serde_json::{Value, json};
use std::{
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Duo {
    pub open: bool,
    address: String,
    invitation: String,
    link: Option<Link>,
    host: bool,
    connected: bool,
    approved: bool,
    grant: u64,
    allowed: bool,
    deadline: Option<Instant>,
    message: String,
    sent: Value,
    doc: Value,
    draft: Option<(Value, String)>,
    last: Option<Instant>,
    region: bool,
    setup: ui::Setup,
    share: sharing::Share,
    presence: cursor::Presence,
    imports: transfer::Host,
    dropping: Option<transfer::Guest>,
    material_request: Option<lan::Request>,
}
fn note(c: &crate::workspace::Card) -> Value {
    json!({"id":c.id.to_string(),"text":c.note,"position":{"x":c.xy[0],"y":c.xy[1]},"size":{"width":c.wh[0],"height":c.wh[1]}})
}
fn shared_settings(w: &Workspace, regions: bool) -> Result<Value, String> {
    let mut notes = vec![];
    for c in w.cards.iter().filter(|c| c.kind == NOTE) {
        if notes.len() >= 128 {
            return Err("Слишком много заметок для сеанса Duo".into());
        }
        notes.push(note(c));
    }
    let mut list = vec![];
    if regions && let Some(items) = w.prefs["canvasRegions"].as_array() {
        for item in items.iter().take(32) {
            if let Some(r) = crate::regions::rect(item) {
                list.push(json!({"id":item["id"].as_str().unwrap_or_default(),"title":item["title"].as_str().unwrap_or_default(),"color":item["color"].as_str().unwrap_or_default(),"position":{"x":r.left(),"y":r.top()},"size":{"width":r.width(),"height":r.height()}}))
            }
        }
    }
    let mut d = json!({});
    d["stickyNotes"] = Value::Array(notes);
    d["canvasRegions"] = Value::Array(list);
    Ok(d)
}
fn document(w: &Workspace, regions: bool) -> Result<Value, String> {
    let d = shared_settings(w, regions)?;
    if serde_json::to_vec(&d).map_or(true, |b| b.len() > 48000) {
        return Err("Общий документ превышает 48 КБ".into());
    }
    Ok(d)
}
fn update_notes(w: &mut Workspace, ops: &Value) -> Result<(), String> {
    let list = ops.as_array().ok_or("Неверная правка")?;
    if list.len() != 1
        || list[0]["key"] != "stickyNotes"
        || list[0]["fields"] != json!(["text"])
        || !list[0]["before"].is_object()
        || !list[0]["after"]["text"].is_string()
    {
        return Err("Доступно только редактирование текста заметки".into());
    }
    let id = list[0]["id"].as_str().ok_or("Нет ID")?;
    let target = w
        .cards
        .iter_mut()
        .find(|c| c.kind == NOTE && c.id.to_string() == id)
        .ok_or("Заметка закрыта")?;
    let next = apply(&json!({"stickyNotes":[note(target)]}), ops)?;
    let row = &next["stickyNotes"][0];
    if row["text"]
        .as_str()
        .is_none_or(|s| s.encode_utf16().count() > crate::notes::LIMIT)
    {
        return Err("Неверная длина заметки".into());
    }
    target.note_checked = false;
    target.note = row["text"].as_str().ok_or("Неверный текст")?.to_owned();
    Ok(())
}
impl Duo {
    pub fn live(&self) -> bool {
        self.link.is_some() || self.setup.demo
    }
    fn stop(&mut self, why: String) {
        *self = Self {
            message: why,
            open: true,
            ..Default::default()
        };
        self.setup.accepted = true;
    }
    fn send(&mut self, value: Value) {
        if let Some(link) = &self.link
            && let Err(e) = link.send(value)
        {
            self.stop(e)
        }
    }
    fn grant(&mut self, allow: bool) {
        self.share.launches.revoke();
        self.share.themes.revoke();
        self.allowed = allow;
        self.grant = self.grant.wrapping_add(1);
        self.sent = Value::Null;
        self.share.pages.clear();
        self.share.resources.remarks = Default::default();
        self.share.resources.pins.clear();
        self.share.resources.invalidate();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.share.resources.screen.revoke_input();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.share.resources.stop_navigation();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.share.resources.service.revoke();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        self.share.resources.data.revoke();
        self.imports.revoke();
        self.share.drag_preview = None;
        self.share.rename = None;
        self.deadline = allow.then(|| Instant::now() + Duration::from_secs(300))
    }
    fn received(&mut self, w: &mut Workspace, v: Value) -> bool {
        if self.link.as_ref().is_some_and(|link| link.lan) {
            self.accept_snapshot(v);
            return false;
        }
        if self.host {
            if self.approved
                && self.allowed
                && self.deadline.is_some_and(|t| t > Instant::now())
                && v["grant"] == self.grant
            {
                match update_notes(w, &v["ops"]) {
                    Ok(()) => {
                        self.sent = Value::Null;
                        return true;
                    }
                    Err(e) => self.send(json!({"error":e})),
                }
            } else {
                self.send(json!({"error":"Нет разрешения на изменения"}))
            }
        } else if let Some(msg) = v["error"].as_str() {
            self.message = msg.chars().take(360).collect()
        } else if v["doc"]["stickyNotes"].is_array() && v["doc"]["canvasRegions"].is_array() {
            self.doc = v["doc"].clone();
            self.approved = true;
            self.allowed = v["allow"] == true;
            self.grant = v["grant"].as_u64().unwrap_or(0);
            if !self.allowed {
                self.draft = None
            }
        }
        false
    }
    fn process(&mut self, w: &mut Workspace, ctx: &Context, scan: &[String]) -> bool {
        if self.link.is_none() {
            return false;
        }
        self.share.pages.expire();
        #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
        if self.host {
            let edit = self.can_edit();
            let assets = &mut self.share.resources;
            if self.connected && self.approved && !self.share.terminals_only {
                assets.maintain_navigation(w, edit);
                assets.screen.tick(w, &assets.sites, ctx, edit);
                assets.service.tick(w, ctx, edit && assets.plugins);
                assets
                    .data
                    .tick(w, ctx, &self.share.folders.chunks, edit && assets.plugins);
            } else {
                assets.stop_navigation();
                assets.service.revoke();
                assets.data.revoke();
                assets.screen.revoke()
            }
        }
        self.share.folders.chunks.expire();
        if !self.can_receive_files(w) {
            self.imports.revoke();
        }
        let mut changed = false;
        for _ in 0..16 {
            let Some(link) = &self.link else { break };
            match link.incoming.try_recv() {
                #[cfg(feature = "duo-p2p")]
                Ok(Event::Invitation(link)) => {
                    if self.host && !self.connected {
                        self.invitation = link;
                        ctx.copy_text(self.invitation.clone());
                        self.message = [
                            "Ссылка скопирована и действует 1 час",
                            "Invitation copied. Valid for one hour",
                        ][usize::from(w.prefs["locale"] == "en")]
                        .into();
                    }
                }
                Ok(Event::Joined) => {
                    self.connected = true;
                    self.open = true;
                    self.invitation.clear();
                    self.message.clear()
                }
                Ok(Event::Message(v)) => changed |= self.received(w, v),
                Ok(Event::Upload(id, result)) => self.upload_reply(id, result),
                Ok(Event::Request(req)) => {
                    if Instant::now() < req.until {
                        if req.command["action"] == "resource"
                            && (materials::handles(&req.command["channel"])
                                || req.command["channel"] == remarks::ADD
                                    && self.share.resources.material_control)
                        {
                            if self.material_request.is_none() {
                                self.material_request = Some(req);
                                ctx.request_repaint();
                                break;
                            }
                            let _ = req.reply.try_send(Err(crate::files::shared::DENIED.into()));
                            continue;
                        }
                        if req.command["action"] == "resource"
                            && !remarks::handles(&req.command["channel"])
                            && !matches!(
                                req.command["channel"].as_str(),
                                Some("materials:set-bounds" | "materials:set-bounds-batch")
                            )
                            && self.host
                            && self.connected
                            && self.approved
                            && !self.share.terminals_only
                        {
                            let channel = req.command["channel"].as_str().unwrap_or_default();
                            let args = &req.command["args"];
                            if channel.len() > 128
                                || args.as_array().is_none_or(|a| a.len() > 6)
                                || serde_json::to_string(args)
                                    .map_or(true, |s| s.encode_utf16().count() > 48_000)
                            {
                                let _ = req
                                    .reply
                                    .try_send(Err("Invalid Canvas resource request.".into()));
                                continue;
                            }
                            if channel == "chunk" {
                                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                                self.share.resources.data.verify(w);
                                self.share.refresh_resources(w);
                            }
                            match self.snapshot(w, true) {
                                Ok(base) if req.command["channel"] == "file-upload" => {
                                    if self.can_receive_files(w)
                                        && req.command.get("grant").is_none_or(|g| g == self.grant)
                                        && let Some(deadline) = self.deadline
                                    {
                                        self.imports.receive(req, base, deadline);
                                    } else {
                                        let _ = req
                                            .reply
                                            .try_send(Err("Duo file access was revoked".into()));
                                    }
                                }
                                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                                Ok(base)
                                    if matches!(channel, "browser-frame" | "browser-input") =>
                                {
                                    let edit = self.can_edit()
                                        && req.command.get("grant").is_none_or(|g| g == self.grant);
                                    let assets = &mut self.share.resources;
                                    assets.screen.request(
                                        w,
                                        &assets.sites,
                                        ctx,
                                        self.deadline.filter(|_| edit),
                                        req,
                                        base,
                                    );
                                }
                                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                                Ok(mut base)
                                    if surface::navigation::handles(channel)
                                        || channel == plugin_data::BROWSE =>
                                {
                                    let edit = self.can_edit()
                                        && req.command.get("grant").is_none_or(|g| g == self.grant);
                                    let reply =
                                        self.share.resources.navigate(w, &req.command, edit).map(
                                            |value| {
                                                base["result"] = json!({"value":value});
                                                base
                                            },
                                        );
                                    let _ = req.reply.try_send(reply);
                                    ctx.request_repaint();
                                }
                                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                                Ok(base)
                                    if plugin_data::handles(channel)
                                        || plugin_data::media(channel, args) =>
                                {
                                    if self.can_edit()
                                        && self.share.resources.plugins
                                        && req.command.get("grant").is_none_or(|g| g == self.grant)
                                    {
                                        self.share.resources.data.request(w, ctx, req, base);
                                    } else {
                                        let _ = req
                                            .reply
                                            .try_send(Err("Plugin data unavailable".into()));
                                    }
                                }
                                #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
                                Ok(base) if channel == service::CHANNEL => {
                                    if self.can_edit()
                                        && self.share.resources.plugins
                                        && req.command.get("grant").is_none_or(|g| g == self.grant)
                                        && let Some(deadline) = self.deadline
                                    {
                                        self.share
                                            .resources
                                            .service
                                            .request(w, ctx, deadline, req, base);
                                    } else {
                                        let _ = req
                                            .reply
                                            .try_send(Err("Shared service unavailable".into()));
                                    }
                                }
                                Ok(base) if channel == avatar::CHANNEL => {
                                    self.share.resources.avatar.request(
                                        w,
                                        self.share.folders.chunks.clone(),
                                        req,
                                        base,
                                    );
                                }
                                Ok(base) if themes::handles(channel) => {
                                    let access = self
                                        .deadline
                                        .filter(|_| self.can_edit())
                                        .map(|t| (self.grant, t));
                                    self.share.themes.request(
                                        w,
                                        self.share.folders.chunks.clone(),
                                        req,
                                        base,
                                        access,
                                    );
                                    ctx.request_repaint();
                                }
                                Ok(base) if resources::Exports::handles(channel, args) => {
                                    self.share
                                        .resources
                                        .handle(w, &self.share.folders, req, base);
                                }
                                Ok(base) => {
                                    let manage = self.can_edit()
                                        && req.command.get("grant").is_none_or(|g| g == self.grant);
                                    self.share.folders.handle(req, base, manage)
                                }
                                Err(e) => {
                                    let _ = req.reply.try_send(Err(e));
                                }
                            }
                            continue;
                        }
                        let result = self.handle_request(w, ctx, scan, req.command);
                        changed |= result.as_ref().is_ok_and(|(_, edited)| *edited);
                        let _ = req.reply.try_send(result.map(|(snapshot, _)| snapshot));
                    }
                }
                Ok(Event::Ended(s)) => {
                    self.stop(s);
                    break;
                }
                Err(TryRecvError::Disconnected) => {
                    self.stop("Соединение прервано".into());
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        self.poll_upload();
        if self.host && self.connected && self.approved {
            if self.deadline.is_some_and(|d| Instant::now() >= d) {
                self.grant(false)
            }
            if self.link.as_ref().is_some_and(|link| link.lan) {
                if let Some(until) = self.deadline {
                    ctx.request_repaint_after(
                        until
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_secs(1)),
                    );
                }
                return changed;
            }
            if self
                .last
                .is_none_or(|last| last.elapsed() >= Duration::from_millis(250))
            {
                self.last = Some(Instant::now());
                match document(w, self.region) {
                    Ok(doc) if doc != self.sent => {
                        self.send(json!({"doc":doc,"allow":self.allowed,"grant":self.grant}));
                        self.sent = doc
                    }
                    Err(e) => self.stop(e),
                    _ => {}
                }
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        changed
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn share_only_notes_and_revoke_control() {
        let mut w = Workspace {
            directory: "/private/never-share".into(),
            ..Default::default()
        };
        w.add(NOTE, &Context::default());
        w.cards[0].note = "alpha".into();
        let d = document(&w, false).unwrap();
        assert!(!d.to_string().contains(&w.directory));
        let mut next = d.clone();
        next["stickyNotes"][0]["text"] = json!("beta");
        let ops = diff(&d, &next).unwrap();
        let mut duo = Duo {
            host: true,
            approved: true,
            ..Default::default()
        };
        duo.grant(true);
        let request = json!({"ops":ops,"grant":duo.grant});
        assert!(duo.received(&mut w, request.clone()));
        assert_eq!(w.cards[0].note, "beta");
        w.cards[0].note = "gamma".into();
        assert!(!duo.received(&mut w, request.clone()));
        duo.grant(false);
        assert!(!duo.received(&mut w, request));
        assert_eq!(w.cards[0].note, "gamma");
        assert!(
            update_notes(
                &mut w,
                &json!([{"key":"lastDirectory","before":"a","after":"b"}])
            )
            .is_err()
        );
    }
}
#[cfg(test)]
mod peers;
