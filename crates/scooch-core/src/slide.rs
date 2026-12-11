//! The mix slide. The whole picture pans inside its spare width and single near things slide a short way over strips of real background.
//!
//! [`plan`] finds the things and carves the strips, a model heals the squares of the plan, [`finish`] makes the [`Plates`], [`slide_solve`] picks the pan and one shift per thing for a set of icons and [`slide_frame`] draws a frame between two states.

mod carve;
mod things;

#[cfg(feature = "codecs")]
use crate::pack::{fingerprint, Reader, TablesError};
use crate::{RgbImage, Scene};
use carve::{Hole, Mode, WINDOW};
use rayon::prelude::*;

/// The side of a heal square in pixels.
pub const SQUARE: u32 = WINDOW as u32;
/// The version at the head of the bytes of [`Plates`].
pub const FORMAT: u32 = 1;
const STEP: i32 = 8;
const SOLID: u8 = 127;

/// One square for a model to heal. `rgb` holds 512 by 512 pixels and `mask` one byte per pixel, 255 where the model paints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub x: u32,
    pub y: u32,
    pub rgb: Vec<u8>,
    pub mask: Vec<u8>,
}

impl Window {
    /// The square healed with a plain blur, for a host with no model.
    pub fn blur(&self) -> Vec<u8> {
        const REACH: usize = 12;
        let stride = WINDOW + 1;
        let mut sums = vec![[0u32; 3]; stride * stride];
        for y in 0..WINDOW {
            let mut run = [0u32; 3];
            for x in 0..WINDOW {
                for c in 0..3 {
                    run[c] += self.rgb[(y * WINDOW + x) * 3 + c] as u32;
                    sums[(y + 1) * stride + x + 1][c] = sums[y * stride + x + 1][c] + run[c];
                }
            }
        }
        let mut out = self.rgb.clone();
        for y in 0..WINDOW {
            let (y0, y1) = (y.saturating_sub(REACH), (y + REACH + 1).min(WINDOW));
            for x in (0..WINDOW).filter(|x| self.mask[y * WINDOW + x] != 0) {
                let (x0, x1) = (x.saturating_sub(REACH), (x + REACH + 1).min(WINDOW));
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                for c in 0..3 {
                    let total = sums[y1 * stride + x1][c] + sums[y0 * stride + x0][c]
                        - sums[y0 * stride + x1][c]
                        - sums[y1 * stride + x0][c];
                    out[(y * WINDOW + x) * 3 + c] = ((total + n / 2) / n) as u8;
                }
            }
        }
        out
    }
}

/// One thing cut out of the picture. `left` and `right` are the largest clean shifts in pixels, and a thing that stays put has both at 0 and black colour under its matte.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub depth: f32,
    pub left: u32,
    pub right: u32,
    pub rgba: Vec<u8>,
}

/// The work of [`plan`]: the squares to heal and what [`finish`] needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub windows: Vec<Window>,
    width: u32,
    height: u32,
    ground: Vec<u8>,
    heal: Vec<u8>,
    cuts: Vec<Cut>,
}

/// The ground picture with every strip painted in under its thing, and the cuts from far to near.
#[derive(Clone, Debug, PartialEq)]
pub struct Plates {
    pub width: u32,
    pub height: u32,
    pub ground: Vec<u8>,
    pub cuts: Vec<Cut>,
    solid: Vec<Vec<u32>>,
}

/// The pan of the picture and the shift of each cut, in pixels, positive to the right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub pan: i32,
    pub shifts: Vec<i32>,
}

