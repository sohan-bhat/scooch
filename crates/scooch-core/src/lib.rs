//! Saliency, placement solver and renderer for Scooch.
//!
//! A [`Bundle`] is one state of one screen as plain tables. [`frame`] blends two bundles and is the
//! reference for `shaders/frame.wgsl` and `shaders/frame.glsl`, which read the same tables. A pixel
//! position `p` is the pixel center in output pixels from the top left, and every grid is sampled at
//! `p / cell / grid size` in normalized coordinates, so grid texel `i` sits at output pixel `cell * (i + 0.5)`.
//!
//! | Texture | Size | Format | Filter | Wrap |
//! |---|---|---|---|---|
//! | `canvas` | `canvas_width` x `canvas_height`, long side at most twice the output's and at most 8192 | RGBA8 sRGB with mipmaps, alpha 1 | linear, mipmap linear | clamp to edge |
//! | `map_a`, `map_b` | `max(width, height)` x 2, row 0 `xmap`, row 1 `ymap`, padded with the last value | R32F, canvas coordinate from 0 to 1 | none, read with texel fetch | clamp to edge |
//! | `follows` | `max(width, height)` x 4, the rows of [`follow_row`] for the x and y of state a and then of state b, padded with the last value; WGSL only, the GLSL frame solves the same places per pixel | R32F, a place in output pixels | none, read with texel fetch | clamp to edge |
//! | `field_a`, `field_b` | `grid_width` x `grid_height`, a quarter of the output | R16F, distance to the scenery's edge in icon units, negative inside; past an island it is stretched so the shallows end at 1.1 | linear | clamp to edge |
//! | `look_a`, `look_b` | `grid_width` x `grid_height` | RGBA8 unorm: kind (1 cloud, 0 island, and on mist the strength of the soft edge), mark (on clouds the piled puff arcs, on islands the foam strength), broad light, facing with 0.5 for none | linear | clamp to edge |
//! | `pad_a`, `pad_b` | `grid_width` x `grid_height` | RGBA8 sRGB: calm color, alpha is the pad weight | linear | clamp to edge |
//! | `paints_a`, `paints_b` | `paint_width` x `paint_height` x 8 layers, a sixteenth of the output | RGBA8 sRGB array: shallows gain over 4 (alpha land opacity), foam, dry sand (alpha land opacity), wet sand, cloud shade (alpha cloud opacity), cloud light, cloud underside, each holding the mist tone where mist belongs, and in the last layer the mist share in red, which makes mist shrink and swell in a glide like land, the opening under each icon in green, read where the pixel is on screen, the depth of the deepest scenery within 2 units in blue, where 1 stands for 2 units, and the subject guard in alpha, read where each state showed the picture now on screen | linear | clamp to edge |
//! | `ramps_a`, `ramps_b` | 512 x 2 | RGBA8 unorm: row 0 shallows, foam line, sand, wet sand; row 1 cloud body, lit band, underside, unused | linear | clamp to edge |
//!
//! | Uniform | Meaning |
//! |---|---|
//! | `size` | output width and height in pixels |
//! | `grid`, `paint` (`paint_grid` in GLSL) | `grid_width`, `grid_height` and `paint_width`, `paint_height` |
//! | `s` | eased time from bundle A to bundle B |
//! | `unit` | icon height in output pixels, the unit of the field |
//! | `ramp_low`, `ramp_high` | field range the ramps cover, in units |
//! | `reach` | field value past which nothing is painted |
//! | `grain` (`grain_amount` in GLSL) | strength of the sand grain, a hash of the pixel |
//! | `core_lift`, `core_drop` | span and floor of the cloud mark: a cloud's tone is scaled by `1 + mark * core_lift - core_drop` |
//! | `volume_lit`, `volume_dark` | how far broad light lifts a cloud toward its light tone, and how far the underside darkens it |
//! | `grain_scale` | the power of `s` that paces scenery standing alone in a glide, so a bank gains and loses its area evenly |
//! | `grain_floor` | the field range over which a glide hands the look from A to B |
//! | `shadow` (`shadow_at` in GLSL) | how far past its own depth a glide lifts scenery that only one bundle holds, in units, and the room between the scenery of the two bundles, in units, over which the pace goes from `s` to its power |
//! | `spare` | 0 dissolves sky scenery and shrinks and grows land and mist, which stay inside the two end states, 1 dissolves all of it, kept for comparison |
//! | `rise` | the two numbers of [`change`], both 0 for a glide that moves scenery |
//! | `rim`, `belly` | the four numbers of [`paces`] for this frame's `s`; a still of one state may leave them at 0 |
//! | `grain_lod` | unused, kept so the block keeps its layout |

