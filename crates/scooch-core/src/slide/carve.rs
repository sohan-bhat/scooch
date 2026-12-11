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

/// Paints the strips of one hole into the ground and marks every pixel a model heals.
pub fn carve(ground: &mut [u8], heal: &mut [u8], w: usize, h: usize, hole: &Hole, mode: Mode) {
    match mode {
        Mode::Stay => {}
        Mode::Two { left, right } => {
            if left > 0 {
                strip(ground, heal, w, h, hole, false, Some(left));
            }
            if right > 0 {
                strip(ground, heal, w, h, hole, true, Some(right));
            }
        }
        Mode::Whole { from_right } => strip(ground, heal, w, h, hole, !from_right, None),
    }
}

fn strip(
    ground: &mut [u8],
    heal: &mut [u8],
    w: usize,
    h: usize,
    hole: &Hole,
    flip: bool,
    width: Option<i32>,
) {
    let wi = w as i32;
    let rows = hole.left.len();
    let px = |u: i32| {
        if flip {
            (wi - 1 - u) as usize
        } else {
            u as usize
        }
    };
    let turn = |a: &[i32], b: &[i32]| -> Vec<i32> {
        if flip {
            b.iter().map(|v| wi - v).collect()
        } else {
            a.to_vec()
        }
    };
    let (l, r) = (turn(&hole.left, &hole.right), turn(&hole.right, &hole.left));
    let (lo, hi): (Vec<f32>, Vec<f32>) = if flip {
        (
            hole.high.iter().map(|v| w as f32 - v).collect(),
            hole.low.iter().map(|v| w as f32 - v).collect(),
        )
    } else {
        (hole.low.clone(), hole.high.clone())
    };
    let as_f32 = |v: &[i32]| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
    let near_left = filtered(&as_f32(&l), CLIP as usize, false);
    let near_right = filtered(&as_f32(&r), CLIP as usize, true);
    let mut edges: Vec<(usize, i32, i32)> = Vec::new();
    for k in 0..rows {
        let y = hole.y0 + k;
        let lsi = (lo[k].floor() as i32).max(0);
        let rse = (hi[k].ceil() as i32).min(wi);
        let start = lsi.max(near_left[k] as i32 - CLIP);
        let end = match width {
            Some(width) => (lsi + width).min(r[k]),
            None => rse.min(near_right[k] as i32 + CLIP),
        }
        .min(wi);
        if end <= start {
            continue;
        }
        let line = ground[y * w * 3..(y + 1) * w * 3].to_vec();
        let marks = heal[y * w..(y + 1) * w].to_vec();
        let cs = (lsi + SEAM).min(rse);
        let shift = (hi[k] - cs as f32).max(0.0);
        let stop = if width.is_none() {
            (rse - SEAM).max(cs)
        } else {
            end
        };
        let one_seam = width.is_none() && stop < cs + 5;
        let read = |at: f32| -> ([f32; 3], bool) {
            let base = at.floor();
            let (i0, t) = ((base as i32).clamp(0, wi - 1), at - base);
            let i1 = (i0 + 1).min(wi - 1);
            let (a, b) = (px(i0) * 3, px(i1) * 3);
            let mix = |c: usize| line[a + c] as f32 * (1.0 - t) + line[b + c] as f32 * t;
            (
                [mix(0), mix(1), mix(2)],
                marks[px(i0)] != 0 || (t > 0.0 && marks[px(i1)] != 0),
            )
        };
        let mean = |from: i32, moved: f32| -> Option<[f32; 3]> {
            let cells: Vec<[f32; 3]> = (from..from + 5)
                .filter(|u| (0..wi).contains(u))
                .map(|u| read(u as f32 + moved).0)
                .collect();
            let n = cells.len() as f32;
            (!cells.is_empty())
                .then(|| [0, 1, 2].map(|c| cells.iter().map(|v| v[c]).sum::<f32>() / n))
        };
        let mut put = |u: i32, value: [f32; 3], healed: bool| {
            let at = y * w + px(u);
            for c in 0..3 {
                ground[at * 3 + c] = (value[c] + 0.5).clamp(0.0, 255.0) as u8;
            }
            heal[at] = healed as u8;
        };
        let blend =
            |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|c| a[c] * (1.0 - t) + b[c] * t);
        let before = mean(lsi - 5, 0.0);
        if one_seam {
            let after = mean(rse, 0.0).or(before).unwrap_or([0.0; 3]);
            let before = before.unwrap_or(after);
            for u in start..end {
                put(
                    u,
                    blend(
                        before,
                        after,
                        ((u - lsi) as f32 + 0.5) / (rse - lsi).max(1) as f32,
                    ),
                    true,
                );
            }
            continue;
        }
        let first = mean(cs, shift).unwrap_or([0.0; 3]);
        let before = before.unwrap_or(first);
        for u in start..cs.min(end) {
            put(
                u,
                blend(
                    before,
                    first,
                    ((u - lsi) as f32 + 0.5) / (cs - lsi).max(1) as f32,
                ),
                true,
            );
        }
        let (from, to) = (cs.max(start), stop.min(end));
        for u in from..to {
            let (value, healed) = read(u as f32 + shift);
            put(u, value, healed);
        }
        if width.is_none() {
            let last = mean(stop - 5, shift).unwrap_or(first);
            let after = mean(rse, 0.0).unwrap_or(last);
            for u in stop.max(start)..end {
                put(
                    u,
                    blend(
                        last,
                        after,
                        ((u - stop) as f32 + 0.5) / (rse - stop).max(1) as f32,
                    ),
                    true,
                );
            }
        }
        if to <= from {
            continue;
        }
        let mut open = |a: i32, b: i32| {
            if from < a.min(to) {
                edges.push((y, from, a.min(to)));
            }
            if b.max(from) < to {
                edges.push((y, b.max(from), to));
            }
        };
        if y > 0 {
            let (a, b) = if k > 0 { (l[k - 1], r[k - 1]) } else { (0, 0) };
            open(a, b);
        }
        if y + 1 < h {
            let (a, b) = if k + 1 < rows {
                (l[k + 1], r[k + 1])
            } else {
                (0, 0)
            };
            open(a, b);
        }
        if start > cs {
            edges.push((y, start, start + 1));
        }
        if width.is_none() && end < stop {
            edges.push((y, end - 1, end));
        }
    }
    for (y, a, b) in edges {
        let (xa, xb) = if flip { (wi - b, wi - a) } else { (a, b) };
        let (xa, xb) = ((xa - BAND).max(0) as usize, (xb + BAND).min(wi) as usize);
        for yy in y.saturating_sub(BAND as usize)..(y + BAND as usize + 1).min(h) {
            heal[yy * w + xa..yy * w + xb].fill(1);
        }
    }
}

