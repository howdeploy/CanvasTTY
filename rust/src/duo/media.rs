//! Material/FileAccess preview over authenticated Duo ranges. The native player gets only
//! an anonymous completed file. No URL or markup from a peer is loaded by a WebView.
use super::*;
use crate::files::shared::DENIED;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{fs::File, io::Write};
const LIMIT: u64 = 32 * 1024 * 1024;
const RANGE: u64 = 128000;
const TYPES: &[&str] = &[
    "video/mp4",
    "video/quicktime",
    "video/ogg",
    "video/webm",
    "audio/aac",
    "audio/flac",
    "audio/mp4",
    "audio/mpeg",
    "audio/ogg",
    "audio/wav",
    "audio/webm",
];
#[derive(PartialEq)]
struct Source {
    url: String,
    mime: &'static str,
    size: u64,
    revision: u64,
}
impl Source {
    fn new(url: &str, mime: &Value, size: &Value, revision: u64) -> Option<Self> {
        if url.len() > 4096 || url.chars().any(char::is_control) {
            return None;
        }
        let parsed = url::Url::parse(url).ok()?;
        if !matches!(
            parsed.scheme(),
            "canvastty-material" | "canvastty-preview" | "canvastty-media"
        ) || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.port().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !parsed.host_str().is_some_and(|id| {
                !id.is_empty()
                    && id.len() <= 160
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            })
        {
            return None;
        }
        let mime = TYPES.iter().copied().find(|s| mime == *s)?;
        let size = size.as_u64().filter(|n| *n > 0 && *n <= LIMIT)?;
        Some(Self {
            url: url.to_owned(),
            mime,
            size,
            revision,
        })
    }
    fn material(row: &Value) -> Option<Self> {
        let id = row["id"].as_str()?;
        let mut source = Self::new(
            &format!("canvastty-material://{id}/live"),
            &row["mimeType"],
            &row["byteSize"],
            row["liveRevision"].as_u64().unwrap_or(0),
        )?;
        if let Some(revision) = row["liveRevision"].as_u64() {
            source.url.push_str(&format!("?r={revision}"));
        }
        Some(source)
    }
    fn file(row: &Value, root: &str, path: &str) -> Option<Self> {
        let url = row["url"].as_str()?;
        let parsed = url::Url::parse(url).ok()?;
        if parsed.scheme() != "canvastty-preview"
            || parsed.host_str() != Some(root)
            || parsed.path().len() < 2
            || percent_encoding::percent_decode_str(parsed.path().strip_prefix('/')?)
                .decode_utf8()
                .ok()?
                .as_ref()
                != path
            || crate::material::mime(std::path::Path::new(path)) != row["mediaType"].as_str()?
        {
            return None;
        }
        Self::new(url, &row["mediaType"], &row["size"], 0)
    }
}

