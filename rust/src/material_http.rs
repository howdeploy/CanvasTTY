//! WebKitGTK hands media to GStreamer, which needs a seekable HTTP source.
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, Mutex, Weak},
};
use tiny_http::{Header, Method, Request, Response, Server};

struct Media {
    file: Mutex<File>,
    mime: &'static str,
    size: u64,
}
type Files = Arc<Mutex<HashMap<String, Weak<Media>>>>;
struct PlayerServer {
    http: Arc<Server>,
    files: Files,
}
impl Drop for PlayerServer {
    fn drop(&mut self) {
        self.http.unblock()
    }
}
pub(super) struct Lease {
    key: String,
    server: Arc<PlayerServer>,
    _media: Arc<Media>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.server.files.lock().unwrap().remove(&self.key);
    }
}
impl Lease {
    pub(super) fn new(file: File, mime: &'static str, size: u64) -> Result<Self, String> {
        if size == 0 {
            return Err("Empty media file".into());
        }
        let key = crate::control::bridge::nonce().map_err(|e| e.to_string())?;
        static ACTIVE: Mutex<Weak<PlayerServer>> = Mutex::new(Weak::new());
        let mut active = ACTIVE.lock().unwrap();
        let server = if let Some(server) = active.upgrade() {
            server
        } else {
            let http = Arc::new(Server::http("127.0.0.1:0").map_err(|e| e.to_string())?);
            let files: Files = Arc::default();
            let shared = Arc::new(PlayerServer {
                http: http.clone(),
                files: files.clone(),
            });
            let host = http.server_addr().to_string();
            std::thread::Builder::new()
                .name("media".into())
                .spawn(move || {
                    while let Ok(request) = http.recv() {
                        let _ = respond(request, &files, &host);
                    }
                })
                .map_err(|e| e.to_string())?;
            *active = Arc::downgrade(&shared);
            shared
        };
        let media = Arc::new(Media {
            file: Mutex::new(file),
            mime,
            size,
        });
        server
            .files
            .lock()
            .unwrap()
            .insert(key.clone(), Arc::downgrade(&media));
        Ok(Self {
            key,
            server,
            _media: media,
        })
    }
    pub(super) fn url(&self) -> String {
        format!("http://{}/{}/", self.server.http.server_addr(), self.key)
    }
}

fn header(name: &'static str, value: &str) -> Header {
    Header::from_bytes(name, value).unwrap()
}
fn respond(request: Request, files: &Files, host: &str) -> io::Result<()> {
    let field = |key: &'static str| {
        request
            .headers()
            .iter()
            .find(|h| h.field.equiv(key))
            .map(|h| h.value.as_str())
    };
    if !matches!(request.method(), Method::Get | Method::Head)
        || field("Host") != Some(host)
        || field("Origin").is_some_and(|v| v != format!("http://{host}"))
        || field("Sec-Fetch-Site").is_some_and(|v| !matches!(v, "same-origin" | "none"))
    {
        return request.respond(Response::empty(403));
    }
    let Some((key, path)) = request
        .url()
        .strip_prefix('/')
        .and_then(|v| v.split_once('/'))
    else {
        return request.respond(Response::empty(404));
    };
    let Some(media) = files.lock().unwrap().get(key).and_then(Weak::upgrade) else {
        return request.respond(Response::empty(404));
    };
    if path.is_empty() {
        return request.respond(
            Response::from_string(super::page(media.mime))
                .with_header(header("Content-Type", "text/html; charset=utf-8"))
                .with_header(header("Cache-Control", "no-store"))
                .with_header(header("Referrer-Policy", "no-referrer"))
                .with_header(header("Content-Security-Policy", super::POLICY)),
        );
    }
    if path != "content" {
        return request.respond(Response::empty(404));
    }
    let size = media.size;
    let (from, to, status) = if let Some(bytes) = field("Range") {
        let Some((a, b)) = super::range(bytes, size) else {
            return request.respond(
                Response::empty(416)
                    .with_header(header("Content-Range", &format!("bytes */{size}"))),
            );
        };
        (a, b, 206)
    } else {
        (0, size - 1, 200)
    };
    let len = to - from + 1;
    let mut file = media.file.lock().unwrap();
    file.seek(SeekFrom::Start(from))?;
    let mut response = Response::empty(status)
        .with_header(header("Content-Type", media.mime))
        .with_header(header("Accept-Ranges", "bytes"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Cross-Origin-Resource-Policy", "same-origin"))
        .with_data((&mut *file).take(len), usize::try_from(len).ok());
    if status == 206 {
        response.add_header(header(
            "Content-Range",
            &format!("bytes {from}-{to}/{size}"),
        ))
    }
    #[cfg(feature = "visual-tests")]
    let head = request.method() == &Method::Head;
    let result = request.respond(response);
    #[cfg(feature = "visual-tests")]
    if !head && result.is_ok() {
        super::MEDIA_BYTES.fetch_add(len as usize, std::sync::atomic::Ordering::Relaxed);
    }
    result
}

#[test]
fn serves_only_live_handles_under_the_right_origin() {
    use std::io::Write;
    let make = || {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"0123456789").unwrap();
        Lease::new(file, "audio/ogg", 10).unwrap()
    };
    let first = make();
    let second = make();
    let path = first.url() + "content";
    let mut r = ureq::get(&path)
        .header("Range", "bytes=2-6")
        .call()
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(r.headers()["Content-Range"], "bytes 2-6/10");
    assert_eq!(r.body_mut().read_to_vec().unwrap(), b"23456");
    assert!(
        ureq::get(&path)
            .header("Origin", "https://site.invalid")
            .call()
            .is_err()
    );
    assert!(ureq::get(&(first.url() + "other")).call().is_err());
    drop(first);
    assert!(ureq::get(&path).call().is_err());
    let mut r = ureq::get(&second.url()).call().unwrap();
    assert!(r.body_mut().read_to_string().unwrap().contains("<audio"));
}
