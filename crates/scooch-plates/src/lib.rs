//! Runs the two published models once per wallpaper and returns the slide plates.
//!
//! [`Runner::open`] loads ONNX Runtime from a file the host names. [`Runner::depth`] runs Depth Anything V2 Small, [`Runner::heal`] runs the MI-GAN pipeline on the squares of a plan and [`Runner::make`] runs the whole chain. One model is in memory at a time and each model leaves memory when its step ends.

use ort::environment::Environment;
use ort::value::TensorElementType;
use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;

/// The most threads one model run uses, and the default.
pub const THREADS: usize = 2;
/// The short side of the picture the depth model sees, in pixels.
pub const SHORT: u32 = 518;
const PATCH: u32 = 14;
const LONGEST: u32 = SHORT * 4;
const BITS: u32 = 22;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const DEVIATION: [f32; 3] = [0.229, 0.224, 0.225];
const DEPTH_INPUTS: [(&str, TensorElementType); 1] = [("pixel_values", TensorElementType::Float32)];
const FILL_INPUTS: [(&str, TensorElementType); 2] = [
    ("image", TensorElementType::Uint8),
    ("mask", TensorElementType::Uint8),
];

static HOME: Mutex<(Option<PathBuf>, Option<Environment>)> = Mutex::new((None, None));

/// Why a step failed. Each value holds a text for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// ONNX Runtime is missing or did not load.
    Library(String),
    /// A model file is missing or did not load.
    Model(String),
    /// A model takes other inputs than the runner gives.
    Inputs(String),
    /// A picture or a square has a size no model run fits.
    Picture(String),
    /// A model run failed.
    Run(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Error::Library(text)
        | Error::Model(text)
        | Error::Inputs(text)
        | Error::Picture(text)
        | Error::Run(text)) = self;
        f.write_str(text)
    }
}

impl std::error::Error for Error {}

/// A depth grid, row by row, where larger is nearer, as [`scooch_core::slide::plan`] takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Depth {
    pub width: u32,
    pub height: u32,
    pub values: Vec<f32>,
}

/// The seconds each step of [`Runner::make`] took and the number of squares the plan held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timing {
    pub depth: f32,
    pub plan: f32,
    pub heal: f32,
    pub finish: f32,
    pub squares: usize,
}

/// ONNX Runtime, the two model files and a thread count.
#[derive(Clone, Debug)]
pub struct Runner {
    depth_model: PathBuf,
    fill_model: PathBuf,
    threads: usize,
    environment: Environment,
}

/// The size the depth model sees for a picture, each side a multiple of 14 with the short side at [`SHORT`]. `None` for an empty picture and for a picture more than four times as long as wide.
pub fn depth_size(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale = SHORT as f64 / width.min(height) as f64;
    let side = |v: u32| (v as f64 * scale / PATCH as f64).round_ties_even().max(1.0) * PATCH as f64;
    let (w, h) = (side(width), side(height));
    (w.max(h) <= LONGEST as f64).then_some((w as u32, h as u32))
}

fn cubic(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        (((x - 5.0) * x + 8.0) * x - 4.0) * -0.5
    } else {
        0.0
    }
}

fn taps(from: usize, to: usize) -> Vec<(usize, Vec<i32>)> {
    let scale = from as f64 / to as f64;
    let stretch = scale.max(1.0);
    let reach = 2.0 * stretch;
    (0..to)
        .map(|i| {
            let centre = (i as f64 + 0.5) * scale;
            let first = ((centre - reach + 0.5) as i64).max(0) as usize;
            let end = ((centre + reach + 0.5) as i64).min(from as i64) as usize;
            let weights: Vec<f64> = (first..end)
                .map(|x| cubic((x as f64 - centre + 0.5) * (1.0 / stretch)))
                .collect();
            let total: f64 = weights.iter().sum();
            let fixed = weights
                .iter()
                .map(|w| {
                    let w = if total != 0.0 { w / total } else { *w } * (1u32 << BITS) as f64;
                    (w + if w < 0.0 { -0.5 } else { 0.5 }) as i32
                })
                .collect();
            (first, fixed)
        })
        .collect()
}

/// The picture at another size by the bicubic rule of Pillow, byte for byte. Each row is scaled first, then each column, in fixed point with 22 bits.
fn resize(
    source: &[u8],
    width: usize,
    height: usize,
    to_width: usize,
    to_height: usize,
) -> Vec<u8> {
    let byte = |sum: i32| (sum >> BITS).clamp(0, 255) as u8;
    let half = 1i32 << (BITS - 1);
    let mut wide = vec![0u8; to_width * height * 3];
    let columns = taps(width, to_width);
    for (line, out) in source
        .chunks_exact(width * 3)
        .zip(wide.chunks_exact_mut(to_width * 3))
    {
        for ((first, weights), pixel) in columns.iter().zip(out.as_chunks_mut::<3>().0.iter_mut()) {
            for (c, value) in pixel.iter_mut().enumerate() {
                let at = first * 3 + c;
                *value = byte(
                    weights
                        .iter()
                        .enumerate()
                        .fold(half, |sum, (k, w)| sum + line[at + k * 3] as i32 * w),
                );
            }
        }
    }
    let stride = to_width * 3;
    let mut out = vec![0u8; stride * to_height];
    for ((first, weights), line) in taps(height, to_height)
        .iter()
        .zip(out.chunks_exact_mut(stride))
    {
        for (i, value) in line.iter_mut().enumerate() {
            let at = first * stride + i;
            *value = byte(
                weights
                    .iter()
                    .enumerate()
                    .fold(half, |sum, (k, w)| sum + wide[at + k * stride] as i32 * w),
            );
        }
    }
    out
}

/// The mask the fill model takes for the mask of a [`Window`]. A window marks the pixels to paint with 255 and the model marks them with 0.
pub fn kept(mask: &[u8]) -> Vec<u8> {
    mask.iter().map(|&m| if m == 0 { 255 } else { 0 }).collect()
}

fn planes(rgb: &[u8], out: &mut [u8]) {
    let area = rgb.len() / 3;
    for (i, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            out[c * area + i] = pixel[c];
        }
    }
}

fn pixels(planes: &[u8]) -> Vec<u8> {
    let area = planes.len() / 3;
    let mut rgb = vec![0u8; planes.len()];
    for (i, pixel) in rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        for c in 0..3 {
            pixel[c] = planes[c * area + i];
        }
    }
    rgb
}
