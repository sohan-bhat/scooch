//! Near things from a depth grid, each with a matte sharpened against the picture.

use image::RgbImage;
use std::collections::VecDeque;

const PROMINENT: f32 = 0.10;
const WEAK: f32 = 0.05;
const UPRIGHT: f32 = 0.03;
const SUPPORT: f32 = 0.45;
const STRONG: f32 = 0.13;
const SEED_AREA: f32 = 0.0002;
const MIN_AREA: f32 = 0.001;
const SAME_DEPTH: f32 = 0.10;
const JOIN_DEPTH: f32 = 0.05;
const STEP: f32 = 0.05;
const GRID: f32 = 518.0;
const PAD: usize = 48;
const SUB: usize = 4;
const SPREAD: usize = 14;
const BASE: f32 = 50.0;

/// One near thing in picture pixels. `alpha` is the matte inside the box and `depth` the median nearness from 0 to 1.
pub struct Thing {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
    pub depth: f32,
    pub pinned: bool,
}

/// The mean over a square of `2 * r + 1` cells, with the square cut at the borders.
pub fn box_mean(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let stride = w + 1;
    let mut sums = vec![0.0f64; stride * (h + 1)];
    for y in 0..h {
        let mut run = 0.0f64;
        for x in 0..w {
            run += src[y * w + x] as f64;
            sums[(y + 1) * stride + x + 1] = sums[y * stride + x + 1] + run;
        }
    }
    let mut out = vec![0.0f32; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let total = sums[y1 * stride + x1] - sums[y0 * stride + x1] - sums[y1 * stride + x0]
                + sums[y0 * stride + x0];
            out[y * w + x] = (total / ((y1 - y0) * (x1 - x0)) as f64) as f32;
        }
    }
    out
}

/// The least or the greatest value within `r` places of each place of a line.
pub fn line_extreme(line: &[f32], r: usize, greatest: bool, out: &mut [f32]) {
    let n = line.len();
    let better = |a: f32, b: f32| if greatest { a >= b } else { a <= b };
    let mut queue: VecDeque<usize> = VecDeque::new();
    let mut next = 0;
    for (i, slot) in out.iter_mut().enumerate().take(n) {
        while next < n && next <= i + r {
            while queue.back().is_some_and(|&b| better(line[next], line[b])) {
                queue.pop_back();
            }
            queue.push_back(next);
            next += 1;
        }
        while queue.front().is_some_and(|&f| f + r < i) {
            queue.pop_front();
        }
        *slot = queue.front().map_or(line[i], |&f| line[f]);
    }
}

fn rows_extreme(src: &[f32], w: usize, r: usize, greatest: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    for (line, target) in src.chunks_exact(w).zip(out.chunks_exact_mut(w)) {
        line_extreme(line, r, greatest, target);
    }
    out
}

fn columns_extreme(src: &[f32], w: usize, h: usize, r: usize, greatest: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    let (mut line, mut target) = (vec![0.0f32; h], vec![0.0f32; h]);
    for x in 0..w {
        for y in 0..h {
            line[y] = src[y * w + x];
        }
        line_extreme(&line, r, greatest, &mut target);
        for y in 0..h {
            out[y * w + x] = target[y];
        }
    }
    out
}

fn square_extreme(src: &[f32], w: usize, h: usize, r: usize, greatest: bool) -> Vec<f32> {
    columns_extreme(&rows_extreme(src, w, r, greatest), w, h, r, greatest)
}

fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mid = values.len() / 2;
    let (_, upper, _) = values.select_nth_unstable_by(mid, f32::total_cmp);
    let upper = *upper;
    if values.len() % 2 == 1 {
        return upper;
    }
    let lower = values[..mid].iter().copied().fold(f32::MIN, f32::max);
    (lower + upper) / 2.0
}

