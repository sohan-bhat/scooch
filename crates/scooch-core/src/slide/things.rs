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

/// One near thing in picture pixels. `alpha` is the matte inside the box, `depth` the median nearness from 0 to 1 and `edges` whether the thing touches the left and the right edge of the picture.
pub struct Thing {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
    pub depth: f32,
    pub edges: (bool, bool),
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

fn sample(grid: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let (x, y) = (x.clamp(0.0, (w - 1) as f32), y.clamp(0.0, (h - 1) as f32));
    let (xi, yi) = ((x as usize).min(w - 1), (y as usize).min(h - 1));
    let (xj, yj) = ((xi + 1).min(w - 1), (yi + 1).min(h - 1));
    let (tx, ty) = (x - xi as f32, y - yi as f32);
    let top = grid[yi * w + xi] + (grid[yi * w + xj] - grid[yi * w + xi]) * tx;
    let low = grid[yj * w + xi] + (grid[yj * w + xj] - grid[yj * w + xi]) * tx;
    top + (low - top) * ty
}

fn guided(guide: &[Vec<f32>; 3], source: &[f32], w: usize, h: usize) -> [Vec<f32>; 4] {
    const RADIUS: usize = 6;
    const EPS: f32 = 2e-4;
    let mean = |plane: &[f32]| box_mean(plane, w, h, RADIUS);
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(p, q)| p * q).collect::<Vec<f32>>();
    let means: Vec<Vec<f32>> = guide.iter().map(|g| mean(g)).collect();
    let mean_source = mean(source);
    let with_source: Vec<Vec<f32>> = guide.iter().map(|g| mean(&product(g, source))).collect();
    let pairs = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
    let spread: Vec<Vec<f32>> = pairs
        .iter()
        .map(|&(i, j)| mean(&product(&guide[i], &guide[j])))
        .collect();
    let mut gain = [
        vec![0.0f32; w * h],
        vec![0.0f32; w * h],
        vec![0.0f32; w * h],
        vec![0.0f32; w * h],
    ];
    for at in 0..w * h {
        let m = [means[0][at], means[1][at], means[2][at]];
        let cov: Vec<f32> = (0..3)
            .map(|c| with_source[c][at] - m[c] * mean_source[at])
            .collect();
        let var = |k: usize| spread[k][at] - m[pairs[k].0] * m[pairs[k].1];
        let (a11, a12, a13) = (var(0) + EPS, var(1), var(2));
        let (a22, a23, a33) = (var(3) + EPS, var(4), var(5) + EPS);
        let (c11, c12, c13) = (
            a22 * a33 - a23 * a23,
            a13 * a23 - a12 * a33,
            a12 * a23 - a13 * a22,
        );
        let (c22, c23, c33) = (
            a11 * a33 - a13 * a13,
            a12 * a13 - a11 * a23,
            a11 * a22 - a12 * a12,
        );
        let det = a11 * c11 + a12 * c12 + a13 * c13;
        let det = if det.abs() < 1e-12 { 1e-12 } else { det };
        let a = [
            (c11 * cov[0] + c12 * cov[1] + c13 * cov[2]) / det,
            (c12 * cov[0] + c22 * cov[1] + c23 * cov[2]) / det,
            (c13 * cov[0] + c23 * cov[1] + c33 * cov[2]) / det,
        ];
        for c in 0..3 {
            gain[c][at] = a[c];
        }
        gain[3][at] = mean_source[at] - a[0] * m[0] - a[1] * m[1] - a[2] * m[2];
    }
    gain.map(|plane| mean(&plane))
}

