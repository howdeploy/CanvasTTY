//! Match the original mascot player's clip boundaries without preloading its entire atlas.
use super::Deck;

/// Deterministic inspection order used by the workbench, including both seams.
pub(super) fn review_steps<'a>(d: &'a Deck, action: &str) -> Vec<(&'a str, usize, usize, f64)> {
    let mut out = Vec::new();
    let mut add = |name: &str| {
        if let Some((key, seq)) = d.clips.get_key_value(name) {
            out.extend(
                seq.iter()
                    .enumerate()
                    .map(|(i, &(id, t))| (key.as_str(), i, id, t)),
            );
        }
    };
    if action == "idle" || action.contains(':') {
        add(action);
    } else {
        add("idle");
        add(&format!("{action}:in"));
        add(action);
        add(action);
        add(&format!("{action}:out"));
        add("idle");
    }
    out
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Choose,
    Pause,
    Enter,
    Loop,
    Exit,
}
#[derive(Default)]
pub(super) struct Playback {
    phase: Phase,
    action: String,
    clip: String,
    index: usize,
    loops: u32,
    single: bool,
    remaining: Vec<String>,
}
fn random() -> f64 {
    f64::from(getrandom::u32().unwrap_or_default()) / (f64::from(u32::MAX) + 1.)
}

impl Playback {
    fn deal(&mut self, d: &Deck) {
        let mut names = d
            .actions()
            .filter(|v| *v != "idle")
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for i in (1..names.len()).rev() {
            names.swap(i, (random() * (i + 1) as f64) as usize)
        }
        for i in 1..names.len() {
            if names[i] == names[i - 1]
                && let Some(j) = (i + 1..names.len()).find(|&j| names[j] != names[i])
            {
                names.swap(i, j)
            }
        }
        if names.len() > 1 && names[0] == self.action {
            names.rotate_left(1)
        }
        names.reverse();
        self.remaining = names;
    }
    fn enter(&mut self, action: String) {
        self.phase = Phase::Enter;
        self.clip = format!("{action}:in");
        self.action = action;
        self.loops = 0;
    }
    pub(super) fn next(&mut self, d: &Deck, selected: &str) -> (usize, f64) {
        let mode = if selected == "idle" && d.clips.contains_key("idle")
            || d.actions().any(|a| a == selected)
        {
            selected
        } else {
            "all"
        };
        loop {
            if let Some(&frame) = d
                .clips
                .get(&self.clip)
                .and_then(|frames| frames.get(self.index))
            {
                self.index += 1;
                return frame;
            }
            self.index = 0;
            match self.phase {
                Phase::Choose => {
                    if mode != "all" {
                        self.remaining.clear();
                        if mode == "idle" {
                            self.clip = "idle".into()
                        } else {
                            self.single = true;
                            self.enter(mode.to_owned())
                        }
                    } else {
                        self.single = false;
                        if self.remaining.is_empty() {
                            self.deal(d)
                        }
                        if !self.remaining.is_empty() {
                            self.phase = Phase::Pause;
                            self.loops = u32::from(random() >= 0.6);
                        }
                        self.clip = "idle".into()
                    }
                }
                Phase::Pause if self.loops > 0 => self.loops -= 1,
                Phase::Pause => {
                    if mode == "all" {
                        let name = self.remaining.pop().unwrap();
                        self.enter(name)
                    } else {
                        self.phase = Phase::Choose;
                        self.clip.clear()
                    }
                }
                Phase::Enter => {
                    self.phase = Phase::Loop;
                    self.clip.clone_from(&self.action);
                    self.loops = 1;
                }
                Phase::Loop => {
                    if mode == self.action
                        || mode == "all"
                            && self.loops < d.loops.get(&self.action).copied().unwrap_or(1)
                    {
                        self.loops = self.loops.saturating_add(1);
                    } else {
                        self.phase = Phase::Exit;
                        self.clip = format!("{}:out", self.action);
                    }
                }
                Phase::Exit => {
                    if mode == "all"
                        && let Some((name, p)) = d.follow.get(&self.action)
                        && d.clips.contains_key(name)
                        && random() < *p
                    {
                        self.enter(name.clone())
                    } else {
                        self.phase = Phase::Choose;
                        if self.single {
                            self.clip = "idle".into()
                        } else {
                            self.clip.clear()
                        }
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(idle: bool) -> Deck {
        let mut d:Deck=serde_json::from_value(serde_json::json!({"cell":[1,1],"cols":8,"perSheet":8,"sheets":[{"file":"test.webp","rows":1}],"deck":["a","b"],"clips":{
            "a:in":[[1,0.1]],"a":[[2,0.1],[3,0.1]],"a:out":[[4,0.1]],"b:in":[[5,0.1]],"b":[[6,0.1]],"b:out":[[7,0.1]],"idle":[[0,0.1]]
        }})).unwrap();
        if !idle {
            d.clips.remove("idle");
        }
        d.validate().unwrap();
        d
    }
    fn take(p: &mut Playback, deck: &Deck, mode: &str, n: usize) -> Vec<usize> {
        (0..n).map(|_| p.next(deck, mode).0).collect()
    }
    #[test]
    fn review_contains_every_named_step_and_boundary() {
        let d = fixture(true);
        let order = review_steps(&d, "a");
        assert_eq!(
            order.iter().map(|s| s.2).collect::<Vec<_>>(),
            [0, 1, 2, 3, 2, 3, 4, 0]
        );
        assert_eq!(order[4], ("a", 0, 2, 0.1));
        assert_eq!(review_steps(&d, "b:in"), [("b:in", 0, 5, 0.1)]);
        assert_eq!(review_steps(&fixture(false), "b").len(), 4);
    }
    #[test]
    fn reference_held_action_switch_and_last_choice_during_exit() {
        let d = fixture(true);
        let mut p = Playback::default();
        assert_eq!(take(&mut p, &d, "a", 7), [1, 2, 3, 2, 3, 2, 3]);
        assert_eq!(take(&mut p, &d, "a", 2), [2, 3]);
        assert_eq!(take(&mut p, &d, "b", 5), [4, 0, 5, 6, 6]);
        let mut rapid = Playback::default();
        assert_eq!(take(&mut rapid, &d, "a", 1), [1]);
        assert_eq!(take(&mut rapid, &d, "b", 3), [2, 3, 4]);
        assert_eq!(take(&mut rapid, &d, "idle", 3), [0, 0, 0]);
        let mut all = Playback::default();
        let frames = take(&mut all, &d, "all", 21);
        assert!(frames.contains(&4) && frames.contains(&7));
    }
    #[test]
    fn no_idle_loop_count_and_optional_follow() {
        let mut d = fixture(false);
        let mut p = Playback::default();
        assert_eq!(take(&mut p, &d, "b", 4), [5, 6, 6, 6]);
        assert_eq!(take(&mut p, &d, "a", 3), [7, 1, 2]);
        d.deck = vec!["b".into()];
        d.loops.insert("b".into(), 2);
        d.follow.insert("b".into(), ("a".into(), 1.));
        assert_eq!(
            take(&mut Playback::default(), &d, "all", 8),
            [5, 6, 6, 7, 1, 2, 3, 4]
        );
    }
}
