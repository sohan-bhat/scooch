//! The strips of real background under each sliding thing, the caps that keep a slide clean and the squares a model heals.

use super::things::{line_extreme, Thing};

pub const SEAM: i32 = 72;
pub const WINDOW: usize = 512;
const SOLID: u8 = 25;
const GROW: i32 = 15;
const EXTRA: i32 = 40;
const CLIP: i32 = 20;
const BAND: i32 = 24;
const CLEAR: i32 = 16;
const STEP: i32 = 8;
const LEAST: i32 = 32;
const WHOLE: i32 = 320;
const ORDER: f32 = 0.15;
const SMOOTH: usize = 80;
const TOGETHER: usize = 64;

/// The place a thing's cut can uncover. Row `k` belongs to picture row `y0 + k` and spans `left[k]` to `right[k]`, with `low` and `high` the smooth borders that stay outside the ragged span.
pub struct Hole {
    pub y0: usize,
    pub left: Vec<i32>,
    pub right: Vec<i32>,
    low: Vec<f32>,
    high: Vec<f32>,
    slack: i32,
    reach: (i32, i32),
    inner: (i32, i32),
    depth: f32,
    pinned: bool,
}

/// How a thing's place is filled. `Two` holds the width of the strip at the left and at the right border, and `Whole` fills the place from one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Stay,
    Two { left: i32, right: i32 },
    Whole { from_right: bool },
}

fn filtered(values: &[f32], r: usize, greatest: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; values.len()];
    line_extreme(values, r, greatest, &mut out);
    out
}

fn evened(values: &[f32], r: usize) -> Vec<f32> {
    let n = values.len() as isize;
    let at = |i: isize| values[i.clamp(0, n - 1) as usize] as f64;
    (0..n)
        .map(|i| {
            ((i - r as isize..=i + r as isize).map(at).sum::<f64>() / (2 * r + 1) as f64) as f32
        })
        .collect()
}

fn border(values: &[f32], outward: f32) -> Vec<f32> {
    let r = SMOOTH.min(values.len() / 4).max(1);
    let hull = filtered(values, r, outward > 0.0);
    let half = (r / 2).max(1);
    evened(&evened(&hull, half), half)
        .iter()
        .map(|v| v + 2.0 * outward)
        .collect()
}

impl Hole {
    /// The hole of a thing: its matte above 25 of 255, grown by 15 pixels.
    pub fn of(thing: &Thing, w: usize, h: usize) -> Option<Hole> {
        let mut first = vec![f32::MAX; thing.height];
        let mut last = vec![f32::MIN; thing.height];
        for (k, row) in thing.alpha.chunks_exact(thing.width).enumerate() {
            if let Some(a) = row.iter().position(|&v| v > SOLID) {
                let b = row.iter().rposition(|&v| v > SOLID).unwrap_or(a);
                first[k] = (thing.x + a) as f32;
                last[k] = (thing.x + b + 1) as f32;
            }
        }
        let top = first.iter().position(|&v| v < f32::MAX)?;
        let low_row = first.iter().rposition(|&v| v < f32::MAX)? + 1;
        let grow = GROW as usize;
        let y0 = (thing.y + top).saturating_sub(grow);
        let y1 = h.min(thing.y + low_row + grow);
        let pad = |values: &[f32], fill: f32| -> Vec<f32> {
            (y0..y1)
                .map(|y| {
                    if y >= thing.y && y < thing.y + thing.height {
                        values[y - thing.y]
                    } else {
                        fill
                    }
                })
                .collect()
        };
        let mut left = filtered(&pad(&first, f32::MAX), grow, false);
        let mut right = filtered(&pad(&last, f32::MIN), grow, true);
        for k in 0..left.len() {
            if left[k] == f32::MAX || right[k] == f32::MIN {
                let from = if k == 0 {
                    (first[top], last[top])
                } else {
                    (left[k - 1] + GROW as f32, right[k - 1] - GROW as f32)
                };
                (left[k], right[k]) = from;
            }
            left[k] = (left[k] - GROW as f32).max(0.0);
            right[k] = (right[k] + GROW as f32).min(w as f32);
        }
        let (low, high) = (border(&left, -1.0), border(&right, 1.0));
        let over =
            |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(p, q)| p - q).fold(0.0f32, f32::max);
        let slack = over(&left, &low).max(over(&high, &right)).ceil() as i32;
        let reach = (
            left.iter().copied().fold(f32::MAX, f32::min) as i32,
            right.iter().copied().fold(f32::MIN, f32::max) as i32,
        );
        Some(Hole {
            y0,
            left: left.iter().map(|&v| v as i32).collect(),
            right: right.iter().map(|&v| v as i32).collect(),
            low,
            high,
            slack,
            reach,
            inner: (thing.x as i32, (thing.x + thing.width) as i32),
            depth: thing.depth,
            pinned: thing.pinned,
        })
    }

    fn row(&self, y: usize) -> Option<(i32, i32)> {
        let k = y.checked_sub(self.y0)?;
        Some((*self.left.get(k)?, *self.right.get(k)?))
    }

    fn outer(&self, k: usize, w: i32) -> (i32, i32) {
        (
            (self.low[k].floor() as i32).max(0),
            (self.high[k].ceil() as i32).min(w),
        )
    }
}

