use crate::area::{self, Area};
use crate::bundle::{self, Bundle, Parts, Scope};
use crate::pack::fingerprint;
use rayon::prelude::*;
use std::borrow::Cow;
use std::sync::Arc;
use crate::paint;
use crate::{look, pads, render, scenery, shape, solver, Analysis, Options, Placement, RgbImage, Scene};

#[derive(Default)]
pub struct Session {
    held: Option<Held>,
    kept: Option<(u64, (u32, u32), Arc<look::Belonging>)>,
    seen: Option<(Analysis, u64)>,
    turn: u64,
}

/// A still that `Session::still_begin` left to draw. `draw` needs no session, so the session is free for the tables of a newer scene while this still is drawn.
pub struct Draft {
    turn: u64,
    bundle: Arc<Bundle>,
    picture: Arc<RgbImage>,
    still: Option<Arc<RgbImage>>,
    owed: Option<Owed>,
    grid: (usize, usize),
    placement: Placement,
    scene: Scene,
    options: Options,
}

/// The still a `Draft` drew. `Session::still_end` takes this still into the session when the session still holds the scene the draft was begun for.
pub struct Drawn {
    turn: u64,
    still: Arc<RgbImage>,
    redraw: Option<Vec<bool>>,
}

impl Draft {
    /// Draws the still. The pixels are the ones `Session::still_shared` gives for the same call.
    pub fn draw(self, analysis: &Analysis) -> Drawn {
        let Draft { turn, bundle, picture, still, owed, grid, placement, scene, options } = self;
        match (still, owed) {
            (Some(still), Some((cells, around))) if around.is_empty() => Drawn { turn, still, redraw: Some(cells) },
            (Some(still), Some(owed)) => {
                let mut still = Arc::try_unwrap(still).unwrap_or_else(|shared| (*shared).clone());
                let redraw = touch(&picture, &bundle, &mut still, grid, (scene.width, scene.height), owed);
                Drawn { turn, still: Arc::new(still), redraw: Some(redraw) }
            }
            (Some(still), None) => Drawn { turn, still, redraw: Some(Vec::new()) },
            (None, _) => {
                let base = Arc::try_unwrap(picture).unwrap_or_else(|shared| (*shared).clone());
                let still = if scenery::active(&scene, &options) {
                    let (mut shown, layer) = bundle::finish(&bundle, &bundle, 0.0, base, None);
                    paint::composite(&mut shown, &layer);
                    shown
                } else {
                    render::finish_plain(base, analysis, &placement, &scene, &options)
                };
                Drawn { turn, still: Arc::new(still), redraw: None }
            }
        }
    }
}

impl Drawn {
    pub fn still(&self) -> Arc<RgbImage> {
        Arc::clone(&self.still)
    }
}

/// A belonging map handed from one session to another, with the picture it was worked out for.
#[derive(Clone)]
pub struct Map((u64, (u32, u32), Arc<look::Belonging>));

impl Map {
    pub fn bytes(&self) -> usize {
        self.0 .2.bytes()
    }

    /// The picture key, the source size and the stamp this map was worked out for, the same three a session compares before it uses the map. A caller can compare them with the file it keeps without writing any bytes.
    pub fn key(&self) -> (u64, (u32, u32), u64) {
        let (picture, source, map) = &self.0;
        (*picture, *source, map.stamp())
    }

    /// The whole map as one file. The bytes are the same on every system for the same map, fixed width and little endian, and they carry the picture key, the source size, the stamp, `BELONGING_VERSION` and `BELONGING_MAP_FORMAT`, so `from_bytes` and a later `Session::adopt` can tell whether the file still fits.
    pub fn to_bytes(&self) -> Vec<u8> {
        let (picture, source, map) = &self.0;
        map.file(*picture, *source)
    }

