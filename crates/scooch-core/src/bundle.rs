use crate::area;
use crate::look::{self, Sampled, P};
use crate::pads::{self, Lookup};
use crate::paint::{self, Materials, CLOUD, DEEP, FOAM, GAIN, GUARD, LAYERS, LIT, SAND, SHALLOW, WET};
use crate::render;
use crate::shape::{self, smoothstep, Grid, Q};
use crate::table::{self, Curve};
use crate::{color, math, scenery, Analysis, Options, Placement, RgbImage, RgbaImage, Scene};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::Arc;

pub const RAMP: usize = 512;
const RAMP_RANGE: (f32, f32) = (look::FLOOR, look::HOLD.1);
const CANVAS_MOST: u32 = 8192;
const EDGE: f32 = 0.75;
const SHALLOW_POWER: f32 = 2.2;
const FOAM_LINE: (f32, f32) = (0.05, 0.01);
const BEACH: (f32, f32) = (0.12, 0.25);
const BAND: f32 = 0.3;
const UNDER: f32 = 0.15;
const BROAD_MIX: f32 = 0.9;
const UNDER_MIX: f32 = 0.9;
const GRAIN_DOUBLE: f32 = 0.6;
const GRAIN_MIX: [u32; 3] = [0x8da6_b343, 0xd816_3841, 0x5bd1_e995];
const GRAIN_SHIFT: [u32; 3] = [13, 15, 8];
const GLIDE_RISE: f32 = 0.6;
const GLIDE_PAST: f32 = 0.08;
const GLIDE_LONE: f32 = 0.3;
const GLIDE_ROOM: f32 = 0.0001;
const GLIDE_SAME: f32 = 0.001;
const GLIDE_BESIDE: f32 = 0.7;
const GLIDE_CLEAR: f32 = 0.25;
const RING: (f32, f32) = (0.12, 1.0);
const GLIDE_ROUND: (f32, f32, f32, f32) = (0.22, 0.01, 0.2, 0.25);
const GLIDE_OWNED: (f32, f32) = (1.6, 0.8);
const GLIDE_NEAR: (f32, f32) = (0.6, 1.2);
const LABEL_DEEPEN: f32 = 0.0;
const LABEL_CAP: f32 = 0.373;
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
const GLIDE_BLEND: f32 = 0.1;
const GLIDE_EDGE: f32 = 4.0;
const GLIDE_RIM: f32 = 40.0;
const FOLLOW_STEPS: usize = 2;
const BANK_COVER: i32 = 128;
const BANK_SOLID: i32 = 250;
const BANK_TOLD: i32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Constants {
    pub unit: f32,
    pub ramp_low: f32,
    pub ramp_high: f32,
    pub reach: f32,
    pub shadow: [f32; 2],
    pub rim: [f32; 2],
    pub belly: [f32; 2],
    pub grain: f32,
    pub grain_scale: f32,
    pub grain_floor: f32,
    pub core_lift: f32,
    pub core_drop: f32,
    pub volume_lit: f32,
    pub volume_dark: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub width: u32,
    pub height: u32,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub canvas: Vec<u8>,
    pub xmap: Vec<f64>,
    pub ymap: Vec<f64>,
    pub ratio: f64,
    pub grid_width: u32,
    pub grid_height: u32,
    pub field: Vec<f32>,
    pub look: Vec<u8>,
    pub pad: Vec<u8>,
    pub paint_width: u32,
    pub paint_height: u32,
    pub paints: Vec<u8>,
    pub ramps: Vec<u8>,
    pub constants: Constants,
}

impl Bundle {
    /// True when these tables carry no scenery at all, so no field, look, paints or guard were built. That is so when scenery is off and when nothing belongs anywhere on the picture.
    pub fn bare(&self) -> bool {
        self.paints.iter().all(|b| *b == 0) && self.look.iter().all(|b| *b == 0)
    }

    pub fn mirrored(&self) -> bool {
        self.xmap.len() > 1 && self.xmap[self.xmap.len() - 1] < self.xmap[0]
    }

    pub fn table_bytes(&self) -> usize {
        self.xmap.len() * 4 + self.ymap.len() * 4 + self.field.len() * 2 + self.look.len() + self.pad.len() + self.paints.len() + self.ramps.len()
    }

    fn grid(&self) -> Grid {
        Grid { w: self.grid_width as usize, h: self.grid_height as usize, cell: Q }
    }

    fn paint_grid(&self) -> Grid {
        Grid { w: self.paint_width as usize, h: self.paint_height as usize, cell: P }
    }
}

pub fn half(v: f32) -> f32 {
    if !v.is_finite() {
        return if v.is_nan() { 0.0 } else { v.signum() * 65504.0 };
    }
    let clamped = v.clamp(-65504.0, 65504.0);
    let bits = clamped.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 127;
    if exponent < -14 {
        let step = 2.0f32.powi(-24);
        return (clamped / step).round() * step;
    }
    let drop = 13u32;
    let half_ulp = 1u32 << (drop - 1);
    let mantissa = bits & ((1 << drop) - 1);
    let mut kept = bits & !((1 << drop) - 1);
    if mantissa > half_ulp || (mantissa == half_ulp && (kept >> drop) & 1 == 1) {
        kept += 1 << drop;
    }
    f32::from_bits(kept)
}

pub(crate) fn ramps(u: f32) -> Vec<u8> {
    let mut out = vec![0u8; RAMP * 8];
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let cell = look::CELL * u;
    for k in 0..RAMP {
        let t = RAMP_RANGE.0 + (RAMP_RANGE.1 - RAMP_RANGE.0) * k as f32 / (RAMP - 1) as f32;
        let d = t * u;
        let depth = (-d).max(0.0);
        let shallow = if d <= 0.0 { 1.0 } else { math::powf((1.0 - d / cell).max(0.0), SHALLOW_POWER) };
        let foam = if d <= 0.0 { 1.0 } else { smoothstep(FOAM_LINE.0 * cell, FOAM_LINE.1 * cell, d) };
        let first = [shallow, foam, smoothstep(EDGE, -EDGE, d), smoothstep(BEACH.0 * u, (BEACH.0 + BEACH.1) * u, depth)];
        let second = [(0.5 - d).clamp(0.0, 1.0), smoothstep(BAND * cell, 0.0, depth), smoothstep(UNDER * cell, 0.0, depth), 0.0];
        for c in 0..4 {
            out[k * 4 + c] = byte(first[c]);
            out[(RAMP + k) * 4 + c] = byte(second[c]);
        }
    }
    out
}

pub fn grain_hash(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(GRAIN_MIX[0]) ^ y.wrapping_mul(GRAIN_MIX[1]);
    h ^= h >> GRAIN_SHIFT[0];
    h = h.wrapping_mul(GRAIN_MIX[2]);
    h ^= h >> GRAIN_SHIFT[1];
    (h >> GRAIN_SHIFT[2]) as f32 / 16_777_215.0
}

#[inline(always)]
fn grain_at(c: &Constants, x: u32, y: u32) -> f32 {
    1.0 + c.grain * ((grain_hash(x, y) - 0.5) + GRAIN_DOUBLE * (grain_hash(x / 2, y / 2) - 0.5))
}

pub fn canvas(image: &RgbImage, width: u32, height: u32) -> Cow<'_, RgbImage> {
    let cap = (2 * width.max(height)).clamp(1, CANVAS_MOST);
    let long = image.width().max(image.height());
    if long <= cap {
        Cow::Borrowed(image)
    } else {
        Cow::Owned(render::shrink(image, long.div_ceil(cap)))
    }
}

fn sample(canvas: &RgbImage, decode: &[f32; 256], x: f64, y: f64) -> [f32; 3] {
    let (cw, ch) = (canvas.width() as i64, canvas.height() as i64);
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = ((x - fx) as f32, (y - fy) as f32);
    let raw = canvas.as_raw();
    let at = |a: i64, b: i64| {
        let i = (b.clamp(0, ch - 1) * cw + a.clamp(0, cw - 1)) as usize * 3;
        [decode[raw[i] as usize], decode[raw[i + 1] as usize], decode[raw[i + 2] as usize]]
    };
    let (x0, y0) = (fx as i64, fy as i64);
    let (p, q, r, s) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
    std::array::from_fn(|k| {
        let top = p[k] + (q[k] - p[k]) * tx;
        let bottom = r[k] + (s[k] - r[k]) * tx;
        top + (bottom - top) * ty
    })
}

fn centers(map: &[f64], cells: usize) -> Vec<f64> {
    (0..cells)
        .map(|cell| {
            let (a, b) = ((cell * Q + Q / 2 - 1).min(map.len() - 1), (cell * Q + Q / 2).min(map.len() - 1));
            (map[a] + map[b]) * 0.5
        })
        .collect()
}

fn small_picture(canvas: &RgbImage, columns: &[f64], rows: &[f64]) -> Vec<[f32; 3]> {
    let decode = color::decode_table();
    let (cw, ch) = (canvas.width() as f64, canvas.height() as f64);
    let (xs, ys): (Vec<f64>, Vec<f64>) = (columns.iter().map(|f| f * cw - 0.5).collect(), rows.iter().map(|f| f * ch - 0.5).collect());
    (0..xs.len() * ys.len()).into_par_iter().map(|c| sample(canvas, decode, xs[c % xs.len()], ys[c / xs.len()])).collect()
}