fn free(
    holes: &[Hole],
    counts: &dyn Fn(usize) -> bool,
    y: usize,
    from: i32,
    rightward: bool,
    w: i32,
) -> i32 {
    let mut room = if rightward { w - from } else { from };
    for (j, other) in holes.iter().enumerate() {
        let Some((l, r)) = other.row(y).filter(|_| counts(j)) else {
            continue;
        };
        if rightward && r > from {
            room = room.min(l - from);
        } else if !rightward && l < from {
            room = room.min(from - r);
        }
    }
    room.max(0)
}

/// The fill of thing `i` and its largest clean shift to the left and to the right, in steps of 8 pixels. `whole` says which farther things are already filled whole, since those leave no trace in the ground.
///
/// A cap is the least of four widths. Half of the thing's narrowest row less 40 pixels and the border slack, so both strips fit under the thing. The real background on the far side that holds no other thing in any row, plus the 72 pixel seam, less 40 pixels, the slack and 16 pixels of clearance. The room to the picture edge. And the gap to a thing whose depth lies within 0.15, where the order is unclear. A cap under 32 pixels is 0. A thing at most 320 pixels wide whose strips do not fit is filled whole from the side with more real background and slides at most its own width.
pub fn decide(holes: &[Hole], whole: &[bool], i: usize, w: usize) -> (Mode, i32, i32) {
    let hole = &holes[i];
    let w = w as i32;
    if hole.pinned {
        return (Mode::Stay, 0, 0);
    }
    let counts = |j: usize| j != i && !(j < i && whole[j]);
    let spans: Vec<(i32, i32)> = (0..hole.left.len()).map(|k| hole.outer(k, w)).collect();
    let narrow = spans.iter().map(|(a, b)| b - a).min().unwrap_or(0);
    let wide = spans.iter().map(|(a, b)| b - a).max().unwrap_or(0);
    let side = |rightward: bool| {
        spans
            .iter()
            .enumerate()
            .map(|(k, &(a, b))| {
                free(
                    holes,
                    &counts,
                    hole.y0 + k,
                    if rightward { b } else { a },
                    rightward,
                    w,
                )
            })
            .min()
            .unwrap_or(0)
    };
    let (free_left, free_right) = (side(false), side(true));
    let (mut limit_left, mut limit_right) = (hole.inner.0, w - hole.inner.1);
    for (j, other) in holes.iter().enumerate() {
        let apart = other.y0 >= hole.y0 + hole.left.len() || hole.y0 >= other.y0 + other.left.len();
        if j == i || apart || (other.depth - hole.depth).abs() >= ORDER {
            continue;
        }
        if other.reach.0 >= hole.reach.1 {
            limit_right = limit_right.min(other.reach.0 - hole.reach.1);
        } else if other.reach.1 <= hole.reach.0 {
            limit_left = limit_left.min(hole.reach.0 - other.reach.1);
        } else {
            (limit_left, limit_right) = (0, 0);
        }
    }
    let snap = |v: i32| if v < LEAST { 0 } else { v / STEP * STEP };
    let half = narrow / 2 - EXTRA - hole.slack;
    let real = |room: i32| room + SEAM - EXTRA - hole.slack - CLEAR;
    let left = snap(half.min(real(free_left)).min(limit_left));
    let right = snap(half.min(real(free_right)).min(limit_right));
    if left + right > 0 {
        let strip = |cap: i32| if cap > 0 { cap + EXTRA + hole.slack } else { 0 };
        return (
            Mode::Two {
                left: strip(right),
                right: strip(left),
            },
            left,
            right,
        );
    }
    let carried = (wide - 2 * SEAM).max(0) + CLEAR;
    let (left, right) = (snap(wide.min(limit_left)), snap(wide.min(limit_right)));
    if wide <= WHOLE && free_left.max(free_right) >= carried && left + right > 0 {
        return (
            Mode::Whole {
                from_right: free_right >= free_left,
            },
            left,
            right,
        );
    }
    (Mode::Stay, 0, 0)
}

