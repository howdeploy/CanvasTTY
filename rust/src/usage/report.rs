use super::*;
use std::collections::BTreeMap;

pub(super) const PERIODS: [i64; 4] = [3_600_000, 86_400_000, 604_800_000, 2_592_000_000];

#[derive(Default)]
pub(super) struct Window {
    pub last: f64,
    pub at: i64,
    pub points: f64,
    pub estimated: f64,
    pub comparable: usize,
    pub gaps: BTreeMap<&'static str, usize>,
    pub weights: BTreeMap<(String, String, String), (u64, f64)>,
}
#[derive(Default)]
pub(super) struct Report {
    pub from: i64,
    pub to: i64,
    pub totals: BTreeMap<String, [u64; 3]>,
    pub apps: BTreeMap<(String, String), [u64; 3]>,
    pub windows: BTreeMap<(String, String, String), Window>,
}
impl Usage {
    fn weight(&self, all: bool) -> u64 {
        let read = if all { 0 } else { self.cached };
        self.input.saturating_sub(read).saturating_add(self.output)
    }
}
#[derive(Default)]
struct Cluster<'a> {
    start: i64,
    end: i64,
    latest: i64,
    delta: f64,
    weight: u64,
    rows: Vec<(&'a Usage, u64)>,
}
impl Cluster<'_> {
    fn commit(self, h: &History, w: &mut Window, delay: i64) {
        if self.weight == 0
            || self.delta <= 0.
            || h.partial
            || h.started_at <= 0
            || self.start < h.started_at.saturating_add(120000)
        {
            return;
        }
        if h.health.first().is_none_or(|x| x.at > self.start) {
            return;
        }
        let mature = self.end.saturating_add(delay);
        let start = h.health.partition_point(|a| a.at < self.start);
        for reading in &h.health[start..] {
            if reading.lost {
                return;
            }
            if reading.at >= mature && reading.complete {
                w.estimated += self.delta;
                for (row, n) in self.rows {
                    let entry = w
                        .weights
                        .entry((row.app.clone(), row.profile.clone(), row.session.clone()))
                        .or_default();
                    entry.0 = entry.0.saturating_add(n);
                    entry.1 += self.delta * (n as f64 / self.weight as f64);
                }
                return;
            }
        }
    }
}
impl History {
    pub(super) fn report(&self, now: i64, period: usize, all: bool) -> Report {
        let from = now.saturating_sub(PERIODS[period]);
        let mut out = Report {
            from,
            to: now,
            ..Default::default()
        };
        for row in &self.events {
            if row.to < from || row.to > now || row.from > row.to || row.cached > row.input {
                continue;
            }
            let provider = out.totals.entry(row.provider.clone()).or_default();
            let app = out
                .apps
                .entry((row.provider.clone(), row.app.clone()))
                .or_default();
            for counts in [provider, app] {
                for (a, b) in counts.iter_mut().zip([row.input, row.output, row.cached]) {
                    *a = a.saturating_add(b)
                }
            }
        }
        for chain in self
            .samples
            .chunk_by(|a, b| a.provider == b.provider && a.window == b.window)
        {
            let series = &chain
                [chain.partition_point(|s| s.at < from)..chain.partition_point(|s| s.at <= now)];
            let mut anchor = None;
            let mut cluster = Cluster::default();
            let mut prev: Option<&Sample> = None;
            for sample in series {
                let key = (
                    sample.provider.clone(),
                    sample.window.clone(),
                    sample.scope.clone().unwrap_or_default(),
                );
                let delay = if sample.provider == "claude" {
                    420000
                } else {
                    120000
                };
                let old = prev.replace(sample);
                if let Some(a) = old
                    && a.scope != sample.scope
                {
                    if let Some(w) = out.windows.get_mut(&(
                        a.provider.clone(),
                        a.window.clone(),
                        a.scope.clone().unwrap_or_default(),
                    )) {
                        std::mem::take(&mut cluster).commit(self, w, delay);
                    }
                    anchor = None;
                }
                let w = out.windows.entry(key).or_default();
                w.last = sample.percent;
                w.at = sample.at;
                let Some(a) = old else { continue };
                let delta = match interval::compare(a, sample, anchor) {
                    Ok(delta) => {
                        anchor = anchor.or(a.reset);
                        delta
                    }
                    Err(reason) => {
                        std::mem::take(&mut cluster).commit(self, w, delay);
                        anchor = None;
                        *w.gaps.entry(reason).or_default() += 1;
                        continue;
                    }
                };
                w.comparable += 1;
                w.points += delta;
                let first = self.events.partition_point(|row| row.to <= a.at);
                let last = self.events.partition_point(|row| row.to <= sample.at);
                let mut entries = Cluster {
                    start: a.at,
                    end: sample.at,
                    delta,
                    ..Default::default()
                };
                let mut blocked = false;
                for row in &self.events[first..last] {
                    if row.provider != sample.provider {
                        continue;
                    }
                    // A poll split by a reset, gap or collection interval cannot be assigned safely.
                    if row.from > row.to
                        || row.cached > row.input
                        || row.timing == "poll-delta" && row.from < a.at
                    {
                        blocked = true;
                        break;
                    }
                    let value = row.weight(all);
                    if value > 0 {
                        entries.rows.push((row, value));
                        entries.weight = entries.weight.saturating_add(value);
                        entries.latest = entries.latest.max(row.to);
                    }
                }
                if !blocked
                    && entries.weight == 0
                    && cluster.weight > 0
                    && a.at.saturating_sub(cluster.latest) < 60000
                {
                    cluster.end = sample.at;
                    cluster.delta += delta;
                } else {
                    cluster.commit(self, w, delay);
                    cluster = if blocked { Cluster::default() } else { entries };
                }
            }
            if let Some(a) = prev
                && let Some(w) = out.windows.get_mut(&(
                    a.provider.clone(),
                    a.window.clone(),
                    a.scope.clone().unwrap_or_default(),
                ))
            {
                cluster.commit(
                    self,
                    w,
                    if a.provider == "claude" {
                        420000
                    } else {
                        120000
                    },
                );
            }
        }
        out
    }
}