/// Finds the things of a picture that covers the screen and carves the strips under each thing that can slide. `depth` holds `depth_width` by `depth_height` values where larger is nearer.
pub fn plan(picture: &RgbImage, depth: &[f32], depth_width: u32, depth_height: u32) -> Plan {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let mut ground = picture.as_raw().clone();
    let still = |ground: Vec<u8>| Plan {
        windows: Vec::new(),
        width: w as u32,
        height: h as u32,
        ground,
        heal: Vec::new(),
        cuts: Vec::new(),
    };
    if w == 0 || h == 0 {
        return still(ground);
    }
    let found = things::things(picture, depth, depth_width as usize, depth_height as usize);
    let pairs: Vec<(things::Thing, Hole)> = found
        .into_iter()
        .filter_map(|t| Hole::of(&t, w, h).map(|hole| (t, hole)))
        .collect();
    let (found, holes): (Vec<things::Thing>, Vec<Hole>) = pairs.into_iter().unzip();
    let mut whole = vec![false; holes.len()];
    let mut fills = Vec::with_capacity(holes.len());
    for i in 0..holes.len() {
        let fill = carve::decide(&holes, &whole, i, w);
        whole[i] = matches!(fill.0, Mode::Whole { .. });
        fills.push(fill);
    }
    if fills.iter().all(|fill| fill.0 == Mode::Stay) {
        return still(ground);
    }
    let mut heal = vec![0u8; w * h];
    for (hole, fill) in holes.iter().zip(&fills) {
        carve::carve(&mut ground, &mut heal, w, h, hole, fill.0);
    }
    let raw = picture.as_raw();
    let cuts = found
        .iter()
        .zip(&fills)
        .map(|(thing, &(mode, left, right))| {
            let mut rgba = vec![0u8; thing.width * thing.height * 4];
            for (k, pixel) in rgba.chunks_exact_mut(4).enumerate() {
                let at = ((thing.y + k / thing.width) * w + thing.x + k % thing.width) * 3;
                if mode != Mode::Stay {
                    pixel[..3].copy_from_slice(&raw[at..at + 3]);
                }
                pixel[3] = thing.alpha[k];
            }
            Cut {
                x: thing.x as u32,
                y: thing.y as u32,
                width: thing.width as u32,
                height: thing.height as u32,
                depth: thing.depth,
                left: left as u32,
                right: right as u32,
                rgba,
            }
        })
        .collect();
    let windows = carve::squares(&heal, w, h)
        .into_iter()
        .map(|(left, top)| {
            let (rgb, mask) = carve::square(&ground, &heal, w, h, left, top);
            Window {
                x: left as u32,
                y: top as u32,
                rgb,
                mask,
            }
        })
        .collect();
    Plan {
        windows,
        width: w as u32,
        height: h as u32,
        ground,
        heal,
        cuts,
    }
}

/// Makes the plates from a plan and one healed square of 512 by 512 RGB pixels per window, in the order of the windows. A square that is missing or has another size is healed with [`Window::blur`].
pub fn finish(plan: Plan, healed: &[Vec<u8>]) -> Plates {
    let Plan {
        windows,
        width,
        height,
        mut ground,
        heal,
        cuts,
    } = plan;
    if !windows.is_empty() {
        let corners: Vec<(usize, usize)> = windows
            .iter()
            .map(|w| (w.x as usize, w.y as usize))
            .collect();
        let blurred: Vec<Option<Vec<u8>>> = windows
            .iter()
            .enumerate()
            .map(|(i, w)| (healed.get(i).map(Vec::len) != Some(w.rgb.len())).then(|| w.blur()))
            .collect();
        let squares: Vec<&[u8]> = blurred
            .iter()
            .enumerate()
            .map(|(i, b)| b.as_deref().unwrap_or_else(|| healed[i].as_slice()))
            .collect();
        carve::mend(
            &mut ground,
            &heal,
            width as usize,
            height as usize,
            &corners,
            &squares,
        );
    }
    Plates::new(width, height, ground, cuts)
}

impl Plates {
    /// Plates from a ground of `width` by `height` RGB pixels and cuts from far to near.
    pub fn new(width: u32, height: u32, ground: Vec<u8>, cuts: Vec<Cut>) -> Plates {
        let solid = cuts
            .iter()
            .map(|cut| {
                let (w, h) = (cut.width as usize, cut.height as usize);
                let mut sums = vec![0u32; (w + 1) * (h + 1)];
                for y in 0..h {
                    let mut run = 0u32;
                    for x in 0..w {
                        run += (cut.rgba[(y * w + x) * 4 + 3] > SOLID) as u32;
                        sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + run;
                    }
                }
                sums
            })
            .collect();
        Plates {
            width,
            height,
            ground,
            cuts,
            solid,
        }
    }

    fn covered(&self, cut: usize, x0: i32, y0: i32, x1: i32, y1: i32) -> u32 {
        let (w, h) = (self.cuts[cut].width as i32, self.cuts[cut].height as i32);
        let (xa, xb) = (
            (x0 - self.cuts[cut].x as i32).clamp(0, w),
            (x1 - self.cuts[cut].x as i32).clamp(0, w),
        );
        let (ya, yb) = (
            (y0 - self.cuts[cut].y as i32).clamp(0, h),
            (y1 - self.cuts[cut].y as i32).clamp(0, h),
        );
        let at = |x: i32, y: i32| self.solid[cut][(y * (w + 1) + x) as usize];
        at(xb, yb) + at(xa, ya) - at(xa, yb) - at(xb, ya)
    }

