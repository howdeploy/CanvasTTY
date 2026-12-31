//! CanvasTTY v2.2.2 canvasAutoSort.ts. Layout is computed in world coordinates.
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Task,
    Status,
    Project,
    Grid,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    pub bounds: Bounds,
    pub parent: Option<u64>,
    pub status: String,
    pub project: String,
    pub started: i64,
}

const GAP: f32 = 20.0;
const GROUP_GAP: f32 = 40.0;
const GRID: f32 = 10.0;

fn cmp_f(a: f32, b: f32) -> std::cmp::Ordering {
    a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
}
fn reading(a: &Item, b: &Item) -> std::cmp::Ordering {
    cmp_f(a.bounds.y, b.bounds.y)
        .then_with(|| cmp_f(a.bounds.x, b.bounds.x))
        .then(a.started.cmp(&b.started))
        .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
}
fn near_square(n: usize) -> usize {
    (n as f64).sqrt().ceil() as usize
}
pub(super) fn snapped(v: f32, snap: bool) -> f32 {
    let factor = if snap { GRID } else { 1. };
    (((v / factor) as f64 + 0.5).floor() as f32) * factor
}
fn step(v: f32, gap: f32, snap: bool) -> f32 {
    let n = v + gap;
    if snap { (n / GRID).ceil() * GRID } else { n }
}
fn at(x: f32, y: f32, b: Bounds) -> Bounds {
    Bounds {
        x,
        y,
        w: b.w,
        h: b.h,
    }
}
fn right(b: Bounds) -> f32 {
    b.x + b.w
}
fn bottom(b: Bounds) -> f32 {
    b.y + b.h
}
fn overlaps(a: Bounds, b: Bounds) -> bool {
    a.x < right(b) && right(a) > b.x && a.y < bottom(b) && bottom(a) > b.y
}
fn bbox(bs: impl Iterator<Item = Bounds>) -> Bounds {
    let mut it = bs;
    let first = it.next().unwrap_or(Bounds {
        x: 0.,
        y: 0.,
        w: 0.,
        h: 0.,
    });
    let (mut l, mut t, mut r, mut d) = (first.x, first.y, right(first), bottom(first));
    for b in it {
        l = l.min(b.x);
        t = t.min(b.y);
        r = r.max(right(b));
        d = d.max(bottom(b));
    }
    Bounds {
        x: l,
        y: t,
        w: r - l,
        h: d - t,
    }
}