    /// The map from a file `to_bytes` wrote, or nothing when the file cannot be trusted: shorter than its header, another magic word, another `BELONGING_MAP_FORMAT` or `BELONGING_VERSION`, a payload of another length than the header gives, or a checksum that does not match. It never panics and never reads past the slice. A map it gives back is used by a session only for the same picture, source size and stamp, so a file from another picture or screen is never drawn from.
    pub fn from_bytes(bytes: &[u8]) -> Option<Map> {
        let (picture, source, map) = look::Belonging::from_file(bytes)?;
        Some(Map((picture, source, Arc::new(map))))
    }
}

struct Held {
    image: u64,
    source: (u32, u32),
    analysis: u64,
    placement: Placement,
    options: Options,
    scene: Scene,
    parts: Parts,
    bundle: Arc<Bundle>,
    still: Option<Arc<RgbImage>>,
    picture: Option<Arc<RgbImage>>,
    redraw: Option<Vec<bool>>,
    owed: Option<Owed>,
    shrunk: bool,
}

type Owed = (Vec<bool>, Vec<Area>);

fn glance(width: u32, height: u32, bytes: &[u8]) -> u64 {
    let (words, rest) = bytes.as_chunks::<32>();
    let mut lanes = [0x9e37_79b9_7f4a_7c15u64 ^ width as u64, 0xc2b2_ae3d_27d4_eb4f ^ height as u64, 0x1656_67b1_9e37_79f9, 0x27d4_eb2f_1656_67c5 ^ bytes.len() as u64];
    for block in words {
        for (k, lane) in lanes.iter_mut().enumerate() {
            let word = u64::from_le_bytes(block[k * 8..k * 8 + 8].try_into().unwrap_or([0; 8]));
            *lane = (*lane ^ word).wrapping_mul(0x9fb2_1c65_1e98_df25).rotate_left(29);
        }
    }
    fingerprint(width, height, &[lanes.iter().flat_map(|l| l.to_le_bytes()).collect::<Vec<u8>>(), rest.to_vec()].concat())
}

fn changes(old: &[[f64; 4]], new: &[[f64; 4]]) -> Option<Vec<[f64; 4]>> {
    let mut out = Vec::new();
    if old.len() == new.len() {
        for (a, b) in old.iter().zip(new) {
            if a != b {
                out.push(*a);
                out.push(*b);
            }
        }
        return Some(out);
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            i += 1;
            j += 1;
        } else if j < new.len() && (i >= old.len() || new[j + 1..].first() == old.get(i)) {
            out.push(new[j]);
            j += 1;
        } else if i < old.len() && (j >= new.len() || old[i + 1..].first() == new.get(j)) {
            out.push(old[i]);
            i += 1;
        } else if i < old.len() && j < new.len() {
            out.push(old[i]);
            out.push(new[j]);
            i += 1;
            j += 1;
        }
        if out.len() > 64 {
            return None;
        }
    }
    Some(out)
}

fn field_margin(c: &bundle::Constants) -> usize {
    let most = [c.shadow, c.rim, c.belly].iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    (most * c.unit / shape::Q as f32).ceil() as usize + 4
}

impl Session {
    pub fn new() -> Session {
        Session::default()
    }

    pub fn forget(&mut self) {
        self.turn = self.turn.wrapping_add(1);
        self.held = None;
        self.kept = None;
        self.seen = None;
    }

    /// Whether scenery belongs anywhere on this picture for this screen, these icons and this setting. False when scenery is off or when there are no icons to size it by. With scenery on and icons the answer is yes on every picture, since mist belongs wherever clouds and islands do not. The map is worked out here or taken from an earlier call, and a later `still`, `still_shared` or `tables_shared` with the same picture reuses it.
    pub fn belongs(&mut self, image: &RgbImage, analysis: &Analysis, scene: &Scene, options: &Options) -> bool {
        self.worked(image, analysis, scene, options).is_some_and(|map| !map.empty)
    }

