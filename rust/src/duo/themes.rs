//! Expose bundled media by catalog id and selected images by temporary aliases.
//! No path supplied by the guest is used to open a file.
use super::*;
use crate::{
    border,
    wallpaper::{self, author},
    workshop,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const LIST: &str = "author-themes:list";
const PREVIEW: &str = "author-themes:preview";
const APPLY: &str = "author-themes:apply";
const PAPERS: &str = "wallpapers:list";
const READ: &str = "wallpapers:read";
const PIXELS: &str = "pixel-skins:list";
const PIXEL: &str = "pixel-skins:read-asset";
const SKINS: &str = "terminal-border-skins:list";
const SKIN: &str = "terminal-border-skins:get";
const DENIED: &str = "Shared theme unavailable";
const LIMIT: usize = 20 * 1024 * 1024;
pub(super) fn handles(ch: &str) -> bool {
    matches!(
        ch,
        LIST | PREVIEW | APPLY | PAPERS | READ | PIXELS | PIXEL | SKINS | SKIN
    )
}

pub(crate) struct Change {
    req: lan::Request,
    base: Value,
    grant: u64,
    until: Instant,
    revoked: Arc<AtomicBool>,
}
impl Change {
    pub(crate) fn id(&self) -> &str {
        self.req.command["args"][0].as_str().unwrap_or_default()
    }
    pub(crate) fn valid(&self, duo: &Duo) -> bool {
        !self.revoked.load(Ordering::Acquire)
            && self.grant == duo.grant
            && Instant::now() < self.until
            && duo.can_edit()
            && duo.share.themes.apply
            && !duo.share.terminals_only
    }
    pub(crate) fn finish(mut self, result: Option<Value>) {
        let result = result
            .map(|value| {
                self.base["result"] = json!({"value":value});
                self.base
            })
            .ok_or_else(|| DENIED.to_string());
        let _ = self.req.reply.try_send(result);
    }
}
struct Paper {
    key: &'static str,
    original: String,
    summary: Value,
    data: bytes::Bytes,
}
fn alias() -> Result<String, String> {
    let n = crate::pairing::id(16)?;
    Ok(format!(
        "wallpaper:{}-{}-{}-{}-{}",
        &n[..8],
        &n[8..12],
        &n[12..16],
        &n[16..20],
        &n[20..]
    ))
}
fn paper(key: &'static str, original: &str, art: wallpaper::Art) -> Result<Paper, String> {
    let (format, width, height) = wallpaper::inspect(&art.bytes)?;
    let (ext, animated) = match format {
        image::ImageFormat::Png => ("png", art.bytes.windows(4).any(|chunk| chunk == b"acTL")),
        image::ImageFormat::Gif => (
            "gif",
            border::pack::animated_gif(&art.bytes).unwrap_or(false),
        ),
        image::ImageFormat::WebP => (
            "webp",
            image_webp::WebPDecoder::new(std::io::Cursor::new(art.bytes.clone()))
                .map_err(|_| DENIED)?
                .is_animated(),
        ),
        _ => return Err(DENIED.into()),
    };
    let id = alias()?;
    let summary = json!({"id":id,"name":match key{"homeClockWallpaper"=>"Clock","homeAvatarWallpaper"=>"Avatar",_=>"Canvas"},
        "recipe":art.recipe,"media":{"format":ext,"animated":animated,"width":width,"height":height}});
    Ok(Paper {
        key,
        original: original.into(),
        summary,
        data: art.bytes,
    })
}

#[derive(Default)]
pub(super) struct Host {
    pub apply: bool,
    pub change: Option<Change>,
    current: Vec<Paper>,
    local_skin: Option<String>,
    revision: Option<Value>,
    revoked: Arc<AtomicBool>,
    last: Option<Instant>,
    message: String,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.invalidate();
    }
}
impl Host {
    fn invalidate(&mut self) {
        self.revoked.store(true, Ordering::Release);
        self.revoked = Arc::default();
        if let Some(job) = self.change.take() {
            job.finish(None);
        }
    }
    pub(super) fn revoke(&mut self) {
        self.apply = false;
        self.local_skin = None;
        self.revision = None;
        self.current.clear();
        self.invalidate();
    }
    fn current(&mut self, w: &Workspace) {
        if self.current.iter().any(|p| w.prefs[p.key] != p.original) {
            self.current.clear();
            self.invalidate();
        }
        if self.local_skin.as_ref().is_some_and(|s| {
            w.prefs["terminalBorderSkin"] != *s
                || s.starts_with("custom:") && self.custom(s).is_none()
        }) {
            self.local_skin = None;
            self.invalidate();
        }
    }
    pub(super) fn snapshot(&mut self, w: &Workspace, out: &mut Value) {
        self.current(w);
        for p in &self.current {
            out[p.key] = p.summary["id"].clone();
        }
        if !self.current.is_empty() {
            out["canvasBackgroundPaused"] = json!(w.prefs["canvasBackgroundPaused"] == true);
            out["canvasBackgroundFit"] = json!(if w.prefs["canvasBackgroundFit"] == "contain" {
                "contain"
            } else {
                "cover"
            });
        }
    }
    fn capture(&mut self, w: &Workspace, dir: &std::path::Path) -> Result<(), String> {
        let mut papers = Vec::new();
        for key in [
            "canvasBackground",
            "homeAvatarWallpaper",
            "homeClockWallpaper",
        ] {
            let Some(id) = w.prefs[key].as_str() else {
                continue;
            };
            let Some(path) = workshop::art_path(dir, id) else {
                continue;
            };
            if crate::material_text::regular(&path)?
                .metadata()
                .map_err(|_| DENIED)?
                .len()
                > 28 * 1024 * 1024
            {
                return Err(DENIED.into());
            }
            let art = wallpaper::Art::import(&path)?;
            papers.push(paper(key, id, art)?);
        }
        if papers.is_empty() {
            return Err(DENIED.into());
        }
        self.invalidate();
        self.current = papers;
        Ok(())
    }
    pub(super) fn controls(&mut self, ui: &mut Ui, w: &Workspace, edit: bool, l: usize) {
        self.current(w);
        ui.collapsing(["Темы и обои","Themes and wallpapers"][l], |ui|{
            ui.weak(["Встроенные темы доступны для просмотра. Собственные изображения передаются только после выбора здесь.","Bundled themes are viewable. Only share your own images with this guest if you select them here."][l]);
            if self.current.is_empty(){
                if ui.button(["Поделиться текущими обоями, часами и аватаром","Share current canvas, clock and avatar images"][l]).clicked()
                    && let Some(dir)=crate::profile::config() {
                    self.message=if self.capture(w,&dir.join("wallpapers")).is_err(){
                        ["Нужны обои PNG, WebP или GIF из мастерской.","Select PNG, WebP or GIF assets in the workshop first."][l].into()
                    }else{String::new()};
                }
            }else if ui.button(["Отозвать изображения","Stop sharing images"][l]).clicked(){
                self.current.clear();self.invalidate();
            }
            if let Some(id)=w.prefs["terminalBorderSkin"].as_str().filter(|s|s.starts_with("custom:")||s.starts_with("pixel:")){
                let mut selected=self.local_skin.is_some();
                if ui.checkbox(&mut selected,["Поделиться выбранной рамкой терминала","Share the selected terminal frame"][l]).changed(){
                    self.invalidate();
                    self.local_skin=selected.then(||id.to_owned());
                    self.revision=self.local_skin.as_deref().and_then(border::custom::get).map(|v|v["revision"].clone());
                }
            }
            if ui.add_enabled(edit,Checkbox::new(&mut self.apply,["Разрешить гостю менять авторскую тему хоста","Allow guest to apply a bundled theme on host"][l])).changed(){
                self.invalidate();
            }
            if !self.message.is_empty(){ui.weak(&self.message);}
        });
    }
    pub(super) fn request(
        &mut self,
        w: &Workspace,
        chunks: resources::Chunks,
        req: lan::Request,
        mut base: Value,
        access: Option<(u64, Instant)>,
    ) {
        self.current(w);
        let ch = req.command["channel"].as_str().unwrap_or_default();
        let args = &req.command["args"];
        let exactly = |n| args.as_array().is_some_and(|a| a.len() == n);
        let id = args[0].as_str().unwrap_or_default();
        let denied = || {
            let _ = req.reply.try_send(Err(DENIED.into()));
        };
        if !handles(ch) || Instant::now() >= req.until {
            return denied();
        }
        if ch == APPLY {
            let Some((grant, until)) = access else {
                return denied();
            };
            if !self.apply
                || self.change.is_some()
                || !exactly(1)
                || author::named(id).is_none()
                || Instant::now() >= until
                || req.command.get("grant").is_some_and(|g| g != grant)
            {
                return denied();
            }
            self.change = Some(Change {
                until: until.min(req.until),
                req,
                base,
                grant,
                revoked: self.revoked.clone(),
            });
            return;
        }
        let selected = self.local_skin.clone();
        let immediate = match ch {
            LIST if exactly(0) => Some(author::catalogue()),
            PIXELS if exactly(0) => Some(Value::Array(
                border::pack::all()
                    .into_iter()
                    .filter(|p| p.bundled || selected.as_ref() == Some(&p.id))
                    .map(|p| p.summary.clone())
                    .collect(),
            )),
            PAPERS if exactly(0) => Some(Value::Array(
                self.current.iter().map(|p| p.summary.clone()).collect(),
            )),
            SKINS if exactly(0) => Some(self.custom_list()),
            SKIN if exactly(1) && selected.as_deref() == Some(id) => self.custom(id),
            _ => None,
        };
        if let Some(value) = immediate {
            let _ = req
                .reply
                .try_send(chunks.begin(value, self.revoked.clone()).map(|result| {
                    base["result"] = result;
                    base
                }));
            return;
        }
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
        {
            return denied();
        }
        let work: Box<dyn FnOnce() -> Result<Value, String> + Send> = match ch {
            PREVIEW if exactly(2) => {
                let Some(theme) = author::named(id) else {
                    return denied();
                };
                let slot = args[1].as_str().unwrap_or("").to_owned();
                Box::new(move || {
                    Ok(json!({"base64":STANDARD.encode(author::preview(theme,&slot)?)}))
                })
            }
            READ if exactly(1) => {
                let Some(p) = self.current.iter().find(|p| p.summary["id"] == id) else {
                    return denied();
                };
                let (data, summary) = (p.data.clone(), p.summary.clone());
                Box::new(move || Ok(json!({"summary":summary,"base64":STANDARD.encode(data)})))
            }
            PIXEL if exactly(2) || exactly(3) => {
                let Some(p) =
                    border::pack::get(id).filter(|p| p.bundled || selected.as_ref() == Some(&p.id))
                else {
                    return denied();
                };
                let Some(slot) = args[1]
                    .as_str()
                    .filter(|v| v.len() < 40 && !v.contains(['/', '\\']))
                else {
                    return denied();
                };
                let Some(path) = border::pack::path(&format!("{}/{slot}", p.id)) else {
                    return denied();
                };
                Box::new(move || {
                    let bytes = crate::material_text::read(
                        crate::material_text::regular(&path).map_err(|_| DENIED)?,
                        LIMIT,
                    )
                    .map_err(|_| DENIED)?;
                    wallpaper::inspect(&bytes).map_err(|_| DENIED)?;
                    Ok(json!({"base64":STANDARD.encode(bytes)}))
                })
            }
            _ => return denied(),
        };
        self.last = Some(Instant::now());
        let revoke = self.revoked.clone();
        std::thread::spawn(move || {
            let reply = work()
                .and_then(|value| chunks.begin(value, revoke.clone()))
                .and_then(|result| {
                    if revoke.load(Ordering::Acquire) || Instant::now() >= req.until {
                        return Err(DENIED.into());
                    }
                    base["result"] = result;
                    Ok(base)
                });
            let _ = req.reply.try_send(reply);
        });
    }
    fn custom_list(&self) -> Value {
        let Some(id) = self
            .local_skin
            .as_ref()
            .filter(|v| v.starts_with("custom:"))
        else {
            return json!([]);
        };
        let mut rows = border::custom::list();
        if let Some(a) = rows.as_array_mut() {
            a.retain(|row| row["id"] == *id && self.revision.as_ref() == row.get("revision"));
        }
        rows
    }
    fn custom(&self, id: &str) -> Option<Value> {
        if self.local_skin.as_deref() != Some(id) {
            return None;
        }
        let data = border::custom::get(id)?;
        (data["revision"] == *self.revision.as_ref()?).then_some(data)
    }
}