#[cfg(any(test, feature = "visual-tests"))]
pub(super) fn fixture(now: i64) -> History {
    let origin = now - 3_600_000;
    let stamp = now - 1_787_000;
    History {
        started_at: origin,
        at: now,
        samples: (0..=60)
            .map(|n| Sample {
                provider: "codex".into(),
                scope: Some("qa".into()),
                window: "weekly".into(),
                at: origin + 60000 * n,
                reset: Some(now + 86400000),
                percent: if n < 31 { 12. } else { 17. },
                conflict: false,
            })
            .collect(),
        health: (0..=60)
            .map(|n| Health {
                at: origin + 60000 * n,
                complete: true,
                lost: false,
            })
            .collect(),
        events: vec![Usage {
            id: "A1".into(),
            provider: "codex".into(),
            app: "Codex CLI".into(),
            profile: "default".into(),
            session: "session-1".into(),
            from: stamp,
            to: stamp,
            input: 1200,
            output: 540,
            cached: 400,
            timing: "event".into(),
        }],
        ..Default::default()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_charge_is_separate_from_an_estimate() {
        let now = 1_800_000_000_000;
        let mut h = fixture(now);
        for (all, expected) in [(false, 1340), (true, 1740)] {
            let r = h.report(now, 1, all);
            let w = r.windows.values().next().unwrap();
            assert_eq!(w.points, 5.);
            assert_eq!(w.estimated, 5.);
            assert_eq!(w.weights.values().next().unwrap(), &(expected, 5.));
            assert_eq!(r.totals["codex"], [1200, 540, 400]);
        }
        h.health[32].lost = true;
        let r = h.report(now, 1, false);
        let w = r.windows.values().next().unwrap();
        assert_eq!((w.points, w.estimated), (5., 0.));
        h.health.clear();
        assert_eq!(
            h.report(now, 1, false)
                .windows
                .values()
                .next()
                .unwrap()
                .estimated,
            0.
        );
        h.samples[31].scope = None;
        assert!(
            h.report(now, 1, false)
                .windows
                .values()
                .all(|w| w.points == 0.)
        );
    }
}
