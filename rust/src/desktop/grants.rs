use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(60);
const PER_OWNER: usize = 200;

#[derive(Default)]
pub(crate) struct Grants {
    entries: Vec<Grant>,
}

struct Grant {
    owner: String,
    token: String,
    handle: usize,
    pid: u32,
    issued: Instant,
}

impl Grants {
    pub(crate) fn issue(
        &mut self,
        owner: &str,
        token: String,
        handle: usize,
        pid: u32,
        now: Instant,
    ) {
        self.entries
            .retain(|g| now < g.issued || now.duration_since(g.issued) < TTL);
        if handle == 0 || pid <= 1 || self.entries.iter().any(|g| g.token == token) {
            return;
        }
        if self.entries.iter().filter(|g| g.owner == owner).count() >= PER_OWNER {
            return;
        }
        self.entries.push(Grant {
            owner: owner.into(),
            token,
            handle,
            pid,
            issued: now,
        });
    }

    pub(crate) fn clear(&mut self, owner: &str) {
        self.entries.retain(|g| g.owner != owner);
    }

    pub(crate) fn take(&mut self, owner: &str, token: &str, now: Instant) -> Option<(usize, u32)> {
        let i = self
            .entries
            .iter()
            .position(|g| g.owner == owner && g.token == token)?;
        let g = self.entries.remove(i);
        (now >= g.issued && now.duration_since(g.issued) < TTL).then_some((g.handle, g.pid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time() -> Instant {
        Instant::now()
    }

    #[test]
    fn owner_scoped_and_one_use() {
        let t = time();
        let mut g = Grants::default();
        g.issue("a", "x".into(), 3, 42, t);
        assert_eq!(g.take("b", "x", t), None);
        assert_eq!(g.take("a", "x", t), Some((3, 42)));
        assert_eq!(g.take("a", "x", t), None);
    }

    #[test]
    fn expiry_and_clear() {
        let t = time();
        let mut g = Grants::default();
        g.issue("a", "old".into(), 3, 42, t);
        assert_eq!(g.take("a", "old", t + TTL), None);
        g.issue("a", "new".into(), 4, 43, t);
        g.clear("a");
        assert_eq!(g.take("a", "new", t), None);
    }

    #[test]
    fn rejects_invalid_duplicate_and_over_limit() {
        let t = time();
        let mut g = Grants::default();
        g.issue("a", "bad".into(), 0, 42, t);
        g.issue("a", "bad".into(), 1, 1, t);
        g.issue("a", "dup".into(), 1, 42, t);
        g.issue("b", "dup".into(), 2, 42, t);
        for n in 0..PER_OWNER {
            g.issue("a", format!("{n}"), n + 1, 42, t);
        }
        g.issue("a", "overflow".into(), 999, 42, t);
        assert_eq!(g.take("a", "bad", t), None);
        assert_eq!(g.take("b", "dup", t), None);
        assert_eq!(g.take("a", "overflow", t), None);
        assert_eq!(
            g.entries.iter().filter(|g| g.owner == "a").count(),
            PER_OWNER
        );
    }
}
