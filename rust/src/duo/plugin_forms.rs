//! Local, inert controls. A guest never executes host plugin scripts.
use super::*;

impl Host {
    pub(in crate::duo) fn controls(
        &mut self,
        ui: &mut Ui,
        w: &Workspace,
        l: usize,
        until: Instant,
    ) {
        if self.selected.is_none() {
            for row in placements(w) {
                if let Some(access) = w.plugins.iter().find_map(|p| Access::candidate(p, row)) {
                    let label = format!(
                        "{} · {} v{}",
                        ["Настроить гостевые данные", "Configure guest data"][l],
                        access.plugin,
                        access.version
                    );
                    if ui
                        .push_id(&access.placement, |ui| ui.button(label))
                        .inner
                        .clicked()
                    {
                        self.selected = Grant::new(access, w, until);
                        self.key = "note".into();
                        self.failed = self.selected.is_none();
                        break;
                    }
                }
            }
            if self.failed {
                ui.weak(
                    [
                        "Версия плагина не подтверждена",
                        "Plugin revision is not approved",
                    ][l],
                );
            }
            return;
        }
        let g = self.selected.as_mut().unwrap();
        let Some((pack, _)) = binding(w, &g.access, false) else {
            self.revoke();
            return;
        };
        ui.separator();
        ui.strong(format!(
            "{} · {} v{}",
            ["Гостевые данные", "Guest data"][l],
            g.access.plugin,
            g.access.version
        ));
        ui.weak(
            [
                "Выберите доступные данные. Для каждой записи потребуется отдельное подтверждение.",
                "Choose guest access. Each write needs a separate confirmation.",
            ][l],
        );
        if g.access.browser
            && ui
                .checkbox(
                    &mut g.browse,
                    [
                        "Открывать ссылки плагина во временных вкладках разрешённого сайта",
                        "Open plugin links in temporary tabs on the approved site",
                    ][l],
                )
                .changed()
        {
            g.renew();
        }
        if g.access.storage {
            if let Some(store) = &g.storage {
                let label = format!(
                    "{} · {}",
                    ["Закрыть гостевой ключ", "Revoke guest key"][l],
                    store.key
                );
                if ui.button(label).clicked() {
                    g.store(None);
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.key)
                            .desired_width(125.)
                            .char_limit(80),
                    );
                    if ui
                        .add_enabled(
                            data::key(&self.key),
                            Button::new(["Разрешить гостевой ключ", "Allow guest key"][l]),
                        )
                        .clicked()
                    {
                        self.failed = !g.store(Some(&self.key))
                    }
                });
                ui.weak([
                    "Гость получит пустой ключ на время управления. Личные записи плагина закрыты.",
                    "The guest gets an empty key for this control period. Personal plugin storage stays private."
                ][l]);
            }
        }
        for library in [true, false] {
            if library && !g.access.media || !library && !g.access.files {
                continue;
            }
            let title = if library {
                ["Медиатека", "Media library"][l]
            } else {
                ["Список файлов", "File listing"][l]
            };
            let selected = if library { &g.media } else { &g.files };
            if let Some(root) = selected {
                let label = format!("{} · {title} · {}", ["Отозвать", "Revoke"][l], root.name());
                if ui.button(label).clicked() {
                    self.failed = !g.select(w, library, None)
                }
            } else {
                let choices = g.access.choices(pack, library);
                if choices.is_empty() {
                    ui.weak(format!(
                        "{title} · {}",
                        [
                            "Выберите папку в самом плагине",
                            "Choose a folder in the plugin first"
                        ][l]
                    ));
                }
                for (id, name) in choices {
                    let label = format!(
                        "{} · {title} · {name} ({})",
                        ["Разрешить", "Allow"][l],
                        &id[..6]
                    );
                    if ui
                        .push_id((library, &id), |ui| ui.button(label))
                        .inner
                        .clicked()
                    {
                        self.failed = !g.select(w, library, Some(&id));
                        break;
                    }
                }
            }
        }
        if g.media.is_some() {
            if ui
                .checkbox(
                    &mut g.stream,
                    [
                        "Разрешить прослушивание выбранных треков",
                        "Allow previewing tracks in this library",
                    ][l],
                )
                .changed()
            {
                g.renew();
            }
            if g.access.write
                && ui
                    .checkbox(
                        &mut g.write,
                        [
                            "Разрешить запросы на создание плейлистов",
                            "Allow requests to create playlists",
                        ][l],
                    )
                    .changed()
            {
                g.renew();
            }
        }
        if self.failed {
            ui.weak(
                [
                    "Проверьте выбранное разрешение",
                    "Check the selected permission",
                ][l],
            );
        }
        if ui
            .button(
                [
                    "Закрыть доступ к данным плагина",
                    "Revoke access to plugin data",
                ][l],
            )
            .clicked()
        {
            self.revoke();
        }
    }
    pub(in crate::duo) fn confirm(&mut self, ctx: &Context, w: &Workspace) -> bool {
        let Some(g) = self.selected.as_mut() else {
            return false;
        };
        let Some(p) = &mut g.pending else {
            return false;
        };
        let l = usize::from(w.prefs["locale"] == "en");
        let remaining = p.until.saturating_duration_since(Instant::now());
        let mut act = None;
        let modal = Modal::new(Id::new(("duo-plugin-write", &p.id))).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 70.).clamp(220., 520.));
            ui.heading(["Запрос гостя на запись", "Guest write request"][l]);
            ui.label(format!(
                "{} · v{} · {} {}",
                g.access.plugin, g.access.version, remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0), ["с", "s"][l]
            ));
            let text = match &p.change {
                Mutation::Storage { key, value } => {
                    let label = ["Гостевой ключ на время сеанса", "Temporary guest key"][l];
                    ui.strong(format!("{label} · {key}"));
                    value.to_string()
                }
                Mutation::Playlist { name, content, .. } => {
                    let title = g.media.as_ref().map(Root::name).unwrap_or("");
                    ui.strong(format!("{title} / Playlists / {name}"));
                    ui.weak([
                        "После сеанса файл останется в медиатеке. Существующий файл не заменится.",
                        "The file will remain in the library after Duo ends. Existing files are preserved."
                    ][l]);
                    content.clone()
                }
            };
            crate::fonts::ensure(ctx, text.chars());
            ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 254.).clamp(60., 270.))
                .show(ui, |ui| { ui.add(Label::new(RichText::new(text).monospace()).wrap()); });
            ui.checkbox(&mut p.reviewed, ["Я проверил содержание этой записи", "I reviewed this specific write"][l]);
            ui.horizontal_wrapped(|ui| {
                if ui.button(["Отклонить", "Decline"][l]).clicked() { act = Some(false); }
                let button = Button::new(["Записать один раз", "Allow once"][l]);
                if ui.add_enabled(p.reviewed && !remaining.is_zero(), button).clicked() { act = Some(true); }
            });
        });
        if modal.should_close() || remaining.is_zero() {
            act = Some(false)
        }
        if let Some(yes) = act {
            let id = p.id.clone();
            g.decide(w, &id, yes);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        true
    }
}

