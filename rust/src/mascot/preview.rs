//! Optional private browser view. All responses are generated from whitelisted data.
use super::{
    Deck, Path, PathBuf,
    files::*,
    fs, json,
    pipeline::{self, Config},
    playback,
};
use std::{
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tiny_http::{Header, Method, Request, Response, Server};

pub(super) struct Preview {
    pub project: PathBuf,
    pub url: String,
    server: Arc<Server>,
    live: Arc<AtomicBool>,
}
impl Preview {
    pub fn start(root: &Path) -> Result<Self> {
        super::projects::record(root)?;
        let server = Arc::new(Server::http("127.0.0.1:0").map_err(err)?);
        let host = server.server_addr().to_string();
        let token = crate::control::bridge::nonce().map_err(err)?;
        // Query strings are discarded by the host when restoring browser tabs.
        let url = format!("http://{host}/?session={token}");
        let live = Arc::new(AtomicBool::new(true));
        let view = Self {
            project: root.to_owned(),
            url,
            server: server.clone(),
            live: live.clone(),
        };
        let root = root.to_owned();
        std::thread::Builder::new()
            .name("mascot-preview".into())
            .spawn(move || {
                while live.load(Ordering::Acquire)
                    && let Ok(request) = server.recv()
                {
                    if !live.load(Ordering::Acquire) {
                        break;
                    }
                    serve(request, &root, &host, &token)
                }
            })
            .map_err(err)?;
        Ok(view)
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        self.server.unblock();
    }
}

fn serve(req: Request, root: &Path, host: &str, token: &str) {
    let field = |name: &'static str| {
        req.headers()
            .iter()
            .find(|h| h.field.equiv(name))
            .map(|h| h.value.as_str())
    };
    let error = if req.method() != &Method::Get {
        Some(405)
    } else if req
        .headers()
        .iter()
        .filter(|h| h.field.equiv("Host"))
        .count()
        != 1
        || field("Host") != Some(host)
        || field("Origin").is_some_and(|v| v != format!("http://{host}"))
        || field("Sec-Fetch-Site").is_some_and(|s| !matches!(s, "none" | "same-origin"))
    {
        Some(403)
    } else {
        None
    };
    if let Some(status) = error {
        let _ = req.respond(Response::empty(status));
        return;
    }
    let route = req
        .url()
        .split_once("?session=")
        .filter(|(_, key)| *key == token)
        .map(|(route, _)| route);
    if let Some(name) = route.and_then(|r| r.strip_prefix("/previews/"))
        && let Ok((mime, file)) = export_file(root, name)
    {
        return respond(req, mime, Response::from_file(file));
    }
    let Some((mime, data)) = route.and_then(|r| payload(root, r, token).ok()) else {
        let _ = req.respond(Response::empty(404));
        return;
    };
    respond(req, mime, Response::from_data(data))
}
fn respond<R: std::io::Read>(req: Request, mime: &str, mut response: Response<R>) {
    for (name, value) in [
        ("Content-Type", mime),
        ("Cache-Control", "no-store"),
        ("Referrer-Policy", "no-referrer"),
        ("X-Content-Type-Options", "nosniff"),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        ("X-Frame-Options", "DENY"),
        (
            "Content-Security-Policy",
            "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'",
        ),
    ] {
        response.add_header(Header::from_bytes(name, value).unwrap());
    }
    let _ = req.respond(response);
}
// A preview can be much larger than an individual atlas. Stream it from the
// checked handle, and do not publish stale output from a previous rebuild.
pub(super) fn export_file(root: &Path, name: &str) -> Result<(&'static str, fs::File)> {
    use std::io::{Read, Seek};
    let (action, mime, kind) = if let Some(a) = name.strip_suffix(".webp") {
        (a, "image/webp", image::ImageFormat::WebP)
    } else {
        (
            name.strip_suffix("-sheet.png").ok_or("preview")?,
            "image/png",
            image::ImageFormat::Png,
        )
    };
    if !pipeline::valid_frame(action) {
        return Err("preview".into());
    }
    let cfg = Config::open(&root.join("character.json"))?;
    if !cfg.actions.iter().any(|a| a == action) {
        return Err("action".into());
    }
    let path = child(root, "previews")?.join(name);
    checked_file(&path)?;
    let mut file = crate::material_text::regular(&path)?;
    let meta = file.metadata().map_err(err)?;
    let report = crate::material_text::regular(&root.join("build-report.json"))?;
    if meta.len() > 1024 * MB as u64
        || meta.modified().map_err(err)?
            < report.metadata().and_then(|m| m.modified()).map_err(err)?
    {
        return Err("stale".into());
    }
    let mut header = [0; 16];
    file.read_exact(&mut header).map_err(err)?;
    if image::guess_format(&header).map_err(err)? != kind {
        return Err("format".into());
    }
    file.rewind().map_err(err)?;
    Ok((mime, file))
}
fn image_name(s: &str) -> bool {
    s.len() <= 160
        && !s.starts_with('.')
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && s.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg")
        })
}
type Payload = (&'static str, Vec<u8>);
fn img(path: &Path, max: usize) -> Result<Payload> {
    checked_file(path)?;
    let bytes = read(path, max)?;
    let mime = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        _ => return Err("image".into()),
    };
    Ok((mime, bytes))
}