fn planes(found: &Analysis, ax: Vec<f32>, ay: Vec<f32>, grid: &Grid) -> (Lookup, bool, Vec<f32>, Vec<f32>) {
    let (aw, ah) = (found.width as usize, found.height as usize);
    let usable = aw > 0 && ah > 0 && found.saliency.len() == aw * ah && found.busy.len() == aw * ah;
    let lookup = Lookup { ax, ay, aw: aw.max(1), ah: ah.max(1) };
    let clean = |v: &f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let (saliency, busy) = if usable {
        let s: Vec<f32> = if found.flat { vec![0.0; aw * ah] } else { found.saliency.iter().map(clean).collect() };
        let b: Vec<f32> = found.busy.iter().map(clean).collect();
        (lookup.plane(&s, grid), lookup.plane(&b, grid))
    } else {
        (vec![0.0; grid.w * grid.h], vec![0.0; grid.w * grid.h])
    };
    (lookup, usable, saliency, busy)
}

pub struct Home {
    pub grid: Grid,
    pub small: Vec<[f32; 3]>,
    pub saliency: Vec<f32>,
    pub busy: Vec<f32>,
    pub columns: Vec<f64>,
    pub rows: Vec<f64>,
}

impl Home {
    pub fn sampled(&self) -> Sampled<'_> {
        Sampled { grid: self.grid, small: &self.small, saliency: &self.saliency, busy: &self.busy, columns: &self.columns, rows: &self.rows }
    }
}

pub fn home(canvas: &RgbImage, found: &Analysis, source: (u32, u32), screen: (u32, u32)) -> Home {
    let (grid, size) = look::home_grid(source, screen);
    let fraction = |k: usize, span: f64| ((k * grid.cell) as f64 + grid.cell as f64 / 2.0) / span;
    let columns: Vec<f64> = (0..grid.w).map(|i| fraction(i, size[0])).collect();
    let rows: Vec<f64> = (0..grid.h).map(|j| fraction(j, size[1])).collect();
    let small = small_picture(canvas, &columns, &rows);
    let (aw, ah) = (found.width.max(1) as f64, found.height.max(1) as f64);
    let ax = columns.iter().map(|f| (f * aw - 0.5) as f32).collect();
    let ay = rows.iter().map(|f| (f * ah - 0.5) as f32).collect();
    let (_, _, saliency, busy) = planes(found, ax, ay, &grid);
    Home { grid, small, saliency, busy, columns, rows }
}

pub fn make(image: &RgbImage, found: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> Bundle {
    still(image, found, placement, scene, options, materials)
}

pub struct Framed {
    pub placement: Placement,
    pub canvas: RgbImage,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub xmap: Vec<f64>,
    pub ymap: Vec<f64>,
    pub ratio: f64,
    pub grid: Grid,
    pub small: Vec<[f32; 3]>,
    pub columns: Vec<f64>,
    pub rows: Vec<f64>,
    pub width: u32,
    pub height: u32,
}

impl Framed {
    pub fn empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.canvas_width == 0 || self.canvas_height == 0
    }
}

pub fn framed((sw, sh): (u32, u32), canvas: RgbImage, placement: &Placement, width: u32, height: u32) -> Framed {
    let placement = if table::usable(&placement.fx) && table::usable(&placement.fy) { placement.clone() } else { table::fill(sw.max(1), sh.max(1), width.max(1), height.max(1)) };
    let (cw, ch) = canvas.dimensions();
    let (xc, yc) = (Curve::new(&placement.fx), Curve::new(&placement.fy));
    let xmap: Vec<f64> = (0..width).map(|i| xc.at((i as f64 + 0.5) / width as f64)).collect();
    let ymap: Vec<f64> = (0..height).map(|j| yc.at((j as f64 + 0.5) / height as f64)).collect();
    let ratio = render::worst_ratio(&placement.fx, cw, width).max(render::worst_ratio(&placement.fy, ch, height));
    let grid = Grid::of(width as usize, height as usize, Q);
    let mut out = Framed { placement, canvas, canvas_width: cw, canvas_height: ch, xmap, ymap, ratio, grid, small: Vec::new(), columns: Vec::new(), rows: Vec::new(), width, height };
    if !out.empty() {
        out.columns = centers(&out.xmap, grid.w);
        out.rows = centers(&out.ymap, grid.h);
        out.small = small_picture(&out.canvas, &out.columns, &out.rows);
    }
    out
}

pub struct Grounded {
    pub lookup: Lookup,
    pub usable: bool,
    pub saliency: Vec<f32>,
    pub busy: Vec<f32>,
}

impl Grounded {
    pub fn sampled<'a>(&'a self, framed: &'a Framed) -> Sampled<'a> {
        Sampled { grid: framed.grid, small: &framed.small, saliency: &self.saliency, busy: &self.busy, columns: &framed.columns, rows: &framed.rows }
    }
}

pub fn grounded(framed: &Framed, found: &Analysis) -> Grounded {
    let (grid, width, height) = (framed.grid, framed.width, framed.height);
    let (aw, ah) = (found.width.max(1) as f64, found.height.max(1) as f64);
    let ax = (0..grid.w).map(|i| (framed.xmap[(i * Q + Q / 2).min(width as usize - 1)] * aw - 0.5) as f32).collect();
    let ay = (0..grid.h).map(|j| (framed.ymap[(j * Q + Q / 2).min(height as usize - 1)] * ah - 0.5) as f32).collect();
    let (lookup, usable, saliency, busy) = planes(found, ax, ay, &grid);
    Grounded { lookup, usable, saliency, busy }
}

pub fn constants(materials: &Materials, unit: f32) -> Constants {
    Constants {
        unit,
        ramp_low: RAMP_RANGE.0,
        ramp_high: RAMP_RANGE.1,
        reach: look::REACH,
        shadow: [GLIDE_PAST, GLIDE_LONE],
        rim: [0.0; 2],
        belly: [0.0; 2],
        grain: materials.grain,
        grain_scale: GLIDE_RISE,
        grain_floor: GLIDE_BLEND,
        core_lift: look::LIFT + look::DIM,
        core_drop: look::DIM,
        volume_lit: BROAD_MIX,
        volume_dark: UNDER_MIX,
    }
}

pub fn shell(framed: &Framed, materials: &Materials) -> Bundle {
    Bundle {
        width: framed.width,
        height: framed.height,
        canvas_width: framed.canvas_width,
        canvas_height: framed.canvas_height,
        canvas: Vec::new(),
        xmap: framed.xmap.clone(),
        ymap: framed.ymap.clone(),
        ratio: framed.ratio,
        grid_width: framed.grid.w as u32,
        grid_height: framed.grid.h as u32,
        field: Vec::new(),
        look: Vec::new(),
        pad: Vec::new(),
        paint_width: 0,
        paint_height: 0,
        paints: Vec::new(),
        ramps: Vec::new(),
        constants: constants(materials, 1.0),
    }
}

pub fn fill(out: &mut Bundle, framed: &Framed, fixed: Option<&look::Fixed>, live: Option<&look::Live>, pad: Option<Vec<u8>>, unit: f32) {
    let (grid, width, height) = (framed.grid, framed.width as usize, framed.height as usize);
    match (fixed, live) {
        (Some(fixed), Some(live)) => {
            out.field = live.field().into_iter().map(half).collect();
            out.look = live.look.clone();
            out.paint_width = fixed.paint_grid.w as u32;
            out.paint_height = fixed.paint_grid.h as u32;
            out.paints = fixed.paints.clone();
            live.guard_into(&mut out.paints);
        }
        _ => {
            let none = look::none(grid, width, height);
            out.field = none.field.iter().map(|v| half(*v)).collect();
            out.look = none.look;
            out.paint_width = none.paint_grid.w as u32;
            out.paint_height = none.paint_grid.h as u32;
            out.paints = none.paints;
        }
    }
    out.pad = pad.unwrap_or_else(|| vec![0; grid.w * grid.h * 4]);
    out.ramps = ramps(unit);
    out.constants.unit = unit;
}

pub struct Parts {
    pub unit: f32,
    pub framed: Framed,
    pub grounded: Option<Grounded>,
    pub belonging: Option<Arc<look::Belonging>>,
    pub fixed: Option<look::Fixed>,
    pub live: Option<look::Live>,
    pub calm: Option<pads::Calm>,
    pub pads: Option<pads::Pads>,
}

impl Parts {
    pub fn bytes(&self) -> usize {
        let f = &self.framed;
        let framed = f.canvas.as_raw().len() + (f.xmap.len() + f.ymap.len() + f.columns.len() + f.rows.len()) * 8 + f.small.len() * 12;
        let grounded = self.grounded.as_ref().map_or(0, |g| (g.saliency.len() + g.busy.len() + g.lookup.ax.len() + g.lookup.ay.len()) * 4);
        framed + grounded + self.belonging.as_ref().map_or(0, |b| b.bytes()) + self.fixed.as_ref().map_or(0, |x| x.bytes()) + self.live.as_ref().map_or(0, |x| x.bytes()) + self.calm.as_ref().map_or(0, |x| x.bytes()) + self.pads.as_ref().map_or(0, |x| x.bytes())
    }

    pub fn pad(&self) -> Option<Vec<u8>> {
        self.pads.as_ref().zip(self.calm.as_ref()).and_then(|(p, c)| p.table(c))
    }