mod analysis;
mod area;
mod blur;
mod bundle;
mod color;
mod look;
mod math;
mod pack;
mod pads;
mod paint;
mod puffs;
mod render;
mod sat;
mod scenery;
mod session;
mod shape;
pub mod slide;
mod solver;
mod surface;
mod table;
mod warp;

pub use bundle::{Bundle, Constants, RAMP};
pub use pack::{fingerprint, half_bits, Canvas, TablesError, TABLES_VERSION};
pub use session::{Draft, Drawn, Map, Session};
#[doc(hidden)]
pub use puffs::SITES_MOST;
pub use image::{GrayImage, RgbImage, RgbaImage};
pub use paint::Materials;
pub use shape::FIELD_STEP as SCENERY_FIELD_STEP;
use serde::{Deserialize, Serialize};

pub const TABLE: usize = 257;

#[doc(hidden)]
pub const ISLAND_WATER: [u8; 3] = [20, 110, 120];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    pub icons: Vec<Rect>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scenery {
    Auto,
    Islands,
    Clouds,
    #[default]
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub strength: f32,
    pub max_zoom: f32,
    pub mirror: bool,
    pub pads: f32,
    pub scenery: Scenery,
}

fn one() -> f32 {
    1.0
}

impl Default for Options {
    fn default() -> Self {
        Self { strength: 1.0, max_zoom: 1.3, mirror: false, pads: 0.7, scenery: Scenery::Off }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    pub width: u32,
    pub height: u32,
    pub saliency: Vec<f32>,
    pub busy: Vec<f32>,
    pub subject: Rect,
    #[serde(default)]
    pub flat: bool,
    #[serde(default)]
    pub source_width: u32,
    #[serde(default)]
    pub source_height: u32,
    #[serde(default)]
    pub palette: Vec<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    #[serde(default)]
    pub fx: Vec<f32>,
    #[serde(default)]
    pub fy: Vec<f32>,
    #[serde(default = "one")]
    pub zoom: f32,
    #[serde(default)]
    pub mirrored: bool,
    #[serde(default)]
    pub crop: [f32; 4],
    #[serde(default)]
    pub shift: [f32; 2],
}

/// The number of threads in the pool `inside` runs work on.
pub const WORKERS: usize = 3;

/// Runs `work` on a pool of `WORKERS` threads that is built at the first call and sleeps between calls. Every parallel loop `work` reaches runs on that pool. Where no thread can start, `work` runs on the calling thread.
pub fn inside<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    match POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(WORKERS).thread_name(|index| format!("scooch-work-{index}")).build().ok()) {
        Some(pool) => pool.install(work),
        None => work(),
    }
}

pub fn analyze(image: &RgbImage) -> Analysis {
    analysis::analyze(image)
}

pub fn solve(analysis: &Analysis, scene: &Scene, options: &Options, previous: Option<&Placement>) -> Placement {
    solver::solve(analysis, scene, options, previous)
}

/// The version of the rules that decide where scenery belongs. It is part of `belonging_stamp`, so an answer kept from a build with other rules never matches. A rule change that moves any answer raises it.
pub const BELONGING_VERSION: u32 = 3;

/// The layout of the file `Map::to_bytes` writes. A change to that layout raises it.
pub const BELONGING_MAP_FORMAT: u32 = 2;

/// Each belonging version with the digest of the answers it gives over the test set. A test checks the last entry against the rules as they are.
#[doc(hidden)]
pub const BELONGING_ANSWERS: &[(u32, u64)] = &[(1, 0x44fb_d8cd_2af2_5f5f), (2, 0xfc36_2b43_6890_42ea), (3, 0x1232_939d_c65a_0442)];

/// A hash of everything the belonging map depends on apart from the picture's pixels: the belonging version, the analysis, the screen size, the icon unit and the scenery setting. It is the key a `Session` compares before it reuses a map, so a caller that keeps the answer of `Session::belongs` beside its own picture key and this stamp knows when the answer still holds.
pub fn belonging_stamp(analysis: &Analysis, scene: &Scene, options: &Options) -> u64 {
    look::stamp(look::print(analysis), scene, options)
}

/// A quick placement near the previous one, only for while an icon is held. It searches nearby pans only and can hide more of the subject than `solve`, so the caller follows it with a full `solve` when the icon is dropped.
pub fn solve_near(analysis: &Analysis, scene: &Scene, options: &Options, previous: &Placement, budget: std::time::Duration) -> Placement {
    let started = std::time::Instant::now();
    solver::solve_near(analysis, scene, options, previous, budget, &|| started.elapsed())
}

