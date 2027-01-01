use super::*;
use std::sync::atomic::AtomicUsize;
type Ack = std::result::Result<Value, String>;
const BAD: &str = "Drop one to eight regular files of up to 32 MiB each";

fn send_one(path: &Path, mut rpc: impl FnMut(Value) -> Ack) -> std::result::Result<String, String> {
    if !path.is_absolute() || path.to_string_lossy().encode_utf16().count() > 8192 {
        return Err(BAD.into());
    }
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(BAD)?;
    target_name(name)?;
    let mut file = crate::material_text::regular(path).map_err(|_| BAD)?;
    let len = file.metadata().map_err(|_| IO)?.len();
    if len > FILE {
        return Err(BAD.into());
    }
    let hash = digest(&mut file, len)?;
    let begin = rpc(json!(["begin",{"name":name,"hash":hash,"size":len}]))?;
    let id = begin["id"]
        .as_str()
        .filter(|id| {
            (1..=80).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or(INVALID)?;
    let answer = (|| {
        let mut offset = 0;
        let mut bytes = [0u8; CHUNK];
        while offset < len {
            let n = (len - offset).min(CHUNK as u64) as usize;
            file.read_exact(&mut bytes[..n]).map_err(|_| IO)?;
            let ack =
                rpc(json!(["chunk",id,{"offset":offset,"data":STANDARD.encode(&bytes[..n])}]))?;
            offset += n as u64;
            if ack["offset"] != offset {
                return Err(MISMATCH.into());
            }
        }
        if file.metadata().map_err(|_| IO)?.len() != len {
            return Err(MISMATCH.into());
        }
        let committed = rpc(json!(["commit", id]))?;
        if committed["bytes"] != len || committed["hash"] != hash {
            return Err(MISMATCH.into());
        }
        let path = committed["text"]
            .as_str()
            .filter(|p| {
                p.starts_with('\'')
                    && p.ends_with("' ")
                    && !p.chars().any(char::is_control)
                    && p.encode_utf16().count() <= 4096
            })
            .ok_or(INVALID)?;
        Ok(path.to_owned())
    })();
    if answer.is_err() {
        let _ = rpc(json!(["cancel", id]));
    }
    answer
}

pub(in crate::duo) struct Guest {
    ticket: u64,
    card: String,
    grant: u64,
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicUsize>,
    response: mpsc::SyncSender<Ack>,
    done: mpsc::Receiver<std::result::Result<String, String>>,
}
impl Drop for Guest {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Guest {
    pub(in crate::duo) fn progress(&self, ui: &mut Ui, rect: Rect, l: usize) {
        let area = Rect::from_center_size(rect.center_bottom() - vec2(0., 48.), vec2(258., 36.));
        let stop = ui
            .put(
                area,
                Button::new(format!(
                    "{} · {} KiB    ×",
                    ["Передача", "Sending"][l],
                    self.bytes.load(Ordering::Relaxed) / 1024
                ))
                .corner_radius(10.),
            )
            .on_hover_text(["Отменить передачу", "Cancel upload"][l]);
        if stop.clicked() || ui.input(|s| s.key_pressed(Key::Escape)) {
            self.cancel.store(true, Ordering::Release);
        }
    }
    fn authorized(&self, duo: &Duo) -> bool {
        self.grant == duo.grant && duo.can_drop(&self.card)
    }
}
impl Duo {
    fn can_drop(&self, id: &str) -> bool {
        self.shared()
            && self.connected
            && self.allowed
            && !self.share.terminals_only
            && self
                .share
                .cards
                .iter()
                .any(|c| c["id"] == id && c["running"] == true && c["control"] == true)
    }
    pub(in crate::duo) fn drop_files(
        &mut self,
        ctx: &Context,
        card: String,
        paths: Vec<PathBuf>,
    ) -> std::result::Result<(), String> {
        if self.dropping.is_some() || !self.can_drop(&card) {
            return Err(DENIED.into());
        }
        if !(1..=8).contains(&paths.len()) {
            return Err(BAD.into());
        }
        let queue = self.link.as_ref().ok_or(DENIED)?.file_queue();
        let (tx, done) = mpsc::sync_channel(1);
        let (response, acks) = mpsc::sync_channel::<Ack>(1);
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
        let grant = self.grant;
        let cancel = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicUsize::new(0));
        self.dropping = Some(Guest {
            ticket,
            card,
            grant,
            cancel: cancel.clone(),
            bytes: bytes.clone(),
            response,
            done,
        });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut next = Instant::now();
            let mut rpc = |args: Value| {
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
                if cancel.load(Ordering::Acquire) && args[0] != "cancel" {
                    return Err(DENIED.into());
                }
                // The original service permits 16 upload requests a second.
                next = Instant::now() + Duration::from_millis(75);
                queue.try_send(json!({"action":"resource","channel":"file-upload","args":args,"grant":grant,"_upload":ticket})).map_err(|_|DENIED)?;
                let answer = acks
                    .recv_timeout(Duration::from_secs(18))
                    .map_err(|_| DENIED)??;
                if args[0] == "chunk"
                    && let Some(amount) = args[2]["data"].as_str()
                {
                    bytes.fetch_add(
                        amount.len() / 4 * 3
                            - amount.bytes().rev().take_while(|b| *b == b'=').count(),
                        Ordering::Relaxed,
                    );
                }
                Ok(answer)
            };
            let mut text = String::new();
            let result = paths
                .iter()
                .try_for_each(|file| -> std::result::Result<(), String> {
                    if cancel.load(Ordering::Acquire) {
                        return Err(DENIED.into());
                    }
                    text.push_str(&send_one(file, &mut rpc)?);
                    if text.encode_utf16().count() > 4096 {
                        return Err(LIMIT.into());
                    }
                    Ok(())
                });
            let _ = tx.send(result.map(|_| text));
            ctx.request_repaint();
        });
        Ok(())
    }
    pub(in crate::duo) fn upload_reply(&mut self, id: u64, reply: Ack) {
        if let Some(job) = &self.dropping
            && job.ticket == id
            && job.authorized(self)
        {
            let _ = job.response.try_send(reply);
        }
    }
    pub(in crate::duo) fn poll_upload(&mut self) {
        let Some(job) = &self.dropping else { return };
        if !job.authorized(self) {
            self.dropping = None;
            return;
        }
        let result = match job.done.try_recv() {
            Ok(value) => value,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(IO.into()),
        };
        let job = self.dropping.take().unwrap();
        if !job.cancel.load(Ordering::Acquire) {
            match result {
                Ok(text) => self.send(
                    json!({"action":"input","cardId":job.card,"text":text,"grant":job.grant}),
                ),
                Err(e) => {
                    self.message = e;
                    self.open = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceptions_trigger_cancellation_and_never_submit_remote_text() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("click me.txt");
        fs::write(&file, b"abc").unwrap();
        for fail in ["offset", "hash", "input"] {
            let mut cancelled = false;
            let result = send_one(&file, |args| match args[0].as_str().unwrap() {
                "begin" => Ok(json!({"id":"remote"})),
                "chunk" => Ok(json!({"offset":if fail=="offset"{2}else{3}})),
                "commit" => Ok(
                    json!({"bytes":3,"hash":if fail=="hash"{"wrong".into()}else{hex::encode(Sha256::digest(b"abc"))},"text":"'file'\r'bad' "}),
                ),
                "cancel" => {
                    cancelled = true;
                    Ok(Value::Null)
                }
                _ => unreachable!(),
            });
            assert!(result.is_err() && cancelled);
        }
        assert!(send_one(dir.path(), |_| panic!("must not send folders")).is_err());
    }

    #[test]
    fn old_reply_and_revocation_cannot_write_into_another_terminal() {
        let ctx = Context::default();
        let (link, commands) = Link::recorder();
        let mut duo = Duo {
            connected: true,
            approved: true,
            allowed: true,
            grant: 4,
            link: Some(link),
            ..Default::default()
        };
        duo.share.cards = vec![json!({"id":"one","control":true,"running":true})];
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hello");
        fs::write(&file, b"abc").unwrap();
        let take = || commands.recv_timeout(Duration::from_secs(6)).unwrap();
        duo.drop_files(&ctx, "one".into(), vec![file.clone()])
            .unwrap();
        let first = take();
        let old = first["_upload"].as_u64().unwrap();
        assert_eq!(first["args"][0], "begin");
        duo.upload_reply(old, Ok(json!({"id":"id-old"})));
        assert_eq!(take()["args"][0], "chunk");
        duo.accept_snapshot(json!({"partial":true,"manage":false,"grant":5}));
        assert!(duo.dropping.is_none());
        duo.share.cards[0]["control"] = json!(true);
        duo.allowed = true;
        duo.drop_files(&ctx, "one".into(), vec![file]).unwrap();
        // Cancellation of the old upload can race any request from the new worker.
        let current = || loop {
            let msg = take();
            if msg["_upload"] != old {
                return msg;
            }
            assert_eq!(msg["args"], json!(["cancel", "id-old"]));
        };
        let now = current();
        assert_eq!(now["args"][0], "begin");
        let ticket = now["_upload"].as_u64().unwrap();
        assert_ne!(old, ticket);
        duo.upload_reply(old, Ok(json!({"id":"stale"})));
        duo.upload_reply(ticket, Ok(json!({"id":"right"})));
        let data = current();
        assert_eq!(data["_upload"], ticket);
        assert_eq!(data["args"][0], "chunk");
        assert_eq!(data["args"][1], "right");
        duo.upload_reply(ticket, Ok(json!({"offset":3})));
        let commit = current();
        assert_eq!(commit["_upload"], ticket);
        assert_eq!(commit["args"], json!(["commit", "right"]));
        duo.upload_reply(
            ticket,
            Ok(json!({"bytes":3,"hash":now["args"][1]["hash"],"text":"'remote file' "})),
        );
        duo.accept_snapshot(json!({"partial":true,"workspaceId":"new","manage":true,"grant":5}));
        duo.poll_upload();
        assert!(duo.dropping.is_none());
        assert!(commands.try_iter().all(|v| v["action"] != "input"));
    }
}
