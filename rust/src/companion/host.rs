use super::*;
use std::{
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use tiny_http::{Header, Method, Request, Response, Server};

fn serve(req: Request, status: u16, kind: &str, bytes: &'static [u8], gzip: bool) {
    let mut response = Response::from_data(bytes)
        .with_status_code(status)
        .with_chunked_threshold(bytes.len() + 1);
    for (name, value) in [
        ("Content-Type", kind),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        (
            "Content-Security-Policy",
            "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    ] {
        response.add_header(Header::from_bytes(name, value).unwrap())
    }
    if gzip {
        response.add_header(Header::from_bytes("Content-Encoding", "gzip").unwrap());
    }
    let _ = req.respond(response);
}

struct Call {
    ip: IpAddr,
    path: String,
    body: Value,
    deadline: Instant,
    response: mpsc::SyncSender<crate::pairing::Result<Value>>,
}

fn route(mut req: Request, origin: &str, tx: &mpsc::SyncSender<Call>, ctx: &Context) {
    use devices::header;
    let host = origin.split_once("://").unwrap().1;
    let from = req
        .remote_addr()
        .map(SocketAddr::ip)
        .filter(IpAddr::is_loopback);
    let Some(ip) = from.filter(|_| {
        header(&req, "Host") == Some(host) && header(&req, "Origin").is_none_or(|v| v == origin)
    }) else {
        return serve(req, 403, "text/plain", b"Invalid origin", false);
    };
    if req.method() == &Method::Get {
        match req.url() {
            "/mobile" | "/mobile/" | "/mobile/index.html" => {
                return serve(
                    req,
                    200,
                    "text/html; charset=utf-8",
                    include_bytes!("../../assets/mobile/index.html"),
                    false,
                );
            }
            "/mobile/style.css" => {
                return serve(
                    req,
                    200,
                    "text/css",
                    include_bytes!("../../assets/mobile/style.css"),
                    false,
                );
            }
            "/mobile/app.js" => {
                return serve(
                    req,
                    200,
                    "text/javascript",
                    include_bytes!("../../assets/mobile/app.js.gz"),
                    true,
                );
            }
            "/mobile/app_bg.wasm" => {
                return serve(
                    req,
                    200,
                    "application/wasm",
                    include_bytes!("../../assets/mobile/app_bg.wasm.gz"),
                    true,
                );
            }
            "/g2/discover" => (),
            _ => return serve(req, 404, "text/plain", b"Not found", false),
        }
    } else if req.method() != &Method::Post
        || header(&req, "Origin") != Some(origin)
        || !matches!(req.url(), "/g2/pair-start" | "/g2/pair-finish" | "/g2/link")
    {
        return serve(req, 403, "text/plain", b"Forbidden", false);
    }
    let path = req.url().to_owned();
    let result = devices::request_json(&mut req, &path, false).and_then(|body| {
        let (response, receive) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(10);
        tx.try_send(Call {
            ip,
            path,
            body,
            response,
            deadline,
        })
        .map_err(|_| DENIED)?;
        ctx.request_repaint();
        receive
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| DENIED)?
    });
    devices::respond_json(req, result.map(|value| (200, value)), false)
}

pub(super) struct Host {
    pub state: device_protocol::State,
    pub origin: String,
    inbox: mpsc::Receiver<Call>,
    stop: Arc<AtomicBool>,
    worker: thread::JoinHandle<()>,
}
impl Host {
    pub fn start(ctx: &Context, origin: &str, addr: SocketAddr) -> Result<Self, String> {
        if !valid_origin(origin) || !addr.ip().is_loopback() {
            return Err("Нужен адрес USB или точный HTTPS-адрес Tailscale".into());
        }
        let server = Server::http(addr).map_err(|e| e.to_string())?;
        let origin = if origin == LOCAL {
            format!(
                "http://{}",
                server.server_addr().to_ip().ok_or("Нет адреса")?
            )
        } else {
            origin.to_string()
        };
        let state = device_protocol::State::new(origin.clone(), false)?;
        let (tx, inbox) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let shutdown = stop.clone();
        let endpoint = origin.clone();
        let ctx = ctx.clone();
        let worker = thread::Builder::new()
            .name("CanvasTTY mobile".into())
            .spawn(move || {
                while !shutdown.load(Ordering::Acquire) {
                    match server.recv_timeout(Duration::from_millis(150)) {
                        Ok(Some(req)) => route(req, &endpoint, &tx, &ctx),
                        Ok(None) => (),
                        Err(_) => break,
                    }
                }
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            origin,
            state,
            stop,
            inbox,
            worker,
        })
    }
    pub fn ended(&self) -> bool {
        self.state.expired()
            || (self.state.name().is_none()
                && Instant::now() >= self.state.pairing.until
                && !self.state.binding())
            || self.worker.is_finished()
    }
    pub fn poll(
        &mut self,
        ctx: &Context,
        w: &mut Workspace,
        scan: &[String],
        grants: &mut Grants,
    ) -> bool {
        let mut changed = false;
        if let Ok(call) = self.inbox.try_recv()
            && call.deadline > Instant::now()
        {
            let mut dispatch = |b: &Value| grants.dispatch(b, w, ctx, scan, &mut changed);
            let answer = self
                .state
                .route_with(call.ip, &call.path, call.body, Some(&mut dispatch));
            let _ = call.response.send(answer);
        }
        changed
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.state.revoke();
    }
}