/// `solve_near` with the caller's clock, for targets without `std::time::Instant`. `elapsed` returns the time since the call began.
pub fn solve_near_timed(analysis: &Analysis, scene: &Scene, options: &Options, previous: &Placement, budget: std::time::Duration, elapsed: &dyn Fn() -> std::time::Duration) -> Placement {
    solver::solve_near(analysis, scene, options, previous, budget, elapsed)
}

pub fn render(image: &RgbImage, placement: &Placement, scene: &Scene, options: &Options) -> RgbImage {
    render::render(image, None, placement, scene, options)
}

pub fn render_with(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> RgbImage {
    render::render(image, Some(analysis), placement, scene, options)
}

pub fn render_painted(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> RgbImage {
    let (mut picture, layer) = render::layers(image, Some(analysis), placement, scene, options, Some(materials));
    paint::composite(&mut picture, &layer);
    picture
}

pub fn bundle(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> Bundle {
    bundle::make(image, analysis, placement, scene, options, &paint::materials(analysis))
}

#[doc(hidden)]
pub fn regions(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Vec<[u8; 4]>, u32, u32) {
    bundle::regions(image, analysis, placement, scene, options, &paint::materials(analysis))
}

pub fn still(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Bundle, RgbImage) {
    render::still(image, analysis, placement, scene, options)
}

/// Whether a still of this scene carries scenery. Mist belongs wherever clouds and islands do not, and every icon keeps a core of scenery, so the answer is yes whenever scenery is on and the scene has icons.
pub fn scenery_active(_analysis: &Analysis, _placement: &Placement, scene: &Scene, options: &Options) -> bool {
    scenery::active(scene, options)
}

pub fn canvas(image: &RgbImage, width: u32, height: u32) -> Canvas {
    let made = bundle::canvas(image, width, height);
    Canvas { width: made.width(), height: made.height(), pixels: made.into_owned().into_raw() }
}

pub fn frame(a: &Bundle, b: &Bundle, s: f32) -> RgbImage {
    bundle::frame(a, b, s)
}

#[doc(hidden)]
pub fn solid_cells(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Vec<bool>, u32, u32) {
    bundle::solid_cells(image, analysis, placement, scene, options, &paint::materials(analysis))
}

#[doc(hidden)]
pub fn belonging_map(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Vec<[f32; 3]>, u32, u32) {
    bundle::belonging_map(image, analysis, placement, scene, options, &paint::materials(analysis))
}

#[doc(hidden)]
pub fn frame_through(a: &Bundle, b: &Bundle, s: f32) -> RgbImage {
    bundle::frame_through(a, b, s)
}

#[doc(hidden)]
pub use bundle::Banks;

/// One row of the `follows` table of a glide frame at eased progress `s`. `own` is this state's x map or y map as 32 bit numbers and `other` the other state's. Entry `i` is the place in this state's own frame, in pixels with centres at half steps, that shows the picture point which pixel `i` shows in the glide frame, so the subject guard is read where the subject lies. A host that glides fills the four rows for every frame, state a's x and y with `s` and then state b's with `1 - s`, each padded to the longer side, so no pixel inverts a map. For two states with the same maps every entry is `i + 0.5`.
pub fn follow_row(own: &[f32], other: &[f32], s: f32) -> Vec<f32> {
    bundle::follow_row(own, other, s)
}

/// The `rim` and `belly` uniforms of a glide frame at eased progress `s`, with `rise` the `grain_scale` constant. `rim` is `1 - s` and `s` to the power `rise`, the pace of a bank that stands alone, and `belly` the same two to the power 0.7, the pace of new scenery beside a neighbour. A host that glides sets the four numbers for every frame, so no pixel takes a power.
pub fn paces(s: f32, rise: f32) -> [f32; 4] {
    bundle::paces(s, rise)
}

/// The `rise` uniform for a glide from the field `a` to the field `b`. The first number is the depth in units of the deepest new scenery when the glide only gains scenery, such as a new icon, and the second the depth of the deepest scenery that leaves when the glide only loses scenery, such as a deleted icon. Both are 0 for every other glide. In a glide that only gains scenery the old scenery stands still and the new scenery rises from its deepest place, whether or not it joins a neighbour, and a glide that only loses scenery runs the other way.
pub fn change(a: &[f32], b: &[f32]) -> [f32; 2] {
    bundle::change(a, b)
}

/// How far the banks inside the pixel box `x0, y0, x1, y1` have come at each eased time in `steps` of a glide from `a` to `b`. Every frame's scenery is laid over the picture as `b` shows it, so a picture that moves in the glide does not count. `came` counts the pixels that solid scenery covers in `b` and less than half covers in `a`, where the colour differs by at least 24 of 255, and `there` is the share of them whose colour has moved at least half way to its last colour. `went` and `left` say the same of the pixels that lose their solid scenery, as the share that has not yet moved half way.
#[doc(hidden)]
pub fn banks(a: &Bundle, b: &Bundle, area: [u32; 4], steps: &[f32]) -> Banks {
    bundle::banks(a, b, area, steps)
}

pub fn frame_dissolve(a: &Bundle, b: &Bundle, s: f32) -> RgbImage {
    bundle::frame_with(a, b, s, bundle::Glide::Dissolve)
}

pub fn frame_dissolve_layers(a: &Bundle, b: &Bundle, s: f32) -> Layers {
    let (picture, scenery) = bundle::layers_with(a, b, s, bundle::Glide::Dissolve);
    Layers { picture, scenery }
}

pub fn frame_layers(a: &Bundle, b: &Bundle, s: f32) -> Layers {
    let (picture, scenery) = bundle::layers(a, b, s);
    Layers { picture, scenery }
}

pub fn compatible(a: &Bundle, b: &Bundle) -> bool {
    bundle::compatible(a, b)
}

pub struct Layers {
    pub picture: RgbImage,
    pub scenery: RgbaImage,
}

pub fn render_layers(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> Layers {
    let (picture, scenery) = render::layers(image, Some(analysis), placement, scene, options, None);
    Layers { picture, scenery }
}

pub fn composite(picture: &mut RgbImage, scenery: &RgbaImage) {
    paint::composite(picture, scenery)
}

pub fn materials(analysis: &Analysis) -> Materials {
    paint::materials(analysis)
}

pub fn scenery_field(scene: &Scene, width: u32, height: u32) -> GrayImage {
    shape::field_image(scene, width, height)
}

pub fn pads_active(analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> bool {
    pads::active(analysis, placement, scene, options)
}

pub fn home(analysis: &Analysis, scene: &Scene) -> Placement {
    solver::home(analysis, scene)
}

pub fn fill(image_width: u32, image_height: u32, scene: &Scene) -> Placement {
    table::fill(image_width, image_height, scene.width, scene.height)
}

pub fn hidden_share(analysis: &Analysis, scene: &Scene, placement: &Placement) -> f32 {
    solver::hidden_share(analysis, scene, placement)
}

/// Whether the icons still sit on the subject of the picture with this placement.
pub fn on_subject(analysis: &Analysis, scene: &Scene, placement: &Placement) -> bool {
    solver::on_subject(analysis, scene, placement)
}

#[doc(hidden)]
pub use solver::{FLIP_FLOOR, FLIP_SHARE};

#[doc(hidden)]
pub fn flip_sides(analysis: &Analysis, scene: &Scene, options: &Options, previous: Option<&Placement>) -> [Option<(Placement, f64)>; 2] {
    solver::flip_sides(analysis, scene, options, previous)
}

#[doc(hidden)]
pub fn placement_cost(analysis: &Analysis, scene: &Scene, options: &Options, placement: &Placement) -> f64 {
    solver::placement_cost(analysis, scene, options, placement)
}

#[doc(hidden)]
pub fn placement_parts(analysis: &Analysis, scene: &Scene, options: &Options, placement: &Placement) -> [f64; 7] {
    solver::placement_parts(analysis, scene, options, placement)
}

pub fn saliency_image(analysis: &Analysis) -> GrayImage {
    analysis::gray(analysis.width, analysis.height, &analysis.saliency)
}

pub fn busy_image(analysis: &Analysis) -> GrayImage {
    analysis::gray(analysis.width, analysis.height, &analysis.busy)
}

#[cfg(feature = "codecs")]
pub fn open(path: &std::path::Path) -> image::ImageResult<RgbImage> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    Ok(picture.to_rgb8())
}

#[cfg(feature = "codecs")]
pub fn encode_jpeg(image: &RgbImage, quality: u8) -> image::ImageResult<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(image)?;
    Ok(out)
}

#[cfg(feature = "codecs")]
pub fn encode_png(image: &RgbImage) -> image::ImageResult<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive).write_image(image, image.width(), image.height(), image::ExtendedColorType::Rgb8)?;
    Ok(out)
}