#[derive(Default)]
pub(super) struct Guest {
    waiting: Option<(&'static str, Instant)>,
    entries: Vec<(String, String)>,
    preview: Option<crate::skin::Motion>,
    message: String,
    private: Option<String>,
    selected: Option<String>,
    requested_home: Option<usize>,
    home_ids: [Option<String>; 2],
    images: [Option<crate::skin::Motion>; 2],
    wallpaper: Option<(String, crate::skin::Motion)>,
}
fn decode(data: &Value) -> Option<crate::skin::Motion> {
    let encoded = data["base64"]
        .as_str()
        .filter(|v| v.len() <= LIMIT.div_ceil(3) * 4)?;
    let bytes = STANDARD.decode(encoded).ok()?;
    let (_, w, h) = wallpaper::inspect(&bytes).ok()?;
    if u64::from(w) * u64::from(h) > 8 * 1024 * 1024 {
        return None;
    }
    Some(crate::skin::Motion::from_bytes(bytes.into()))
}
fn identity(doc: &Value) -> Option<&str> {
    doc["canvasBackground"]
        .as_str()
        .filter(|v| wallpaper::library_id(v).is_some())
}
impl Guest {
    pub(super) fn receive(&mut self, doc: &Value) {
        for (i, key) in ["homeAvatarWallpaper", "homeClockWallpaper"]
            .iter()
            .enumerate()
        {
            let id = doc["settings"][key]
                .as_str()
                .filter(|id| wallpaper::library_id(id).is_some());
            if self.home_ids[i].as_deref() != id {
                self.home_ids[i] = id.map(str::to_owned);
                self.images[i] = None;
            }
        }
        let id = identity(&doc["settings"]);
        if self.private.as_deref() != id {
            self.private = id.map(str::to_owned);
            self.wallpaper = None;
            if self.waiting.is_some_and(|(ch, _)| ch == READ) {
                self.waiting = None;
            }
        }
    }
    fn send(&mut self, link: &Link, ch: &'static str, args: Value, grant: u64) {
        if self.waiting.is_some() {
            return;
        }
        self.message.clear();
        self.requested_home = None;
        self.selected = if ch == READ {
            args[0].as_str().map(str::to_owned)
        } else {
            None
        };
        if link
            .send(json!({"action":"resource","channel":ch,"args":args,"grant":grant}))
            .is_ok()
        {
            self.waiting = Some((ch, Instant::now()));
        } else {
            self.message = DENIED.into();
        }
    }
    pub(super) fn reply(&mut self, ch: &str, value: &Value) {
        if self
            .waiting
            .is_none_or(|(expected, at)| expected != ch || at.elapsed() > Duration::from_secs(30))
        {
            return;
        }
        self.waiting = None;
        let ok = match ch {
            LIST => {
                self.entries = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(6)
                    .filter_map(|row| {
                        let id = row["id"].as_str()?;
                        let theme = author::named(id)?;
                        (theme["skin"] == row["skin"])
                            .then(|| (id.to_owned(), theme["name"].as_str().unwrap().to_owned()))
                    })
                    .collect();
                !self.entries.is_empty()
            }
            PREVIEW => {
                self.preview = decode(value);
                self.preview.is_some()
            }
            READ => {
                if let Some(id) = self
                    .selected
                    .take()
                    .filter(|id| value["summary"]["id"] == *id)
                {
                    if let Some(index) = self.requested_home.take() {
                        if self.home_ids[index].as_ref() != Some(&id) {
                            false
                        } else {
                            self.images[index] = decode(value);
                            self.images[index].is_some()
                        }
                    } else if self.private.as_ref() == Some(&id) {
                        self.wallpaper = decode(value).map(|image| (id, image));
                        self.wallpaper.is_some()
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            APPLY => value.is_object(),
            _ => false,
        };
        if !ok {
            self.message = DENIED.into();
        }
    }
    pub(super) fn home(
        &mut self,
        p: &Painter,
        r: Rect,
        doc: &Value,
        index: usize,
        paused: bool,
    ) -> bool {
        let key = ["homeAvatarWallpaper", "homeClockWallpaper"][index];
        if let Some(image) = self.images[index].as_mut()
            && self.home_ids[index].as_deref() == doc[key].as_str()
        {
            image.custom(p, r, &json!({"fit":"cover"}), paused, 1., None);
            return true;
        }
        false
    }
    pub(super) fn draw(&mut self, p: &Painter, r: Rect, doc: &Value, paused: bool) -> bool {
        if let Some((id, bg)) = &mut self.wallpaper
            && identity(doc) == Some(id.as_str())
        {
            p.rect_filled(r, 0., crate::appearance::surface(doc).0);
            bg.custom(
                p,
                r,
                &json!({"fit":doc["canvasBackgroundFit"]}),
                paused || doc["canvasBackgroundPaused"] == true,
                1.,
                None,
            );
            return true;
        }
        false
    }
    pub(super) fn show(&mut self, ui: &mut Ui, link: &Link, edit: bool, grant: u64, l: usize) {
        if self
            .waiting
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(30))
        {
            self.waiting = None;
            self.message = DENIED.into();
        }
        ui.collapsing(
            ["Темы общего холста", "Shared canvas themes"][l],
            |ui| {
                if self.waiting.is_some() {
                    ui.spinner();
                }
                if !self.message.is_empty() {
                    ui.weak(&self.message);
                }
                if let Some(id) = self.private.clone() {
                    if self.wallpaper.is_some() {
                        if ui
                            .button(["Скрыть обои хоста", "Hide host wallpaper"][l])
                            .clicked()
                        {
                            self.wallpaper = None;
                        }
                    } else if ui
                        .button(["Показать обои хоста", "Show host wallpaper"][l])
                        .clicked()
                    {
                        self.send(link, READ, json!([id]), grant);
                    }
                }
                for (i, source) in self.home_ids.clone().into_iter().enumerate() {
                    let Some(alias) = source else {
                        continue;
                    };
                    let name = [
                        ["Аватар хоста", "Host avatar"],
                        ["Фон часов", "Clock wallpaper"],
                    ][i][l];
                    let mut on = self.images[i].is_some();
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            if self.waiting.is_none() {
                                self.send(link, READ, json!([alias]), grant);
                                self.requested_home = Some(i);
                            }
                        } else {
                            self.images[i] = None;
                        }
                    }
                }
                if ui
                    .button(["Получить каталог тем", "Load theme list"][l])
                    .clicked()
                {
                    self.send(link, LIST, json!([]), grant);
                }
                if let Some(image) = &mut self.preview {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 180.), Sense::hover());
                    if ui.is_rect_visible(r) {
                        image.custom(
                            ui.painter(),
                            r,
                            &json!({"fit":"contain"}),
                            crate::skin::motion_paused(ui),
                            1.,
                            None,
                        );
                    }
                }
                for (id, name) in self.entries.clone() {
                    ui.push_id(&id, |ui| {
                        ui.label(name);
                        ui.horizontal_wrapped(|ui| {
                            for (slot, title) in [
                                ("canvas", ["Холст", "Canvas"]),
                                ("avatar", ["Аватар", "Avatar"]),
                                ("clock", ["Часы", "Clock"]),
                            ] {
                                if ui.small_button(title[l]).clicked() {
                                    self.send(link, PREVIEW, json!([id, slot]), grant);
                                }
                            }
                            if ui
                                .add_enabled(
                                    edit,
                                    Button::new(["Применить у хоста", "Apply on host"][l]),
                                )
                                .clicked()
                            {
                                self.send(link, APPLY, json!([id]), grant);
                            }
                        });
                    });
                }
            },
        );
    }
}
impl Duo {
    pub(crate) fn take_theme(&mut self) -> Option<Change> {
        self.share.themes.change.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    fn request(
        channel: &str,
        args: Value,
    ) -> (lan::Request, mpsc::Receiver<Result<Value, String>>) {
        let (reply, rx) = mpsc::sync_channel(1);
        (
            lan::Request {
                command: json!({"action":"resource","channel":channel,"args":args,"grant":3}),
                reply,
                until: Instant::now() + Duration::from_secs(4),
            },
            rx,
        )
    }
    #[test]
    fn blocked_resources_and_stale_controls_never_start_a_theme_job() {
        let w = Workspace::default();
        let chunks = resources::Chunks::default();
        let mut host = Host::default();
        let proof = Some((3, Instant::now() + Duration::from_secs(5)));
        for (ch, args) in [
            (READ, json!(["../../file"])),
            (SKIN, json!(["custom:unapproved"])),
            (APPLY, json!(["living-forge"])),
            (PREVIEW, json!(["../../", "canvas"])),
            (PIXEL, json!(["x", "../../"])),
        ] {
            host.last = None;
            let (request, rx) = request(ch, args);
            host.request(&w, chunks.clone(), request, json!({}), proof);
            assert!(
                rx.recv_timeout(Duration::from_secs(1)).unwrap().is_err(),
                "{ch}"
            );
        }
        host.apply = true;
        let (stale, rx) = request(APPLY, json!(["living-forge"]));
        host.request(
            &w,
            chunks.clone(),
            stale,
            json!({}),
            Some((5, Instant::now() + Duration::from_secs(5))),
        );
        assert!(rx.recv().unwrap().is_err());
        let (accepted, rx) = request(APPLY, json!(["living-forge"]));
        host.request(&w, chunks, accepted, json!({}), proof);
        assert_eq!(host.change.as_ref().unwrap().id(), "living-forge");
        assert!(rx.try_recv().is_err());
        host.revoke();
        assert!(rx.recv().unwrap().is_err());
        assert!(!host.apply && host.change.is_none());
    }
    #[test]
    fn identical_home_and_background_ids_still_load_only_the_requested_slot() {
        let art = wallpaper::Art::generate(123, "forest", 96, 80).unwrap();
        let id = "same".to_string();
        let mut guest = Guest {
            private: Some(id.clone()),
            home_ids: [Some(id.clone()), Some(id.clone())],
            selected: Some(id.clone()),
            requested_home: Some(1),
            waiting: Some((READ, Instant::now())),
            ..Default::default()
        };
        let bytes = art.bytes;
        guest.reply(
            READ,
            &json!({"summary":{"id":id},"base64":STANDARD.encode(bytes)}),
        );
        assert!(
            guest.images[1].is_some() && guest.images[0].is_none() && guest.wallpaper.is_none()
        );
    }
    #[test]
    fn guest_uses_only_an_explicitly_shared_image_until_revoked() {
        let mut room = fixture::Room::connect();
        let dir = tempfile::tempdir().unwrap();
        let mut art = wallpaper::Art::generate(123, "forest", 96, 80).unwrap();
        art.name = "Host private label".into();
        let name = art.save(dir.path()).unwrap();
        room.w.prefs["canvasBackground"] = json!(format!("{}{name}", workshop::PREFIX));
        room.host.approved = true;
        room.wait(|r| r.guest.approved);
        assert!(room.guest.share.gallery.private.is_none());
        room.host.share.themes.capture(&room.w, dir.path()).unwrap();
        room.wait(|r| r.guest.share.gallery.private.is_some());
        let id = room.guest.share.gallery.private.clone().unwrap();
        assert!(wallpaper::library_id(&id).is_some());
        let document = room.guest.doc.to_string();
        assert!(!document.contains(&name) && !document.contains("private label"));
        room.guest.share.gallery.send(
            room.guest.link.as_ref().unwrap(),
            READ,
            json!([id]),
            room.guest.grant,
        );
        room.wait(|r| r.guest.share.gallery.wallpaper.is_some());
        room.host.share.themes.revoke();
        room.wait(|r| {
            r.guest.share.gallery.wallpaper.is_none() && r.guest.share.gallery.private.is_none()
        });
        let (req, rx) = request(READ, json!([id]));
        room.host
            .share
            .themes
            .request(&room.w, Default::default(), req, json!({}), None);
        assert!(rx.recv_timeout(Duration::from_secs(1)).unwrap().is_err());
    }
    #[test]
    #[ignore = "requires the full v2.2.2 media pack"]
    fn bundled_catalog_and_chunked_preview_match_over_a_real_room() {
        let mut room = fixture::Room::connect();
        room.host.approved = true;
        room.wait(|r| r.guest.approved);
        room.guest.share.gallery.send(
            room.guest.link.as_ref().unwrap(),
            LIST,
            json!([]),
            room.guest.grant,
        );
        room.wait(|r| !r.guest.share.gallery.entries.is_empty());
        assert_eq!(room.guest.share.gallery.entries.len(), 6);
        room.guest.share.gallery.send(
            room.guest.link.as_ref().unwrap(),
            PREVIEW,
            json!(["living-forge", "clock"]),
            room.guest.grant,
        );
        room.wait(|r| r.guest.share.gallery.waiting.is_none());
        assert!(
            room.guest.share.gallery.preview.is_some(),
            "{}",
            room.guest.share.gallery.message
        );
        let mut host = Host::default();
        let (req, rx) = request(PIXELS, json!([]));
        host.request(&room.w, Default::default(), req, json!({}), None);
        let out = rx.recv().unwrap().unwrap();
        let items = out["result"]["value"].as_array().unwrap();
        assert_eq!(items.len(), 6);
        assert!(!out.to_string().contains("paths"));
        let (req, rx) = request(PIXEL, json!([items[0]["id"], "minimal_idle"]));
        host.request(&room.w, Default::default(), req, json!({}), None);
        assert!(rx.recv_timeout(Duration::from_secs(4)).unwrap().is_ok());
    }
}
