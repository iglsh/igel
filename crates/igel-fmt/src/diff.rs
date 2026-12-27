//! What differs between two texts, line by line.

use std::fmt;

/// Lines without a change shown around the changes.
const CONTEXT: usize = 3;
/// With more changed lines than this, all of them are shown as one change.
const MAX_CHANGES: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffLine<'a> {
    Same(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

/// Changes close to each other, with the lines around them.
#[derive(Debug, PartialEq, Eq)]
pub struct Hunk<'a> {
    /// The first line in the old text, from 1.
    pub line: usize,
    pub lines: Vec<DiffLine<'a>>,
}

impl fmt::Display for DiffLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiffLine::Same(line) => write!(f, " {line}"),
            DiffLine::Removed(line) => write!(f, "-{line}"),
            DiffLine::Added(line) => write!(f, "+{line}"),
        }
    }
}

pub fn diff<'a>(old: &'a str, new: &'a str) -> Vec<Hunk<'a>> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let lines = diff_lines(&split(old), &split(new));
    let mut line = 1;
    let mut start = 0;
    while start < lines.len() {
        if let DiffLine::Same(_) = lines[start] {
            line += 1;
            start += 1;
            continue;
        }
        let before = start.min(CONTEXT);
        // The end of the changes that are not further apart than their contexts together.
        let mut end = start;
        let mut same = 0;
        for (i, entry) in lines.iter().enumerate().skip(start) {
            if let DiffLine::Same(_) = entry {
                same += 1;
                if same > 2 * CONTEXT {
                    break;
                }
            } else {
                same = 0;
                end = i + 1;
            }
        }
        let shown = &lines[start - before..(end + CONTEXT).min(lines.len())];
        hunks.push(Hunk {
            line: line - before,
            lines: shown.to_vec(),
        });
        line += lines[start..end]
            .iter()
            .filter(|line| !matches!(line, DiffLine::Added(_)))
            .count();
        start = end;
    }
    hunks
}

fn split(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

fn diff_lines<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<DiffLine<'a>> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (&old[prefix..], &new[prefix..]);
    let ends = old_rest.iter().rev().zip(new_rest.iter().rev());
    let suffix = ends.take_while(|(a, b)| a == b).count();
    let old_middle = &old_rest[..old_rest.len() - suffix];
    let new_middle = &new_rest[..new_rest.len() - suffix];

    let mut lines: Vec<DiffLine> = old[..prefix].iter().map(|l| DiffLine::Same(l)).collect();
    match shortest_edit(old_middle, new_middle) {
        Some(middle) => lines.extend(middle),
        None => {
            lines.extend(old_middle.iter().map(|l| DiffLine::Removed(l)));
            lines.extend(new_middle.iter().map(|l| DiffLine::Added(l)));
        }
    }
    lines.extend(
        old_rest[old_middle.len()..]
            .iter()
            .map(|l| DiffLine::Same(l)),
    );
    lines
}