    pub fn tables(&self, materials: &Materials) -> Bundle {
        let mut out = shell(&self.framed, materials);
        if !self.framed.empty() {
            fill(&mut out, &self.framed, self.fixed.as_ref(), self.live.as_ref(), self.pad(), self.unit);
        }
        out
    }

    pub fn settle(&mut self) {
        let mut keep = false;
        if let Some(grounded) = &mut self.grounded {
            keep = grounded.usable && self.calm.is_none();
            grounded.saliency = Vec::new();
            grounded.busy = Vec::new();
        }
        if !keep {
            self.framed.small = Vec::new();
        }
    }

    pub fn repad(&mut self, found: &Analysis, scene: &Scene, options: &Options) {
        let Some(grounded) = &self.grounded else { return };
        let (calm, pads) = padding((&self.framed, grounded), (self.fixed.as_ref(), self.calm.take(), self.live.is_some()), found, scene, options);
        self.calm = calm;
        self.pads = pads;
    }
}

type Padded = (Option<pads::Calm>, Option<pads::Pads>);

fn padding((framed, grounded): (&Framed, &Grounded), (fixed, calm, live): (Option<&look::Fixed>, Option<pads::Calm>, bool), found: &Analysis, scene: &Scene, options: &Options) -> Padded {
    let padded = grounded.usable && (live || pads::active(found, &framed.placement, scene, options));
    if !padded {
        return (calm, None);
    }
    let calm = calm.or_else(|| pads::calm(&framed.small, &framed.grid, found, &grounded.lookup, scene.width as usize));
    let pads = calm.as_ref().and_then(|calm| pads::Pads::new(calm, &framed.grid, &grounded.lookup, scene, options, fixed.map(|f| &f.belong[..])));
    (calm, pads)
}

pub fn map_of(canvas: &RgbImage, found: &Analysis, source: (u32, u32), scene: &Scene, options: &Options, materials: &Materials, (u, stamp): (f32, u64)) -> look::Belonging {
    let screen = (scene.width, scene.height);
    look::belonging_map(&home(canvas, found, source, screen).sampled(), source, screen, options, u, paint::sand(materials)[0], stamp)
}

pub fn parts(source: (u32, u32), (canvas, kept, print): (RgbImage, Option<Arc<look::Belonging>>, Option<u64>), found: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> Parts {
    let (width, height) = (scene.width, scene.height);
    let framed = framed(source, canvas, placement, width, height);
    let unit = shape::ground(scene).map_or(1.0, |g| g.u);
    let mut out = Parts { unit, framed, grounded: None, belonging: None, fixed: None, live: None, calm: None, pads: None };
    if out.framed.empty() {
        return out;
    }
    let grounded = grounded(&out.framed, found);
    let ground = scenery::active(scene, options).then(|| shape::ground(scene)).flatten();
    out.belonging = ground.as_ref().map(|g| {
        let stamp = look::stamp(print.unwrap_or_else(|| look::print(found)), scene, options);
        match kept.filter(|b| b.fits(source, stamp)) {
            Some(b) => b,
            None => Arc::new(map_of(&out.framed.canvas, found, source, scene, options, materials, (g.u, stamp))),
        }
    });
    out.fixed = ground.as_ref().zip(out.belonging.as_deref().filter(|b| !b.empty)).map(|(g, b)| look::fixed(&grounded.sampled(&out.framed), b, materials, g.u, (width as usize, height as usize)));
    let living = ground.as_ref().zip(out.fixed.as_ref());
    let (live, (calm, pads)) = rayon::join(|| living.map(|(g, f)| look::live(f, g)), || padding((&out.framed, &grounded), (out.fixed.as_ref(), None, living.is_some()), found, scene, options));
    out.live = live;
    out.calm = calm;
    out.pads = pads;
    out.grounded = Some(grounded);
    out
}

pub fn still(image: &RgbImage, found: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> Bundle {
    let parts = parts(image.dimensions(), (canvas(image, scene.width, scene.height).into_owned(), None, None), found, placement, scene, options, materials);
    let mut out = parts.tables(materials);
    out.canvas = parts.framed.canvas.into_raw();
    out
}

pub fn regions(image: &RgbImage, found: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> (Vec<[u8; 4]>, u32, u32) {
    let parts = parts(image.dimensions(), (canvas(image, scene.width, scene.height).into_owned(), None, None), found, placement, scene, options, materials);
    let grid = &parts.framed.grid;
    let cells = match &parts.fixed {
        Some(f) => (0..f.sky.len()).map(|i| {
            let (x, y) = grid.center(i);
            [look::byte(f.sky[i]), look::byte(f.belong[i]), look::byte(f.mist[i]), look::byte(f.haze(x, y))]
        }).collect(),
        None => vec![[0; 4]; grid.w * grid.h],
    };
    (cells, grid.w as u32, grid.h as u32)
}

pub fn solid_cells(image: &RgbImage, found: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> (Vec<bool>, u32, u32) {
    let parts = parts(image.dimensions(), (canvas(image, scene.width, scene.height).into_owned(), None, None), found, placement, scene, options, materials);
    match &parts.fixed {
        Some(f) => (f.solid_cells(), f.paint_grid.w as u32, f.paint_grid.h as u32),
        None => (Vec::new(), 0, 0),
    }
}

pub fn belonging_map(image: &RgbImage, found: &Analysis, placement: &Placement, scene: &Scene, options: &Options, materials: &Materials) -> (Vec<[f32; 3]>, u32, u32) {
    let parts = parts(image.dimensions(), (canvas(image, scene.width, scene.height).into_owned(), None, None), found, placement, scene, options, materials);
    match &parts.belonging {
        Some(b) => ((0..b.sky.len()).map(|i| [b.sky[i], b.belong[i], b.mist[i]]).collect(), b.grid.w as u32, b.grid.h as u32),
        None => (Vec::new(), 0, 0),
    }
}

pub fn compatible(a: &Bundle, b: &Bundle) -> bool {
    a.width == b.width
        && a.height == b.height
        && a.canvas_width == b.canvas_width
        && a.canvas_height == b.canvas_height
        && a.grid_width == b.grid_width
        && a.grid_height == b.grid_height
        && a.paint_width == b.paint_width
        && a.paint_height == b.paint_height
        && a.mirrored() == b.mirrored()
        && a.canvas == b.canvas
}

#[derive(Clone, Copy)]
struct Probe {
    a: usize,
    b: usize,
    t: f32,
}

fn probes(count: usize, cell: usize, cells: usize) -> Vec<Probe> {
    (0..count).map(|x| probe_at(x as f32 + 0.5, cell, cells)).collect()
}

fn probe_at(at: f32, cell: usize, cells: usize) -> Probe {
    let g = (at / cell as f32 - 0.5).clamp(0.0, (cells - 1) as f32);
    let a = g as usize;
    Probe { a, b: (a + 1).min(cells - 1), t: g - a as f32 }
}

fn followed(own: &[f64], other: &[f64], s: f32, cell: usize, cells: usize) -> Vec<Probe> {
    follow_row(own, other, s).into_iter().map(|at| probe_at(at, cell, cells)).collect()
}

pub fn follow_row(own: &[f64], other: &[f64], s: f32) -> Vec<f32> {
    let own: Vec<f32> = own.iter().map(|v| *v as f32).collect();
    let other: Vec<f32> = other.iter().map(|v| *v as f32).collect();
    let last = own.len().saturating_sub(1);
    let seek = |want: f32, start: f32| {
        let mut q = start;
        for _ in 0..FOLLOW_STEPS {
            let g = (q - 0.5).clamp(0.0, last as f32);
            let i = (g as usize).min(last.saturating_sub(1));
            let a = own[i];
            let slope = own[(i + 1).min(last)] - a;
            if slope != 0.0 {
                q += (want - (a + slope * (g - i as f32))) / slope;
            }
        }
        q
    };
    (0..own.len())
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(1), (i + 1).min(last));
            let slope = (own[hi] - own[lo]) / (hi - lo).max(1) as f32;
            let want = own[i] + (other[i] - own[i]) * s;
            let start = i as f32 + 0.5 + if slope != 0.0 { (want - own[i]) / slope } else { 0.0 };
            seek(want, start)
        })
        .collect()
}

#[inline(always)]
fn bilinear4(values: &[[f32; 4]], w: usize, column: &Probe, row: &Probe) -> [f32; 4] {
    let (p, q, r, s) = (&values[row.a * w + column.a], &values[row.a * w + column.b], &values[row.b * w + column.a], &values[row.b * w + column.b]);
    std::array::from_fn(|k| {
        let upper = p[k] + (q[k] - p[k]) * column.t;
        let lower = r[k] + (s[k] - r[k]) * column.t;
        upper + (lower - upper) * row.t
    })
}

#[inline(always)]
fn guarded(values: &[[f32; 4]], w: usize, column: &Probe, row: &Probe) -> f32 {
    let down = |c: usize| values[row.a * w + c][3] + (values[row.b * w + c][3] - values[row.a * w + c][3]) * row.t;
    down(column.a) + (down(column.b) - down(column.a)) * column.t
}

#[inline(always)]
fn lerp4(line: &[[f32; 4]], probe: &Probe) -> [f32; 4] {
    let (p, q) = (&line[probe.a], &line[probe.b]);
    std::array::from_fn(|k| p[k] + (q[k] - p[k]) * probe.t)
}

fn line4(values: &[[f32; 4]], w: usize, row: &Probe, (lo, hi): (usize, usize), out: &mut Vec<[f32; 4]>) {
    let (top, bottom) = (&values[row.a * w..(row.a + 1) * w], &values[row.b * w..(row.b + 1) * w]);
    out.resize(w, [0.0; 4]);
    for (o, (p, q)) in out[lo..hi].iter_mut().zip(top[lo..hi].iter().zip(&bottom[lo..hi])) {
        *o = std::array::from_fn(|k| p[k] + (q[k] - p[k]) * row.t);
    }
}

fn line1(values: &[f32], w: usize, row: &Probe, (lo, hi): (usize, usize), out: &mut Vec<f32>) {
    let (top, bottom) = (&values[row.a * w..(row.a + 1) * w], &values[row.b * w..(row.b + 1) * w]);
    out.resize(w, 0.0);
    for (o, (p, q)) in out[lo..hi].iter_mut().zip(top[lo..hi].iter().zip(&bottom[lo..hi])) {
        *o = p + (q - p) * row.t;
    }
}

#[derive(Default)]
struct Lines {
    fields: Vec<Vec<f32>>,
    looks: Vec<Vec<[f32; 4]>>,
    tints: Vec<Vec<Vec<[f32; 4]>>>,
}

pub fn paces(s: f32, rise: f32) -> [f32; 4] {
    [math::powf(1.0 - s, rise), math::powf(s, rise), math::powf(1.0 - s, GLIDE_BESIDE), math::powf(s, GLIDE_BESIDE)]
}

pub fn change(a: &[f32], b: &[f32]) -> [f32; 2] {
    if a.len() != b.len() {
        return [0.0; 2];
    }
    let (mut gained, mut lost, mut new, mut gone) = (false, false, 0.0f32, 0.0f32);
    for (da, db) in a.iter().zip(b) {
        gained |= *db < *da - GLIDE_SAME;
        lost |= *db > *da + GLIDE_SAME;
        if gained && lost {
            return [0.0; 2];
        }
        if *da > 0.0 {
            new = new.max(-*db);
        }
        if *db > 0.0 {
            gone = gone.max(-*da);
        }
    }
    match (gained, lost) {
        (true, false) => [new, 0.0],
        (false, true) => [0.0, gone],
        _ => [0.0; 2],
    }
}

fn field_at(field: &[f32], (wide, tall): (usize, usize), x: f32, y: f32) -> f32 {
    let probe = |v: f32, n: usize| {
        let g = (v / Q as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let a = g as usize;
        (a, (a + 1).min(n - 1), g - a as f32)
    };
    let ((xa, xb, tx), (ya, yb, ty)) = (probe(x, wide), probe(y, tall));
    let top = field[ya * wide + xa] + (field[ya * wide + xb] - field[ya * wide + xa]) * tx;
    let bottom = field[yb * wide + xa] + (field[yb * wide + xb] - field[yb * wide + xa]) * tx;
    top + (bottom - top) * ty
}

pub fn field_round(field: &[f32], width: usize, height: usize, unit: f32) -> Vec<f32> {
    let grid = (width.max(1), height.max(1));
    let cells: Vec<f32> = (0..grid.0 * grid.1).map(|cell| field.get(cell).copied().unwrap_or(1.0)).collect();
    let reach = GLIDE_ROUND.0 * unit;
    (0..grid.0 * grid.1)
        .into_par_iter()
        .map(|cell| {
            let (x, y) = (((cell % grid.0) * Q + Q / 2) as f32, ((cell / grid.0) * Q + Q / 2) as f32);
            (field_at(&cells, grid, x + reach, y) + field_at(&cells, grid, x - reach, y) + field_at(&cells, grid, x, y + reach) + field_at(&cells, grid, x, y - reach)) / 4.0
        })
        .collect()
}

struct Plane {
    look: Vec<[f32; 4]>,
    pad: Vec<[f32; 4]>,
    paints: Vec<Vec<[f32; 4]>>,
    ramps: Vec<[f32; 8]>,
}

fn plane(x: &Bundle, decode: &[f32; 256], only: Option<&[bool]>) -> Plane {
    let unit = |p: &[u8; 4]| p.map(|v| v as f32 / 255.0);
    let linear = |p: &[u8; 4]| [decode[p[0] as usize], decode[p[1] as usize], decode[p[2] as usize], p[3] as f32 / 255.0];
    let size = x.paint_grid().w * x.paint_grid().h * 4;
    let wanted = |c: usize| only.is_none_or(|o| o[c]);
    Plane {
        look: x.look.as_chunks::<4>().0.par_iter().enumerate().map(|(c, p)| if wanted(c) { unit(p) } else { [0.0; 4] }).collect(),
        pad: x.pad.as_chunks::<4>().0.par_iter().enumerate().map(|(c, p)| if wanted(c) { linear(p) } else { [0.0; 4] }).collect(),
        paints: (0..LAYERS).map(|k| x.paints[k * size..(k + 1) * size].as_chunks::<4>().0.iter().map(linear).collect()).collect(),
        ramps: (0..RAMP).map(|k| std::array::from_fn(|c| x.ramps[((c / 4) * RAMP + k) * 4 + c % 4] as f32 / 255.0)).collect(),
    }
}

#[derive(Clone, Copy)]
struct Ramp<'a> {
    p: &'a [f32; 8],
    q: &'a [f32; 8],
    t: f32,
}

impl Ramp<'_> {
    #[inline(always)]
    fn at(&self, k: usize) -> f32 {
        self.p[k] + (self.q[k] - self.p[k]) * self.t
    }
}