pub fn arrange(
    items: &[Item],
    mode: Mode,
    avoid: &[Bounds],
    snap: bool,
    within: Option<Bounds>,
) -> Option<BTreeMap<u64, Bounds>> {
    if items.len() < 2 {
        return None;
    }
    let mut ordered: Vec<&Item> = items.iter().collect();
    ordered.sort_by(|a, b| reading(a, b));
    let mut column_choices = vec![None];
    if mode != Mode::Task && within.is_some() {
        let largest = if mode == Mode::Grid {
            items.len()
        } else {
            let mut counts: HashMap<String, usize> = HashMap::new();
            for i in &ordered {
                *counts.entry(group_key(i, mode)).or_default() += 1;
            }
            counts.values().copied().max().unwrap_or(1)
        };
        let usual = near_square(largest).max(1);
        let mut limits: Vec<usize> = (1..=largest)
            .filter(|&n| n != usual || mode != Mode::Grid)
            .collect();
        limits.sort_by_key(|&n| (n.abs_diff(usual), n));
        column_choices.extend(limits.into_iter().map(Some));
    }
    let current = bbox(items.iter().map(|i| i.bounds));
    for limit in column_choices {
        let local = arrange_local(&ordered, mode, snap, limit);
        let ext = bbox(local.values().copied());
        let start = (snapped(current.x, snap), snapped(current.y, snap));
        let origin = if let Some(region) = within {
            let Some(origin) = place_region(ext, region, avoid, snap) else {
                continue;
            };
            origin
        } else {
            clear_spot(start, (ext.w, ext.h), avoid, snap)
        };
        let out: BTreeMap<u64, Bounds> = local
            .into_iter()
            .map(|(id, b)| (id, at(origin.0 + b.x, origin.1 + b.y, b)))
            .collect();
        return Some(out);
    }
    None
}
fn group_key(i: &Item, m: Mode) -> String {
    match m {
        Mode::Status => match i.status.as_str() {
            "needs_approval" => "0".into(),
            "working" => "1".into(),
            "idle" => "2".into(),
            "done" => "3".into(),
            "failed" => "4".into(),
            "unavailable" => "5".into(),
            _ => "6".into(),
        },
        Mode::Project => {
            let p = i.project.trim_end_matches(['/', '\\']);
            if p.is_empty() {
                i.project
                    .chars()
                    .next()
                    .map_or_else(|| "1".into(), |c| format!("0{c}"))
            } else {
                format!("0{p}")
            }
        }
        _ => String::new(),
    }
}
fn arrange_local(
    items: &[&Item],
    mode: Mode,
    snap: bool,
    limit: Option<usize>,
) -> BTreeMap<u64, Bounds> {
    if mode == Mode::Task {
        return task(items, snap);
    }
    if mode == Mode::Grid {
        return grid(items, 0., snap, limit);
    }
    let mut groups: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for i in items {
        groups.entry(group_key(i, mode)).or_default().push(i)
    }
    let mut out = BTreeMap::new();
    let mut x = 0.;
    for group in groups.values() {
        let part = grid(group, x, snap, limit);
        let r = part.values().map(|b| right(*b)).fold(x, f32::max);
        out.extend(part);
        x = step(r, GROUP_GAP, snap);
    }
    out
}
fn grid(items: &[&Item], left: f32, snap: bool, limit: Option<usize>) -> BTreeMap<u64, Bounds> {
    let cols = items
        .len()
        .min(limit.unwrap_or_else(|| near_square(items.len())))
        .max(1);
    let rows = items.len().div_ceil(cols);
    let mut cw = vec![0f32; cols];
    let mut rh = vec![0f32; rows];
    for (n, i) in items.iter().enumerate() {
        cw[n % cols] = cw[n % cols].max(i.bounds.w);
        rh[n / cols] = rh[n / cols].max(i.bounds.h)
    }
    let mut xs = vec![left; cols];
    for c in 1..cols {
        xs[c] = step(xs[c - 1] + cw[c - 1], GAP, snap)
    }
    let mut ys = vec![0.; rows];
    for r in 1..rows {
        ys[r] = step(ys[r - 1] + rh[r - 1], GAP, snap)
    }
    items
        .iter()
        .enumerate()
        .map(|(n, i)| (i.id, at(xs[n % cols], ys[n / cols], i.bounds)))
        .collect()
}
fn task(items: &[&Item], snap: bool) -> BTreeMap<u64, Bounds> {
    let by: HashMap<u64, &Item> = items.iter().map(|i| (i.id, *i)).collect();
    let mut children: HashMap<u64, Vec<&Item>> = HashMap::new();
    let mut roots = Vec::new();
    for i in items {
        if let Some(p) = i.parent.filter(|p| *p != i.id && by.contains_key(p)) {
            children.entry(p).or_default().push(i)
        } else {
            roots.push(*i)
        }
    }
    // Break malformed cycles at the first unread item, matching reading-order traversal.
    let mut depths = HashMap::new();
    fn mark(
        i: &Item,
        level: usize,
        ch: &HashMap<u64, Vec<&Item>>,
        depths: &mut HashMap<u64, usize>,
    ) {
        if depths.contains_key(&i.id) {
            return;
        }
        depths.insert(i.id, level);
        for child in ch.get(&i.id).into_iter().flatten() {
            mark(child, level + 1, ch, depths);
        }
    }
    for root in &roots {
        mark(root, 0, &children, &mut depths);
    }
    for i in items {
        if !depths.contains_key(&i.id) {
            if let Some(row) = i.parent.and_then(|id| children.get_mut(&id)) {
                row.retain(|child| child.id != i.id);
            }
            roots.push(i);
            mark(i, 0, &children, &mut depths);
        }
    }
    let maxd = depths.values().copied().max().unwrap_or(0);
    let mut widths = vec![0f32; maxd + 1];
    for i in items {
        let d = *depths.get(&i.id).unwrap_or(&0);
        widths[d] = widths[d].max(i.bounds.w)
    }
    let mut xs = vec![0.; widths.len()];
    for d in 1..widths.len() {
        xs[d] = step(xs[d - 1] + widths[d - 1], GAP, snap)
    }
    fn height(
        i: &Item,
        ch: &HashMap<u64, Vec<&Item>>,
        snap: bool,
        cache: &mut HashMap<u64, f32>,
    ) -> f32 {
        if let Some(h) = cache.get(&i.id) {
            return *h;
        }
        let mut bottom = 0.;
        if let Some(cs) = ch.get(&i.id) {
            let mut y = 0.;
            for c in cs {
                bottom = y + height(c, ch, snap, cache);
                y = step(bottom, GAP, snap);
            }
        }
        let h = i.bounds.h.max(bottom);
        cache.insert(i.id, h);
        h
    }
    fn place(
        i: &Item,
        y: f32,
        ch: &HashMap<u64, Vec<&Item>>,
        x: &HashMap<u64, f32>,
        snap: bool,
        cache: &mut HashMap<u64, f32>,
        out: &mut BTreeMap<u64, Bounds>,
    ) {
        out.insert(i.id, at(x[&i.id], y, i.bounds));
        let mut cy = y;
        if let Some(cs) = ch.get(&i.id) {
            for c in cs {
                place(c, cy, ch, x, snap, cache, out);
                cy = step(cy + height(c, ch, snap, cache), GAP, snap)
            }
        }
    }
    let mut out = BTreeMap::new();
    let mut cache = HashMap::new();
    let mut y = 0.;
    let x = depths
        .into_iter()
        .map(|(id, level)| (id, xs[level]))
        .collect();
    for r in roots {
        place(r, y, &children, &x, snap, &mut cache, &mut out);
        y = step(y + height(r, &children, snap, &mut cache), GAP, snap)
    }
    out
}
fn clear_spot(start: (f32, f32), size: (f32, f32), obs: &[Bounds], snap: bool) -> (f32, f32) {
    let sweep = |axis: usize| {
        let (mut x, mut y) = start;
        for _ in 0..=obs.len() {
            let m = Bounds {
                x: x - GAP,
                y: y - GAP,
                w: size.0 + 2. * GAP,
                h: size.1 + 2. * GAP,
            };
            if let Some(o) = obs.iter().find(|o| overlaps(m, **o)) {
                if axis == 0 {
                    x = step(right(*o), GAP, snap)
                } else {
                    y = step(bottom(*o), GAP, snap)
                }
            } else {
                break;
            }
        }
        (x, y)
    };
    let r = sweep(0);
    let d = sweep(1);
    if d.1 - start.1 < r.0 - start.0 { d } else { r }
}
fn place_region(block: Bounds, region: Bounds, obs: &[Bounds], snap: bool) -> Option<(f32, f32)> {
    let l = region.x + GAP;
    let t = region.y + 3. * GAP;
    let w = region.w - 2. * GAP;
    let h = region.h - 4. * GAP;
    if w < block.w || h < block.h {
        return None;
    }
    let inside: Vec<Bounds> = obs
        .iter()
        .copied()
        .filter(|o| overlaps(region, *o))
        .collect();
    let spots = |axis: usize| {
        let len = if axis == 0 { block.w } else { block.h };
        let base = if axis == 0 { l } else { t };
        let far = if axis == 0 { l + w } else { t + h };
        let up = if snap {
            (base / GRID).ceil() * GRID
        } else {
            base.ceil()
        };
        let down = if snap {
            ((far - len) / GRID).floor() * GRID
        } else {
            (far - len).floor()
        };
        let center = snapped(base + (far - base - len) / 2., snap)
            .max(up)
            .min(down);
        let mut v = vec![up, down, center];
        for o in &inside {
            let (edge, pos) = if axis == 0 {
                (right(*o), o.x)
            } else {
                (bottom(*o), o.y)
            };
            let a = step(edge, GAP, snap).ceil();
            let raw = pos - GAP - len;
            let b = if snap {
                (raw / GRID).floor() * GRID
            } else {
                raw.floor()
            };
            v.extend([a, b]);
        }
        v.retain(|x| *x >= up && *x <= down);
        v.sort_by(|a, b| cmp_f(*a, *b));
        v.dedup_by(|a, b| *a == *b);
        (center, v)
    };
    let (cx, xs) = spots(0);
    let (cy, ys) = spots(1);
    let mut best = None;
    for y in ys {
        for x in &xs {
            let dist = (*x - cx).powi(2) + (y - cy).powi(2);
            if best.is_some_and(|(_, _, d): (f32, f32, f32)| dist >= d) {
                continue;
            }
            let margin = Bounds {
                x: *x - GAP,
                y: y - GAP,
                w: block.w + 2. * GAP,
                h: block.h + 2. * GAP,
            };
            if inside.iter().any(|o| overlaps(margin, *o)) {
                continue;
            }
            best = Some((*x, y, dist))
        }
    }
    best.map(|(x, y, _)| (x - block.x, y - block.y))
}
#[cfg(test)]
fn has_overlap(out: &BTreeMap<u64, Bounds>) -> bool {
    let v: Vec<_> = out.values().copied().collect();
    for i in 0..v.len() {
        for j in i + 1..v.len() {
            if overlaps(v[i], v[j]) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: u64, x: f32, y: f32, w: f32, h: f32) -> Item {
        Item {
            id,
            bounds: Bounds { x, y, w, h },
            parent: None,
            status: "working".into(),
            project: "/p".into(),
            started: id as i64,
        }
    }
    #[test]
    fn idempotent() {
        let a = vec![
            item(1, 80., 0., 50., 40.),
            item(2, 0., 0., 60., 40.),
            item(3, 0., 80., 40., 50.),
        ];
        let first = arrange(&a, Mode::Grid, &[], true, None).unwrap();
        let b: Vec<_> = a
            .iter()
            .map(|i| Item {
                bounds: first[&i.id],
                ..i.clone()
            })
            .collect();
        assert_eq!(first, arrange(&b, Mode::Grid, &[], true, None).unwrap());
    }
    #[test]
    fn parent_child_rightward() {
        let mut a = vec![item(1, 0., 0., 50., 40.), item(2, 20., 10., 30., 30.)];
        a[1].parent = Some(1);
        let out = arrange(&a, Mode::Task, &[], false, None).unwrap();
        assert!(out[&2].x > out[&1].x);
        assert_eq!(out[&2].y, out[&1].y);
    }
    #[test]
    fn avoids_obstacle() {
        let a = vec![item(1, 0., 0., 40., 40.), item(2, 50., 0., 40., 40.)];
        let obstacle = Bounds {
            x: -10.,
            y: -10.,
            w: 150.,
            h: 100.,
        };
        let out = arrange(&a, Mode::Grid, &[obstacle], false, None).unwrap();
        for b in out.values() {
            assert!(!overlaps(*b, obstacle));
        }
    }
    #[test]
    fn region_no_space() {
        let a = vec![item(1, 0., 0., 100., 100.), item(2, 0., 0., 100., 100.)];
        assert!(
            arrange(
                &a,
                Mode::Grid,
                &[],
                false,
                Some(Bounds {
                    x: 0.,
                    y: 0.,
                    w: 100.,
                    h: 100.
                })
            )
            .is_none()
        );
    }
    #[test]
    fn no_overlapping_output() {
        let a = vec![
            item(1, 0., 0., 45., 30.),
            item(2, 0., 0., 50., 35.),
            item(3, 0., 0., 55., 40.),
            item(4, 0., 0., 60., 45.),
        ];
        let out = arrange(&a, Mode::Status, &[], false, None).unwrap();
        assert!(!has_overlap(&out));
    }
}

#[test]
fn regression_try_narrow_region_and_preserve_root() {
    let mut pair = (1..=2)
        .map(|id| Item {
            id,
            parent: None,
            status: String::new(),
            project: "/".into(),
            started: 0,
            bounds: Bounds {
                x: -55.,
                y: 8.,
                w: 101.,
                h: 79.,
            },
        })
        .collect::<Vec<_>>();
    let zone = Bounds {
        x: 0.,
        y: 0.,
        w: 160.,
        h: 300.,
    };
    let inside = arrange(&pair, Mode::Grid, &[], true, Some(zone)).unwrap();
    assert_eq!(inside[&1].x, inside[&2].x);
    assert_eq!(inside[&2].y - inside[&1].y, 100.);
    pair[1].project.clear();
    assert_eq!(group_key(&pair[0], Mode::Project), "0/");
    assert!(
        arrange(
            &pair,
            Mode::Grid,
            &[],
            true,
            Some(Bounds {
                x: 1.,
                w: 141.,
                ..zone
            })
        )
        .is_none()
    );
    assert_eq!(snapped(-55., true), -50.);
}
#[test]
fn regression_tree_does_not_add_a_trailing_child_gap() {
    let tree = [1, 2, 3].map(|id| Item {
        id,
        parent: (id == 2).then_some(1),
        status: String::new(),
        project: String::new(),
        started: 0,
        bounds: Bounds {
            x: 0.,
            y: 0.,
            w: 20.,
            h: 77.,
        },
    });
    let out = arrange(&tree, Mode::Task, &[], true, None).unwrap();
    assert_eq!(out[&3].y, 100.);
    assert_eq!(out[&2].x, 40.);
}