    /// The options to solve with on this picture and scene, for `solve`, `solve_near` and `solve_near_timed`. They are the given options, with the scenery setting off where no cloud and no island belongs anywhere on the picture. Mist follows the icons wherever the picture goes, so a picture with only mist is placed exactly as with scenery off, and the draw still takes the given options.
    pub fn solving(&mut self, image: &RgbImage, analysis: &Analysis, scene: &Scene, options: &Options) -> Options {
        if self.worked(image, analysis, scene, options).is_some_and(|map| !map.plain) {
            *options
        } else {
            Options { scenery: crate::Scenery::Off, ..*options }
        }
    }

    fn worked(&mut self, image: &RgbImage, analysis: &Analysis, scene: &Scene, options: &Options) -> Option<Arc<look::Belonging>> {
        let source = image.dimensions();
        let g = scenery::active(scene, options).then(|| shape::ground(scene)).flatten()?;
        if source.0 == 0 || source.1 == 0 {
            return None;
        }
        let stamp = self.stamp(analysis, scene, options);
        let picture = glance(source.0, source.1, image.as_raw());
        let held = self.held.as_ref().filter(|h| h.image == picture && h.source == source).and_then(|h| h.parts.belonging.clone());
        let kept = self.kept.as_ref().filter(|k| k.0 == picture && k.1 == source).map(|k| Arc::clone(&k.2));
        let map = match held.into_iter().chain(kept).find(|b| b.fits(source, stamp)) {
            Some(map) => map,
            None => Arc::new(bundle::map_of(&bundle::canvas(image, scene.width, scene.height), analysis, source, scene, options, &paint::materials(analysis), (g.u, stamp))),
        };
        self.kept = Some((picture, source, Arc::clone(&map)));
        Some(map)
    }

    /// `belonging_stamp` for this analysis, scene and setting. The session prints an analysis once and keeps a copy of it, and while a later call passes an analysis equal to that copy bit for bit it reuses the print, so a move never hashes the analysis again.
    pub fn stamp(&mut self, analysis: &Analysis, scene: &Scene, options: &Options) -> u64 {
        look::stamp(self.print(analysis), scene, options)
    }

    fn print(&mut self, analysis: &Analysis) -> u64 {
        match &self.seen {
            Some((copy, print)) if look::same(copy, analysis) => *print,
            _ => {
                let print = look::print(analysis);
                self.seen = Some((analysis.clone(), print));
                print
            }
        }
    }

    /// The options to draw with on this picture and scene. They are the given options, with the scenery setting off where nothing belongs anywhere on the picture. It asks `belongs`, so the map is worked out once.
    pub fn options(&mut self, image: &RgbImage, analysis: &Analysis, scene: &Scene, options: &Options) -> Options {
        if options.scenery == crate::Scenery::Off || self.belongs(image, analysis, scene, options) {
            *options
        } else {
            Options { scenery: crate::Scenery::Off, ..*options }
        }
    }

    /// `scooch_core::solve` with the options `solving` gives for this picture and scene.
    pub fn solve(&mut self, image: &RgbImage, analysis: &Analysis, scene: &Scene, options: &Options, previous: Option<&Placement>) -> Placement {
        let options = self.solving(image, analysis, scene, options);
        crate::solve(analysis, scene, &options, previous)
    }

    /// The belonging map this session last drew from, or when it has drawn nothing the one it last worked out or adopted, to hand to a later session for the same picture with `adopt`, so the map is not worked out again. Once the session has drawn with scenery, the map it drew from comes first, so an adopted map that did not fit is not handed back.
    pub fn map(&self) -> Option<Map> {
        let held = self.held.as_ref().and_then(|h| h.parts.belonging.clone().map(|b| (h.image, h.source, b)));
        held.or_else(|| self.kept.clone()).map(Map)
    }