#[inline(always)]
fn ramp<'a>(table: &'a [[f32; 8]], value: f32, c: &Constants) -> Ramp<'a> {
    let f = ((value - c.ramp_low) / (c.ramp_high - c.ramp_low) * (RAMP - 1) as f32).clamp(0.0, (RAMP - 1) as f32);
    let a = (f as usize).min(RAMP - 1);
    Ramp { p: &table[a], q: &table[(a + 1).min(RAMP - 1)], t: f - a as f32 }
}

#[derive(Clone, Copy, Default)]
struct Paint {
    rgb: [f32; 3],
    a: f32,
}

impl Paint {
    #[inline(always)]
    fn over(&mut self, color: [f32; 3], alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let alpha = alpha.min(1.0);
        for (mine, theirs) in self.rgb.iter_mut().zip(color) {
            *mine = theirs * alpha + *mine * (1.0 - alpha);
        }
        self.a = alpha + self.a * (1.0 - alpha);
    }

    fn scaled(self, k: f32) -> Self {
        Self { rgb: self.rgb.map(|v| v * k), a: self.a * k }
    }

    fn plus(self, other: Self) -> Self {
        Self { rgb: std::array::from_fn(|i| self.rgb[i] + other.rgb[i]), a: self.a + other.a }
    }

    fn toward(self, other: Self, t: f32) -> Self {
        Self { rgb: std::array::from_fn(|i| self.rgb[i] + (other.rgb[i] - self.rgb[i]) * t), a: self.a + (other.a - self.a) * t }
    }
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn rgb(c: [f32; 4]) -> [f32; 3] {
    [c[0], c[1], c[2]]
}

#[inline(always)]
fn pieces<L: Fn(usize) -> [f32; 4]>(c: &Constants, ramps: &[[f32; 8]], (d, own): (f32, f32), look: [f32; 4], layer: L, picture: [f32; 3], grain: f32) -> (Paint, Paint) {
    let [kind, mark, broad, facing] = look;
    let facing = facing * 2.0 - 1.0;
    let here = ramp(ramps, d, c);
    let (mut shallow, mut rest) = (Paint::default(), Paint::default());
    let ring = d * c.unit > (RING.0 * c.unit).max(RING.1);
    if kind < 1.0 {
        let gain = layer(SHALLOW);
        let sand = layer(SAND);
        let keep = sand[3] * (1.0 - kind);
        shallow.over(std::array::from_fn(|k| (picture[k] * gain[k] * GAIN).min(1.0)), ramp(ramps, own, c).at(0) * gain[3]);
        shallow = shallow.scaled(keep);
        if ring {
            return (shallow, rest);
        }
        let mut land = Paint::default();
        land.over(rgb(layer(FOAM)), here.at(1) * mark);
        let body = mix3(rgb(sand), rgb(layer(WET)), here.at(3)).map(|v| v * grain);
        let luma = LUMA[0] * body[0] + LUMA[1] * body[1] + LUMA[2] * body[2];
        let deeper = 1.0 - broad * LABEL_DEEPEN.max(1.0 - LABEL_CAP / luma.max(1e-4));
        land.over(body.map(|v| (v * deeper).min(1.0)), here.at(2));
        rest = land.scaled(keep);
    }
    if !ring && kind > 0.0 && here.at(4) > 0.0 {
        let shaded = layer(CLOUD);
        let (lit, deep) = (rgb(layer(LIT)), rgb(layer(DEEP)));
        let mut tone = mix3(rgb(shaded), lit, c.volume_lit * broad);
        tone = mix3(tone, deep, here.at(6) * (-facing).max(0.0) * c.volume_dark);
        tone = mix3(tone, lit, here.at(5) * facing.max(0.0));
        let lift = 1.0 + mark * c.core_lift - c.core_drop;
        let mut cloud = Paint::default();
        cloud.over(tone.map(|v| (v * lift).min(1.0)), here.at(4));
        rest = rest.plus(cloud.scaled(shaded[3] * kind));
    }
    (shallow, rest)
}

fn under((shallow, rest): (Paint, Paint)) -> Paint {
    rest.plus(shallow.scaled(1.0 - rest.a))
}

fn crossfade(a: &Bundle, b: &Bundle, s: f32) -> RgbImage {
    let (first, second) = (frame(a, a, 0.0), frame(b, b, 0.0));
    if first.dimensions() != second.dimensions() {
        return if s < 0.5 { first } else { second };
    }
    let decode = color::decode_table();
    let encode = color::encode_table();
    let mut out = first;
    let below: &mut [u8] = &mut out;
    below.par_iter_mut().zip(second.as_raw().par_iter()).for_each(|(p, q)| {
        let (x, y) = (decode[*p as usize], decode[*q as usize]);
        *p = color::encode(encode, x + (y - x) * s);
    });
    out
}

pub fn frame(a: &Bundle, b: &Bundle, s: f32) -> RgbImage {
    frame_with(a, b, s, Glide::ByKind)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Glide {
    ByKind,
    Dissolve,
}

pub fn frame_with(a: &Bundle, b: &Bundle, s: f32, glide: Glide) -> RgbImage {
    if !compatible(a, b) {
        return crossfade(a, b, s.clamp(0.0, 1.0));
    }
    let (mut picture, layer) = draw_with(a, b, s, &a.canvas, glide);
    paint::composite(&mut picture, &layer);
    picture
}

pub fn frame_through(a: &Bundle, b: &Bundle, s: f32) -> RgbImage {
    if !compatible(a, b) {
        return crossfade(a, b, s.clamp(0.0, 1.0));
    }
    let (mut picture, layer) = draw_both(a, b, s, &a.canvas, Glide::ByKind, false);
    paint::composite(&mut picture, &layer);
    picture
}

pub fn layers(a: &Bundle, b: &Bundle, s: f32) -> (RgbImage, RgbaImage) {
    draw(a, b, s, &a.canvas)
}

pub fn layers_with(a: &Bundle, b: &Bundle, s: f32, glide: Glide) -> (RgbImage, RgbaImage) {
    draw_with(a, b, s, &a.canvas, glide)
}

pub struct Banks {
    pub came: usize,
    pub there: Vec<f32>,
    pub went: usize,
    pub left: Vec<f32>,
}

pub fn banks(a: &Bundle, b: &Bundle, [x0, y0, x1, y1]: [u32; 4], steps: &[f32]) -> Banks {
    let (ground, last) = layers(b, b, 0.0);
    let (w, h) = ground.dimensions();
    let spots: Vec<(u32, u32)> = (y0.min(h)..y1.min(h)).flat_map(|y| (x0.min(w)..x1.min(w)).map(move |x| (x, y))).collect();
    let seen = |layer: &RgbaImage| -> Vec<[i32; 4]> {
        spots
            .iter()
            .map(|(x, y)| {
                let (mut under, over) = (ground.get_pixel(*x, *y).0, layer.get_pixel(*x, *y).0);
                paint::blend(&mut under, &over);
                [under[0] as i32, under[1] as i32, under[2] as i32, over[3] as i32]
            })
            .collect()
    };
    let (start, end) = (seen(&layers(a, a, 0.0).1), seen(&last));
    let span = |p: usize, c: usize| end[p][c] - start[p][c];
    let told = |p: &usize| (0..3).any(|c| span(*p, c).abs() >= BANK_TOLD);
    let came: Vec<usize> = (0..spots.len()).filter(|p| end[*p][3] >= BANK_SOLID && start[*p][3] < BANK_COVER && told(p)).collect();
    let went: Vec<usize> = (0..spots.len()).filter(|p| start[*p][3] >= BANK_SOLID && end[*p][3] < BANK_COVER && told(p)).collect();
    let (mut there, mut left) = (Vec::new(), Vec::new());
    for s in steps {
        let now = seen(&layers(a, b, *s).1);
        let passed = |pixels: &[usize]| {
            let half = |p: &&usize| 2 * (0..3).map(|c| (now[**p][c] - start[**p][c]) * span(**p, c)).sum::<i32>() >= (0..3).map(|c| span(**p, c).pow(2)).sum::<i32>();
            pixels.iter().filter(half).count() as f32 / pixels.len().max(1) as f32
        };
        there.push(passed(&came));
        left.push(1.0 - passed(&went));
    }
    Banks { came: came.len(), there, went: went.len(), left }
}

fn dilate(cells: &[bool], grid: &Grid) -> Vec<bool> {
    let mut across = vec![false; cells.len()];
    across.par_chunks_mut(grid.w).zip(cells.par_chunks(grid.w)).for_each(|(out, row)| {
        for (i, o) in out.iter_mut().enumerate() {
            *o = row[i.saturating_sub(1)] || row[i] || row[(i + 1).min(grid.w - 1)];
        }
    });
    let mut out = vec![false; cells.len()];
    out.par_chunks_mut(grid.w).enumerate().for_each(|(j, line)| {
        let (up, here, down) = (j.saturating_sub(1), j, (j + 1).min(grid.h - 1));
        for (i, o) in line.iter_mut().enumerate() {
            *o = across[up * grid.w + i] || across[here * grid.w + i] || across[down * grid.w + i];
        }
    });
    out
}

pub fn draw(a: &Bundle, b: &Bundle, s: f32, canvas: &[u8]) -> (RgbImage, RgbaImage) {
    draw_with(a, b, s, canvas, Glide::ByKind)
}

fn draw_with(a: &Bundle, b: &Bundle, s: f32, canvas: &[u8], glide: Glide) -> (RgbImage, RgbaImage) {
    draw_both(a, b, s, canvas, glide, true)
}

fn draw_both(a: &Bundle, b: &Bundle, s: f32, canvas: &[u8], glide: Glide, ends: bool) -> (RgbImage, RgbaImage) {
    let s = if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 };
    let (a, b, s) = if !ends && compatible(a, b) {
        (a, b, s)
    } else if !compatible(a, b) {
        if s < 0.5 {
            (a, a, 0.0)
        } else {
            (b, b, 0.0)
        }
    } else if s <= 0.0 {
        (a, a, 0.0)
    } else if s >= 1.0 {
        (b, b, 0.0)
    } else {
        (a, b, s)
    };
    let (width, height) = (a.width, a.height);
    if width == 0 || height == 0 || a.canvas_width == 0 || a.canvas_height == 0 || canvas.len() != (a.canvas_width * a.canvas_height * 3) as usize {
        return (RgbImage::new(width, height), RgbaImage::new(width, height));
    }
    let same = std::ptr::eq(a, b) || (ends && s == 0.0);
    let (xmap, ymap): (Cow<[f64]>, Cow<[f64]>) = if same {
        (Cow::Borrowed(&a.xmap), Cow::Borrowed(&a.ymap))
    } else {
        let blend = |p: &[f64], q: &[f64]| p.iter().zip(q).map(|(x, y)| x + (y - x) * s as f64).collect::<Vec<f64>>();
        (Cow::Owned(blend(&a.xmap, &b.xmap)), Cow::Owned(blend(&a.ymap, &b.ymap)))
    };
    let ratio = if same { a.ratio } else { a.ratio.max(b.ratio) };
    let picture = render::picture((canvas, a.canvas_width, a.canvas_height), (&xmap, &ymap), ratio, (width, height));
    finish_with(a, b, s, picture, None, glide, ends)
}

pub struct Scope {
    pub redraw: Vec<bool>,
    pub need: Vec<bool>,
    pub decode: Vec<bool>,
}

impl Scope {
    pub fn new(redraw: Vec<bool>, boxes: &[area::Area], grid_width: usize, grid_height: usize) -> Scope {
        let grown = |r: usize| {
            let mut out = vec![false; redraw.len()];
            area::spread(&redraw, grid_width, grid_height, r, boxes, &mut out);
            out
        };
        let (need, decode) = (grown(2), grown(4));
        Scope { redraw, need, decode }
    }

