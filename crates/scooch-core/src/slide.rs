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

/// One thing cut out of the picture. `left` and `right` are the largest clean shifts in pixels. The box of a thing that slides holds every pixel its strips change, with the picture's own colour under the matte and at every changed pixel. A thing that stays put has both shifts at 0 and black colour under its matte.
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
    /// How many things the depth holds, sliding or not.
    pub things: u32,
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
    let still = |ground: Vec<u8>, things: usize| Plan {
        windows: Vec::new(),
        things: things as u32,
        width: w as u32,
        height: h as u32,
        ground,
        heal: Vec::new(),
        cuts: Vec::new(),
    };
    if w == 0 || h == 0 {
        return still(ground, 0);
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
        return still(ground, holes.len());
    }
    let mut heal = vec![0u8; w * h];
    let changed: Vec<Option<[usize; 4]>> = holes
        .iter()
        .zip(&fills)
        .map(|(hole, fill)| carve::carve(&mut ground, &mut heal, w, h, hole, fill.0))
        .collect();
    let raw = picture.as_raw();
    let cuts = found
        .iter()
        .zip(&fills)
        .zip(&changed)
        .map(|((thing, &(mode, left, right)), changed)| {
            let own = [
                thing.x,
                thing.y,
                thing.x + thing.width,
                thing.y + thing.height,
            ];
            let c = changed.unwrap_or(own);
            let area = [
                own[0].min(c[0]),
                own[1].min(c[1]),
                own[2].max(c[2]),
                own[3].max(c[3]),
            ];
            let (cw, ch) = (area[2] - area[0], area[3] - area[1]);
            let mut rgba = vec![0u8; cw * ch * 4];
            for (k, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (area[0] + k % cw, area[1] + k / cw);
                let at = y * w + x;
                if (own[0]..own[2]).contains(&x) && (own[1]..own[3]).contains(&y) {
                    pixel[3] = thing.alpha[(y - own[1]) * thing.width + x - own[0]];
                }
                let colour = &raw[at * 3..at * 3 + 3];
                let changed = heal[at] != 0 || ground[at * 3..at * 3 + 3] != *colour;
                if mode != Mode::Stay && (pixel[3] > 0 || changed) {
                    pixel[..3].copy_from_slice(colour);
                    if pixel[3] == 0 && colour == [0, 0, 0] {
                        pixel[3] = 1;
                    }
                }
            }
            Cut {
                x: area[0] as u32,
                y: area[1] as u32,
                width: cw as u32,
                height: ch as u32,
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
        things: holes.len() as u32,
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
        ..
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
            for (k, shift) in shifts.iter().enumerate().take(n) {
                row(k, pan + shift)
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

/// The frame at `s` from 0 to 1 between two states, as wide and as high as the screen. Every part moves on a straight line in whole pixels, and `s` 1 is the still of `b`. A frame in which no cut is shifted shows the picture that went into [`plan`], bit for bit.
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
    let rest = parts
        .iter()
        .all(|&(k, left)| left == plates.cuts[k].x as i32 - x0);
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
                    let pixel = &cut.rgba[source..source + 4];
                    let alpha = if pixel == [0, 0, 0, 0] {
                        0
                    } else if rest {
                        255
                    } else {
                        pixel[3] as u32
                    };
                    if alpha == 0 {
                        continue;
                    }
                    let target = &mut line[x as usize * 3..x as usize * 3 + 3];
                    for (c, value) in target.iter_mut().enumerate() {
                        *value = ((*value as u32 * (255 - alpha)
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
        PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive);
    if encoder.write_image(pixels, width, height, colour).is_err() {
        out.clear();
    }
    out
}

#[cfg(feature = "codecs")]
fn under(cut: &Cut, i: usize, width: u32, height: u32) -> Option<usize> {
    let x = cut.x as usize + i % cut.width as usize;
    let y = cut.y as usize + i / cut.width as usize;
    (x < width as usize && y < height as usize).then_some((y * width as usize + x) * 3)
}

/// The plates as bytes: `SCSL`, the version, the sizes, the ground and each cut as PNG data and a checksum at the end. A cut whose flag word is 1 holds black where its colour equals the ground under its place.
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
        let mut lean = cut.rgba.clone();
        let mut clash = false;
        for (i, pixel) in lean.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let same = under(cut, i, plates.width, plates.height)
                .is_some_and(|at| plates.ground[at..at + 3] == pixel[..3]);
            if pixel[3] > 0 && same {
                pixel[..3].fill(0);
            } else if pixel[3] > 0 && pixel[..3] == [0, 0, 0] {
                clash = true;
                break;
            }
        }
        word(&mut out, !clash as u32);
        let pixels = png(
            if clash { &cut.rgba } else { &lean },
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
        let mut words = [0u32; 9];
        for slot in &mut words {
            *slot = reader.u32()?;
        }
        let [x, y, w, h, depth, left, right, lean, length] = words;
        let rgba = picture(reader.take(length as usize)?)?.into_rgba8();
        if (rgba.width(), rgba.height()) != (w, h) || lean > 1 {
            return Err(TablesError::Shape);
        }
        let depth = f32::from_bits(depth);
        let mut cut = Cut {
            x,
            y,
            width: w,
            height: h,
            depth,
            left,
            right,
            rgba: rgba.into_raw(),
        };
        for i in 0..(w as usize * h as usize) * lean as usize {
            let Some(at) = under(&cut, i, width, height) else {
                continue;
            };
            if cut.rgba[i * 4 + 3] > 0 && cut.rgba[i * 4..i * 4 + 3] == [0, 0, 0] {
                cut.rgba[i * 4..i * 4 + 3].copy_from_slice(&ground.as_raw()[at..at + 3]);
            }
        }
        cuts.push(cut);
    }
    Ok(Plates::new(width, height, ground.into_raw(), cuts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rect;

    fn made(w: u32, h: u32, bars: &[(u32, u32, f32)]) -> (RgbImage, Vec<f32>, u32, u32) {
        let (gw, gh) = (w / 4, h / 4);
        let picture = RgbImage::from_fn(w, h, |x, y| {
            match bars.iter().position(|b| x >= b.0 && x < b.1) {
                Some(i) => image::Rgb([120 + 30 * i as u8, 70 + (y % 16) as u8, 40]),
                None => image::Rgb([
                    30 + ((x * 7 + y * 13) % 40) as u8,
                    90 + ((x * 3 + y * 5) % 50) as u8,
                    60,
                ]),
            }
        });
        let depth = (0..gw * gh)
            .map(|i| {
                let (x, y) = (i % gw * 4, i / gw);
                bars.iter()
                    .find(|b| x >= b.0 && x < b.1)
                    .map_or(0.1 + 0.1 * y as f32 / gh as f32, |b| b.2)
            })
            .collect();
        (picture, depth, gw, gh)
    }

    fn plates_of(picture: &RgbImage, depth: &[f32], gw: u32, gh: u32) -> Plates {
        let plan = plan(picture, depth, gw, gh);
        let healed: Vec<Vec<u8>> = plan.windows.iter().map(Window::blur).collect();
        finish(plan, &healed)
    }

    fn bar(caps: (u32, u32)) -> Plates {
        let ground: Vec<u8> = (0..400 * 100)
            .flat_map(|i| [(i % 400) as u8, ((i % 400) >> 8) as u8, 7])
            .collect();
        let rgba: Vec<u8> = (0..50 * 100).flat_map(|_| [250, 251, 252, 255]).collect();
        let cut = Cut {
            x: 150,
            y: 0,
            width: 50,
            height: 100,
            depth: 0.9,
            left: caps.0,
            right: caps.1,
            rgba,
        };
        Plates::new(400, 100, ground, vec![cut])
    }

    fn icons(at: &[u32]) -> Scene {
        let icons = at
            .iter()
            .map(|&x| Rect {
                x: x as f32,
                y: 10.0,
                w: 40.0,
                h: 40.0,
            })
            .collect();
        Scene {
            width: 360,
            height: 100,
            icons,
        }
    }

    #[test]
    fn near_bars_become_things_and_an_edge_bar_slides_outward() {
        let (picture, depth, gw, gh) = made(960, 540, &[(0, 200, 0.5), (400, 580, 0.9)]);
        let plan = plan(&picture, &depth, gw, gh);
        assert!(!plan.windows.is_empty());
        for window in &plan.windows {
            assert_eq!(
                (window.rgb.len(), window.mask.len()),
                (512 * 512 * 3, 512 * 512)
            );
            assert!(window.mask.contains(&255));
        }
        let plates = finish(plan, &[]);
        assert_eq!(plates.cuts.len(), 2);
        let (edge, near) = (&plates.cuts[0], &plates.cuts[1]);
        assert!(edge.depth < near.depth);
        assert_eq!((edge.x, edge.right), (0, 0));
        assert!(edge.left >= 32 && edge.left <= 176, "{}", edge.left);
        assert!(
            near.x.abs_diff(400) <= 64 && (near.x + near.width).abs_diff(580) <= 64,
            "{} {}",
            near.x,
            near.width
        );
        assert!(
            near.left >= 32 && near.right >= 32,
            "{} {}",
            near.left,
            near.right
        );
        let raw = picture.as_raw();
        let same = |x: usize, y: usize| {
            plates.ground[(y * 960 + x) * 3..][..3] == raw[(y * 960 + x) * 3..][..3]
        };
        assert!((0..540).all(|y| (260..340).chain(640..960).all(|x| same(x, y))));
        assert!((0..540).any(|y| (400..580).any(|x| !same(x, y))));
    }

    #[test]
    fn caps_stay_inside_the_room() {
        let (picture, depth, gw, gh) = made(960, 540, &[(300, 480, 0.6), (560, 740, 0.6)]);
        let plates = plates_of(&picture, &depth, gw, gh);
        assert_eq!(plates.cuts.len(), 2);
        let (a, b) = if plates.cuts[0].x < plates.cuts[1].x {
            (0, 1)
        } else {
            (1, 0)
        };
        assert!(plates.cuts[a].right <= 80 && plates.cuts[b].left <= 80);
        assert!(plates.cuts[a].left >= 32 && plates.cuts[b].right >= 32);
        let (picture, depth, gw, gh) = made(960, 540, &[(820, 920, 0.9)]);
        let plates = plates_of(&picture, &depth, gw, gh);
        let cut = &plates.cuts[0];
        assert!(cut.right <= 40 && cut.left <= 820);
        assert!(cut.left >= 32, "{}", cut.left);
    }

    #[test]
    fn a_thing_with_no_real_background_stays() {
        let (picture, depth, gw, gh) = made(
            960,
            540,
            &[(120, 440, 0.5), (460, 620, 0.9), (640, 940, 0.7)],
        );
        let plates = plates_of(&picture, &depth, gw, gh);
        assert_eq!(plates.cuts.len(), 3);
        let near = &plates.cuts[2];
        assert_eq!((near.left, near.right), (0, 0));
        assert!(plates.cuts[0].left >= 32);
        let raw = picture.as_raw();
        assert!(
            (0..540).all(|y| plates.ground[(y * 960 + 500) * 3..(y * 960 + 580) * 3]
                == raw[(y * 960 + 500) * 3..(y * 960 + 580) * 3])
        );
    }

    #[test]
    fn no_thing_gives_back_the_input() {
        let (picture, _, gw, gh) = made(640, 360, &[]);
        for depth in [
            vec![0.3f32; (gw * gh) as usize],
            (0..gw * gh).map(|i| (i / gw) as f32).collect(),
        ] {
            let plan = plan(&picture, &depth, gw, gh);
            assert!(plan.windows.is_empty());
            let plates = finish(plan, &[]);
            assert!(plates.cuts.is_empty());
            assert_eq!(&plates.ground, picture.as_raw());
            let scene = Scene {
                width: 600,
                height: 360,
                icons: vec![Rect {
                    x: 9.0,
                    y: 9.0,
                    w: 50.0,
                    h: 50.0,
                }],
            };
            let state = slide_solve(&plates, &scene, None);
            assert_eq!(state, State::default());
            let frame = slide_frame(&plates, (600, 360), &state, &state, 1.0);
            assert_eq!(frame.get_pixel(0, 0), picture.get_pixel(20, 0));
        }
    }

    #[cfg(feature = "codecs")]
    #[test]
    fn plates_survive_their_bytes() {
        let (picture, depth, gw, gh) = made(960, 540, &[(0, 120, 0.5), (400, 580, 0.9)]);
        let plates = plates_of(&picture, &depth, gw, gh);
        let bytes = encode(&plates);
        assert_eq!(&bytes[..8], b"SCSL\x01\x00\x00\x00");
        assert_eq!(decode(&bytes).as_ref(), Ok(&plates));
        let mut broken = bytes.clone();
        broken[bytes.len() / 2] ^= 1;
        assert_eq!(decode(&broken).err(), Some(TablesError::Checksum));
        for cut in [0, 3, 11, bytes.len() - 1] {
            assert!(decode(&bytes[..cut]).is_err());
        }
        let mut other = bytes[..bytes.len() - 8].to_vec();
        other[4] = 2;
        let sum = fingerprint(0, 0, &other);
        other.extend_from_slice(&sum.to_le_bytes());
        assert_eq!(decode(&other).err(), Some(TablesError::Version));
    }

    #[test]
    fn the_solve_clears_what_a_hand_count_clears() {
        let plates = bar((40, 40));
        let one = icons(&[130]);
        assert_eq!(
            slide_clear(
                &plates,
                &one,
                &State {
                    pan: 0,
                    shifts: vec![0]
                }
            ),
            [false]
        );
        let state = slide_solve(&plates, &one, None);
        assert_eq!(
            state,
            State {
                pan: 0,
                shifts: vec![40]
            }
        );
        assert_eq!(slide_clear(&plates, &one, &state), [true]);
        let two = icons(&[130, 200]);
        let state = slide_solve(&plates, &two, None);
        assert_eq!(
            state,
            State {
                pan: -8,
                shifts: vec![-40]
            }
        );
        assert_eq!(slide_clear(&plates, &two, &state), [true, true]);
        let fixed = bar((0, 0));
        let state = slide_solve(&fixed, &two, None);
        assert_eq!(
            state,
            State {
                pan: 0,
                shifts: vec![0]
            }
        );
        assert_eq!(slide_clear(&fixed, &two, &state), [false, true]);
        let wide = icons(&[100, 160]);
        let state = slide_solve(&plates, &wide, None);
        assert_eq!(
            slide_clear(&plates, &wide, &state)
                .iter()
                .filter(|c| **c)
                .count(),
            1
        );
    }

    #[test]
    fn the_solve_matches_a_search_of_every_state() {
        let plates = bar((40, 24));
        for at in [
            [60u32, 130, 250],
            [110, 170, 215],
            [20, 150, 300],
            [140, 190, 240],
        ] {
            let scene = icons(&at);
            let count = |state: &State| {
                slide_clear(&plates, &scene, state)
                    .iter()
                    .filter(|c| **c)
                    .count()
            };
            let mut best = (0, 0);
            for pan in (-16..=16).step_by(8) {
                for shift in (-40..=24).step_by(8) {
                    let cleared = count(&State {
                        pan,
                        shifts: vec![shift],
                    });
                    best = best.max((cleared, -(pan.abs() + shift.abs())));
                }
            }
            let state = slide_solve(&plates, &scene, None);
            assert_eq!(
                (count(&state), -(state.pan.abs() + state.shifts[0].abs())),
                best,
                "{at:?}"
            );
        }
    }

    #[test]
    fn the_last_state_holds_until_another_clears_more() {
        let plates = bar((40, 40));
        let two = icons(&[130, 200]);
        let held = State {
            pan: -16,
            shifts: vec![-32],
        };
        assert_eq!(slide_clear(&plates, &two, &held), [true, true]);
        assert_eq!(slide_solve(&plates, &two, Some(&held)), held);
        let rest = State {
            pan: 0,
            shifts: vec![0],
        };
        assert_eq!(
            slide_solve(&plates, &two, Some(&rest)),
            State {
                pan: -8,
                shifts: vec![-40]
            }
        );
        let far = State {
            pan: 900,
            shifts: vec![-900],
        };
        assert_eq!(
            slide_solve(&plates, &icons(&[]), Some(&far)),
            State {
                pan: 20,
                shifts: vec![-40]
            }
        );
    }

    #[test]
    fn a_frame_moves_in_whole_pixels_between_two_stills() {
        let plates = bar((40, 40));
        let (a, b) = (
            State {
                pan: 0,
                shifts: vec![0],
            },
            State {
                pan: -8,
                shifts: vec![-40],
            },
        );
        let frame =
            |from: &State, to: &State, s: f32| slide_frame(&plates, (360, 100), from, to, s);
        assert_eq!(frame(&a, &b, 0.0), frame(&a, &a, 0.5));
        assert_eq!(frame(&a, &b, 1.0), frame(&b, &b, 0.3));
        let mid = frame(&a, &b, 0.5);
        assert_eq!(mid.dimensions(), (360, 100));
        assert_eq!(mid.get_pixel(0, 5).0, [24, 0, 7]);
        assert_eq!(mid.get_pixel(105, 5).0, [129, 0, 7]);
        assert_eq!(mid.get_pixel(106, 5).0, [250, 251, 252]);
        assert_eq!(mid.get_pixel(155, 5).0, [250, 251, 252]);
        assert_eq!(mid.get_pixel(156, 5).0, [180, 0, 7]);
    }

    #[test]
    fn a_frame_at_rest_is_the_input() {
        let (picture, depth, gw, gh) =
            made(960, 540, &[(0, 200, 0.5), (400, 580, 0.9), (700, 790, 0.7)]);
        let plates = plates_of(&picture, &depth, gw, gh);
        assert!((0..3).all(|k| plates.slides(k)));
        assert_ne!(&plates.ground, picture.as_raw());
        let rest = State::default();
        let whole = slide_frame(&plates, (960, 540), &rest, &rest, 1.0);
        assert_eq!(whole.as_raw(), picture.as_raw());
        for pan in [-30, 0, 30] {
            let state = State {
                pan,
                shifts: vec![0; 3],
            };
            let frame = slide_frame(&plates, (900, 500), &state, &state, 0.4);
            let crop = image::imageops::crop_imm(&picture, (30 - pan) as u32, 20, 900, 500);
            assert_eq!(frame, crop.to_image(), "{pan}");
        }
        let moved = State {
            pan: 0,
            shifts: vec![0, 0, 32],
        };
        assert_ne!(slide_frame(&plates, (960, 540), &rest, &moved, 1.0), whole);
        assert_eq!(slide_frame(&plates, (960, 540), &rest, &moved, 0.0), whole);
    }

    #[test]
    fn a_frame_never_leaves_the_picture() {
        let plates = bar((40, 40));
        for (pan, first, last) in [
            (900, [0, 0, 7], [103, 1, 7]),
            (-900, [40, 0, 7], [143, 1, 7]),
        ] {
            let state = State {
                pan,
                shifts: vec![pan],
            };
            let frame = slide_frame(&plates, (360, 100), &state, &state, 1.0);
            assert_eq!(
                (frame.get_pixel(0, 99).0, frame.get_pixel(359, 0).0),
                (first, last)
            );
            let inside = |p: &image::Rgb<u8>| {
                p.0 == [250, 251, 252]
                    || (p.0[2] == 7 && p.0[0] as u32 + 256 * (p.0[1] as u32) < 400)
            };
            assert!(frame.pixels().all(inside));
        }
        let tall = slide_frame(
            &plates,
            (9000, 9000),
            &State::default(),
            &State::default(),
            f32::NAN,
        );
        assert_eq!(tall.dimensions(), (400, 100));
    }
}