    /// Takes a map from `map`. A later call uses it only for the same picture and source size and when it fits the stamp, so a map from another picture, screen, icon unit, setting or belonging version is never used.
    pub fn adopt(&mut self, map: Map) {
        self.kept = Some(map.0);
    }

    #[doc(hidden)]
    pub fn map_ids(&self) -> (Option<usize>, Option<usize>) {
        let id = |b: &Arc<look::Belonging>| Arc::as_ptr(b) as usize;
        (self.kept.as_ref().map(|k| id(&k.2)), self.held.as_ref().and_then(|h| h.parts.belonging.as_ref()).map(id))
    }

    pub fn redrawn(&self, x: u32, y: u32) -> bool {
        match &self.held {
            Some(h) => h.redraw.as_ref().is_none_or(|cells| {
                let w = h.parts.framed.grid.w;
                cells.get((y as usize / shape::Q) * w + x as usize / shape::Q).copied().unwrap_or(false)
            }),
            None => true,
        }
    }

    #[doc(hidden)]
    pub fn sites(&self) -> usize {
        self.held.as_ref().and_then(|h| h.parts.live.as_ref()).map_or(0, |live| live.sites())
    }

    pub fn bytes(&self) -> usize {
        let held = self.held.as_ref().map_or(0, |h| h.parts.bytes() + h.bundle.canvas.len() + h.bundle.table_bytes() + h.still.as_ref().map_or(0, |s| s.as_raw().len()) + h.picture.as_ref().map_or(0, |p| p.as_raw().len()));
        let shared = |k: &Arc<look::Belonging>| self.held.as_ref().and_then(|h| h.parts.belonging.as_ref()).is_some_and(|b| Arc::ptr_eq(b, k));
        let seen = self.seen.as_ref().map_or(0, |(a, _)| (a.saliency.len() + a.busy.len() + a.palette.len() * 4) * 4);
        held + seen + self.kept.as_ref().filter(|k| !shared(&k.2)).map_or(0, |k| k.2.bytes())
    }

    pub fn still(&mut self, image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Bundle, RgbImage) {
        let Some(held) = self.advance::<true>(image, analysis, placement, scene, options) else { return render::still(image, analysis, placement, scene, options) };
        let mut bundle = (*held.bundle).clone();
        if !held.shrunk && bundle.canvas.is_empty() {
            bundle.canvas = image.as_raw().clone();
        }
        let still = held.still.as_deref().cloned().unwrap_or_default();
        (bundle, still)
    }

    pub fn still_shared(&mut self, image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Arc<Bundle>, Arc<RgbImage>) {
        let Some(held) = self.advance::<true>(image, analysis, placement, scene, options) else {
            let (bundle, still) = render::still(image, analysis, placement, scene, options);
            return (Arc::new(bundle), Arc::new(still));
        };
        if !held.shrunk && held.bundle.canvas.is_empty() {
            Arc::make_mut(&mut held.bundle).canvas = image.as_raw().clone();
        }
        let still = held.still.clone().unwrap_or_default();
        (Arc::clone(&held.bundle), still)
    }