    pub fn ranges(cells: &[bool], grid_width: usize, y: usize, width: usize) -> Vec<(usize, usize)> {
        let row = &cells[(y / Q) * grid_width..(y / Q + 1) * grid_width];
        let mut out = Vec::new();
        let mut i = 0;
        while i < row.len() {
            if row[i] {
                let start = i;
                while i < row.len() && row[i] {
                    i += 1;
                }
                out.push((start * Q, (i * Q).min(width)));
            } else {
                i += 1;
            }
        }
        out
    }
}

pub fn finish(a: &Bundle, b: &Bundle, s: f32, picture: RgbImage, scope: Option<&Scope>) -> (RgbImage, RgbaImage) {
    finish_with(a, b, s, picture, scope, Glide::ByKind, true)
}

fn finish_with(a: &Bundle, b: &Bundle, s: f32, mut picture: RgbImage, scope: Option<&Scope>, glide: Glide, ends: bool) -> (RgbImage, RgbaImage) {
    let same = std::ptr::eq(a, b) || (ends && s == 0.0);
    let (width, height) = (a.width, a.height);
    let mut layer = RgbaImage::new(width, height);
    let decode = color::decode_table();
    let encode = color::encode_table();
    let pad_on = |x: &Bundle| x.pad.as_chunks::<4>().0.iter().any(|p| p[3] > 0);
    let field_on = |x: &Bundle| x.field.iter().any(|f| *f < x.constants.reach);
    let wanted = |x: &Bundle| pad_on(x) || field_on(x);
    if !(wanted(a) || (!same && wanted(b))) {
        return (picture, layer);
    }
    let grid = a.grid();
    let (w, h) = (width as usize, height as usize);
    let columns = probes(w, Q, grid.w);
    let rows = probes(h, Q, grid.h);
    let only = scope.map(|sc| &sc.decode[..]);
    let planes: Vec<Plane> = if same { vec![plane(a, decode, only)] } else { vec![plane(a, decode, only), plane(b, decode, only)] };
    let shares: Vec<(f32, &Bundle)> = if same { vec![(1.0, a)] } else { vec![(1.0 - s, a), (s, b)] };
    let padded = dilate(&(0..grid.w * grid.h).map(|c| planes.iter().any(|p| p.pad[c][3] > 0.0)).collect::<Vec<bool>>(), &grid);
    if padded.iter().any(|p| *p) {
        let buffer: &mut [u8] = &mut picture;
        buffer.par_chunks_mut(w * 3).enumerate().for_each(|(y, line)| {
            let row = &rows[y];
            if !padded[row.a * grid.w..(row.a + 1) * grid.w].iter().any(|p| *p) {
                return;
            }
            let ranges = scope.map_or_else(|| vec![(0, w)], |sc| Scope::ranges(&sc.need, grid.w, y, w));
            for x in ranges.into_iter().flat_map(|(x0, x1)| x0..x1) {
                let px = &mut line[x * 3..x * 3 + 3];
                let column = &columns[x];
                if !padded[row.a * grid.w + column.a] {
                    continue;
                }
                let (mut weight, mut calm) = (0.0f32, [0.0f32; 3]);
                for (plane, (share, _)) in planes.iter().zip(&shares) {
                    let here = bilinear4(&plane.pad, grid.w, column, row);
                    let k = here[3] * share;
                    weight += k;
                    for c in 0..3 {
                        calm[c] += here[c] * k;
                    }
                }
                if weight <= 0.0 {
                    continue;
                }
                for k in 0..3 {
                    let hard = decode[px[k] as usize];
                    px[k] = color::encode(encode, hard + (calm[k] / weight - hard) * weight);
                }
            }
        });
    }
    let c = a.constants;
    let [alone_stay, alone_come, beside_stay, beside_come] = paces(s, c.grain_scale);
    let (alone, beside) = ([alone_stay, alone_come], [beside_stay, beside_come]);
    let fields: Vec<&[f32]> = shares.iter().map(|(_, x)| &x.field[..]).collect();
    let rise = if fields.len() == 2 { change(fields[0], fields[1]) } else { [0.0; 2] };
    let rounds: Vec<Vec<f32>> = if fields.len() == 2 { fields.iter().map(|field| field_round(field, grid.w, grid.h, a.constants.unit)).collect() } else { Vec::new() };
    let (gains, loses) = (rise[0] > 0.0, rise[1] > 0.0);
    let active = dilate(&(0..grid.w * grid.h).map(|cell| fields.iter().any(|f| f[cell] < c.reach)).collect::<Vec<bool>>(), &grid);
    if !active.iter().any(|a| *a) {
        return (picture, layer);
    }
    let raw = picture.as_raw();
    let paint_grid = a.paint_grid();
    let tint_columns = probes(w, P, paint_grid.w);
    let tint_rows = probes(h, P, paint_grid.h);
    let follows = !same && (a.xmap != b.xmap || a.ymap != b.ymap);
    let held = follows.then(|| {
        [
            (followed(&a.xmap, &b.xmap, s, P, paint_grid.w), followed(&a.ymap, &b.ymap, s, P, paint_grid.h)),
            (followed(&b.xmap, &a.xmap, 1.0 - s, P, paint_grid.w), followed(&b.ymap, &a.ymap, 1.0 - s, P, paint_grid.h)),
        ]
    });
    let out: &mut [u8] = &mut layer;
    out.par_chunks_mut(w * 4).enumerate().for_each_init(Lines::default, |lines, (y, line)| {
        let row = &rows[y];
        let j = row.a;
        if !active[j * grid.w..(j + 1) * grid.w].iter().any(|a| *a) {
            return;
        }
        let ranges = scope.map_or_else(|| vec![(0, w)], |sc| Scope::ranges(&sc.redraw, grid.w, y, w));
        if ranges.is_empty() {
            return;
        }
        let tint_row = &tint_rows[y];
        let (first, last) = (ranges[0].0, ranges[ranges.len() - 1].1);
        let span = ((first / Q).saturating_sub(1), (last / Q + 2).min(grid.w));
        let tint_span = ((first / P).saturating_sub(1), (last / P + 2).min(paint_grid.w));
        lines.fields.resize_with(fields.len(), Vec::new);
        lines.looks.resize_with(planes.len(), Vec::new);
        lines.tints.resize_with(planes.len(), Vec::new);
        for (f, out) in fields.iter().zip(&mut lines.fields) {
            line1(f, grid.w, row, span, out);
        }
        for ((p, look), tint) in planes.iter().zip(&mut lines.looks).zip(&mut lines.tints) {
            line4(&p.look, grid.w, row, span, look);
            tint.resize_with(p.paints.len(), Vec::new);
            for (layer, out) in p.paints.iter().zip(tint.iter_mut()) {
                line4(layer, paint_grid.w, tint_row, tint_span, out);
            }
        }
        let (field_lines, look_lines, tint_lines) = (&lines.fields, &lines.looks, &lines.tints);
        let cells = line.as_chunks_mut::<4>().0;
        for x in ranges.into_iter().flat_map(|(x0, x1)| x0..x1) {
            let px = &mut cells[x];
            let column = &columns[x];
            if !active[j * grid.w + column.a] {
                continue;
            }
            let mut ds = [f32::MAX; 2];
            for (slot, f) in ds.iter_mut().zip(field_lines.iter()) {
                *slot = f[column.a] + (f[column.b] - f[column.a]) * column.t;
            }
            if ds.iter().all(|d| *d > c.reach) {
                continue;
            }
            let tint_column = &tint_columns[x];
            let p = &raw[(y * w + x) * 3..(y * w + x) * 3 + 3];
            let here = [decode[p[0] as usize], decode[p[1] as usize], decode[p[2] as usize]];
            let grain = grain_at(&c, x as u32, y as u32);
            let part = |k: usize, d: f32, own: f32| {
                let tints = &tint_lines[k];
                pieces(&shares[k].1.constants, &planes[k].ramps, (d, own), lerp4(&look_lines[k], column), |layer| lerp4(&tints[layer], tint_column), here, grain)
            };
            let guard_layer = |k: usize| lerp4(&tint_lines[k][GUARD], tint_column);
            let mist = |k: usize| guard_layer(k)[0];
            if planes.len() == 2 && ds[0].min(ds[1]) > GLIDE_CLEAR && mist(0) >= 1.0 && mist(1) >= 1.0 {
                continue;
            }
            let kept = |k: usize| match &held {
                Some(held) => guarded(&planes[k].paints[GUARD], paint_grid.w, &held[k].0[x], &held[k].1[y]),
                None => guard_layer(k)[3],
            };
            let faded = |guards: [f32; 2]| {
                let mut sum = Paint::default();
                for (k, (share, _)) in shares.iter().enumerate() {
                    if ds[k] <= c.reach {
                        sum = sum.plus(under(part(k, ds[k], ds[k])).scaled(*share * (1.0 - guards[k])));
                    }
                }
                sum
            };
            let moved = |guards: [f32; 2]| {
                let (da, db) = (ds[0], ds[1]);
                let (deep_a, deep_b) = (guard_layer(0)[2] * look::BANK_DEEP, guard_layer(1)[2] * look::BANK_DEEP);
                let lone = |near: f32, core: f32| ((near - core - c.shadow[0]) / c.shadow[1].max(GLIDE_ROOM)).clamp(0.0, 1.0);
                let (lone_a, lone_b) = (lone(db, da + deep_a), lone(da, db + deep_b));
                let (stay, come) = ((1.0 - s) + (alone[0] - (1.0 - s)) * lone_a, s + (alone[1] - s) * lone_b);
                let puff = |k: usize, own: f32, core: f32, lone: f32, here: f32| {
                    let turn = mist(k) * lone * (1.0 - here) * (1.0 - here) * (core / GLIDE_ROUND.3).clamp(0.0, 1.0);
                    if turn <= GLIDE_ROUND.1 || own > GLIDE_ROUND.2 {
                        return own;
                    }
                    own + (field_at(&rounds[k], (grid.w, grid.h), x as f32 + 0.5, y as f32 + 0.5) - own) * turn
                };
                let (round_a, round_b) = (puff(0, da, da + deep_a, lone_a, stay), puff(1, db, db + deep_b, lone_b, come));
                let lifted = |past: f32| {
                    let ta = stay * round_a + (1.0 - stay) * db.min(round_a + deep_a + past);
                    let tb = come * round_b + (1.0 - come) * da.min(round_b + deep_b + past);
                    let both = ta.min(tb);
                    if gains {
                        let held = if da <= 0.0 { da - round_b } else { 0.0 };
                        let swell = beside[1] + (alone[1] - beside[1]) * lone_b;
                        let risen = da.min(round_b + (1.0 - swell) * (rise[0] + past).max(held));
                        return both + (risen - both) * mist(1);
                    }
                    if loses {
                        let held = if db <= 0.0 { db - round_a } else { 0.0 };
                        let swell = beside[0] + (alone[0] - beside[0]) * lone_a;
                        let sunk = db.min(round_a + (1.0 - swell) * (rise[1] + past).max(held));
                        return both + (sunk - both) * mist(0);
                    }
                    both
                };
                let (d, own) = (lifted(c.shadow[0]), lifted(c.ramp_high));
                let owns = |v: f32| 1.0 - smoothstep(-GLIDE_OWNED.0 * c.grain_floor, -GLIDE_OWNED.1 * c.grain_floor, v);
                let near = |v: f32| 1.0 - smoothstep(GLIDE_NEAR.0 * c.grain_floor, GLIDE_NEAR.1 * c.grain_floor, v);
                let (in_a, in_b) = (owns(da), owns(db));
                let mut w = in_b * (1.0 - in_a * (1.0 - s)) + (1.0 - in_a) * (1.0 - in_b) * smoothstep(-c.grain_floor, c.grain_floor, da - db);
                w *= 1.0 - near(da) * (1.0 - (GLIDE_RIM * s).min(1.0));
                w = 1.0 - (1.0 - w) * (1.0 - near(db) * (1.0 - (GLIDE_RIM * (1.0 - s)).min(1.0)));
                let ((sa, ra), (sb, rb)) = (part(0, d, own), part(1, d, own));
                let (shallow, rest) = (sa.toward(sb, s), ra.toward(rb, w));
                let (over_rest, over_shallow) = (guards[0] + (guards[1] - guards[0]) * w, guards[0] + (guards[1] - guards[0]) * s);
                rest.scaled(1.0 - over_rest).plus(shallow.scaled((1.0 - rest.a) * (1.0 - over_shallow)))
            };
            let sky = |k: usize| lerp4(&look_lines[k], column)[0] * (1.0 - smoothstep(0.5 * c.reach, c.reach, ds[k])) * (1.0 - mist(k));
            let tide = if planes.len() == 1 || glide == Glide::Dissolve { 0.0 } else { 1.0 - sky(0).max(sky(1)) };
            let total = if planes.len() == 1 {
                under(part(0, ds[0], ds[0])).scaled(1.0 - kept(0) * (1.0 - guard_layer(0)[1]))
            } else {
                let solid = (kept(0) * (GLIDE_EDGE * (1.0 - s)).min(1.0)).max(kept(1) * (GLIDE_EDGE * s).min(1.0));
                let guards = [solid * (1.0 - guard_layer(0)[1]), solid * (1.0 - guard_layer(1)[1])];
                if tide <= 0.0 {
                    faded(guards)
                } else if tide >= 1.0 {
                    moved(guards)
                } else {
                    faded(guards).toward(moved(guards), tide)
                }
            };
            if total.a <= 1e-4 {
                continue;
            }
            let inverse = 1.0 / total.a;
            for (slot, value) in px.iter_mut().zip(total.rgb) {
                *slot = color::encode(encode, value * inverse);
            }
            px[3] = (total.a.min(1.0) * 255.0).round() as u8;
        }
    });
    (picture, layer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_hold_the_numbers_the_cpu_frame_uses() {
        let (wgsl, glsl) = (include_str!("../shaders/frame.wgsl"), include_str!("../shaders/frame.glsl"));
        let both = [
            (format!("{:?} * (grain_hash(", GRAIN_DOUBLE), 1),
            ("* grain;".to_string(), 1),
            (format!("1.0 - broad * max({LABEL_DEEPEN:?}, 1.0 - {LABEL_CAP:?} / max(dot(body, "), 1),
            (format!("({:?}, {:?}, {:?})), 0.0001));", LUMA[0], LUMA[1], LUMA[2]), 1),
            (format!("(x * {:#x}u) ^ (y * {:#x}u)", GRAIN_MIX[0], GRAIN_MIX[1]), 1),
            (format!("h * {:#x}u", GRAIN_MIX[2]), 1),
            (format!("h ^ (h >> {}u)", GRAIN_SHIFT[0]), 1),
            (format!("h ^ (h >> {}u)", GRAIN_SHIFT[1]), 1),
            (format!("(h >> {}u) / 16777215.0", GRAIN_SHIFT[2]), 1),
        ];
        for (text, count) in &both {
            assert_eq!(wgsl.matches(text.as_str()).count(), *count, "wgsl {text}");
            assert_eq!(glsl.matches(text.as_str()).count(), *count, "glsl {text}");
        }
        for edge in [format!("min({GLIDE_EDGE:?} * "), format!("min({GLIDE_RIM:?} * ")] {
            assert_eq!((wgsl.matches(edge.as_str()).count(), glsl.matches(edge.as_str()).count()), (2, 2), "{edge}");
        }
        let guard = format!(", {GUARD})");
        assert_eq!((wgsl.matches(guard.as_str()).count(), glsl.matches(guard.as_str()).count()), (4, 4), "{guard}");
        for (k, w, g) in [("a", "paints_a", 0), ("b", "paints_b", 1)] {
            let (shaded, flat) = (format!("let here_{k} = layer({w}, p, {GUARD});"), format!("vec4 here_{k} = layer({g}, p, {GUARD});"));
            assert_eq!((wgsl.matches(shaded.as_str()).count(), glsl.matches(flat.as_str()).count()), (1, 1), "{shaded} {flat}");
        }
        let deep = look::BANK_DEEP;
        let guards = [
            (format!("let kept_a = layer(paints_a, followed(pixel, 0), {GUARD}).a * min({GLIDE_EDGE:?} * (1.0 - frame.s), 1.0);"), format!("float kept_a = layer(0, follow(0, pixel, from_a, uv, p), {GUARD}).a * min({GLIDE_EDGE:?} * (1.0 - s), 1.0);")),
            (format!("let kept_b = layer(paints_b, followed(pixel, 2), {GUARD}).a * min({GLIDE_EDGE:?} * frame.s, 1.0);"), format!("float kept_b = layer(1, follow(1, pixel, from_b, uv, p), {GUARD}).a * min({GLIDE_EDGE:?} * s, 1.0);")),
            ("let guard_a = max(kept_a, kept_b) * (1.0 - here_a.g);".to_string(), "float guard_a = max(kept_a, kept_b) * (1.0 - here_a.g);".to_string()),
            ("let guard_b = max(kept_a, kept_b) * (1.0 - here_b.g);".to_string(), "float guard_b = max(kept_a, kept_b) * (1.0 - here_b.g);".to_string()),
            (format!("return clamp(room / max(frame.shadow.y, {GLIDE_ROOM:?}), 0.0, 1.0);"), format!("return clamp(room / max(shadow_at.y, {GLIDE_ROOM:?}), 0.0, 1.0);")),
            ("return mix(t, power, alone(room));".to_string(), "return mix(t, power, alone(room));".to_string()),
            ("let stay = pace(1.0 - frame.s, frame.rim.x, d_b - core_a - frame.shadow.x);".to_string(), "float stay = pace(1.0 - s, rim_at.x, d_b - core_a - shadow_at.x);".to_string()),
            ("let come = pace(frame.s, frame.rim.y, d_a - core_b - frame.shadow.x);".to_string(), "float come = pace(s, rim_at.y, d_a - core_b - shadow_at.x);".to_string()),
            ("let risen = mix(frame.belly.y, frame.rim.y, alone(d_a - core_b - frame.shadow.x));".to_string(), "float risen = mix(belly_at.y, rim_at.y, alone(d_a - core_b - shadow_at.x));".to_string()),
            ("let sunk = mix(frame.belly.x, frame.rim.x, alone(d_b - core_a - frame.shadow.x));".to_string(), "float sunk = mix(belly_at.x, rim_at.x, alone(d_b - core_a - shadow_at.x));".to_string()),
            (format!("if (min(d_a, d_b) > {GLIDE_CLEAR:?} && here_a.r >= 1.0 && here_b.r >= 1.0) {{"), format!("if (min(d_a, d_b) > {GLIDE_CLEAR:?} && here_a.r >= 1.0 && here_b.r >= 1.0) {{")),
            (format!("if (d * frame.unit > max({:?} * frame.unit, {:?})) {{", RING.0, RING.1), format!("if (d * unit > max({:?} * unit, {:?})) {{", RING.0, RING.1)),
            ("let gains = frame.rise.x > 0.0;".to_string(), "bool gains = rise.x > 0.0;".to_string()),
            ("let loses = frame.rise.y > 0.0;".to_string(), "bool loses = rise.y > 0.0;".to_string()),
            ("d = mix(d, min(d_a, mix(round_b + max(frame.rise.x + frame.shadow.x, held_b), round_b, risen)), here_b.r);".to_string(), "d = mix(d, min(d_a, mix(round_b + max(rise.x + shadow_at.x, held_b), round_b, risen)), here_b.r);".to_string()),
            ("d = mix(d, min(d_b, mix(round_a + max(frame.rise.y + frame.shadow.x, held_a), round_a, sunk)), here_a.r);".to_string(), "d = mix(d, min(d_b, mix(round_a + max(rise.y + shadow_at.x, held_a), round_a, sunk)), here_a.r);".to_string()),
            (format!("return select(mix(own, soft, turn), own, turn <= {:?} || own > {:?});", GLIDE_ROUND.1, GLIDE_ROUND.2), format!("return turn <= {:?} || own > {:?} ? own : mix(own, soft, turn);", GLIDE_ROUND.1, GLIDE_ROUND.2)),
            (
                format!("let round_a = puff(seen_a.g, d_a, here_a.r * alone(d_b - core_a - frame.shadow.x) * (1.0 - stay) * (1.0 - stay) * clamp(core_a / {:?}, 0.0, 1.0));", GLIDE_ROUND.3),
                format!("float round_a = puff(seen_a.g, d_a, here_a.r * alone(d_b - core_a - shadow_at.x) * (1.0 - stay) * (1.0 - stay) * clamp(core_a / {:?}, 0.0, 1.0));", GLIDE_ROUND.3),
            ),
            (
                format!("let round_b = puff(seen_b.g, d_b, here_b.r * alone(d_a - core_b - frame.shadow.x) * (1.0 - come) * (1.0 - come) * clamp(core_b / {:?}, 0.0, 1.0));", GLIDE_ROUND.3),
                format!("float round_b = puff(seen_b.g, d_b, here_b.r * alone(d_a - core_b - shadow_at.x) * (1.0 - come) * (1.0 - come) * clamp(core_b / {:?}, 0.0, 1.0));", GLIDE_ROUND.3),
            ),
            (format!("let core_a = d_a + here_a.b * {deep:?};"), format!("float core_a = d_a + here_a.b * {deep:?};")),
            (format!("let core_b = d_b + here_b.b * {deep:?};"), format!("float core_b = d_b + here_b.b * {deep:?};")),
            (
                format!("return 1.0 - smoothstep(-{:?} * frame.grain_floor, -{:?} * frame.grain_floor, d);", GLIDE_OWNED.0, GLIDE_OWNED.1),
                format!("return 1.0 - smoothstep(-{:?} * grain_floor, -{:?} * grain_floor, d);", GLIDE_OWNED.0, GLIDE_OWNED.1),
            ),
            (
                format!("return 1.0 - smoothstep({:?} * frame.grain_floor, {:?} * frame.grain_floor, d);", GLIDE_NEAR.0, GLIDE_NEAR.1),
                format!("return 1.0 - smoothstep({:?} * grain_floor, {:?} * grain_floor, d);", GLIDE_NEAR.0, GLIDE_NEAR.1),
            ),
        ];
        for (w, g) in &guards {
            assert_eq!(wgsl.matches(w.as_str()).count(), 1, "wgsl {w}");
            assert_eq!(glsl.matches(g.as_str()).count(), 1, "glsl {g}");
        }
        assert_eq!(wgsl.matches("return vec2<f32>(textureLoad(follows, vec2<i32>(pixel.x, row), 0).r, textureLoad(follows, vec2<i32>(pixel.y, row + 1), 0).r);").count(), 1);
        assert_eq!(glsl.matches(&format!("for (int k = 0; k < {FOLLOW_STEPS}; k++)")).count(), 1);
    }

    #[test]
    fn the_follow_row_finds_where_a_state_shows_the_glide_point() {
        let count = 400usize;
        let at = |i: usize| (i as f64 + 0.5) / count as f64;
        let own: Vec<f64> = (0..count).map(|i| at(i) + 0.04 * (at(i) * 6.0).sin() * at(i) * (1.0 - at(i))).collect();
        let other: Vec<f64> = (0..count).map(|i| 0.1 + 0.8 * at(i)).collect();
        for (i, place) in follow_row(&own, &own, 0.3).iter().enumerate() {
            assert!((place - (i as f32 + 0.5)).abs() < 1e-3, "pixel {i} of a state gliding to itself is followed to {place}");
        }
        for s in [0.25f32, 0.5, 0.9] {
            for (i, place) in follow_row(&own, &other, s).iter().enumerate() {
                let want = own[i] as f32 + (other[i] - own[i]) as f32 * s;
                let g = (place - 0.5).clamp(0.0, (count - 1) as f32);
                let k = (g as usize).min(count - 2);
                let seen = own[k] as f32 + (own[k + 1] - own[k]) as f32 * (g - k as f32);
                assert!((seen - want).abs() < 2e-4, "at s {s} pixel {i} is followed to {place}, where the state shows {seen} and the glide shows {want}");
            }
        }
    }

    #[test]
    fn past_the_ring_distance_the_ramps_hold_nothing_but_shallows() {
        for unit in [6.0f32, 8.0, 16.0, 47.0, 94.0, 110.0, 190.0, 224.0, 400.0] {
            let table = ramps(unit);
            let step = (RAMP_RANGE.1 - RAMP_RANGE.0) * unit / (RAMP - 1) as f32;
            let ring = (RING.0 * unit).max(RING.1);
            for k in 0..RAMP {
                let d = (RAMP_RANGE.0 + (RAMP_RANGE.1 - RAMP_RANGE.0) * k as f32 / (RAMP - 1) as f32) * unit;
                if d > ring - step {
                    assert_eq!((table[k * 4 + 1], table[k * 4 + 2], table[(RAMP + k) * 4]), (0, 0, 0), "unit {unit}: foam, land or cloud is left {d} px out, past the ring at {ring} px less one table step of {step} px");
                }
            }
        }
    }

    #[test]
    fn a_bank_lifted_past_its_depth_paints_nothing_solid() {
        for u in [shape::UNIT_FLOOR, 24.0, 60.0, 110.0, 240.0] {
            let table = ramps(u);
            let solid = |k: usize| [table[k * 4 + 1], table[k * 4 + 2], table[(RAMP + k) * 4]];
            let at = |k: usize| RAMP_RANGE.0 + (RAMP_RANGE.1 - RAMP_RANGE.0) * k as f32 / (RAMP - 1) as f32;
            let step = (RAMP_RANGE.1 - RAMP_RANGE.0) / (RAMP - 1) as f32;
            assert!((0..RAMP).filter(|k| at(*k) >= GLIDE_PAST - step).all(|k| solid(k) == [0; 3]), "u {u} foam, sand or cloud is still painted {GLIDE_PAST} past the edge");
            assert!(table[(RAMP - 1) * 4] == 0 && RAMP_RANGE.1 >= look::REACH, "u {u} the shallows are still painted at the top of the ramp");
        }
        assert!(look::BANK_DEEP >= -look::HOLD.0, "the depth channel is too small for the deepest bank");
    }

    #[test]
    fn the_guard_follows_the_picture_within_a_pixel() {
        let n = 1200usize;
        let warp = |x: f64, k: f64, lo: f64, span: f64| lo + span * (x + k * (std::f64::consts::TAU * x).sin() / std::f64::consts::TAU);
        let own: Vec<f64> = (0..n).map(|i| warp((i as f64 + 0.5) / n as f64, 0.35, 0.1, 0.7)).collect();
        let other: Vec<f64> = (0..n).map(|i| warp((i as f64 + 0.5) / n as f64, -0.3, 0.18, 0.62)).collect();
        for s in [0.25f32, 0.5, 0.75] {
            let probes = followed(&own, &other, s, 1, n);
            let mut worst = 0.0f64;
            for i in 0..n {
                let want = own[i] + (other[i] - own[i]) * s as f64;
                let k = own.partition_point(|v| *v < want);
                if k == 0 || k >= n {
                    continue;
                }
                let exact = (k - 1) as f64 + (want - own[k - 1]) / (own[k] - own[k - 1]) + 0.5;
                let p = &probes[i];
                let got = p.a as f64 + p.t as f64 + 0.5;
                worst = worst.max((got - exact).abs());
            }
            assert!(worst <= 1.0, "s {s}: the guard follows the picture off by {worst:.2} px");
        }
    }

    #[test]
    fn half_rounds_to_the_nearest_half_float() {
        assert_eq!(half(1.0), 1.0);
        assert_eq!(half(0.1), 0.099975586);
        assert_eq!(half(-2.5), -2.5);
        assert_eq!(half(1.0 + 1.0 / 4096.0), 1.0);
        assert_eq!(half(70000.0), 65504.0);
        assert_eq!(half(f32::NAN), 0.0);
    }

    #[test]
    fn ramps_cover_the_land_and_fade_outside() {
        let table = ramps(100.0);
        let c = constants(&paint::from_palette(&[]), 100.0);
        let rows: Vec<[f32; 8]> = (0..RAMP).map(|k| std::array::from_fn(|c| table[((c / 4) * RAMP + k) * 4 + c % 4] as f32 / 255.0)).collect();
        let inside = ramp(&rows, -0.5, &c);
        assert!(inside.at(0) > 0.99 && inside.at(2) > 0.99 && inside.at(4) > 0.99 && inside.at(3) > 0.99);
        assert!(ramp(&rows, -BEACH.0, &c).at(3) < 0.01 && ramp(&rows, -BEACH.0 - BEACH.1, &c).at(3) > 0.99);
        let shore = ramp(&rows, 0.011, &c);
        assert!(shore.at(0) > 0.9 && shore.at(1) > 0.9 && shore.at(2) < 0.01 && shore.at(4) < 0.01);
        let outside = ramp(&rows, look::REACH, &c);
        assert!([0, 1, 2, 4].iter().all(|k| outside.at(*k) < 0.01));
    }
}
