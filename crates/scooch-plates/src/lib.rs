//! Runs the two published models once per wallpaper and returns the slide plates.
//!
//! [`Runner::open`] loads ONNX Runtime from a file the host names. [`Runner::depth`] runs Depth Anything V2 Small, [`Runner::heal`] runs the MI-GAN pipeline on the squares of a plan and [`Runner::make`] runs the whole chain. One model is in memory at a time and each model leaves memory when its step ends.

use ort::environment::Environment;
use ort::session::Session;
use ort::value::{TensorElementType, TensorRef};
use scooch_core::slide::{self, Plates, Window, SQUARE};
use scooch_core::RgbImage;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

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

fn fits(windows: &[Window]) -> Result<(), Error> {
    let area = (SQUARE * SQUARE) as usize;
    match windows.iter().position(|w| w.rgb.len() != area * 3 || w.mask.len() != area) {
        Some(i) => Err(Error::Picture(format!(
            "square {i} holds {} colour bytes and {} mask bytes, and a square of {SQUARE} by {SQUARE} pixels holds {} and {area}",
            windows[i].rgb.len(),
            windows[i].mask.len(),
            area * 3
        ))),
        None => Ok(()),
    }
}

fn names(inputs: &[(String, Option<TensorElementType>)]) -> String {
    let parts: Vec<String> = inputs
        .iter()
        .map(|(name, kind)| match kind {
            Some(kind) => format!("{name} of {kind}"),
            None => format!("{name} of no tensor type"),
        })
        .collect();
    if parts.is_empty() {
        "no input".into()
    } else {
        parts.join(" and ")
    }
}

fn check(
    session: &Session,
    title: &str,
    path: &Path,
    wanted: &[(&str, TensorElementType)],
) -> Result<(), Error> {
    let found: Vec<(String, Option<TensorElementType>)> = session
        .inputs()
        .iter()
        .map(|input| (input.name().to_string(), input.dtype().tensor_type()))
        .collect();
    let same = found.len() == wanted.len()
        && wanted
            .iter()
            .all(|(name, kind)| found.iter().any(|(n, k)| n == name && *k == Some(*kind)));
    if same {
        return Ok(());
    }
    let wanted: Vec<(String, Option<TensorElementType>)> = wanted
        .iter()
        .map(|(name, kind)| (name.to_string(), Some(*kind)))
        .collect();
    Err(Error::Inputs(format!(
        "the {title} model at {} takes {} and the runner gives {}",
        path.display(),
        names(&found),
        names(&wanted)
    )))
}

impl Runner {
    /// Loads ONNX Runtime from the file at `library` and keeps the paths of the depth model and the fill model. One process holds one library, so a later call with another library fails.
    pub fn open(library: &Path, depth_model: &Path, fill_model: &Path) -> Result<Runner, Error> {
        if !library.is_file() {
            return Err(Error::Library(format!(
                "ONNX Runtime was not found at {}",
                library.display()
            )));
        }
        for (title, path) in [("depth", depth_model), ("fill", fill_model)] {
            if !path.is_file() {
                return Err(Error::Model(format!(
                    "the {title} model was not found at {}",
                    path.display()
                )));
            }
        }
        let library = library
            .canonicalize()
            .unwrap_or_else(|_| library.to_path_buf());
        let mut home = HOME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(first) = home.0.as_ref().filter(|first| **first != library) {
            return Err(Error::Library(format!(
                "ONNX Runtime is loaded from {} and one process holds one library, so {} stays unloaded",
                first.display(),
                library.display()
            )));
        }
        let environment = match &home.1 {
            Some(environment) => environment.clone(),
            None => {
                let builder = ort::init_from(&library)
                    .map_err(|e| Error::Library(format!("ONNX Runtime did not load, {e}")))?;
                home.0 = Some(library.clone());
                let environment = builder
                    .with_name("scooch")
                    .with_telemetry(false)
                    .build()
                    .map_err(|e| {
                        Error::Library(format!(
                            "ONNX Runtime at {} did not start, {e}",
                            library.display()
                        ))
                    })?;
                home.1 = Some(environment.clone());
                environment
            }
        };
        Ok(Runner {
            depth_model: depth_model.to_path_buf(),
            fill_model: fill_model.to_path_buf(),
            threads: THREADS,
            environment,
        })
    }

    /// The same runner with `threads` threads inside one model run, from 1 to [`THREADS`].
    pub fn with_threads(mut self, threads: usize) -> Runner {
        self.threads = threads.clamp(1, THREADS);
        self
    }

    fn session(
        &self,
        title: &str,
        path: &Path,
        wanted: &[(&str, TensorElementType)],
    ) -> Result<Session, Error> {
        if !path.is_file() {
            return Err(Error::Model(format!(
                "the {title} model was not found at {}",
                path.display()
            )));
        }
        let fail = |e: &dyn fmt::Display| {
            Error::Model(format!(
                "the {title} model at {} did not load, {e}",
                path.display()
            ))
        };
        let session = Session::builder(&self.environment)
            .map_err(|e| fail(&e))?
            .with_intra_threads(self.threads)
            .map_err(|e| fail(&e))?
            .with_inter_threads(1)
            .map_err(|e| fail(&e))?
            .with_intra_op_spinning(false)
            .map_err(|e| fail(&e))?
            .with_memory_pattern(false)
            .map_err(|e| fail(&e))?
            .commit_from_file(path)
            .map_err(|e| fail(&e))?;
        check(&session, title, path, wanted)?;
        Ok(session)
    }

