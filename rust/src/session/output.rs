//! A live grant owns the history. No PTY stream is recorded before permission or after revoke.
use super::*;
use serde_json::{Value, json};
use std::collections::VecDeque;

const CAP: usize = 240_000;
const PAGE: usize = 16_000;

#[derive(Default)]
pub(crate) struct History {
    tail: VecDeque<u16>,
    pending: Vec<u8>,
    offset: u64,
}

impl History {
    fn append(&mut self, text: &str) {
        let old = self.tail.len();
        self.tail.extend(text.encode_utf16());
        self.offset += (self.tail.len() - old) as u64;
        let drop = self.tail.len().saturating_sub(CAP);
        self.tail.drain(..drop);
        if matches!(self.tail.front(), Some(0xdc00..=0xdfff)) {
            self.tail.pop_front();
        }
    }
    fn push(&mut self, bytes: &[u8]) {
        let mut buf = std::mem::take(&mut self.pending);
        let mut input = if buf.is_empty() {
            bytes
        } else {
            buf.extend_from_slice(bytes);
            &buf
        };
        loop {
            match std::str::from_utf8(input) {
                Ok(text) => {
                    self.append(text);
                    break;
                }
                Err(e) => {
                    let (text, rest) = input.split_at(e.valid_up_to());
                    self.append(std::str::from_utf8(text).unwrap());
                    let Some(n) = e.error_len() else {
                        self.pending.extend_from_slice(rest);
                        break;
                    };
                    self.append("\u{fffd}");
                    input = &rest[n..]
                }
            }
        }
    }
    pub(crate) fn page(&self, cursor: Option<u64>, cols: u16, rows: u16) -> Value {
        let first = self.offset - self.tail.len() as u64;
        let mut start = cursor
            .filter(|&v| v <= self.offset)
            .unwrap_or_else(|| self.offset.saturating_sub(PAGE as u64))
            .max(first);
        if matches!(
            self.tail.get((start - first) as usize),
            Some(0xdc00..=0xdfff)
        ) {
            start += 1;
        }
        let mut data = self
            .tail
            .iter()
            .skip((start - first) as usize)
            .take(PAGE)
            .copied()
            .collect::<Vec<_>>();
        if matches!(data.last(), Some(0xd800..=0xdbff)) {
            data.pop();
        }
        let offset = start + data.len() as u64;
        json!({"data":String::from_utf16_lossy(&data),"offset":offset,"gap":cursor.unwrap_or(0)!=start,
               "hasMore":offset<self.offset,"cols":cols,"rows":rows})
    }
}
impl Events {
    pub(super) fn output<'a>(&self, bytes: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        self.ghostty.write(bytes);
        if let Some(slot) = self.capture.get()
            && let Some(log) = slot.lock().unwrap().upgrade()
        {
            log.lock().unwrap().push(bytes)
        }
        let mut view = self.viewport.lock().unwrap();
        let output = view.output(bytes);
        if view.take_query()
            && let Some(tx) = self.sender.get()
        {
            let _ = tx.send(super::Msg::Input(super::provider::RESPONSE.into()));
        }
        output
    }
}
impl Session {
    pub(crate) fn share_output(&self) -> Arc<Mutex<History>> {
        // Seed with the current redacted view, never with unshared historical output.
        let mut history = History::default();
        history.append(&self.visible_text(PAGE).replace('\n', "\r\n"));
        let slot = self.events.capture.get_or_init(Default::default);
        let mut sink = slot.lock().unwrap();
        if let Some(existing) = sink.upgrade() {
            return existing;
        }
        let shared = Arc::new(Mutex::new(history));
        *sink = Arc::downgrade(&shared);
        shared
    }
    pub(crate) fn output_page(&self, log: &Mutex<History>, cursor: Option<u64>) -> Value {
        let size = *self.events.size.lock().unwrap();
        log.lock()
            .unwrap()
            .page(cursor, size.num_cols, size.num_lines)
    }
}

#[cfg(unix)]
pub(super) use unix::Tap;
#[cfg(unix)]
mod unix {
    use super::*;
    use alacritty_terminal::event::OnResize;
    use polling::{Event, PollMode, Poller};
    use tty::{EventedPty, EventedReadWrite, Pty};

    pub(in crate::session) struct Tap(pub Pty, pub Arc<Events>, pub VecDeque<u8>);
    impl io::Read for Tap {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.2.is_empty() {
                return self.2.read(buf);
            }
            // Leave room for normalized erase sequences in Alacritty's read buffer.
            let limit = buf.len().min(32 * 1024);
            let n = self.0.reader().read(&mut buf[..limit])?;
            let std::borrow::Cow::Owned(data) = self.1.output(&buf[..n]) else {
                return Ok(n);
            };
            let count = buf.len().min(data.len());
            buf[..count].copy_from_slice(&data[..count]);
            self.2.extend(&data[count..]);
            Ok(count)
        }
    }
    impl OnResize for Tap {
        fn on_resize(&mut self, size: WindowSize) {
            self.0.on_resize(size)
        }
    }
    impl EventedPty for Tap {
        fn next_child_event(&mut self) -> Option<tty::ChildEvent> {
            self.0.next_child_event()
        }
    }
    impl EventedReadWrite for Tap {
        type Reader = Self;
        type Writer = <Pty as EventedReadWrite>::Writer;
        fn reader(&mut self) -> &mut Self {
            self
        }
        fn writer(&mut self) -> &mut Self::Writer {
            self.0.writer()
        }
        unsafe fn register(&mut self, p: &Arc<Poller>, e: Event, m: PollMode) -> io::Result<()> {
            // The event loop retains the same owning Pty through deregistration.
            unsafe { self.0.register(p, e, m) }
        }
        fn reregister(&mut self, p: &Arc<Poller>, e: Event, m: PollMode) -> io::Result<()> {
            self.0.reregister(p, e, m)
        }
        fn deregister(&mut self, p: &Arc<Poller>) -> io::Result<()> {
            self.0.deregister(p)
        }
    }
}

#[test]
fn stream_pages_keep_utf8_boundaries_and_absolute_utf16_offsets() {
    let mut h = History::default();
    h.push("a".repeat(PAGE - 1).as_bytes());
    for b in "🌎你好".bytes() {
        h.push(&[b]);
    }
    let p = h.page(Some(0), 90, 30);
    assert_eq!(p["offset"], PAGE - 1);
    assert_eq!(p["hasMore"], true);
    assert_eq!(h.page(Some(PAGE as u64 - 1), 90, 30)["data"], "🌎你好");
    let p = h.page(Some(PAGE as u64), 90, 30);
    assert_eq!(p["gap"], true);
    assert_eq!(p["data"], "你好");
    h.push(&[b'x'; 8192]);
    for _ in 0..33 {
        h.push(&[b'x'; 8192]);
    }
    assert!(h.tail.len() <= CAP);
    assert_eq!(h.page(Some(0), 90, 30)["gap"], true);
    assert_eq!(h.page(Some(h.offset), 90, 30)["data"], "");
    assert_eq!(h.page(None, 90, 30)["offset"], h.offset);
}
