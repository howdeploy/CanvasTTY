use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use eframe::egui::Context;
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

#[path = "lan.rs"]
pub(super) mod lan;
const MAGIC: &str = "canvastty-rust://duo/1/";
const MAX: usize = 60_000;
pub enum Event {
    #[cfg(feature = "duo-p2p")]
    Invitation(String),
    Joined,
    Message(Value),
    Request(lan::Request),
    Upload(u64, Result<Value, String>),
    Ended(String),
}
pub struct Link {
    pub incoming: Receiver<Event>,
    tx: SyncSender<Value>,
    stop: Arc<AtomicBool>,
    pub lan: bool,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}
fn allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_private(),
        IpAddr::V6(v) => v.is_loopback() || v.is_unique_local(),
    }
}
fn parse(s: &str) -> Result<(SocketAddr, [u8; 32]), String> {
    let err = "Неверное приглашение Rust Duo";
    let (addr, key) = s
        .trim()
        .strip_prefix(MAGIC)
        .and_then(|v| v.split_once('#'))
        .ok_or(err)?;
    let addr: SocketAddr = addr.parse().map_err(|_| err)?;
    if !allowed(addr.ip()) || addr.port() < 1024 || key.len() != 43 {
        return Err(err.into());
    }
    let key = URL_SAFE_NO_PAD
        .decode(key)
        .map_err(|_| err)?
        .try_into()
        .map_err(|_| err)?;
    Ok((addr, key))
}
fn write(stream: &mut TcpStream, frame: &[u8]) -> io::Result<()> {
    stream.write_all(&(frame.len() as u16).to_be_bytes())?;
    stream.write_all(frame)
}
fn read<'a>(stream: &mut TcpStream, buf: &'a mut [u8]) -> io::Result<&'a [u8]> {
    let mut len = [0; 2];
    stream.read_exact(&mut len)?;
    let n = u16::from_be_bytes(len) as usize;
    if n == 0 || n > buf.len() {
        return Err(io::Error::other("Некорректный размер сообщения"));
    }
    stream.read_exact(&mut buf[..n])?;
    Ok(&buf[..n])
}
fn protocol_error(_: snow::Error) -> io::Error {
    io::Error::other("Не удалось подтвердить приглашение Duo")
}
fn handshake(
    stream: &mut TcpStream,
    key: &[u8; 32],
    host: bool,
) -> io::Result<snow::TransportState> {
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;
    stream.set_nodelay(true)?;
    let builder = snow::Builder::new(
        "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s"
            .parse()
            .map_err(protocol_error)?,
    )
    .psk(0, key)
    .map_err(protocol_error)?
    .prologue(MAGIC.as_bytes())
    .map_err(protocol_error)?;
    let mut state = if host {
        builder.build_responder()
    } else {
        builder.build_initiator()
    }
    .map_err(protocol_error)?;
    let mut buf = [0; 512];
    for send in [!host, host] {
        if send {
            let size = state.write_message(&[], &mut buf).map_err(protocol_error)?;
            write(stream, &buf[..size])?
        } else {
            state
                .read_message(read(stream, &mut buf)?, &mut [])
                .map_err(protocol_error)?;
        }
    }
    state.into_transport_mode().map_err(protocol_error)
}
impl Link {
    #[cfg(test)]
    pub(in crate::duo) fn recorder() -> (Self, Receiver<Value>) {
        let (tx, rx) = mpsc::sync_channel(32);
        let (_, incoming) = mpsc::sync_channel(1);
        (
            Self {
                tx,
                incoming,
                stop: Arc::new(AtomicBool::new(false)),
                lan: true,
            },
            rx,
        )
    }
    pub(super) fn file_queue(&self) -> SyncSender<Value> {
        self.tx.clone()
    }
    pub fn send(&self, v: Value) -> Result<(), String> {
        if serde_json::to_vec(&v).map_or(true, |b| b.len() > MAX) {
            return Err("Пакет Duo превышает лимит".into());
        }
        self.tx
            .try_send(v)
            .map_err(|_| "Нет связи или очередь Duo заполнена".to_owned())
    }
    pub fn host(ctx: &Context, ip: IpAddr) -> Result<(Self, String), String> {
        if !allowed(ip) {
            return Err("Укажите локальный IP своего устройства".into());
        }
        let listener = TcpListener::bind((ip, 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| e.to_string())?;
        let invitation = format!(
            "{MAGIC}{}#{}",
            listener.local_addr().map_err(|e| e.to_string())?,
            URL_SAFE_NO_PAD.encode(key)
        );
        let link = Self::start(ctx, move |stop| {
            let until = Instant::now() + Duration::from_secs(600);
            while !stop.load(Ordering::Acquire) && Instant::now() < until {
                match listener.accept() {
                    Ok((mut stream, peer)) if allowed(peer.ip()) => {
                        // macOS inherits the listener's nonblocking flag. Reads need the configured timeout.
                        stream.set_nonblocking(false)?;
                        if let Ok(transport) = handshake(&mut stream, &key, true) {
                            return Ok((stream, transport));
                        }
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(80))
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(io::Error::other("Срок приглашения истёк"))
        });
        Ok((link, invitation))
    }
    pub fn join(ctx: &Context, invitation: &str) -> Result<Self, String> {
        let (addr, key) = parse(invitation)?;
        Ok(Self::start(ctx, move |_| {
            let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
            let transport = handshake(&mut stream, &key, false)?;
            Ok((stream, transport))
        }))
    }
    fn start(
        ctx: &Context,
        connect: impl FnOnce(&AtomicBool) -> io::Result<(TcpStream, snow::TransportState)>
        + Send
        + 'static,
    ) -> Self {
        Self::run(ctx, false, move |stopped, rx, event| {
            let (mut stream, mut transport) = connect(stopped)?;
            if stopped.load(Ordering::Acquire) {
                return Ok(());
            }
            event(Event::Joined)?;
            let mut wire = vec![0; MAX + 16];
            let mut plain = vec![0; MAX];
            let mut last_send = Instant::now();
            let mut last_seen = last_send;
            stream.set_read_timeout(Some(Duration::from_millis(40)))?;
            while !stopped.load(Ordering::Acquire) {
                let msg = match rx.try_recv() {
                    Ok(v) => Some(serde_json::to_vec(&v)?),
                    Err(mpsc::TryRecvError::Disconnected) => break,
                    Err(_) if last_send.elapsed() > Duration::from_secs(3) => Some(vec![]),
                    _ => None,
                };
                if let Some(bytes) = msg {
                    let n = transport
                        .write_message(&bytes, &mut wire)
                        .map_err(protocol_error)?;
                    write(&mut stream, &wire[..n])?;
                    last_send = Instant::now()
                }
                if last_seen.elapsed() > Duration::from_secs(15) {
                    return Err(io::Error::other("Duo не отвечает"));
                }
                match stream.peek(&mut wire[..1]) {
                    Ok(0) => break,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e),
                    Ok(_) => {}
                }
                stream.set_read_timeout(Some(Duration::from_secs(3)))?;
                let n = transport
                    .read_message(read(&mut stream, &mut wire)?, &mut plain)
                    .map_err(protocol_error)?;
                stream.set_read_timeout(Some(Duration::from_millis(40)))?;
                last_seen = Instant::now();
                if n > 0 {
                    event(Event::Message(serde_json::from_slice(&plain[..n])?))?
                }
            }
            Ok(())
        })
    }
    fn run(
        ctx: &Context,
        lan: bool,
        work: impl FnOnce(
            &AtomicBool,
            Receiver<Value>,
            &dyn Fn(Event) -> io::Result<()>,
        ) -> io::Result<()>
        + Send
        + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel(8);
        let (sender, incoming) = mpsc::sync_channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            // The UI can briefly lag behind a burst of file or terminal events.
            // Apply backpressure without losing the last event or blocking Drop.
            let event = |mut e| loop {
                match sender.try_send(e) {
                    Ok(()) => {
                        ctx.request_repaint();
                        break Ok(());
                    }
                    Err(mpsc::TrySendError::Full(pending)) if !stopped.load(Ordering::Acquire) => {
                        e = pending;
                        ctx.request_repaint();
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break Err(io::Error::other("Соединение закрыто")),
                }
            };
            let result = work(&stopped, rx, &event)
                .err()
                .map_or_else(|| "Сеанс завершён".into(), |e| e.to_string());
            let _ = event(Event::Ended(result));
        });
        Self {
            incoming,
            tx,
            stop,
            lan,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slow_consumer_receives_bursts_in_order_and_the_end_event() {
        let (ready, wait) = mpsc::channel();
        let link = Link::run(&Context::default(), true, move |_, _, send| {
            for i in 0..32 {
                if i == 16 {
                    ready.send(()).unwrap();
                }
                send(Event::Message(Value::from(i)))?;
            }
            Ok(())
        });
        let timeout = Duration::from_secs(3);
        wait.recv_timeout(timeout).unwrap();
        thread::sleep(Duration::from_millis(25));
        for i in 0..32 {
            assert!(matches!(link.incoming.recv_timeout(timeout), Ok(Event::Message(v)) if v == i));
        }
        assert!(matches!(
            link.incoming.recv_timeout(timeout),
            Ok(Event::Ended(_))
        ));
    }
    #[test]
    fn host_waits_for_a_delayed_first_write() {
        let ctx = Context::default();
        let (host, invitation) = Link::host(&ctx, "127.0.0.1".parse().unwrap()).unwrap();
        let (address, key) = parse(&invitation).unwrap();
        let mut guest = TcpStream::connect(address).unwrap();
        // Let the host accept before the first bytes arrive, even with its 80 ms poll.
        thread::sleep(Duration::from_millis(240));
        handshake(&mut guest, &key, false).unwrap();
        assert!(matches!(
            host.incoming.recv_timeout(Duration::from_secs(6)),
            Ok(Event::Joined)
        ));
    }

    #[test]
    fn authenticated_exchange_and_shutdown() {
        let ctx = Context::default();
        let (a, id) = Link::host(&ctx, "127.0.0.1".parse().unwrap()).unwrap();
        let b = Link::join(&ctx, &id).unwrap();
        let receive = |peer: &Link| peer.incoming.recv_timeout(Duration::from_secs(6)).unwrap();
        assert!(matches!(receive(&a), Event::Joined));
        assert!(matches!(receive(&b), Event::Joined));
        let doc = serde_json::json!({"title":"Чай"});
        a.send(doc.clone()).unwrap();
        assert!(matches!(receive(&b),Event::Message(v) if v==doc));
        assert!(b.send(Value::String("x".repeat(MAX))).is_err());
        drop(b);
        assert!(matches!(receive(&a), Event::Ended(_)));
        assert!(parse("https://example.org").is_err());
    }
}