    fn slides(&self, cut: usize) -> bool {
        self.cuts[cut].left as i32 >= STEP || self.cuts[cut].right as i32 >= STEP
    }
}

struct View {
    width: i32,
    height: i32,
    room: i32,
    top: i32,
}

fn view(plates: &Plates, width: u32, height: u32) -> View {
    let (width, height) = (
        width.min(plates.width) as i32,
        height.min(plates.height) as i32,
    );
    View {
        width,
        height,
        room: (plates.width as i32 - width) / 2,
        top: (plates.height as i32 - height) / 2,
    }
}

fn held(plates: &Plates, view: &View, state: &State) -> State {
    let shift = |k: usize| {
        let cut = &plates.cuts[k];
        state
            .shifts
            .get(k)
            .copied()
            .unwrap_or(0)
            .clamp(-(cut.left as i32), cut.right as i32)
    };
    State {
        pan: state.pan.clamp(-view.room, view.room),
        shifts: (0..plates.cuts.len()).map(shift).collect(),
    }
}

fn boxes(scene: &Scene, view: &View) -> Vec<[i32; 4]> {
    let edge = |v: f32, most: i32| (v.round() as i32).clamp(0, most);
    scene
        .icons
        .iter()
        .map(|r| {
            [
                edge(r.x, view.width),
                edge(r.y, view.height),
                edge(r.x + r.w, view.width),
                edge(r.y + r.h, view.height),
            ]
        })
        .collect()
}

fn on_things(plates: &Plates, view: &View, b: &[i32; 4], state: &State) -> u32 {
    (0..plates.cuts.len())
        .map(|k| {
            let moved = view.room - state.pan - state.shifts[k];
            plates.covered(
                k,
                b[0] + moved,
                b[1] + view.top,
                b[2] + moved,
                b[3] + view.top,
            )
        })
        .sum()
}

fn is_clear(covered: u32, b: &[i32; 4]) -> bool {
    covered as i64 * 10 <= (b[2] - b[0]) as i64 * (b[3] - b[1]) as i64
}

/// Whether each icon of the scene is clear in a state. A box is clear when at most 10 % of the box lies on a thing.
pub fn slide_clear(plates: &Plates, scene: &Scene, state: &State) -> Vec<bool> {
    let view = view(plates, scene.width, scene.height);
    let state = held(plates, &view, state);
    boxes(scene, &view)
        .iter()
        .map(|b| is_clear(on_things(plates, &view, b, &state), b))
        .collect()
}