fn label(mask: &[bool], w: usize, h: usize) -> (Vec<u32>, usize) {
    let mut labels = vec![0u32; w * h];
    let mut count = 0;
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !mask[start] || labels[start] != 0 {
            continue;
        }
        count += 1;
        labels[start] = count as u32;
        stack.push(start);
        while let Some(at) = stack.pop() {
            let (x, y) = (at % w, at / w);
            let mut visit = |to: usize| {
                if mask[to] && labels[to] == 0 {
                    labels[to] = count as u32;
                    stack.push(to);
                }
            };
            if x > 0 {
                visit(at - 1);
            }
            if x + 1 < w {
                visit(at + 1);
            }
            if y > 0 {
                visit(at - w);
            }
            if y + 1 < h {
                visit(at + w);
            }
        }
    }
    (labels, count)
}

fn around(at: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = ((at % w) as isize, (at / w) as isize);
    (-1..=1isize)
        .flat_map(move |dy| (-1..=1isize).map(move |dx| (x + dx, y + dy)))
        .filter(move |&(nx, ny)| {
            (nx, ny) != (x, y) && nx >= 0 && ny >= 0 && nx < w as isize && ny < h as isize
        })
        .map(move |(nx, ny)| ny as usize * w + nx as usize)
}

/// The things of a depth grid where larger is nearer. Returns one label per cell, 0 for none, and the median depth of each label from 1, nearest first.
///
/// A seed is a joined shape that stands out from its row by more than 0.10 of the depth range, is upright or lies on a depth step, has a depth step on at least 45 % of its outline and a median prominence of at least 0.13. A seed grows over joined cells that stand out by more than 0.05 within 0.10 of its depth, touching shapes within 0.05 of depth become one thing, and a thing covers at least 0.1 % of the grid.
pub fn find(depth: &[f32], w: usize, h: usize) -> (Vec<u32>, Vec<f32>) {
    let none = (vec![0u32; w * h], Vec::new());
    if w < 4 || h < 4 || depth.len() != w * h {
        return none;
    }
    let (low, high) = depth
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, g), &v| (l.min(v), g.max(v)));
    if !(high - low).is_finite() || high - low < 1e-6 {
        return none;
    }
    let near: Vec<f32> = depth.iter().map(|v| (v - low) / (high - low)).collect();
    let scaled = |cells: f32| ((cells * h as f32 / GRID).round() as usize).max(1);
    let reach = (w / 4).max(1);
    let opened = rows_extreme(&rows_extreme(&near, w, reach, false), w, reach, true);
    let opened = box_mean(&opened, w, h, scaled(6.0));
    let prominence: Vec<f32> = near
        .iter()
        .zip(&opened)
        .map(|(n, o)| n - o.min(*n))
        .collect();
    let smooth = box_mean(&near, w, h, scaled(4.0));
    let rise = scaled(10.0);
    let slope = |x: usize, y: usize| {
        if h <= 2 * rise {
            return 0.0;
        }
        let y = y.clamp(rise, h - rise - 1);
        smooth[(y + rise) * w + x] - smooth[(y - rise) * w + x]
    };
    let span = scaled(2.0);
    let top = square_extreme(&near, w, h, span, true);
    let bottom = square_extreme(&near, w, h, span, false);
    let step: Vec<f32> = top
        .iter()
        .zip(&bottom)
        .map(|(t, b)| if t - b > STEP { 1.0 } else { 0.0 })
        .collect();
    let by_step = square_extreme(&step, w, h, scaled(3.0), true);
    let core: Vec<bool> = (0..w * h)
        .map(|i| prominence[i] > PROMINENT && (slope(i % w, i / w) < UPRIGHT || by_step[i] > 0.0))
        .collect();
    let (shapes, count) = label(&core, w, h);
    let mut cells: Vec<Vec<usize>> = vec![Vec::new(); count + 1];
    for (i, &shape) in shapes.iter().enumerate() {
        cells[shape as usize].push(i);
    }
    let mut seeds: Vec<(f32, Vec<usize>)> = Vec::new();
    for members in cells.iter().skip(1) {
        if (members.len() as f32) < SEED_AREA * (w * h) as f32 {
            continue;
        }
        let shape = shapes[members[0]];
        let (mut rim, mut stepped) = (0usize, 0usize);
        for &at in members {
            let (x, y) = (at % w, at / w);
            let inside = x > 0 && y > 0 && x + 1 < w && y + 1 < h;
            if inside && around(at, w, h).any(|to| shapes[to] != shape) {
                rim += 1;
                stepped += (by_step[at] > 0.0) as usize;
            }
        }
        let support = if rim == 0 {
            0.0
        } else {
            stepped as f32 / rim as f32
        };
        let strong = median(&mut members.iter().map(|&at| prominence[at]).collect::<Vec<_>>());
        if support >= SUPPORT && strong >= STRONG {
            let depth = median(&mut members.iter().map(|&at| near[at]).collect::<Vec<_>>());
            seeds.push((depth, members.clone()));
        }
    }
    seeds.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut owner = vec![0u32; w * h];
    let mut queue = VecDeque::new();
    for (index, (_, members)) in seeds.iter().enumerate() {
        for &at in members {
            owner[at] = index as u32 + 1;
            queue.push_back(at);
        }
    }
    while let Some(at) = queue.pop_front() {
        let thing = owner[at];
        let depth = seeds[thing as usize - 1].0;
        for to in around(at, w, h) {
            if owner[to] == 0 && prominence[to] > WEAK && (near[to] - depth).abs() < SAME_DEPTH {
                owner[to] = thing;
                queue.push_back(to);
            }
        }
    }
    let mut parent: Vec<usize> = (0..=seeds.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for at in 0..w * h {
        let a = owner[at] as usize;
        if a == 0 {
            continue;
        }
        for to in [at + 1, at + w] {
            let split = to >= w * h || (to == at + 1 && to % w == 0);
            let b = if split { 0 } else { owner[to] as usize };
            if b != 0 && b != a && (seeds[a - 1].0 - seeds[b - 1].0).abs() < JOIN_DEPTH {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut area = vec![0usize; seeds.len() + 1];
    for slot in owner.iter_mut().filter(|slot| **slot != 0) {
        *slot = root(&mut parent, *slot as usize) as u32;
        area[*slot as usize] += 1;
    }
    let mut number = vec![0u32; seeds.len() + 1];
    let mut depths = Vec::new();
    for thing in 1..=seeds.len() {
        if area[thing] > 0 && area[thing] as f32 >= MIN_AREA * (w * h) as f32 {
            depths.push(seeds[thing - 1].0);
            number[thing] = depths.len() as u32;
        }
    }
    let mut labels: Vec<u32> = owner.iter().map(|&o| number[o as usize]).collect();
    skirt(&mut labels, &near, &depths, w, h, scaled(40.0));
    (labels, depths)
}

fn skirt(labels: &mut [u32], near: &[f32], depths: &[f32], w: usize, h: usize, most: usize) {
    for (index, &depth) in depths.iter().enumerate() {
        let thing = index as u32 + 1;
        let rows: Vec<usize> = (0..h)
            .filter(|&y| labels[y * w..(y + 1) * w].contains(&thing))
            .collect();
        let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else {
            continue;
        };
        if last + 2 >= h {
            continue;
        }
        let reach = most.min((last - first + 1) / 4);
        for x in 0..w {
            let Some(low) = (first..=last).rev().find(|&y| labels[y * w + x] == thing) else {
                continue;
            };
            if low + 3 * reach < last {
                continue;
            }
            let mut y = low + 1;
            while y < h.min(low + 1 + reach)
                && labels[y * w + x] == 0
                && near[y * w + x] > depth - 0.08
                && near[y * w + x] < depth + 0.05
            {
                labels[y * w + x] = thing;
                y += 1;
            }
        }
    }
}