#[derive(Default)]
pub(in crate::duo) struct Guest {
    plugin: String,
    browser: bool,
    address: String,
    scope: String,
    key: String,
    library: String,
    root: String,
    note: String,
    files: Vec<Value>,
    path: String,
    search: String,
    offset: u64,
    next: Option<u64>,
    details: Option<Value>,
    tracks: Vec<Value>,
    playlists: Vec<Value>,
    playlist: String,
    loaded: String,
    body: String,
    read: bool,
    write: bool,
    stream: bool,
    waiting: Option<(&'static str, Instant)>,
    receipt: Option<String>,
    status: Option<[&'static str; 2]>,
    pub(in crate::duo) player: media::Player,
}
const FAILED: [&str; 2] = [
    "Запрос отклонён или данные недоступны",
    "Request declined or data unavailable",
];
const PENDING: [&str; 2] = ["Владелец проверяет запись", "Waiting for host confirmation"];
const DONE: [&str; 2] = ["Запись подтверждена владельцем", "Write approved by host"];
impl Guest {
    pub(in crate::duo) fn receive(&mut self, doc: &Value, enabled: bool) {
        let row = doc["settings"]["pluginCanvas"]
            .as_array()
            .into_iter()
            .flatten()
            .take(64)
            .find(|v| {
                enabled
                    && board::bounds(v).is_some()
                    && v["duoData"]["scope"]
                        .as_str()
                        .is_some_and(|s| crate::pairing::valid(s, 16))
            });
        let Some(row) = row else {
            *self = Self::default();
            return;
        };
        let Some(plugin) = row["pluginId"]
            .as_str()
            .filter(|s| crate::manifest::valid_id(s, 80))
        else {
            *self = Self::default();
            return;
        };
        let meta = &row["duoData"];
        let scope = meta["scope"].as_str().unwrap_or_default();
        if self.scope != scope || self.plugin != plugin {
            *self = Self {
                scope: scope.into(),
                plugin: plugin.into(),
                ..Default::default()
            };
        }
        let root = |field: &str| {
            meta[field]["id"]
                .as_str()
                .filter(|s| crate::pairing::valid(s, 16))
                .unwrap_or_default()
                .to_owned()
        };
        self.key = meta["storageKey"]
            .as_str()
            .filter(|s| data::key(s))
            .unwrap_or_default()
            .to_owned();
        self.library = root("library");
        self.root = root("files");
        self.read = meta["read"] == true;
        self.write = meta["write"] == true;
        self.stream = meta["stream"] == true;
        self.browser = meta["browser"] == true;
        let decision = &meta["decision"];
        if let Some(ticket) = &self.receipt
            && decision["id"] == *ticket
        {
            match decision["status"].as_str() {
                Some("approved") => {
                    self.status = Some(DONE);
                    self.receipt = None;
                    self.waiting = None;
                }
                Some("declined") => {
                    self.status = Some(FAILED);
                    self.receipt = None;
                    self.waiting = None;
                }
                _ => (),
            }
        }
    }
    fn send(&mut self, link: &Link, grant: u64, channel: &'static str, args: Value) {
        if !handles(channel)
            || self.scope.is_empty()
            || self.waiting.is_some()
            || args[0] != self.plugin
        {
            return;
        }
        if channel == READ {
            self.loaded = args[2].as_str().unwrap_or_default().to_owned();
        }
        let mut cmd = json!({"action":"resource","channel":channel,"args":args,"duoDataScope":self.scope,"grant":grant});
        if matches!(channel, SET | WRITE) {
            let Ok(ticket) = crate::pairing::id(16) else {
                self.status = Some(FAILED);
                return;
            };
            cmd["duoDecisionId"] = json!(ticket);
            self.receipt = Some(ticket);
        }
        self.status = None;
        if link.send(cmd).is_ok() {
            self.waiting = Some((channel, Instant::now()));
        } else {
            self.receipt = None;
            self.status = Some(FAILED)
        }
    }
    pub(in crate::duo) fn reply(&mut self, channel: &str, value: Option<&Value>) {
        if self.waiting.is_none_or(|(expected, _)| expected != channel) {
            return;
        }
        if matches!(channel, SET | WRITE)
            && let Some(v) = value
            && self.receipt.as_ref().is_some_and(|id| v["pending"] == *id)
        {
            self.status = Some(PENDING);
            return;
        }
        self.waiting = None;
        self.receipt = None;
        if value.is_none_or(|v| self.accept(channel, v).is_none()) {
            self.status = Some(FAILED)
        }
    }
    fn accept(&mut self, channel: &str, v: &Value) -> Option<()> {
        match channel {
            BROWSE if v.is_null() => {
                self.address.clear();
                self.status = Some(["Вкладка открыта", "Tab opened"]);
            }
            GET if fields(v) => {
                self.note = if v.is_null() {
                    String::new()
                } else {
                    v["text"]
                        .as_str()
                        .or_else(|| v.as_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                };
            }
            SCAN | LIST => {
                let limit = if channel == SCAN { 1024 } else { 128 };
                let rows = v
                    .as_array()?
                    .iter()
                    .take(limit)
                    .filter(|r| r["relativePath"].as_str().is_some_and(data::relative))
                    .map(|r| {
                        json!({
                            "id": r["relativePath"], "relativePath": r["relativePath"],
                            "size": r["size"].as_u64(),
                            "streamUrl": r["streamUrl"].as_str().filter(|s|s.len()<=4096),
                            "mimeType": r["mimeType"].as_str().filter(|s|s.len()<=64)
                        })
                    })
                    .collect();
                if channel == SCAN {
                    self.tracks = rows;
                    self.player = Default::default();
                } else {
                    self.playlists = rows;
                }
            }
            READ => {
                let content = v.as_str()?;
                data::references(&self.loaded, content)?;
                self.body = content.into();
                if let Some(name) = self.loaded.rsplit('/').next() {
                    self.playlist = format!("copy-{name}");
                }
            }
            FILES if v["entries"].is_array() => {
                self.next = v["nextOffset"]
                    .as_u64()
                    .filter(|n| *n > self.offset && *n <= 4096);
                self.files = v["entries"]
                    .as_array()?
                    .iter()
                    .take(200)
                    .filter(|r| r["relativePath"].as_str().is_some_and(data::relative))
                    .map(|r| json!({"path":r["relativePath"],"directory":r["kind"]=="directory"}))
                    .collect();
                self.details = None;
            }
            FILES if v["relativePath"].as_str().is_some_and(data::relative) => {
                self.details = Some(json!({"path":v["relativePath"],"size":v["size"].as_u64()}));
            }
            _ => return None,
        }
        Some(())
    }
    pub(in crate::duo) fn show(&mut self, ui: &mut Ui, link: &Link, grant: u64, l: usize) {
        if self.scope.is_empty() {
            return;
        }
        if self.waiting.is_some_and(|(_, at)| {
            at.elapsed() > Duration::from_secs(if self.receipt.is_some() { 65 } else { 15 })
        }) {
            self.waiting = None;
            self.receipt = None;
            self.status = Some(FAILED);
        }
        let title = format!("{} · {}", ["Данные плагина", "Plugin data"][l], self.plugin);
        ui.collapsing(title, |ui| {
            ui.add_enabled_ui(self.waiting.is_none(), |ui| {
                if self.browser {
                    ui.add(
                        TextEdit::singleline(&mut self.address)
                            .char_limit(2048)
                            .hint_text(["Адрес разрешённого сайта", "Approved site address"][l]),
                    );
                    if !self.address.trim().is_empty()
                        && ui
                            .button(["Открыть во временной вкладке", "Open in temporary tab"][l])
                            .clicked()
                    {
                        self.send(
                            link,
                            grant,
                            BROWSE,
                            json!([self.plugin, self.address.trim()]),
                        );
                    }
                }
                if !self.key.is_empty() {
                    self.storage_form(ui, link, grant, l);
                }
                if !self.library.is_empty() {
                    self.library_form(ui, link, grant, l);
                }
                if !self.root.is_empty() {
                    self.file_form(ui, link, grant, l);
                }
            });
            if let Some(message) = self.status {
                ui.weak(message[l]);
            }
            if self.waiting.is_some() {
                ui.spinner();
            }
            self.player.show(ui, l);
        });
    }
    fn storage_form(&mut self, ui: &mut Ui, link: &Link, grant: u64, l: usize) {
        ui.label(format!(
            "{} · {}",
            ["Гостевая заметка", "Guest note"][l],
            self.key
        ));
        ui.add(
            TextEdit::multiline(&mut self.note)
                .desired_rows(3)
                .char_limit(2000),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button(["Загрузить", "Load"][l]).clicked() {
                self.send(link, grant, GET, json!([self.plugin, self.key]));
            }
            let button = Button::new(["Запросить запись", "Request save"][l]);
            if ui
                .add_enabled(self.note.encode_utf16().count() <= 2000, button)
                .clicked()
            {
                self.send(
                    link,
                    grant,
                    SET,
                    json!([self.plugin,self.key,{"text":self.note}]),
                );
            }
        });
    }
    fn library_form(&mut self, ui: &mut Ui, link: &Link, grant: u64, l: usize) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(["Сканировать медиатеку", "Scan library"][l])
                .clicked()
            {
                self.send(link, grant, SCAN, json!([self.plugin, self.library]));
            }
            if self.read && ui.button(["Плейлисты", "Playlists"][l]).clicked() {
                self.send(link, grant, LIST, json!([self.plugin, self.library]));
            }
        });
        if !self.tracks.is_empty() || !self.playlists.is_empty() {
            let mut chosen = None;
            ScrollArea::vertical()
                .id_salt("duo-library")
                .max_height(168.)
                .show(ui, |ui| {
                    for playlist in &self.playlists {
                        if let Some(path) = playlist["id"].as_str()
                            && ui.button(path).clicked()
                        {
                            chosen = Some(path.to_owned());
                        }
                    }
                    for row in &self.tracks {
                        let Some(path) = row["id"].as_str() else {
                            continue;
                        };
                        ui.horizontal_wrapped(|ui| {
                            if self.write && ui.small_button("+").clicked() {
                                if self.body.len() + path.len() < 16384
                                    && let Some(text) =
                                        data::append_track(&self.playlist, &self.body, path)
                                    && text.len() <= 16384
                                {
                                    self.body = text;
                                } else {
                                    self.status = Some(FAILED)
                                }
                            }
                            if self.stream
                                && ui.small_button("▶").clicked()
                                && self
                                    .player
                                    .plugin(row, &self.plugin, &self.library)
                                    .is_err()
                            {
                                self.status = Some(FAILED);
                            }
                            ui.label(path);
                        });
                    }
                });
            if let Some(path) = chosen {
                self.send(link, grant, READ, json!([self.plugin, self.library, path]));
            }
        }
        if self.write {
            ui.add(
                TextEdit::singleline(&mut self.playlist)
                    .hint_text("playlist.m3u8")
                    .char_limit(180),
            );
            ui.add(
                TextEdit::multiline(&mut self.body)
                    .desired_rows(3)
                    .char_limit(16384),
            );
            if ui
                .add_enabled(
                    data::part(&self.playlist)
                        && data::playlist(&self.playlist)
                        && data::references(&self.playlist, &self.body).is_some(),
                    Button::new(["Запросить создание плейлиста", "Request playlist creation"][l]),
                )
                .clicked()
            {
                self.send(
                    link,
                    grant,
                    WRITE,
                    json!([self.plugin, self.library, self.playlist, self.body]),
                );
            }
        } else if !self.body.is_empty() {
            ui.monospace(&self.body);
        }
    }
    fn file_form(&mut self, ui: &mut Ui, link: &Link, grant: u64, l: usize) {
        let mut next = None;
        let mut at = 0;
        ui.horizontal_wrapped(|ui| {
            if ui.button(["Список файлов", "List files"][l]).clicked() {
                self.search.clear();
                next = Some((true, String::new()));
            }
            let filter = ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text(["Имя файла", "File name"][l])
                    .desired_width(125.)
                    .char_limit(200),
            );
            if filter.changed() {
                self.offset = 0;
                self.next = None;
            }
            if ui.button(["Поиск", "Search"][l]).clicked()
                || filter.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            {
                next = Some((true, self.path.clone()));
            }
            if self.offset > 0 && ui.button("‹").clicked() {
                at = self.offset.saturating_sub(200);
                next = Some((true, self.path.clone()));
            }
            if let Some(offset) = self.next
                && ui.button("›").clicked()
            {
                at = offset;
                next = Some((true, self.path.clone()));
            }
            if !self.path.is_empty() && ui.button("↑").clicked() {
                next = Some((
                    true,
                    self.path
                        .rsplit_once('/')
                        .map_or(String::new(), |v| v.0.into()),
                ));
            }
        });
        ScrollArea::vertical()
            .id_salt("duo-plugin-files")
            .max_height(138.)
            .show(ui, |ui| {
                for row in &self.files {
                    if let Some(path) = row["path"].as_str()
                        && ui.button(path).clicked()
                    {
                        next = Some((row["directory"] == true, path.to_owned()));
                    }
                }
            });
        if let Some((dir, path)) = next {
            let method = if dir { "files.list" } else { "files.stat" };
            if dir {
                if path != self.path {
                    self.search.clear();
                }
                self.offset = at;
                self.path = path.clone();
            }
            self.send(
                link,
                grant,
                FILES,
                json!([self.plugin,method,{"rootId":self.root,"relativePath":path,"offset":at,"query":self.search}]),
            );
        }
        if let Some(details) = &self.details {
            ui.label(format!(
                "{} · {} B",
                details["path"].as_str().unwrap_or(""),
                details["size"]
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn row(plugin: &str, contribution: &str) -> Value {
        json!({"id":"demo","pluginId":plugin,"contributionId":contribution,
            "position":{"x":50,"y":20},"size":{"width":440,"height":300}})
    }
    fn connect(pack: Pack, placement: Value) -> fixture::Room {
        let mut r = fixture::Room::connect();
        r.w.prefs["pluginCanvas"] = json!([placement]);
        r.w.plugins.push(pack);
        r.host.approved = true;
        r.host.share.resources.plugins = true;
        r.host.grant(true);
        r.wait(|p| p.guest.allowed);
        assert!(r.guest.share.data.scope.is_empty());
        let access = Access::candidate(&r.w.plugins[0], &placement).unwrap();
        r.host.share.resources.data.selected = Grant::new(access, &r.w, r.host.deadline.unwrap());
        assert!(r.host.share.resources.data.selected.is_some());
        r
    }
    fn send(r: &mut fixture::Room, channel: &'static str, args: Value) {
        let g = &mut r.guest;
        g.share
            .data
            .send(g.link.as_ref().unwrap(), g.grant, channel, args);
        assert!(g.share.data.waiting.is_some());
        if matches!(channel, SET | WRITE) {
            r.wait(|p| p.guest.share.data.status == Some(PENDING));
        } else {
            r.wait(|p| p.guest.share.data.waiting.is_none());
            assert_ne!(r.guest.share.data.status, Some(FAILED), "{channel}");
        }
    }
    fn confirm(r: &mut fixture::Room, yes: bool) {
        let host = r.host.share.resources.data.selected.as_mut().unwrap();
        let p = host.pending.as_mut().unwrap();
        assert!(!p.reviewed);
        p.reviewed = yes;
        let id = p.id.clone();
        assert_eq!(host.decide(&r.w, &id, yes), yes);
        r.wait(|p| p.guest.share.data.waiting.is_none());
        assert_eq!(
            r.guest.share.data.status,
            Some(if yes { DONE } else { FAILED })
        );
    }

    #[test]
    #[ignore = "requires unchanged CanvasTTY v2.2.2 Studio Kit in CANVASTTY_TEST_ASSETS"]
    fn original_studio_kit_guest_note_uses_explicit_ephemeral_storage_and_versioned_events() {
        let plugin = "com.example.studio-kit";
        let mut r = connect(data::example("studio-kit"), row(plugin, "notes"));
        assert!(
            r.host
                .share
                .resources
                .data
                .selected
                .as_mut()
                .unwrap()
                .store(Some("note"))
        );
        r.wait(|v| v.guest.share.data.key == "note");
        let get = json!([plugin, "note"]);
        send(&mut r, GET, get.clone());
        assert!(r.guest.share.data.note.is_empty());
        let write = json!([plugin,"note",{"text":"Тест 你好"}]);
        send(&mut r, SET, write.clone());
        confirm(&mut r, false);
        send(&mut r, GET, get.clone());
        assert!(r.guest.share.data.note.is_empty());
        send(&mut r, SET, write.clone());
        confirm(&mut r, true);
        send(&mut r, GET, get);
        assert_eq!(r.guest.share.data.note, "Тест 你好");
        let doc = r.host.snapshot(&r.w, false).unwrap();
        assert_eq!(
            doc["document"]["storageEvents"],
            json!([{"pluginId":plugin,"key":"note","version":1,"value":write[2]}])
        );
        r.host.grant(false);
        r.wait(|v| !v.guest.allowed && v.guest.share.data.scope.is_empty());
        let after = r.host.snapshot(&r.w, false).unwrap();
        assert_eq!(after["document"]["storageEvents"], json!([]));
        assert!(!after["document"].to_string().contains("Тест 你好"));
    }

    #[test]
    #[ignore = "requires unchanged CanvasTTY v2.2.2 File Explorer in CANVASTTY_TEST_ASSETS"]
    fn original_explorer_guest_gets_only_the_explicit_directory_listing_and_stat() {
        let plugin = "com.canvastty.file-explorer";
        let tmp = tempfile::tempdir().unwrap();
        let selected = tmp.path().join("Selected");
        fs::create_dir(&selected).unwrap();
        fs::write(selected.join("visible.txt"), "hidden contents").unwrap();
        fs::write(selected.join(".env"), "hidden").unwrap();
        let elsewhere = tmp.path().join("Elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("other.txt"), "other").unwrap();
        let mut pack = data::example("file-explorer");
        data::example_library(&mut pack, &elsewhere, false);
        let id = data::example_library(&mut pack, &selected, false);
        let mut r = connect(pack, row(plugin, "explorer"));
        assert!(
            r.host
                .share
                .resources
                .data
                .selected
                .as_mut()
                .unwrap()
                .select(&r.w, false, Some(&id))
        );
        r.wait(|v| !v.guest.share.data.root.is_empty());
        let root = r.guest.share.data.root.clone();
        assert_ne!(root, id);
        send(
            &mut r,
            FILES,
            json!([plugin,"files.list",{"rootId":root,"relativePath":""}]),
        );
        assert_eq!(
            r.guest.share.data.files,
            json!([{"path":"visible.txt","directory":false}])
                .as_array()
                .unwrap()
                .clone()
        );
        send(
            &mut r,
            FILES,
            json!([plugin,"files.stat",{"rootId":root,"relativePath":"visible.txt"}]),
        );
        assert_eq!(r.guest.share.data.details.as_ref().unwrap()["size"], 15);
        data::revoke_fixture(&mut r.w.plugins[0]);
        r.wait(|v| v.guest.share.data.scope.is_empty());
        assert!(r.guest.share.data.files.is_empty());
    }

    #[test]
    fn original_media_fixture_fields_round_trip_over_dedicated_loopback_grant() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("Music");
        fs::create_dir_all(library.join("Album")).unwrap();
        fs::write(library.join("Album/track.mp3"), [0, 1, 2, 3, 4, 5]).unwrap();
        fs::write(library.join("favorites.m3u8"), "#EXTM3U\nAlbum/track.mp3\n").unwrap();
        let mut pack = data::fixture(&tmp.path().join("package"));
        let lib = data::example_library(&mut pack, &library, true);
        let plugin = "com.example.player";
        let mut r = connect(pack, row(plugin, "player"));
        let host = r.host.share.resources.data.selected.as_mut().unwrap();
        assert!(host.select(&r.w, true, Some(&lib)));
        host.write = true;
        host.stream = true;
        r.wait(|v| v.guest.share.data.write && v.guest.share.data.stream);
        let alias = r.guest.share.data.library.clone();
        send(&mut r, SCAN, json!([plugin, alias]));
        let track = r.guest.share.data.tracks[0].clone();
        assert_eq!(track["relativePath"], "Album/track.mp3");
        assert!(
            r.guest
                .share
                .data
                .player
                .plugin(&track, plugin, &alias)
                .is_ok()
        );
        media::assert_plugin_transfer(&mut r, &[0, 1, 2, 3, 4, 5]);
        send(&mut r, LIST, json!([plugin, alias]));
        assert_eq!(r.guest.share.data.playlists[0]["id"], "favorites.m3u8");
        send(&mut r, READ, json!([plugin, alias, "favorites.m3u8"]));
        let content = r.guest.share.data.body.clone();
        assert_eq!(content, "#EXTM3U\nAlbum/track.mp3\n");
        send(
            &mut r,
            WRITE,
            json!([plugin, alias, "road-trip.m3u8", content]),
        );
        let target = library.join("Playlists/road-trip.m3u8");
        assert!(!target.exists());
        confirm(&mut r, true);
        assert_eq!(fs::read_to_string(&target).unwrap(), content);
        send(
            &mut r,
            WRITE,
            json!([plugin, alias, "cancelled.m3u8", content]),
        );
        r.w.prefs["pluginCanvas"] = json!([]);
        r.wait(|v| v.guest.share.data.scope.is_empty());
        assert!(!library.join("Playlists/cancelled.m3u8").exists());
    }
}