/// The pan and the shift per cut that clear the most icons inside the caps and the pan room, with the least total movement among those. `prev` stays unless another state clears at least one more icon.
pub fn slide_solve(plates: &Plates, scene: &Scene, prev: Option<&State>) -> State {
    let view = view(plates, scene.width, scene.height);
    let boxes = boxes(scene, &view);
    let n = plates.cuts.len();
    let count = |state: &State| {
        boxes
            .iter()
            .filter(|b| is_clear(on_things(plates, &view, b, state), b))
            .count()
    };
    let prev = prev
        .filter(|p| p.shifts.len() == n)
        .map(|p| held(plates, &view, p));
    let rest = State {
        pan: 0,
        shifts: vec![0; n],
    };
    if n == 0 || boxes.is_empty() {
        return prev.unwrap_or(rest);
    }
    let reach = view.room / STEP * STEP;
    let caps: Vec<(i32, i32)> = plates
        .cuts
        .iter()
        .map(|c| (c.left as i32 / STEP * STEP, c.right as i32 / STEP * STEP))
        .collect();
    let tables: Vec<Vec<Vec<u32>>> = (0..n)
        .map(|k| {
            (-reach - caps[k].0..=reach + caps[k].1)
                .step_by(STEP as usize)
                .map(|moved| {
                    let x = view.room - moved;
                    boxes
                        .iter()
                        .map(|b| {
                            plates.covered(k, b[0] + x, b[1] + view.top, b[2] + x, b[3] + view.top)
                        })
                        .collect()
                })
                .collect()
        })
        .collect();
    let row = |k: usize, moved: i32| &tables[k][((moved + reach + caps[k].0) / STEP) as usize];
    let moving: Vec<usize> = (0..n).rev().filter(|&k| plates.slides(k)).collect();
    let snapped = |s: i32, k: usize| (s / STEP * STEP).clamp(-caps[k].0, caps[k].1);
    let mut starts = vec![vec![0; n]];
    if let Some(p) = &prev {
        starts.push((0..n).map(|k| snapped(p.shifts[k], k)).collect());
    }
    let clear = |total: &[u32], add: &[u32]| {
        boxes
            .iter()
            .enumerate()
            .filter(|(b, bx)| is_clear(total[*b] + add[*b], bx))
            .count()
    };
    let none = vec![0u32; boxes.len()];
    let mut best: Option<(usize, i32, State)> = None;
    let pans = (0..=reach / STEP).flat_map(|i| {
        if i == 0 {
            vec![0]
        } else {
            vec![i * STEP, -i * STEP]
        }
    });
    for pan in pans {
        for start in &starts {
            let mut shifts = start.clone();
            let mut total = vec![0u32; boxes.len()];
            for k in 0..n {
                row(k, pan + shifts[k])
                    .iter()
                    .zip(&mut total)
                    .for_each(|(c, t)| *t += c);
            }
            for round in 0..7 {
                let tidy = round >= 4;
                let mut changed = false;
                for &k in &moving {
                    let floor = clear(&total, &none);
                    row(k, pan + shifts[k])
                        .iter()
                        .zip(&mut total)
                        .for_each(|(c, t)| *t -= c);
                    let mut pick = (shifts[k], (0usize, 0u64, 0i32));
                    let mut first = true;
                    for s in (-caps[k].0..=caps[k].1).step_by(STEP as usize) {
                        let add = row(k, pan + s);
                        let cleared = clear(&total, add);
                        let key = if tidy {
                            ((cleared >= floor) as usize, 0, -s.abs())
                        } else {
                            (
                                cleared,
                                u64::MAX - add.iter().map(|&v| v as u64).sum::<u64>(),
                                -s.abs(),
                            )
                        };
                        if first || key > pick.1 {
                            pick = (s, key);
                            first = false;
                        }
                    }
                    changed |= pick.0 != shifts[k];
                    shifts[k] = pick.0;
                    row(k, pan + shifts[k])
                        .iter()
                        .zip(&mut total)
                        .for_each(|(c, t)| *t += c);
                }
                if !changed && tidy {
                    break;
                }
            }
            let cleared = clear(&total, &none);
            let moved = pan.abs() + shifts.iter().map(|s| s.abs()).sum::<i32>();
            if best
                .as_ref()
                .is_none_or(|b| (cleared, -moved) > (b.0, -b.1))
            {
                best = Some((cleared, moved, State { pan, shifts }));
            }
        }
    }
    let Some((cleared, _, state)) = best else {
        return prev.unwrap_or(rest);
    };
    match prev {
        Some(prev) if cleared <= count(&prev) => prev,
        _ => state,
    }
}

/// The frame at `s` from 0 to 1 between two states, as wide and as high as the screen. Every part moves on a straight line in whole pixels, and `s` 1 is the still of `b`.
pub fn slide_frame(plates: &Plates, screen: (u32, u32), a: &State, b: &State, s: f32) -> RgbImage {
    let view = view(plates, screen.0, screen.1);
    let (a, b) = (held(plates, &view, a), held(plates, &view, b));
    let s = if s.is_nan() { 1.0 } else { s.clamp(0.0, 1.0) };
    let between = |from: i32, to: i32| from + ((to - from) as f32 * s).round() as i32;
    let x0 = view.room - between(a.pan, b.pan);
    let (w, sw) = (plates.width as usize, view.width as usize);
    let parts: Vec<(usize, i32)> = (0..plates.cuts.len())
        .filter(|&k| plates.slides(k))
        .map(|k| {
            (
                k,
                plates.cuts[k].x as i32 + between(a.shifts[k], b.shifts[k]) - x0,
            )
        })
        .collect();
    let mut out = vec![0u8; sw * view.height as usize * 3];
    out.par_chunks_mut((sw * 3).max(1))
        .enumerate()
        .for_each(|(y, line)| {
            let y = y + view.top as usize;
            let from = (y * w + x0 as usize) * 3;
            line.copy_from_slice(&plates.ground[from..from + sw * 3]);
            for &(k, left) in &parts {
                let cut = &plates.cuts[k];
                let Some(row) = y
                    .checked_sub(cut.y as usize)
                    .filter(|r| *r < cut.height as usize)
                else {
                    continue;
                };
                let (first, last) = (left.max(0), (left + cut.width as i32).min(sw as i32));
                for x in first..last {
                    let source = (row * cut.width as usize + (x - left) as usize) * 4;
                    let alpha = cut.rgba[source + 3] as u32;
                    if alpha == 0 {
                        continue;
                    }
                    let target = &mut line[x as usize * 3..x as usize * 3 + 3];
                    for c in 0..3 {
                        target[c] = ((target[c] as u32 * (255 - alpha)
                            + cut.rgba[source + c] as u32 * alpha
                            + 127)
                            / 255) as u8;
                    }
                }
            }
        });
    RgbImage::from_raw(sw as u32, view.height as u32, out).unwrap_or_default()
}