#[derive(Default)]
pub(super) struct Player {
    source: Option<Source>,
    file: Option<File>,
    position: u64,
    waiting: Option<(u64, Instant)>,
    next: Option<Instant>,
    failed: bool,
    target: Option<Rect>,
    web: Option<crate::embedded::WebView>,
}
impl Player {
    pub(super) fn plugin(
        &mut self,
        row: &Value,
        plugin: &str,
        library: &str,
    ) -> Result<(), String> {
        let url = row["streamUrl"].as_str().ok_or(DENIED)?;
        let parsed = url::Url::parse(url).map_err(|_| DENIED)?;
        let path = row["relativePath"]
            .as_str()
            .filter(|s| crate::plugins::duo_plugin::data::relative(s))
            .ok_or(DENIED)?;
        let (id, relative) = parsed
            .path()
            .strip_prefix('/')
            .and_then(|s| s.split_once('/'))
            .ok_or(DENIED)?;
        if parsed.scheme() != "canvastty-media"
            || parsed.host_str() != Some(plugin)
            || id != library
            || percent_encoding::percent_decode_str(relative)
                .decode_utf8()
                .map_err(|_| DENIED)?
                != path
            || !row["mimeType"]
                .as_str()
                .is_some_and(|s| s.starts_with("audio/"))
        {
            return Err(DENIED.into());
        }
        let source = Source::new(url, &row["mimeType"], &row["size"], 0).ok_or(DENIED)?;
        *self = Self {
            source: Some(source),
            ..Default::default()
        };
        Ok(())
    }
    pub(super) fn material(&mut self, row: &Value) -> Result<(), String> {
        let source = Source::material(row).ok_or(DENIED)?;
        *self = Self {
            source: Some(source),
            ..Default::default()
        };
        Ok(())
    }
    pub(super) fn file(&mut self, row: &Value, root: &str, path: &str) -> Result<(), String> {
        let source = Source::file(row, root, path).ok_or(DENIED)?;
        *self = Self {
            source: Some(source),
            ..Default::default()
        };
        Ok(())
    }
    pub(super) fn matches(&self, row: &Value) -> bool {
        self.source.is_some() && self.source == Source::material(row)
    }
    fn cancel(&mut self, failed: bool) {
        *self = Self {
            source: self.source.take(),
            failed,
            ..Default::default()
        };
    }
    fn start(&mut self) {
        self.cancel(false);
        self.file = tempfile::tempfile().ok();
        self.failed = self.file.is_none();
    }
    pub(super) fn show(&mut self, ui: &mut Ui, l: usize) {
        let Some(s) = &self.source else {
            return;
        };
        let (size, mime) = (s.size, s.mime);
        if self.file.is_none() {
            ui.weak(format!(
                "{mime} · {:.1} {}",
                size as f64 / (1024. * 1024.),
                ["МБ", "MB"][l]
            ));
            if self.failed {
                ui.weak(["Не удалось открыть медиафайл", "Media preview unavailable"][l]);
            }
            if ui
                .button(["Загрузить для просмотра", "Load preview"][l])
                .clicked()
            {
                self.start()
            }
            return;
        }
        if self.position < size {
            ui.add(ProgressBar::new(self.position as f32 / size as f32).show_percentage());
            if ui.button(["Отмена", "Cancel"][l]).clicked() {
                self.cancel(false);
            }
        } else {
            if ui.button(["Закрыть плеер", "Close player"][l]).clicked() {
                self.cancel(false);
                return;
            }
            let height = if mime.starts_with("audio/") {
                72.
            } else {
                (ui.available_width() * 0.54).clamp(100., 258.)
            };
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            if ui.clip_rect().expand(1.).contains_rect(rect) && rect.is_positive() {
                self.target = Some(rect)
            } else if ui.is_rect_visible(rect) {
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    ["Прокрутите до плеера", "Scroll to the player"][l],
                    fonts::strong(14.),
                    Color32::GRAY,
                );
            }
        }
    }
    fn request(&mut self, link: &Link, ctx: &Context) -> Result<(), ()> {
        if let Some((_, at)) = self.waiting {
            if at.elapsed() > Duration::from_secs(8) {
                return Err(());
            }
            ctx.request_repaint_after(Duration::from_secs(1));
            return Ok(());
        }
        if let Some(next) = self.next
            && next > Instant::now()
        {
            ctx.request_repaint_after(next.saturating_duration_since(Instant::now()));
            return Ok(());
        }
        let s = self.source.as_ref().ok_or(())?;
        if self.file.is_none() || self.position >= s.size {
            return Err(());
        }
        let ticket = u64::from_le_bytes(crate::pairing::random::<8>().map_err(|_| ())?);
        let last = (self.position + RANGE).min(s.size) - 1;
        link.send(json!({"action":"resource","channel":"protocol","args":[s.url,format!("bytes={}-{last}",self.position)],"_player":ticket})).map_err(|_|())?;
        self.waiting = Some((ticket, Instant::now()));
        ctx.request_repaint_after(Duration::from_secs(1));
        Ok(())
    }
    pub(super) fn reply(&mut self, ticket: u64, value: &Value) {
        if self.waiting.map(|p| p.0) != Some(ticket) {
            return;
        }
        self.waiting = None;
        if self.append(value).is_none() {
            self.cancel(true)
        }
        self.next = Some(Instant::now() + Duration::from_millis(55))
    }
    fn append(&mut self, value: &Value) -> Option<()> {
        let source = self.source.as_ref()?;
        let n = (source.size - self.position).min(RANGE);
        if n == 0 || value["status"] != 206 {
            return None;
        }
        let headers = &value["headers"];
        let expected = format!(
            "bytes {}-{}/{}",
            self.position,
            self.position + n - 1,
            source.size
        );
        if headers["content-range"] != expected
            || headers["content-type"] != source.mime
            || headers
                .get("content-length")
                .is_some_and(|h| h.as_str().and_then(|s| s.parse::<u64>().ok()) != Some(n))
        {
            return None;
        }
        let raw = value["body"]
            .as_str()
            .filter(|s| s.len() == n.div_ceil(3) as usize * 4)?;
        let bytes = STANDARD.decode(raw).ok()?;
        if bytes.len() as u64 != n {
            return None;
        }
        let file = self.file.as_mut()?;
        file.write_all(&bytes).ok()?;
        self.position += n;
        if self.position == source.size {
            file.flush().ok()?;
        }
        Some(())
    }
    fn display(&mut self, ctx: &Context, frame: &eframe::Frame, link: &Link) -> Result<(), ()> {
        let target = self.target.take();
        let Some(file) = &self.file else {
            return Ok(());
        };
        let s = self.source.as_ref().ok_or(())?;
        if self.position < s.size {
            return self.request(link, ctx);
        }
        let Some(area) = target else {
            self.web = None;
            return Ok(());
        };
        if self.web.is_none() {
            let file = file.try_clone().map_err(|_| ())?;
            self.web =
                Some(crate::material_media::open(frame, file, s.mime, s.size).map_err(|_| ())?);
        }
        crate::material_media::display(self.web.as_ref().ok_or(())?, ctx, area).map_err(|_| ())
    }
}

