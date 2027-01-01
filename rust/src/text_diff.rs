const LINE_LIMIT: usize = 20_000;
const EDIT_LIMIT: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Same(usize, usize),
    Added(usize),
    Removed(usize),
    Skip(usize),
}

/// Produces a context-limited diff using 1-based line indices.
pub fn rows(before: &[&str], after: &[&str], context: usize) -> Option<Vec<Row>> {
    if before.len() > LINE_LIMIT || after.len() > LINE_LIMIT {
        return None;
    }

    let mut prefix = 0;
    while prefix < before.len() && prefix < after.len() && before[prefix] == after[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < before.len() - prefix
        && suffix < after.len() - prefix
        && before[before.len() - 1 - suffix] == after[after.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let left = &before[prefix..before.len() - suffix];
    let right = &after[prefix..after.len() - suffix];
    let script = edit_script(left, right)?;
    let mut all = Vec::with_capacity(prefix + script.len() + suffix);
    for i in 0..prefix {
        all.push(Row::Same(i + 1, i + 1));
    }
    let (mut bi, mut ai) = (prefix, prefix);
    for op in script {
        match op {
            Op::Same => {
                all.push(Row::Same(bi + 1, ai + 1));
                bi += 1;
                ai += 1;
            }
            Op::Added => {
                all.push(Row::Added(ai + 1));
                ai += 1;
            }
            Op::Removed => {
                all.push(Row::Removed(bi + 1));
                bi += 1;
            }
        }
    }
    for i in (0..suffix).rev() {
        all.push(Row::Same(before.len() - i, after.len() - i));
    }

    let mut marked = 0;
    let mut keep = vec![false; all.len()];
    for (i, row) in all.iter().enumerate() {
        if !matches!(row, Row::Same(_, _)) {
            let start = i.saturating_sub(context).max(marked);
            let end = i.saturating_add(context).min(all.len().saturating_sub(1));
            if start <= end {
                keep[start..=end].fill(true);
                marked = end + 1;
            }
        }
    }
    let mut result = Vec::new();
    let mut skipped = 0;
    for (row, show) in all.into_iter().zip(keep) {
        if show {
            if skipped != 0 {
                result.push(Row::Skip(skipped));
                skipped = 0;
            }
            result.push(row);
        } else {
            skipped += 1;
        }
    }
    if skipped != 0 {
        result.push(Row::Skip(skipped));
    }
    Some(result)
}

#[derive(Clone, Copy)]
enum Op {
    Same,
    Added,
    Removed,
}

fn edit_script(before: &[&str], after: &[&str]) -> Option<Vec<Op>> {
    let (n, m) = (before.len(), after.len());
    if n == 0 || m == 0 {
        if n + m > EDIT_LIMIT {
            return None;
        }
        let mut ops = vec![Op::Removed; n];
        ops.extend(std::iter::repeat_n(Op::Added, m));
        return Some(ops);
    }

    if n.abs_diff(m) > EDIT_LIMIT {
        return None;
    }
    let max = (n + m).min(EDIT_LIMIT);
    let offset = max + 1;
    let mut frontier = vec![0isize; 2 * max + 3];
    let mut trace: Vec<Vec<u16>> = Vec::new();
    for depth in 0..=max {
        // Only the previous depth's diagonals are used to reconstruct the edit script.
        trace.push(if depth == 0 {
            vec![]
        } else {
            frontier[offset + 1 - depth..offset + depth]
                .iter()
                .step_by(2)
                .map(|n| *n as u16)
                .collect()
        });
        let d = depth as isize;
        for diagonal in (-d..=d).step_by(2) {
            let k = diagonal;
            let index = (offset as isize + k) as usize;
            let down =
                diagonal == -d || (diagonal != d && frontier[index - 1] < frontier[index + 1]);
            let mut x = if down {
                frontier[index + 1]
            } else {
                frontier[index - 1] + 1
            };
            let mut y = x - k;
            while x < n as isize && y < m as isize && before[x as usize] == after[y as usize] {
                x += 1;
                y += 1;
            }
            frontier[index] = x;
            if x >= n as isize && y >= m as isize {
                return Some(backtrack(&trace, before, after, depth));
            }
        }
    }
    None
}

fn backtrack(trace: &[Vec<u16>], before: &[&str], after: &[&str], depth: usize) -> Vec<Op> {
    let (mut x, mut y) = (before.len() as isize, after.len() as isize);
    let mut ops = Vec::new();
    for step in (1..=depth).rev() {
        let d = step as isize;
        let diagonal = x - y;
        let v = &trace[step];
        let at = |k: isize| v[((d - 1 + k) / 2) as usize] as isize;
        let down = diagonal == -d || (diagonal != d && at(diagonal - 1) < at(diagonal + 1));
        let previous_diagonal = if down { diagonal + 1 } else { diagonal - 1 };
        let previous_x = at(previous_diagonal);
        let previous_y = previous_x - previous_diagonal;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            ops.push(Op::Same);
        }
        if down {
            y -= 1;
            ops.push(Op::Added);
        } else {
            x -= 1;
            ops.push(Op::Removed);
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        ops.push(Op::Same);
    }
    ops.reverse();
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_and_reconstruction() {
        let got = rows(&["a", "old", "z"], &["a", "new", "z"], 9).unwrap();
        assert_eq!(
            got,
            vec![
                Row::Same(1, 1),
                Row::Removed(2),
                Row::Added(2),
                Row::Same(3, 3)
            ]
        );
    }

    #[test]
    fn context_collapses_unchanged_runs() {
        let got = rows(&["0", "1", "2", "3", "4"], &["0", "1", "x", "3", "4"], 0).unwrap();
        assert_eq!(
            got,
            vec![Row::Skip(2), Row::Removed(3), Row::Added(3), Row::Skip(2)]
        );
    }

    #[test]
    fn edit_cap() {
        assert!(rows(&[], &vec!["x"; EDIT_LIMIT + 1], 0).is_none());
    }

    #[test]
    fn large_context_reconstructs_all_lines() {
        let before = ["a", "b", "c"];
        let after = ["a", "x", "c"];
        let got = rows(&before, &after, usize::MAX).unwrap();
        assert_eq!(
            got,
            vec![
                Row::Same(1, 1),
                Row::Removed(2),
                Row::Added(2),
                Row::Same(3, 3)
            ]
        );
    }
}

#[test]
fn compare_all_small_sequences() {
    for a in 1u32..32 {
        for b in 1u32..32 {
            let values = |n: u32| {
                (0..n.ilog2())
                    .map(|bit| if n >> bit & 1 == 1 { "x" } else { "y" })
                    .collect::<Vec<_>>()
            };
            let aa = values(a);
            let bb = values(b);
            let script = rows(&aa, &bb, usize::MAX).unwrap();
            let (mut i, mut j) = (0, 0);
            for m in script {
                match m {
                    Row::Same(x, y) => {
                        i += 1;
                        j += 1;
                        assert_eq!((x, y), (i, j));
                        assert_eq!(aa[x - 1], bb[y - 1])
                    }
                    Row::Added(x) => {
                        j += 1;
                        assert_eq!(x, j)
                    }
                    Row::Removed(x) => {
                        i += 1;
                        assert_eq!(x, i)
                    }
                    Row::Skip(n) => {
                        assert_eq!(&aa[i..i + n], &bb[j..j + n]);
                        i += n;
                        j += n;
                    }
                }
            }
            assert_eq!((i, j), (aa.len(), bb.len()));
        }
    }
}