/// The top left corner of every square that together cover the heal mask, in rows half a square apart.
pub fn squares(heal: &[u8], w: usize, h: usize) -> Vec<(usize, usize)> {
    let mut tops: Vec<usize> = (0..h.saturating_sub(WINDOW)).step_by(WINDOW / 2).collect();
    tops.push(h.saturating_sub(WINDOW));
    let most = w.saturating_sub(WINDOW);
    let mut out: Vec<(usize, usize)> = Vec::new();
    for top in tops {
        let rows = top..(top + WINDOW).min(h);
        let marked: Vec<usize> = (0..w)
            .filter(|&x| rows.clone().any(|y| heal[y * w + x] != 0))
            .collect();
        let mut groups: Vec<(usize, usize)> = Vec::new();
        for x in marked {
            match groups.last_mut() {
                Some(group) if x < group.1 + TOGETHER => group.1 = x + 1,
                _ => groups.push((x, x + 1)),
            }
        }
        for (a, b) in groups {
            let lefts: Vec<usize> = if b - a <= WINDOW * 7 / 10 {
                vec![((a + b) / 2).saturating_sub(WINDOW / 2).min(most)]
            } else {
                let (first, last) = (
                    a.saturating_sub(WINDOW / 4).min(most),
                    (b + WINDOW / 4).saturating_sub(WINDOW).min(most),
                );
                let n = ((last - first).div_ceil(WINDOW / 2) + 1).max(2);
                (0..n)
                    .map(|i| first + (last - first) * i / (n - 1))
                    .collect()
            };
            for left in lefts {
                if !out.contains(&(left, top)) {
                    out.push((left, top));
                }
            }
        }
    }
    out
}

/// The picture and the heal mask inside one square, with the picture's edge repeated where the picture is smaller.
pub fn square(
    ground: &[u8],
    heal: &[u8],
    w: usize,
    h: usize,
    left: usize,
    top: usize,
) -> (Vec<u8>, Vec<u8>) {
    let mut rgb = Vec::with_capacity(WINDOW * WINDOW * 3);
    let mut mask = Vec::with_capacity(WINDOW * WINDOW);
    for j in 0..WINDOW {
        let y = (top + j).min(h - 1);
        for i in 0..WINDOW {
            let x = (left + i).min(w - 1);
            rgb.extend_from_slice(&ground[(y * w + x) * 3..(y * w + x) * 3 + 3]);
            let inside = top + j < h && left + i < w;
            mask.push(if inside && heal[y * w + x] != 0 {
                255
            } else {
                0
            });
        }
    }
    (rgb, mask)
}

/// Writes the healed squares into the ground. Where squares overlap, each counts most near its centre.
pub fn mend(
    ground: &mut [u8],
    heal: &[u8],
    w: usize,
    h: usize,
    corners: &[(usize, usize)],
    healed: &[&[u8]],
) {
    let mut starts = Vec::with_capacity(h + 1);
    let mut total = 0usize;
    for row in heal.chunks_exact(w) {
        starts.push(total);
        total += row.iter().filter(|&&v| v != 0).count();
    }
    let mut sums = vec![[0.0f32; 4]; total];
    let weight: Vec<f32> = (0..WINDOW)
        .map(|i| {
            let edge = (i as f32 + 0.5).min(WINDOW as f32 - i as f32 - 0.5) / (WINDOW as f32 / 2.0);
            (edge * 2.0).clamp(0.02, 1.0)
        })
        .collect();
    for (&(left, top), pixels) in corners.iter().zip(healed) {
        if pixels.len() != WINDOW * WINDOW * 3 {
            continue;
        }
        for j in 0..WINDOW.min(h - top) {
            let row = &heal[(top + j) * w..(top + j + 1) * w];
            let mut slot = starts[top + j] + row[..left].iter().filter(|&&v| v != 0).count();
            for i in 0..WINDOW.min(w - left) {
                if row[left + i] == 0 {
                    continue;
                }
                let share = weight[i] * weight[j];
                let at = (j * WINDOW + i) * 3;
                for c in 0..3 {
                    sums[slot][c] += pixels[at + c] as f32 * share;
                }
                sums[slot][3] += share;
                slot += 1;
            }
        }
    }
    let marked = heal
        .iter()
        .enumerate()
        .filter(|(_, &v)| v != 0)
        .map(|(at, _)| at);
    for (at, sum) in marked.zip(&sums) {
        if sum[3] > 0.0 {
            for c in 0..3 {
                ground[at * 3 + c] = (sum[c] / sum[3] + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
}