impl Duo {
    pub(crate) fn media(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let live = self.open && self.shared() && self.connected && !self.share.terminals_only;
        if live && let Err(e) = self.share.folders.guest.poll_image(ctx, frame) {
            self.message = e;
        }
        for player in [
            &mut self.share.folders.guest.player,
            &mut self.share.data.player,
        ] {
            if !live {
                if player.file.is_some() {
                    player.cancel(false)
                }
                continue;
            }
            if let Some(link) = self.link.as_ref()
                && player.display(ctx, frame, link).is_err()
            {
                player.cancel(true)
            }
        }
    }
}

#[cfg(test)]
pub(super) fn assert_plugin_transfer(room: &mut fixture::Room, expected: &[u8]) {
    use std::io::{Read, Seek};
    let guest = &mut room.guest;
    let player = &mut guest.share.data.player;
    player.start();
    player
        .request(guest.link.as_ref().unwrap(), &room.ctx)
        .unwrap();
    room.wait(|r| r.guest.share.data.player.waiting.is_none());
    let player = &mut room.guest.share.data.player;
    assert!(!player.failed && player.web.is_none());
    let file = player.file.as_mut().unwrap();
    file.rewind().unwrap();
    let mut actual = Vec::new();
    file.read_to_end(&mut actual).unwrap();
    assert_eq!(actual, expected);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek};
    #[test]
    fn selected_file_preview_fetches_only_ordered_ranges_and_discards_a_stale_reply() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap();
        let body = vec![0x23; 170_001];
        std::fs::write(dir.join("sample.wav"), &body).unwrap();
        let source = json!({"kind":"media","mediaType":"audio/wav","size":body.len(),"url":"canvastty-preview://root/sample.wav"});
        let mut player = Player::default();
        let (link, rx) = Link::recorder();
        let ctx = Context::default();
        player.file(&source, "root", "sample.wav").unwrap();
        assert!(player.request(&link, &ctx).is_err());
        assert!(player.file(&source, "other", "sample.wav").is_err());
        assert!(player.file(&source, "root", "other.wav").is_err());
        player.start();
        for expected in ["bytes=0-127999", "bytes=128000-170000"] {
            player.next = None;
            player.request(&link, &ctx).unwrap();
            let command = rx.try_recv().unwrap();
            let id = command["_player"].as_u64().unwrap();
            assert_eq!(command["channel"], "protocol");
            assert_eq!(command["args"][1], expected);
            let part = resources::protocol(&dir, "sample.wav", &command["args"][1], None).unwrap();
            let start = player.position;
            player.reply(id.wrapping_add(1), &part);
            assert_eq!(start, player.position);
            player.reply(id, &part);
            assert!(!player.failed);
        }
        assert_eq!(player.position, body.len() as u64);
        let mut preview = vec![];
        let file = player.file.as_mut().unwrap();
        file.rewind().unwrap();
        file.read_to_end(&mut preview).unwrap();
        assert_eq!(preview, body);
        player.cancel(false);
        assert!(player.web.is_none() && player.file.is_none() && player.waiting.is_none());
    }
    #[test]
    fn wrong_size_content_type_or_range_never_reaches_the_player() {
        let mut player = Player::default();
        for url in [
            "https://example.invalid/",
            "file:///tmp/demo",
            "canvastty-preview://other/file",
            "canvastty-preview://root/file?x=1",
        ] {
            let bad = json!({"url":url,"mediaType":"video/webm","size":1});
            assert!(player.file(&bad, "root", "file.webm").is_err());
        }
        for (mime, size) in [
            ("text/html", 1),
            ("video/mp4", 0),
            ("video/webm", LIMIT + 1),
        ] {
            let bad = json!({"id":"sample","mimeType":mime,"byteSize":size});
            assert!(player.material(&bad).is_err());
        }
        let good = json!({"id":"sample","mimeType":"video/webm","byteSize":3,"liveRevision":11});
        player.material(&good).unwrap();
        let mut changed = good.clone();
        changed["liveRevision"] = json!(12);
        assert!(!player.matches(&changed));
        for (name, value) in [
            ("content-range", "bytes 1-2/3"),
            ("content-type", "text/html"),
            ("content-length", "5"),
        ] {
            let mut packet = json!({"status":206,"headers":{"content-type":"video/webm","content-range":"bytes 0-2/3","content-length":"3"},"body":"YWJj"});
            packet["headers"][name] = json!(value);
            player.start();
            player.waiting = Some((3, Instant::now()));
            player.reply(3, &packet);
            assert!(player.failed && player.file.is_none() && player.web.is_none());
        }
    }
    #[test]
    fn changed_or_removed_material_drops_the_guests_open_file() {
        let mut doc = json!({"settings":{},"materials":{"materials":[{"id":"movie","name":"demo.webm","kind":"video","mimeType":"video/webm","byteSize":64,"liveRevision":3,
            "position":{"x":10,"y":10},"size":{"width":450,"height":250}}]}});
        let mut state = resources::Exports::default();
        state.receive(&doc);
        let mut guest = folders::Guest::default();
        let (link, rx) = Link::recorder();
        guest.open_resource(&link, &state.guest[0]).unwrap();
        assert!(rx.try_recv().is_err());
        guest.player.start();
        guest.retain_preview(&state.guest);
        assert!(guest.player.file.is_some());
        doc["materials"]["materials"][0]["liveRevision"] = json!(5);
        state.receive(&doc);
        guest.retain_preview(&state.guest);
        assert!(guest.player.file.is_none());
    }
}

#[test]
fn loopback_material_preview_cancels_on_host_revocation() {
    let mut room = fixture::Room::connect();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().canonicalize().unwrap().join("fixture.webm");
    std::fs::write(&file, vec![0xab; RANGE as usize + 12]).unwrap();
    room.material(&file);
    room.host.approved = true;
    room.wait(|r| {
        r.guest
            .share
            .resources
            .guest
            .first()
            .is_some_and(|m| m["kind"] == "media")
    });
    let guest = &mut room.guest;
    let link = guest.link.as_ref().unwrap();
    let files = &mut guest.share.folders.guest;
    files
        .open_resource(link, &guest.share.resources.guest[0])
        .unwrap();
    assert!(files.player.file.is_none());
    files.player.start();
    files.player.request(link, &room.ctx).unwrap();
    room.wait(|r| r.guest.share.folders.guest.player.position == RANGE);
    room.host.share.folders = Default::default();
    room.wait(|r| r.guest.share.folders.guest.player.file.is_none());
    assert!(room.guest.share.resources.guest.is_empty());
}