fn payload(root: &Path, route: &str, token: &str) -> Result<Payload> {
    directory(root)?;
    let references = child(root, "references")?;
    let config = Config::open(&root.join("character.json")).ok();
    let frames = if let Some(c) = &config {
        c.frames.clone()
    } else {
        child(root, "frames")?
    };
    let groups = [("references", references), ("frames", frames)];
    for (group, dir) in &groups {
        if let Some(name) = route
            .strip_prefix(&format!("/{group}/"))
            .filter(|n| image_name(n))
        {
            return img(&dir.join(name), 20 * MB);
        }
    }
    let plugin = if let Some(c) = &config {
        c.plugin.clone()
    } else {
        child(root, "plugin")?
    };
    let deck = Deck::read(&plugin.join("motion.json"))
        .or_else(|_| Deck::read(&plugin.join("frames.js")))
        .ok();
    if let Some(n) = route
        .strip_prefix("/atlas/")
        .and_then(|v| v.parse::<usize>().ok())
    {
        let file = &deck
            .as_ref()
            .and_then(|d| d.sheets.get(n))
            .ok_or("atlas")?
            .file;
        return img(&plugin.join(file), 8_000_000);
    }
    let mut images = Vec::new();
    for (group, dir) in &groups {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut names = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                if !image_name(&name) || super::regular(&entry.path(), 20 * MB as u64).is_err() {
                    return None;
                }
                let t = entry
                    .metadata()
                    .ok()?
                    .modified()
                    .ok()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_nanos() as u64;
                Some((name, t))
            })
            .take(1024)
            .collect::<Vec<_>>();
        names.sort();
        for (name, t) in names {
            images.push(json!({"group":group,"name":name,"url":format!("/{group}/{name}?session={token}"),"modified":t}));
        }
    }
    if route == "/state" {
        let mut state = json!({"project":root.file_name().and_then(|s|s.to_str()),"images":images,"actions":[]});
        if let Some(d) = deck {
            state["build"] = json!(d.build_id);
            state["actions"] = json!(
                d.actions()
                    .map(|a| json!({"id":a,"label":d.labels.get(a).map_or(a,String::as_str)}))
                    .collect::<Vec<_>>()
            );
            if let Ok(report) = json_file(&root.join("build-report.json"))
                && report["build_id"] == d.build_id
                && report["placement"].is_object()
            {
                let continuity = json_file(&root.join("continuity-report.json"))
                    .ok()
                    .filter(|c| {
                        c["build_id"] == d.build_id
                            && digest(&root.join("continuity.json"))
                                .is_ok_and(|h| c["manifest_sha256"] == h)
                    });
                state["review"] =
                    json!({"sprite":d,"placement":report["placement"],"continuity":continuity});
            }
        }
        return Ok((
            "application/json; charset=utf-8",
            serde_json::to_vec(&state).map_err(err)?,
        ));
    }
    let mut page = String::from(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>CanvasTTY · Mascot workbench</title><style>body{color:#efeafa;background:#231f2b;font:15px system-ui;margin:2em}a{color:#dfc2ff;padding:.4em;display:inline-block}figure{display:inline-block;vertical-align:top;margin:.5em}img{max-height:300px;max-width:240px}figcaption{max-width:260px;overflow-wrap:anywhere}.frame{background-repeat:no-repeat}</style>",
    );
    if route == "/" {
        page.push_str("<meta http-equiv=refresh content=4>");
    }
    page.push_str("<h1>Mascot workbench</h1>");
    if let Some(d) = &deck {
        let _ = write!(
            page,
            "<p>Build {}</p><nav><a href='/?session={token}'>Drawings</a>",
            escape(&d.build_id)
        );
        let mut actions = d.actions().collect::<Vec<_>>();
        if d.clips.contains_key("idle") {
            actions.insert(0, "idle")
        }
        for (i, name) in actions.iter().enumerate() {
            let _ = write!(
                page,
                "<a href='/play/{i}?session={token}'>{}</a>",
                escape(d.labels.get(*name).map_or(*name, String::as_str))
            );
        }
        page.push_str("</nav>");
        if let Some(index) = route
            .strip_prefix("/play/")
            .and_then(|s| s.parse::<usize>().ok())
        {
            let name = actions.get(index).ok_or("action")?;
            for (suffix, label) in [(".webp", "WebP"), ("-sheet.png", "Contact sheet")] {
                let file = format!("{name}{suffix}");
                if export_file(root, &file).is_ok() {
                    let _ = write!(
                        page,
                        "<a href='/previews/{file}?session={token}'>{label}</a>"
                    );
                }
            }
            let steps = playback::review_steps(d, name);
            let duration = steps.iter().map(|s| s.3).sum::<f64>();
            let _ = write!(
                page,
                "<h2>{} · {duration:.3} s</h2><style>@keyframes play{{",
                escape(name)
            );
            let mut time = 0.;
            for (_, _, id, delay) in &steps {
                let _ = write!(
                    page,
                    "{:.7}%{{{}}}",
                    100. * time / duration,
                    style(d, *id, token, 420.)
                );
                time += delay;
            }
            let _ = write!(
                page,
                "}}</style><div class=frame style='{}animation:play {duration}s steps(1,end) infinite'></div>",
                style(d, steps[0].2, token, 420.)
            );
            let _ = write!(page, "<h2>Steps</h2>");
            for (i, (clip, step, id, t)) in steps.iter().enumerate() {
                let _ = write!(
                    page,
                    "<a href='/inspect/{index}/{i}?session={token}'>{} [{step}] · {} · {t:.3}s</a>",
                    escape(clip),
                    escape(d.frame_names.get(*id).map_or("—", String::as_str))
                );
            }
        } else if let Some((index, i)) = route
            .strip_prefix("/inspect/")
            .and_then(|s| s.split_once('/'))
        {
            let index = index.parse::<usize>().map_err(err)?;
            let i = i.parse::<usize>().map_err(err)?;
            let steps = playback::review_steps(d, actions.get(index).ok_or("action")?);
            let (clip, step, id, t) = *steps.get(i).ok_or("step")?;
            let _ = write!(page, "<h2>{} [{step}] · {t:.3} s</h2>", escape(clip));
            for (label, j) in [
                ("Previous", (i + steps.len() - 1) % steps.len()),
                ("Current", i),
                ("Next", (i + 1) % steps.len()),
            ] {
                let idx = steps[j].2;
                let _ = write!(
                    page,
                    "<figure><a href='/inspect/{index}/{j}?session={token}'>{label}</a><div class=frame style='{}'></div><figcaption>{}</figcaption></figure>",
                    style(d, idx, token, 320.),
                    escape(d.frame_names.get(idx).map_or("—", String::as_str))
                );
            }
            if let Some(n) = d.frame_names.get(id)
                && let Some(c) = config
                && let Some(file) = pipeline::frame_file(&c.frames, n)?
                && let Some(name) = file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|n| image_name(n))
            {
                let _ = write!(
                    page,
                    "<figure><a href='/frames/{name}?session={token}'><img src='/frames/{name}?session={token}' alt='Source'></a><figcaption>Source · {name}</figcaption></figure>"
                );
            }
        } else if route != "/" {
            return Err("unknown".into());
        }
    } else if route != "/" {
        return Err("unknown".into());
    }
    if route == "/" {
        for group in ["references", "frames"] {
            let _ = write!(page, "<h2>{group}</h2>");
            for image in images.iter().filter(|v| v["group"] == group) {
                let name = image["name"].as_str().unwrap_or_default();
                let url = image["url"].as_str().unwrap_or_default();
                let _ = write!(
                    page,
                    "<figure><a href='{url}'><img loading=lazy src='{url}' alt='{name}'></a><figcaption>{name}</figcaption></figure>"
                );
            }
        }
    }
    Ok(("text/html; charset=utf-8", page.into_bytes()))
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn style(d: &Deck, id: usize, token: &str, max: f64) -> String {
    let sheet = id / d.per_sheet;
    let local = id % d.per_sheet;
    let [cw, ch] = d.cell.map(|v| v as f64);
    let scale = (max / ch).min((max * 0.88) / cw);
    let (w, h) = (cw * scale, ch * scale);
    format!(
        "width:{w}px;height:{h}px;background-image:url(\"/atlas/{sheet}?session={token}\");background-size:{}px {}px;background-position:-{}px -{}px;",
        w * d.cols as f64,
        h * d.sheets[sheet].rows as f64,
        w * (local % d.cols) as f64,
        h * (local / d.cols) as f64
    )
}