#[cfg(feature = "codecs")]
const MAGIC: [u8; 4] = *b"SCSL";

#[cfg(feature = "codecs")]
fn png(pixels: &[u8], width: u32, height: u32, colour: image::ExtendedColorType) -> Vec<u8> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive);
    if encoder.write_image(pixels, width, height, colour).is_err() {
        out.clear();
    }
    out
}

/// The plates as bytes: `SCSL`, the version, the sizes, the ground and each cut as PNG data and a checksum at the end.
#[cfg(feature = "codecs")]
pub fn encode(plates: &Plates) -> Vec<u8> {
    let mut out = Vec::with_capacity(plates.ground.len() / 2);
    out.extend_from_slice(&MAGIC);
    let word = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    for v in [
        FORMAT,
        plates.width,
        plates.height,
        plates.cuts.len() as u32,
    ] {
        word(&mut out, v);
    }
    let ground = png(
        &plates.ground,
        plates.width,
        plates.height,
        image::ExtendedColorType::Rgb8,
    );
    word(&mut out, ground.len() as u32);
    out.extend_from_slice(&ground);
    for cut in &plates.cuts {
        for v in [
            cut.x,
            cut.y,
            cut.width,
            cut.height,
            cut.depth.to_bits(),
            cut.left,
            cut.right,
        ] {
            word(&mut out, v);
        }
        let pixels = png(
            &cut.rgba,
            cut.width,
            cut.height,
            image::ExtendedColorType::Rgba8,
        );
        word(&mut out, pixels.len() as u32);
        out.extend_from_slice(&pixels);
    }
    let sum = fingerprint(0, 0, &out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// The plates of [`encode`], or why the bytes are not plates.
#[cfg(feature = "codecs")]
pub fn decode(bytes: &[u8]) -> Result<Plates, TablesError> {
    let body = bytes.len().checked_sub(8).ok_or(TablesError::Short)?;
    if bytes.len() < 4 || bytes[..4] != MAGIC {
        return Err(TablesError::Magic);
    }
    if fingerprint(0, 0, &bytes[..body]).to_le_bytes() != bytes[body..] {
        return Err(TablesError::Checksum);
    }
    let mut reader = Reader {
        bytes: &bytes[..body],
        at: 4,
    };
    if reader.u32()? != FORMAT {
        return Err(TablesError::Version);
    }
    let (width, height, count) = (reader.u32()?, reader.u32()?, reader.u32()?);
    let picture = |data: &[u8]| {
        image::load_from_memory_with_format(data, image::ImageFormat::Png)
            .map_err(|_| TablesError::Shape)
    };
    let length = reader.u32()? as usize;
    let ground = picture(reader.take(length)?)?.into_rgb8();
    if (ground.width(), ground.height()) != (width, height) {
        return Err(TablesError::Shape);
    }
    let mut cuts = Vec::new();
    for _ in 0..count {
        let mut words = [0u32; 8];
        for slot in &mut words {
            *slot = reader.u32()?;
        }
        let [x, y, w, h, depth, left, right, length] = words;
        let rgba = picture(reader.take(length as usize)?)?.into_rgba8();
        if (rgba.width(), rgba.height()) != (w, h) {
            return Err(TablesError::Shape);
        }
        let depth = f32::from_bits(depth);
        cuts.push(Cut {
            x,
            y,
            width: w,
            height: h,
            depth,
            left,
            right,
            rgba: rgba.into_raw(),
        });
    }
    Ok(Plates::new(width, height, ground.into_raw(), cuts))
}