/// The matte of one label at picture size, sharpened with a colour guided filter at a quarter of the size. A thing whose base ends above the picture's lower edge fades out over its last 50 pixels.
pub fn matte(
    picture: &RgbImage,
    labels: &[u32],
    gw: usize,
    gh: usize,
    thing: u32,
    depth: f32,
) -> Option<Thing> {
    let (pw, ph) = (picture.width() as usize, picture.height() as usize);
    let cells: Vec<usize> = (0..gw * gh).filter(|&i| labels[i] == thing).collect();
    let (gx0, gx1) = cells
        .iter()
        .fold((gw, 0), |(l, g), &i| (l.min(i % gw), g.max(i % gw + 1)));
    let (gy0, gy1) = (cells.first()? / gw, cells.last()? / gw + 1);
    let x0 = (gx0 * pw / gw).saturating_sub(PAD) / SUB * SUB;
    let y0 = (gy0 * ph / gh).saturating_sub(PAD) / SUB * SUB;
    let x1 = pw.min((gx1 * pw / gw + PAD).div_ceil(SUB) * SUB);
    let y1 = ph.min((gy1 * ph / gh + PAD).div_ceil(SUB) * SUB);
    let (cw, ch) = (x1 - x0, y1 - y0);
    let (lw, lh) = (cw / SUB, ch / SUB);
    if lw == 0 || lh == 0 {
        return None;
    }
    let mask: Vec<f32> = labels.iter().map(|&l| (l == thing) as u8 as f32).collect();
    let (sx, sy) = (gw as f32 / pw as f32, gh as f32 / ph as f32);
    let mut coarse = vec![0.0f32; cw * ch];
    for y in 0..ch {
        for x in 0..cw {
            let (gx, gy) = (
                ((x0 + x) as f32 + 0.5) * sx - 0.5,
                ((y0 + y) as f32 + 0.5) * sy - 0.5,
            );
            coarse[y * cw + x] = sample(&mask, gw, gh, gx, gy);
        }
    }
    let raw = picture.as_raw();
    let colour =
        |x: usize, y: usize, c: usize| raw[((y0 + y) * pw + x0 + x) * 3 + c] as f32 / 255.0;
    let mut small = [
        vec![0.0f32; lw * lh],
        vec![0.0f32; lw * lh],
        vec![0.0f32; lw * lh],
    ];
    let mut small_mask = vec![0.0f32; lw * lh];
    for y in 0..lh {
        for x in 0..lw {
            let (xa, xb) = (x * cw / lw, ((x + 1) * cw / lw).max(x * cw / lw + 1));
            let (ya, yb) = (y * ch / lh, ((y + 1) * ch / lh).max(y * ch / lh + 1));
            let mut total = [0.0f32; 4];
            for yy in ya..yb {
                for xx in xa..xb {
                    for (c, slot) in total.iter_mut().take(3).enumerate() {
                        *slot += colour(xx, yy, c);
                    }
                    total[3] += coarse[yy * cw + xx];
                }
            }
            let n = ((xb - xa) * (yb - ya)) as f32;
            for c in 0..3 {
                small[c][y * lw + x] = total[c] / n;
            }
            small_mask[y * lw + x] = total[3] / n;
        }
    }
    let gain = guided(&small, &small_mask, lw, lh);
    let spread = box_mean(&coarse, cw, ch, SPREAD);
    let (fx, fy) = (lw as f32 / cw as f32, lh as f32 / ch as f32);
    let mut alpha = vec![0u8; cw * ch];
    for y in 0..ch {
        for x in 0..cw {
            let at = y * cw + x;
            if spread[at] <= 0.03 {
                continue;
            }
            let (u, v) = ((x as f32 + 0.5) * fx - 0.5, (y as f32 + 0.5) * fy - 0.5);
            let mut a = sample(&gain[3], lw, lh, u, v);
            for (c, plane) in gain.iter().take(3).enumerate() {
                a += sample(plane, lw, lh, u, v) * colour(x, y, c);
            }
            let a = if spread[at] > 0.97 {
                1.0
            } else {
                ((a - 0.3) / 0.4).clamp(0.0, 1.0)
            };
            alpha[at] = (a * 255.0 + 0.5) as u8;
        }
    }
    let solid = |x: usize, y: usize| alpha[y * cw + x] > 127;
    let columns: Vec<usize> = (0..cw).filter(|&x| (0..ch).any(|y| solid(x, y))).collect();
    let low = (0..ch).rev().find(|&y| (0..cw).any(|x| solid(x, y)))? + 1;
    let edges = (x0 + columns.first()? == 0, x0 + columns.last()? + 1 >= pw);
    if y0 + low + 5 < ph {
        fade_base(&mut alpha, cw, ch);
    }
    let seen = |x: usize, y: usize| alpha[y * cw + x] > 0;
    let wide: Vec<usize> = (0..cw).filter(|&x| (0..ch).any(|y| seen(x, y))).collect();
    let tall: Vec<usize> = (0..ch).filter(|&y| (0..cw).any(|x| seen(x, y))).collect();
    let (ax0, ax1, ay0, ay1) = (
        *wide.first()?,
        wide.last()? + 1,
        *tall.first()?,
        tall.last()? + 1,
    );
    let (width, height) = (ax1 - ax0, ay1 - ay0);
    let mut cut = Vec::with_capacity(width * height);
    for y in ay0..ay1 {
        cut.extend_from_slice(&alpha[y * cw + ax0..y * cw + ax1]);
    }
    Some(Thing {
        x: x0 + ax0,
        y: y0 + ay0,
        width,
        height,
        alpha: cut,
        depth,
        edges,
    })
}

fn fade_base(alpha: &mut [u8], w: usize, h: usize) {
    let mut base: Vec<f32> = (0..w)
        .map(|x| {
            (0..h)
                .rev()
                .find(|&y| alpha[y * w + x] > 127)
                .map_or(0.0, |y| y as f32 + 1.0)
        })
        .collect();
    let even: Vec<f32> = (0..w)
        .map(|x| {
            let total: f32 = (0..17)
                .map(|k| base[(x + k).saturating_sub(8).min(w - 1)])
                .sum();
            total / 17.0 + 4.0
        })
        .collect();
    for (b, e) in base.iter_mut().zip(&even) {
        *b = b.min(*e);
    }
    for y in 0..h {
        for x in 0..w {
            let ramp = ((base[x] - y as f32) / BASE).clamp(0.0, 1.0);
            alpha[y * w + x] = (alpha[y * w + x] as f32 * ramp) as u8;
        }
    }
}

/// Every thing of the picture, farthest first.
pub fn things(picture: &RgbImage, depth: &[f32], gw: usize, gh: usize) -> Vec<Thing> {
    let (labels, depths) = find(depth, gw, gh);
    let mut out: Vec<Thing> = depths
        .iter()
        .enumerate()
        .filter_map(|(index, &d)| matte(picture, &labels, gw, gh, index as u32 + 1, d))
        .collect();
    out.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    out
}