    /// The tables of this scene at once and the still either finished or left as a `Draft`. The session holds the still only after `still_end`, so a caller that never draws the draft loses nothing: the next still call draws what is owed.
    pub fn still_begin(&mut self, image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> (Arc<Bundle>, Result<Arc<RgbImage>, Draft>) {
        let turn = self.turn.wrapping_add(1);
        let Some(held) = self.advance::<false>(image, analysis, placement, scene, options) else {
            let (bundle, still) = render::still(image, analysis, placement, scene, options);
            return (Arc::new(bundle), Ok(Arc::new(still)));
        };
        if !held.shrunk && held.bundle.canvas.is_empty() {
            Arc::make_mut(&mut held.bundle).canvas = image.as_raw().clone();
        }
        if let (Some(still), None) = (held.still.as_ref(), held.owed.as_ref()) {
            return (Arc::clone(&held.bundle), Ok(Arc::clone(still)));
        }
        let framed = &held.parts.framed;
        let picture = match held.picture.as_ref() {
            Some(picture) => Arc::clone(picture),
            None => {
                let picture = Arc::new(first_picture(held, image, scene, options));
                held.picture = Some(Arc::clone(&picture));
                picture
            }
        };
        let draft = Draft { turn, bundle: Arc::clone(&held.bundle), picture, still: held.still.clone(), owed: held.owed.clone(), grid: (framed.grid.w, framed.grid.h), placement: framed.placement.clone(), scene: scene.clone(), options: *options };
        (Arc::clone(&held.bundle), Err(draft))
    }

    /// Takes the still a draft drew into the session when no call changed the session since `still_begin`, and gives the still back either way.
    pub fn still_end(&mut self, drawn: Drawn) -> Arc<RgbImage> {
        let Drawn { turn, still, redraw } = drawn;
        if turn == self.turn {
            if let Some(held) = self.held.as_mut() {
                held.still = Some(Arc::clone(&still));
                held.redraw = redraw;
                held.owed = None;
            }
        }
        still
    }

    pub fn tables_shared(&mut self, image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> Arc<Bundle> {
        let Some(held) = self.advance::<false>(image, analysis, placement, scene, options) else {
            return Arc::new(crate::bundle(image, analysis, placement, scene, options));
        };
        if !held.shrunk && held.bundle.canvas.is_empty() {
            Arc::make_mut(&mut held.bundle).canvas = image.as_raw().clone();
        }
        Arc::clone(&held.bundle)
    }

    fn advance<const DRAW: bool>(&mut self, image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> Option<&mut Held> {
        self.turn = self.turn.wrapping_add(1);
        let (sw, sh) = image.dimensions();
        if sw == 0 || sh == 0 || scene.width == 0 || scene.height == 0 {
            self.held = None;
            return None;
        }
        let key = (glance(sw, sh, image.as_raw()), self.print(analysis));
        let spare = self.kept.as_ref().filter(|k| k.0 == key.0 && k.1 == (sw, sh)).map(|k| Arc::clone(&k.2));
        let stamp = || look::stamp(key.1, scene, options);
        let held = match self.held.take() {
            Some(mut h) if h.image == key.0 && h.source == (sw, sh) && h.scene.width == scene.width && h.scene.height == scene.height => {
                if h.analysis == key.1 && h.placement == *placement && h.options == *options {
                    shift::<DRAW>(h, image, analysis, scene, key, spare)
                } else {
                    let kept = (reuse(&mut h), fitting(h.parts.belonging.take().filter(|_| h.analysis == key.1), spare, (sw, sh), stamp()));
                    build(image, analysis, placement, scene, options, key, kept)
                }
            }
            _ => build(image, analysis, placement, scene, options, key, (None, fitting(None, spare, (sw, sh), stamp()))),
        };
        let mut held = held;
        if DRAW && held.still.is_none() {
            paint_still(&mut held, image, analysis, scene, options);
        } else if DRAW {
            if let Some(owed) = held.owed.take() {
                patch(&mut held, scene, owed);
            }
        }
        self.held = Some(held);
        self.held.as_mut()
    }
}

fn reuse(h: &mut Held) -> Option<RgbImage> {
    if !h.shrunk {
        return None;
    }
    let raw = match Arc::get_mut(&mut h.bundle) {
        Some(bundle) => std::mem::take(&mut bundle.canvas),
        None => h.bundle.canvas.clone(),
    };
    RgbImage::from_raw(h.bundle.canvas_width, h.bundle.canvas_height, raw)
}

fn build(image: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options, (image_key, analysis_key): (u64, u64), (canvas, kept): (Option<RgbImage>, Option<Arc<look::Belonging>>)) -> Held {
    let materials = paint::materials(analysis);
    let (canvas, shrunk) = match canvas {
        Some(canvas) => (canvas, true),
        None => match bundle::canvas(image, scene.width, scene.height) {
            Cow::Owned(canvas) => (canvas, true),
            Cow::Borrowed(image) => (image.clone(), false),
        },
    };
    let mut parts = bundle::parts(image.dimensions(), (canvas, kept, Some(analysis_key)), analysis, placement, scene, options, &materials);
    let mut out = parts.tables(&materials);
    let canvas = std::mem::replace(&mut parts.framed.canvas, RgbImage::new(0, 0)).into_raw();
    out.canvas = if shrunk { canvas } else { Vec::new() };
    parts.settle();
    Held { image: image_key, source: image.dimensions(), analysis: analysis_key, placement: placement.clone(), options: *options, scene: scene.clone(), parts, bundle: Arc::new(out), still: None, picture: None, redraw: None, owed: None, shrunk }
}

fn first_picture(h: &Held, image: &RgbImage, scene: &Scene, options: &Options) -> RgbImage {
    let framed = &h.parts.framed;
    if scenery::active(scene, options) {
        let canvas: &[u8] = if h.shrunk { &h.bundle.canvas } else { image.as_raw() };
        render::picture((canvas, h.bundle.canvas_width, h.bundle.canvas_height), (&framed.xmap, &framed.ymap), framed.ratio, (scene.width, scene.height))
    } else {
        render::plain(image, &framed.placement, scene.width, scene.height)
    }
}

fn paint_still(h: &mut Held, image: &RgbImage, analysis: &Analysis, scene: &Scene, options: &Options) {
    let picture = match h.picture.take() {
        Some(picture) => picture,
        None => Arc::new(first_picture(h, image, scene, options)),
    };
    let framed = &h.parts.framed;
    let still = if scenery::active(scene, options) {
        let (mut shown, layer) = bundle::finish(&h.bundle, &h.bundle, 0.0, (*picture).clone(), None);
        paint::composite(&mut shown, &layer);
        shown
    } else {
        render::finish_plain((*picture).clone(), analysis, &framed.placement, scene, options)
    };
    h.picture = Some(picture);
    h.still = Some(Arc::new(still));
    h.redraw = None;
    h.owed = None;
}

fn fitting(held: Option<Arc<look::Belonging>>, spare: Option<Arc<look::Belonging>>, source: (u32, u32), stamp: u64) -> Option<Arc<look::Belonging>> {
    held.into_iter().chain(spare).find(|b| b.fits(source, stamp))
}

fn shift<const DRAW: bool>(mut h: Held, image: &RgbImage, analysis: &Analysis, scene: &Scene, key: (u64, u64), spare: Option<Arc<look::Belonging>>) -> Held {
    let (old, new) = (solver::screen_rects(&h.scene), solver::screen_rects(scene));
    if old == new {
        h.scene = scene.clone();
        h.redraw = Some(Vec::new());
        return h;
    }
    let options = h.options;
    let (was, now) = (scenery::active(&h.scene, &options), scenery::active(scene, &options));
    if !was && !now {
        h.parts.repad(analysis, scene, &options);
        let grid = h.parts.framed.grid;
        let pad = h.parts.pad().unwrap_or_else(|| vec![0; grid.w * grid.h * 4]);
        if pad != h.bundle.pad {
            Arc::make_mut(&mut h.bundle).pad = pad;
        }
        let unit = shape::ground(scene).map_or(1.0, |g| g.u);
        if unit.to_bits() != h.bundle.constants.unit.to_bits() {
            h.parts.unit = unit;
            let out = Arc::make_mut(&mut h.bundle);
            out.constants.unit = unit;
            out.ramps = bundle::ramps(unit);
        }
        h.still = None;
        h.owed = None;
        h.scene = scene.clone();
        h.redraw = None;
        return h;
    }
    match (was && now).then(|| changes(&old, &new)).flatten() {
        Some(moved) if lean::<DRAW>(&mut h, analysis, scene, &moved) => h,
        _ => {
            let placement = h.placement.clone();
            let kept = (reuse(&mut h), fitting(h.parts.belonging.take(), spare, h.source, look::stamp(key.1, scene, &options)));
            build(image, analysis, &placement, scene, &options, key, kept)
        }
    }
}

fn lean<const DRAW: bool>(h: &mut Held, analysis: &Analysis, scene: &Scene, moved: &[[f64; 4]]) -> bool {
    let Some(g) = shape::ground(scene) else { return false };
    let options = h.options;
    let parts = &mut h.parts;
    let bare = parts.fixed.is_none() && parts.belonging.as_ref().is_some_and(|b| b.empty && b.fits(h.source, look::stamp(h.analysis, scene, &options)));
    let Some(grounded) = parts.grounded.as_ref() else { return false };
    if parts.pads.as_ref().is_some_and(|p| p.feather().to_bits() != pads::feather(scene).to_bits()) {
        return false;
    }
    let _ = analysis;
    let grid = parts.framed.grid;
    let (w, hh) = (grid.w, grid.h);
    let cells = w * hh;
    let (mut far, mut halves) = (vec![false; cells], Vec::new());
    let (mut near, mut boxes) = (vec![false; cells], Vec::new());
    if !bare {
        let (Some(fixed), Some(live)) = (parts.fixed.as_ref(), parts.live.as_mut()) else { return false };
        if g.u.to_bits() != fixed.u().to_bits() {
            return false;
        }
        let icons: Vec<[f32; 4]> = moved.iter().map(|r| r.map(|v| v as f32)).collect();
        let Some(look::Relived { field, look, guard, depth }) = look::relive(fixed, live, &g, &icons) else { return false };
        let (pw, step) = (fixed.paint_grid.w, look::P / shape::Q);
        for a in depth {
            live.guard_in(pw, a, &mut Arc::make_mut(&mut h.bundle).paints);
        }
        for a in guard {
            live.guard_in(pw, a, &mut Arc::make_mut(&mut h.bundle).paints);
            let wide = [a[0].saturating_sub(1) * step, a[1].saturating_sub(1) * step, ((a[2] + 1) * step).min(w), ((a[3] + 1) * step).min(hh)];
            for y in wide[1]..wide[3] {
                near[y * w + wide[0]..y * w + wide[2]].fill(true);
            }
            boxes.push(wide);
        }
        for a in area::merge(field) {
            let before = area::take(&h.bundle.field, w, a);
            let fresh: Vec<f32> = live.field_in(w, a).into_iter().map(bundle::half).collect();
            if before.iter().zip(&fresh).all(|(p, q)| area::bits(p, q)) {
                continue;
            }
            let out = Arc::make_mut(&mut h.bundle);
            for y in a[1]..a[3] {
                out.field[y * w + a[0]..y * w + a[2]].copy_from_slice(&fresh[(y - a[1]) * (a[2] - a[0])..(y - a[1] + 1) * (a[2] - a[0])]);
            }
            halves.extend(area::mark(&before, &out.field, w, a, area::bits, &mut far));
        }
        for a in area::merge(look) {
            let before = area::take(h.bundle.look.as_chunks::<4>().0, w, a);
            if before == area::take(live.look.as_chunks::<4>().0, w, a) {
                continue;
            }
            let out = Arc::make_mut(&mut h.bundle);
            for y in a[1]..a[3] {
                out.look[(y * w + a[0]) * 4..(y * w + a[2]) * 4].copy_from_slice(&live.look[(y * w + a[0]) * 4..(y * w + a[2]) * 4]);
            }
            boxes.extend(area::mark(&before, out.look.as_chunks::<4>().0, w, a, area::equal, &mut near));
        }
    }
    if let (Some(pads), Some(calm)) = (parts.pads.as_mut(), parts.calm.as_ref()) {
        let was = pads.any();
        let touched = area::merge(pads.update(calm, &grid, &grounded.lookup, scene, parts.fixed.as_ref().map(|f| &f.belong[..]), moved));
        let before: Vec<Vec<[u8; 4]>> = touched.iter().map(|a| area::take(h.bundle.pad.as_chunks::<4>().0, w, *a)).collect();
        if was != pads.any() {
            Arc::make_mut(&mut h.bundle).pad = pads.table(calm).unwrap_or_else(|| vec![0; cells * 4]);
        } else if was && !touched.is_empty() {
            pads.patch(&mut Arc::make_mut(&mut h.bundle).pad, w, &touched);
        }
        for (a, old) in touched.iter().zip(&before) {
            boxes.extend(area::mark(old, h.bundle.pad.as_chunks::<4>().0, w, *a, |p, q| p[3] == q[3], &mut near));
        }
    }
    h.scene = scene.clone();
    let margin = field_margin(&h.bundle.constants);
    let mut redraw = vec![false; cells];
    area::spread(&far, w, hh, margin, &halves, &mut redraw);
    area::spread(&near, w, hh, 3, &boxes, &mut redraw);
    let mut around: Vec<Area> = halves.iter().map(|a| area::grow(*a, margin, w, hh)).collect();
    around.extend(boxes.iter().map(|a| area::grow(*a, 3, w, hh)));
    let around = area::merge(around);
    if h.picture.is_none() || h.still.is_none() {
        h.still = None;
        h.redraw = None;
        h.owed = None;
        return true;
    }
    let owed = match h.owed.take() {
        Some((mut cells, mut areas)) => {
            cells.iter_mut().zip(&redraw).for_each(|(cell, more)| *cell |= *more);
            areas.extend(around);
            (cells, area::merge(areas))
        }
        None => (redraw, around),
    };
    if DRAW {
        patch(h, scene, owed);
    } else {
        h.owed = Some(owed);
        h.redraw = None;
    }
    true
}

fn patch(h: &mut Held, scene: &Scene, (redraw, around): Owed) {
    let Some(picture) = h.picture.as_ref() else { return };
    if around.is_empty() {
        h.redraw = Some(redraw);
        return;
    }
    let grid = h.parts.framed.grid;
    let Some(still) = h.still.as_mut() else { return };
    h.redraw = Some(touch(picture, &h.bundle, Arc::make_mut(still), (grid.w, grid.h), (scene.width, scene.height), (redraw, around)));
}

fn touch(picture: &RgbImage, bundle: &Bundle, still: &mut RgbImage, (w, hh): (usize, usize), (across, down): (u32, u32), (redraw, around): Owed) -> Vec<bool> {
    let width = across as usize;
    let scope = Scope::new(redraw, &around, w, hh);
    let mut work = RgbImage::new(across, down);
    let from = picture.as_raw();
    work.par_chunks_mut(width * 3).enumerate().for_each(|(y, line)| {
        for (x0, x1) in Scope::ranges(&scope.need, w, y, width) {
            line[x0 * 3..x1 * 3].copy_from_slice(&from[(y * width + x0) * 3..(y * width + x1) * 3]);
        }
    });
    let (shown, layer) = bundle::finish(bundle, bundle, 0.0, work, Some(&scope));
    let (shown, layer) = (shown.as_raw(), layer.as_raw());
    let still: &mut [u8] = still;
    still.par_chunks_mut(width * 3).enumerate().for_each(|(y, line)| {
        for (x0, x1) in Scope::ranges(&scope.redraw, w, y, width) {
            for x in x0..x1 {
                let (i, p) = (y * width + x, &mut line[x * 3..x * 3 + 3]);
                p.copy_from_slice(&shown[i * 3..i * 3 + 3]);
                paint::blend(p, &layer[i * 4..i * 4 + 4]);
            }
        }
    });
    scope.redraw
}
