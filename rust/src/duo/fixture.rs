//! Two Rust peers using the real LAN transport on a loopback-only listener.
use super::*;
#[derive(Default)]
pub(super) struct Room {
    pub host: Duo,
    pub guest: Duo,
    pub w: Workspace,
    pub ctx: Context,
    local: Workspace,
}
impl Room {
    pub fn connect() -> Self {
        let mut room = Room::default();
        let (link, invite) = lan::host(&room.ctx, "127.0.0.1".parse().unwrap()).unwrap();
        room.host.host = true;
        room.host.link = Some(link);
        room.guest.link = Some(lan::join(&room.ctx, &invite).unwrap());
        room.wait(|pair| pair.host.connected && pair.guest.connected);
        assert!(!room.guest.approved && room.guest.doc.is_null());
        room
    }
    pub fn wait(&mut self, condition: impl Fn(&Room) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            self.host.process(&mut self.w, &self.ctx, &[]);
            self.guest.process(&mut self.local, &self.ctx, &[]);
            assert!(
                self.host.live() && self.guest.live(),
                "{} / {}",
                self.host.message,
                self.guest.message
            );
            if condition(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "Duo loopback timed out, {} / {}",
                self.host.message,
                self.guest.message
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn material(&mut self, path: &std::path::Path) {
        let id = self.w.add(crate::FILES, &self.ctx).unwrap();
        self.w.cards.iter_mut().find(|c|c.id==id).unwrap().material=Some(Box::new(serde_json::from_value(json!({
            "path":path,"versions":[],"draft_id":"private","remarks":[{"body":"local host","done":false,"version":null,"point":null}]
        })).unwrap()));
        self.host
            .share
            .folders
            .add(path.parent().unwrap().to_owned())
            .unwrap();
        self.host.share.resources.files = true;
    }
}