    /// The depth grid of a picture. The picture is scaled to [`depth_size`] by the bicubic rule of Pillow and the depth model runs once.
    pub fn depth(&self, picture: &RgbImage) -> Result<Depth, Error> {
        let (width, height) = depth_size(picture.width(), picture.height()).ok_or_else(|| {
            Error::Picture(format!(
                "a picture of {} by {} pixels fits no depth run, the long side may be 4 times the short side at most",
                picture.width(),
                picture.height()
            ))
        })?;
        let small = resize(
            picture.as_raw(),
            picture.width() as usize,
            picture.height() as usize,
            width as usize,
            height as usize,
        );
        let area = (width * height) as usize;
        let mut input = vec![0f32; area * 3];
        for (i, pixel) in small.as_chunks::<3>().0.iter().enumerate() {
            for c in 0..3 {
                input[c * area + i] = (pixel[c] as f32 / 255.0 - MEAN[c]) / DEVIATION[c];
            }
        }
        drop(small);
        let mut session = self.session("depth", &self.depth_model, &DEPTH_INPUTS)?;
        let fail = |e: &dyn fmt::Display| Error::Run(format!("the depth run failed, {e}"));
        let shape = [1usize, 3, height as usize, width as usize];
        let tensor = TensorRef::from_array_view((shape, input.as_slice())).map_err(|e| fail(&e))?;
        let outputs = session
            .run(vec![(DEPTH_INPUTS[0].0, tensor)])
            .map_err(|e| fail(&e))?;
        if outputs.len() == 0 {
            return Err(fail(&"the model gave no output"));
        }
        let (_, values) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| fail(&e))?;
        if values.len() != area {
            return Err(fail(&format!(
                "the model gave {} values for a grid of {width} by {height}",
                values.len()
            )));
        }
        Ok(Depth {
            width,
            height,
            values: values.to_vec(),
        })
    }

    /// One healed square of 512 by 512 RGB pixels per window, in the order of the windows, as [`scooch_core::slide::finish`] takes. A window with an empty mask comes back as it went in. The fill model loads only when a mask holds a pixel.
    pub fn heal(&self, windows: &[Window]) -> Result<Vec<Vec<u8>>, Error> {
        fits(windows)?;
        if windows.iter().all(|w| w.mask.iter().all(|&m| m == 0)) {
            return Ok(windows.iter().map(|w| w.rgb.clone()).collect());
        }
        let mut session = self.session("fill", &self.fill_model, &FILL_INPUTS)?;
        let fail = |e: &dyn fmt::Display| Error::Run(format!("the fill run failed, {e}"));
        let side = SQUARE as usize;
        let mut image = vec![0u8; side * side * 3];
        let mut healed = Vec::with_capacity(windows.len());
        for window in windows {
            if window.mask.iter().all(|&m| m == 0) {
                healed.push(window.rgb.clone());
                continue;
            }
            planes(&window.rgb, &mut image);
            let mask = kept(&window.mask);
            let image_tensor =
                TensorRef::from_array_view(([1usize, 3, side, side], image.as_slice()))
                    .map_err(|e| fail(&e))?;
            let mask_tensor =
                TensorRef::from_array_view(([1usize, 1, side, side], mask.as_slice()))
                    .map_err(|e| fail(&e))?;
            let outputs = session
                .run(vec![
                    (FILL_INPUTS[0].0, image_tensor),
                    (FILL_INPUTS[1].0, mask_tensor),
                ])
                .map_err(|e| fail(&e))?;
            if outputs.len() == 0 {
                return Err(fail(&"the model gave no output"));
            }
            let (_, values) = outputs[0]
                .try_extract_tensor::<u8>()
                .map_err(|e| fail(&e))?;
            if values.len() != image.len() {
                return Err(fail(&format!(
                    "the model gave {} bytes for a square of {} bytes",
                    values.len(),
                    image.len()
                )));
            }
            healed.push(pixels(values));
        }
        Ok(healed)
    }

    /// The plates of a picture that covers the screen, through depth, [`scooch_core::slide::plan`], heal and [`scooch_core::slide::finish`]. The depth model leaves memory before the fill model loads.
    pub fn make(&self, picture: &RgbImage) -> Result<(Plates, Timing), Error> {
        let mut timing = Timing::default();
        let mut clock = Instant::now();
        let mut lap = || {
            let seconds = clock.elapsed().as_secs_f32();
            clock = Instant::now();
            seconds
        };
        let depth = self.depth(picture)?;
        timing.depth = lap();
        let plan =
            scooch_core::inside(|| slide::plan(picture, &depth.values, depth.width, depth.height));
        drop(depth);
        timing.plan = lap();
        timing.squares = plan.windows.len();
        let healed = self.heal(&plan.windows)?;
        timing.heal = lap();
        let plates = scooch_core::inside(|| slide::finish(plan, &healed));
        timing.finish = lap();
        Ok((plates, timing))
    }
}
