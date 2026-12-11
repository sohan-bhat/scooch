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