/// Myers' algorithm: the furthest that is reached on each diagonal `k = x - y` with `d` changes.
fn shortest_edit<'a>(old: &[&'a str], new: &[&'a str]) -> Option<Vec<DiffLine<'a>>> {
    let max = (old.len() + new.len()).min(MAX_CHANGES);
    let is_down = |reached: &[usize], k: isize, d: isize, at: &dyn Fn(isize) -> usize| {
        k == -d || (k != d && reached[at(k - 1)] < reached[at(k + 1)])
    };
    let mut reached = vec![0usize; 3];
    let mut trace = Vec::new();
    for d in 0..=max as isize {
        // One more on both sides than the diagonals of this round.
        let at = |k: isize| (k + d + 1) as usize;
        let mut is_done = false;
        for k in (-d..=d).step_by(2) {
            let mut x = if is_down(&reached, k, d, &at) {
                reached[at(k + 1)]
            } else {
                reached[at(k - 1)] + 1
            };
            let mut y = (x as isize - k) as usize;
            while x < old.len() && y < new.len() && old[x] == new[y] {
                x += 1;
                y += 1;
            }
            reached[at(k)] = x;
            if x >= old.len() && y >= new.len() {
                is_done = true;
                break;
            }
        }
        if is_done {
            trace.push(reached);
            return Some(backtrack(old, new, &trace));
        }
        let mut wider = Vec::with_capacity(reached.len() + 2);
        wider.push(0);
        wider.extend_from_slice(&reached);
        wider.push(0);
        trace.push(std::mem::replace(&mut reached, wider));
    }
    None
}

fn backtrack<'a>(old: &[&'a str], new: &[&'a str], trace: &[Vec<usize>]) -> Vec<DiffLine<'a>> {
    let mut lines = Vec::new();
    let (mut x, mut y) = (old.len(), new.len());
    for d in (1..trace.len()).rev() {
        let before = &trace[d - 1];
        let d = d as isize;
        let k = x as isize - y as isize;
        // Those of the round before, whose diagonals go from `-(d - 1)` to `d - 1`.
        let get = |k: isize| {
            usize::try_from(k + d)
                .ok()
                .and_then(|i| before.get(i).copied())
        };
        let down = get(k + 1).filter(|_| k < d - 1);
        let right = get(k - 1).filter(|_| k > -(d - 1));
        let is_down = k == -d || (k != d && right < down);
        let (start_x, previous_k) = if is_down {
            (down.unwrap_or(0), k + 1)
        } else {
            (right.unwrap_or(0), k - 1)
        };
        let start_y = (start_x as isize - previous_k) as usize;
        let changed_x = if is_down { start_x } else { start_x + 1 };
        while x > changed_x {
            x -= 1;
            lines.push(DiffLine::Same(old[x]));
        }
        lines.push(if is_down {
            DiffLine::Added(new[start_y])
        } else {
            DiffLine::Removed(old[start_x])
        });
        (x, y) = (start_x, start_y);
    }
    lines.extend(old[..x].iter().rev().map(|l| DiffLine::Same(l)));
    lines.reverse();
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_changes_with_context() {
        let old = "a\nb\n1\nc\nd\ne\nf\ng\nh\ni\n2\n";
        let new = "a\nb\nc\nd\ne\nf\ng\nh\ni\n3\n";
        let hunks = diff(old, new);
        let text = |hunk: &Hunk| {
            let lines: Vec<String> = hunk.lines.iter().map(ToString::to_string).collect();
            lines.join("|")
        };
        assert_eq!(hunks.len(), 2);
        assert_eq!(
            (hunks[0].line, text(&hunks[0])),
            (1, " a| b|-1| c| d| e".into())
        );
        assert_eq!(
            (hunks[1].line, text(&hunks[1])),
            (8, " g| h| i|-2|+3".into())
        );
        assert!(diff(old, old).is_empty());
    }

    #[test]
    fn is_shortest_and_leads_from_old_to_new() {
        let mut seed = 1u32;
        let mut random = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        for _ in 0..3000 {
            let mut lines = || {
                let len = random(9);
                (0..len)
                    .map(|_| ["a", "b", "c"][random(3) as usize])
                    .collect::<Vec<_>>()
            };
            let (old, new) = (lines(), lines());
            let edit = shortest_edit(&old, &new).unwrap();
            let side = |is_old: bool| -> Vec<&str> {
                let lines = edit.iter().filter_map(|line| match line {
                    DiffLine::Same(l) => Some(*l),
                    DiffLine::Removed(l) => is_old.then_some(*l),
                    DiffLine::Added(l) => (!is_old).then_some(*l),
                });
                lines.collect()
            };
            assert_eq!(side(true), old);
            assert_eq!(side(false), new);

            let mut common = vec![vec![0; new.len() + 1]; old.len() + 1];
            for i in 0..old.len() {
                for j in 0..new.len() {
                    common[i + 1][j + 1] = if old[i] == new[j] {
                        common[i][j] + 1
                    } else {
                        common[i][j + 1].max(common[i + 1][j])
                    };
                }
            }
            let same = edit
                .iter()
                .filter(|l| matches!(l, DiffLine::Same(_)))
                .count();
            assert_eq!(same, common[old.len()][new.len()], "{old:?} {new:?}");
        }
    }
}
