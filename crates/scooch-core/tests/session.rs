#[path = "support/layouts.rs"]
mod layouts;

use scooch_core::{Analysis, Bundle, Options, Placement, Rect, RgbImage, Scene, Scenery, Session};
use std::sync::Arc;
use std::sync::OnceLock;

struct Photo {
    image: RgbImage,
    analysis: Analysis,
}

fn photos() -> &'static [Photo] {
    static CELL: OnceLock<Vec<Photo>> = OnceLock::new();
    CELL.get_or_init(|| {
        layouts::photos()
            .into_iter()
            .step_by(3)
            .take(5)
            .map(|path| {
                let full = scooch_core::open(&path).expect("photo");
                let scale = 900.0 / full.width().max(full.height()) as f32;
                let image = image::imageops::resize(&full, (full.width() as f32 * scale) as u32, (full.height() as f32 * scale) as u32, image::imageops::FilterType::Triangle);
                let analysis = scooch_core::analyze(&image);
                Photo { image, analysis }
            })
            .collect()
    })
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn pick(&mut self, n: usize) -> usize {
        ((self.next() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

struct Walk {
    photo: usize,
    scene: Scene,
    options: Options,
    placement: Placement,
}

fn nudge(dice: &mut Dice, r: &mut Rect, w: u32, h: u32) {
    let u = r.h;
    r.x = (r.x + (dice.next() * 2.0 - 1.0) * 3.0 * u).clamp(0.0, w as f32 - r.w);
    r.y = (r.y + (dice.next() * 2.0 - 1.0) * 3.0 * u).clamp(0.0, h as f32 - r.h);
}

fn step(dice: &mut Dice, walk: &mut Walk) -> &'static str {
    let (w, h) = (walk.scene.width, walk.scene.height);
    let icons = &mut walk.scene.icons;
    let kind = dice.pick(10);
    match kind {
        0..=3 if !icons.is_empty() => {
            let k = dice.pick(icons.len());
            nudge(dice, &mut icons[k], w, h);
            "move"
        }
        4 => {
            let size = icons.first().map_or(Rect { x: 0.0, y: 0.0, w: 40.0, h: 50.0 }, |r| *r);
            let at = dice.pick(icons.len() + 1);
            icons.insert(at, Rect { x: dice.next() * (w as f32 - size.w), y: dice.next() * (h as f32 - size.h), ..size });
            "add"
        }
        5 if icons.len() > 1 => {
            let k = dice.pick(icons.len());
            icons.remove(k);
            "remove"
        }
        6 if !icons.is_empty() => {
            for _ in 0..2 + dice.pick(3) {
                let k = dice.pick(icons.len());
                nudge(dice, &mut icons[k], w, h);
            }
            "several"
        }
        7 => {
            let photo = &photos()[walk.photo];
            walk.placement = if dice.next() < 0.5 { scooch_core::fill(photo.analysis.source_width, photo.analysis.source_height, &walk.scene) } else { scooch_core::solve(&photo.analysis, &walk.scene, &walk.options, None) };
            "placement"
        }
        8 => {
            walk.options = match dice.pick(4) {
                0 => Options { scenery: if walk.options.scenery == Scenery::Off { Scenery::Auto } else { Scenery::Off }, ..walk.options },
                1 => Options { scenery: Scenery::Islands, ..walk.options },
                2 => Options { pads: if walk.options.pads > 0.0 { 0.0 } else { 0.7 }, ..walk.options },
                _ => Options { scenery: Scenery::Clouds, ..walk.options },
            };
            "option"
        }
        _ => {
            walk.photo = (walk.photo + 1 + dice.pick(photos().len() - 1)) % photos().len();
            "picture"
        }
    }
}

fn walk(seed: u64, steps: usize, photo: usize, layout: &str, scenery: Scenery, (w, h): (u32, u32)) {
    let mut dice = Dice(seed);
    let first = &photos()[photo];
    let options = Options { scenery, ..Options::default() };
    let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &first.analysis, w, h) };
    let placement = scooch_core::solve(&first.analysis, &scene, &options, None);
    let mut walk = Walk { photo, scene, options, placement };
    let mut session = Session::new();
    let mut most = 0;
    let mut kept: Option<(Arc<Bundle>, Arc<RgbImage>, Bundle, RgbImage)> = None;
    for n in 0..=steps {
        let what = if n == 0 { "first" } else { step(&mut dice, &mut walk) };
        let photo = &photos()[walk.photo];
        let (want_bundle, want_still) = scooch_core::still(&photo.image, &photo.analysis, &walk.placement, &walk.scene, &walk.options);
        let mode = dice.next();
        if mode < 0.3 {
            let bundle = session.tables_shared(&photo.image, &photo.analysis, &walk.placement, &walk.scene, &walk.options);
            assert!(*bundle == want_bundle, "seed {seed} step {n} {what}: tables differ");
            if let Some((bundle, still, was_bundle, was_still)) = &kept {
                assert!(**bundle == *was_bundle && still.as_raw() == was_still.as_raw(), "seed {seed} step {n} {what}: a held result changed");
            }
        } else if mode < 0.65 {
            let (bundle, still) = session.still_shared(&photo.image, &photo.analysis, &walk.placement, &walk.scene, &walk.options);
            assert!(still.as_raw() == want_still.as_raw(), "seed {seed} step {n} {what}: shared image differs");
            assert!(*bundle == want_bundle, "seed {seed} step {n} {what}: shared bundle differs");
            if let Some((bundle, still, was_bundle, was_still)) = &kept {
                assert!(**bundle == *was_bundle && still.as_raw() == was_still.as_raw(), "seed {seed} step {n} {what}: a held result changed");
            }
            kept = (dice.next() < 0.7).then_some((bundle, still, want_bundle, want_still));
        } else {
            let (bundle, still) = session.still(&photo.image, &photo.analysis, &walk.placement, &walk.scene, &walk.options);
            assert!(still.as_raw() == want_still.as_raw(), "seed {seed} step {n} {what}: image differs");
            assert!(bundle == want_bundle, "seed {seed} step {n} {what}: bundle differs");
            if let Some((bundle, still, was_bundle, was_still)) = &kept {
                assert!(**bundle == *was_bundle && still.as_raw() == was_still.as_raw(), "seed {seed} step {n} {what}: a held result changed");
            }
        }
        most = most.max(session.bytes());
    }
    assert!(most < 24 * (w * h) as usize + 8 * 1024 * 1024, "{most}");
}

#[test]
fn random_walks_match_the_reference_still() {
    let mut seed = 7;
    for photo in 0..photos().len() {
        for layout in ["mac", "scattered", "cluster"] {
            for scenery in [Scenery::Auto, Scenery::Off] {
                walk(seed, 40, photo, layout, scenery, (640, 400));
                seed += 1;
            }
        }
    }
}

#[test]
#[ignore]
fn a_long_walk_matches_the_reference_still() {
    walk(2027, 2000, 0, "scattered", Scenery::Auto, (1440, 900));
}

#[test]
fn single_moves_change_only_what_the_session_redraws() {
    let (w, h) = (960, 600);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    for photo in photos() {
        for layout in ["mac", "scattered", "cluster"] {
            let icons = layouts::layout(layout, &photo.analysis, w, h);
            let scene = Scene { width: w, height: h, icons: icons.clone() };
            let placement = scooch_core::solve(&photo.analysis, &scene, &options, None);
            let before = scooch_core::still(&photo.image, &photo.analysis, &placement, &scene, &options).1;
            for k in [0, icons.len() / 3, 2 * icons.len() / 3] {
                let mut session = Session::new();
                session.still(&photo.image, &photo.analysis, &placement, &scene, &options);
                let mut moved = icons.clone();
                let r = &mut moved[k];
                r.x = if r.x + 2.0 * r.w < w as f32 { r.x + r.w } else { r.x - r.w };
                let next = Scene { icons: moved, ..scene.clone() };
                let (_, shown) = session.still(&photo.image, &photo.analysis, &placement, &next, &options);
                let after = scooch_core::still(&photo.image, &photo.analysis, &placement, &next, &options).1;
                assert!(shown.as_raw() == after.as_raw());
                for (i, (p, q)) in before.pixels().zip(after.pixels()).enumerate() {
                    if p != q {
                        let (x, y) = (i as u32 % w, i as u32 / w);
                        assert!(session.redrawn(x, y), "{layout} icon {k}: pixel {x},{y} changed outside the redrawn cells");
                    }
                }
            }
        }
    }
}

#[test]
fn a_draft_still_drawn_beside_the_session_is_the_same_still_and_is_dropped_after_a_newer_scene() {
    let (w, h) = (960, 600);
    let mut drafted = 0;
    for options in [Options { scenery: Scenery::Auto, ..Options::default() }, Options { scenery: Scenery::Off, pads: 1.0, ..Options::default() }] {
        for photo in photos() {
            for layout in ["mac", "cluster"] {
                let icons = layouts::layout(layout, &photo.analysis, w, h);
                let first = Scene { width: w, height: h, icons: icons.clone() };
                let placement = scooch_core::solve(&photo.analysis, &first, &options, None);
                let step = |scene: &Scene, k: usize| {
                    let mut moved = scene.icons.clone();
                    let r = &mut moved[k];
                    r.x = if r.x + 2.0 * r.w < w as f32 { r.x + r.w } else { r.x - r.w };
                    Scene { icons: moved, ..scene.clone() }
                };
                let (second, third) = (step(&first, 0), step(&step(&first, 0), icons.len() / 2));
                let want = |scene: &Scene| scooch_core::still(&photo.image, &photo.analysis, &placement, scene, &options);
                let mut session = Session::new();
                let (bundle, cold) = session.still_begin(&photo.image, &photo.analysis, &placement, &first, &options);
                assert!(*bundle == want(&first).0, "{layout}: the bundle of a first draft differs");
                let Err(draft) = cold else { panic!("{layout}: a session with no still gave a finished still") };
                let shown = session.still_end(draft.draw(&photo.analysis));
                assert!(shown.as_raw() == want(&first).1.as_raw(), "{layout}: the first drafted still differs from a fresh still");
                let Ok(held) = session.still_begin(&photo.image, &photo.analysis, &placement, &first, &options).1 else { panic!("{layout}: the session did not keep the drafted still") };
                assert!(Arc::ptr_eq(&held, &shown), "{layout}: the kept still is another image");
                let (bundle, next) = session.still_begin(&photo.image, &photo.analysis, &placement, &second, &options);
                assert!(*bundle == want(&second).0, "{layout}: the bundle of the second draft differs");
                let Err(overtaken) = next else { panic!("{layout}: a moved icon left nothing to draw") };
                let tables = session.tables_shared(&photo.image, &photo.analysis, &placement, &third, &options);
                assert!(*tables == want(&third).0, "{layout}: tables made while a draft is out differ");
                let late = session.still_end(overtaken.draw(&photo.analysis));
                assert!(late.as_raw() == want(&second).1.as_raw(), "{layout}: the overtaken draft is not the still of its own scene");
                let (bundle, last) = session.still_begin(&photo.image, &photo.analysis, &placement, &third, &options);
                assert!(*bundle == want(&third).0, "{layout}: the bundle after an overtaken draft differs");
                let last = match last {
                    Ok(still) => still,
                    Err(draft) => {
                        drafted += 1;
                        session.still_end(draft.draw(&photo.analysis))
                    }
                };
                assert!(last.as_raw() == want(&third).1.as_raw(), "{layout}: the still after an overtaken draft differs from a fresh still");
                let again = session.still_shared(&photo.image, &photo.analysis, &placement, &third, &options).1;
                assert!(Arc::ptr_eq(&again, &last), "{layout}: the session did not keep the last drafted still");
            }
        }
    }
    assert!(drafted > 0, "no round drew a draft after an overtaken one");
}

fn kept_cells(session: &Session, (w, h): (u32, u32)) -> usize {
    (0..h).step_by(8).flat_map(|y| (0..w).step_by(8).map(move |x| (x, y))).filter(|(x, y)| !session.redrawn(*x, *y)).count()
}

#[test]
fn a_still_after_tables_calls_patches_the_still_the_session_holds() {
    let (w, h) = (960, 600);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let mut patched = 0;
    for photo in photos() {
        for layout in ["mac", "scattered", "cluster"] {
            let icons = layouts::layout(layout, &photo.analysis, w, h);
            let scene = Scene { width: w, height: h, icons: icons.clone() };
            let placement = scooch_core::solve(&photo.analysis, &scene, &options, None);
            let (mut session, mut stepwise) = (Session::new(), Session::new());
            session.still(&photo.image, &photo.analysis, &placement, &scene, &options);
            stepwise.still(&photo.image, &photo.analysis, &placement, &scene, &options);
            let (mut moved, mut last) = (icons.clone(), scene.clone());
            for k in [0, icons.len() / 2, 0] {
                let r = &mut moved[k];
                r.x = if r.x + 2.0 * r.w < w as f32 { r.x + r.w } else { r.x - r.w };
                last = Scene { icons: moved.clone(), ..scene.clone() };
                let tables = session.tables_shared(&photo.image, &photo.analysis, &placement, &last, &options);
                assert!(*tables == scooch_core::still(&photo.image, &photo.analysis, &placement, &last, &options).0, "{layout} icon {k}: tables differ");
                stepwise.still(&photo.image, &photo.analysis, &placement, &last, &options);
            }
            let (bundle, shown) = session.still_shared(&photo.image, &photo.analysis, &placement, &last, &options);
            let (want_bundle, want) = scooch_core::still(&photo.image, &photo.analysis, &placement, &last, &options);
            assert!(shown.as_raw() == want.as_raw(), "{layout}: the still after three tables calls differs from a fresh still");
            assert!(*bundle == want_bundle, "{layout}: the bundle after three tables calls differs");
            let (kept, stepped) = (kept_cells(&session, (w, h)), kept_cells(&stepwise, (w, h)));
            assert!(kept > 0 || stepped == 0, "{layout}: the whole still was drawn again after tables calls, a still at each step keeps {stepped} samples");
            patched += usize::from(kept > 0);
            let again = session.still_shared(&photo.image, &photo.analysis, &placement, &last, &options).1;
            assert!(Arc::ptr_eq(&again, &shown), "{layout}: a second still with nothing changed is another image");
        }
    }
    assert!(patched > 0, "no case kept any part of the held still");
}

#[test]
fn a_session_at_2880_holds_under_eighty_megabytes() {
    let path = &layouts::photos()[0];
    let image = scooch_core::open(path).expect("photo");
    let analysis = scooch_core::analyze(&image);
    let (w, h) = (2880, 1800);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let mut scene = Scene { width: w, height: h, icons: layouts::layout("scattered", &analysis, w, h) };
    let placement = scooch_core::solve(&analysis, &scene, &options, None);
    let mut session = Session::new();
    for k in 0..4 {
        if k % 2 == 0 {
            session.still(&image, &analysis, &placement, &scene, &options);
        } else {
            session.still_shared(&image, &analysis, &placement, &scene, &options);
        }
        assert!(session.bytes() < 80 * 1024 * 1024, "{}", session.bytes());
        scene.icons[k].x += scene.icons[k].w;
    }
}

#[test]
fn a_session_after_forget_or_an_empty_call_starts_clean() {
    let photo = &photos()[1];
    let (w, h) = (640, 400);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let scene = Scene { width: w, height: h, icons: layouts::layout("scattered", &photo.analysis, w, h) };
    let placement = scooch_core::solve(&photo.analysis, &scene, &options, None);
    let want = scooch_core::still(&photo.image, &photo.analysis, &placement, &scene, &options);
    let mut session = Session::new();
    assert_eq!(session.bytes(), 0);
    let first = session.still(&photo.image, &photo.analysis, &placement, &scene, &options);
    assert!(session.bytes() > 0);
    session.forget();
    assert_eq!(session.bytes(), 0);
    let again = session.still(&photo.image, &photo.analysis, &placement, &scene, &options);
    let empty = Scene { width: 0, height: 0, icons: Vec::new() };
    let nothing = session.still(&photo.image, &photo.analysis, &placement, &empty, &options);
    assert_eq!((nothing.0.width, nothing.1.width()), (0, 0));
    let blank = session.still(&RgbImage::new(0, 0), &photo.analysis, &placement, &scene, &options);
    assert_eq!(blank.1.width(), w);
    let last = session.still(&photo.image, &photo.analysis, &placement, &scene, &options);
    for (bundle, still) in [first, again, last] {
        assert!(bundle == want.0 && still.as_raw() == want.1.as_raw());
    }
}

#[test]
fn a_picture_with_no_sky_or_water_builds_mist() {
    let (w, h) = (960, 600);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let path = layouts::photos().into_iter().find(|p| p.to_string_lossy().contains("fox")).expect("fox");
    let image = scooch_core::open(&path).expect("open");
    let analysis = scooch_core::analyze(&image);
    let icons = layouts::layout("scattered", &analysis, w, h);
    let scene = Scene { width: w, height: h, icons: icons.clone() };
    let placement = scooch_core::solve(&analysis, &scene, &options, None);
    let mut session = Session::new();
    let (bundle, _) = session.still(&image, &analysis, &placement, &scene, &options);
    assert!(session.sites() > 0);
    assert!(bundle.field.iter().any(|f| *f < 0.0), "fox drew no mist");
    let mut moved = icons;
    moved[2].x = (moved[2].x + moved[2].w).min(w as f32 - moved[2].w);
    let next = Scene { icons: moved, ..scene };
    let (_, shown) = session.still(&image, &analysis, &placement, &next, &options);
    assert!(shown.as_raw() == scooch_core::still(&image, &analysis, &placement, &next, &options).1.as_raw());
    let kept = (0..h).step_by(8).flat_map(|y| (0..w).step_by(8).map(move |x| (x, y))).filter(|(x, y)| !session.redrawn(*x, *y)).count();
    assert!(kept * 2 > ((w / 8) * (h / 8)) as usize, "the move redrew the whole still, so it was rebuilt: {kept} cells kept");
}

fn made(name: &str) -> RgbImage {
    let (w, h) = (1600u32, 1000u32);
    RgbImage::from_fn(w, h, |x, y| {
        let mut n = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841);
        n ^= n >> 13;
        n = n.wrapping_mul(0x5bd1_e995);
        let grain = ((n ^ (n >> 15)) >> 8) as f32 / 16_777_215.0 - 0.5;
        let v = y as f32 / h as f32;
        let c: [f32; 3] = match name {
            "navy" => [10.0 + 10.0 * v, 30.0 + 15.0 * v, 70.0 + 25.0 * v],
            "deep-sky" => [20.0 + 65.0 * v, 45.0 + 100.0 * v, 110.0 + 110.0 * v],
            _ => scooch_core::ISLAND_WATER.map(|c| c as f32),
        };
        image::Rgb(c.map(|c| (c + 2.0 * grain).round().clamp(0.0, 255.0) as u8))
    })
}

fn navy(sx: f32) -> RgbImage {
    let mut image = made("navy");
    let (w, h) = image.dimensions();
    for (x, y, p) in image.enumerate_pixels_mut() {
        let (dx, dy) = (x as f32 / w as f32 - sx, (y as f32 / h as f32 - 0.45) * h as f32 / w as f32);
        if dx * dx + dy * dy < 0.045 * 0.045 {
            *p = image::Rgb([240, 200, 150]);
        }
    }
    image
}

fn picture(name: &str) -> RgbImage {
    match name {
        "two-swans" => scooch_core::open(&layouts::photos().into_iter().find(|p| p.to_string_lossy().contains("two-swans")).expect("photo")).expect("open"),
        _ => made(name),
    }
}

#[test]
fn one_session_works_each_map_out_once() {
    let (w, h) = (960u32, 600u32);
    let image = made("flat-water");
    let analysis = scooch_core::analyze(&image);
    let icons = |size: f32| (0..12).map(|k| Rect { x: 60.0 + 70.0 * k as f32, y: 80.0 + 30.0 * (k % 3) as f32, w: size, h: size }).collect::<Vec<Rect>>();
    let auto = Options { scenery: Scenery::Auto, ..Options::default() };
    let clouds = Options { scenery: Scenery::Clouds, ..Options::default() };
    let mut session = Session::new();
    for (size, options) in [(64.0, auto), (80.0, auto), (80.0, clouds)] {
        let scene = Scene { width: w, height: h, icons: icons(size) };
        assert!(session.belongs(&image, &analysis, &scene, &options));
        assert!(session.bytes() > 0, "the kept map is not counted");
        let kept = session.map_ids().0;
        let placement = scooch_core::solve(&analysis, &scene, &options, None);
        session.still(&image, &analysis, &placement, &scene, &options);
        assert!(kept.is_some() && session.map_ids() == (kept, kept), "icons of {size} with {:?}: the map was worked out again", options.scenery);
    }
}

#[test]
fn a_picture_with_only_mist_is_placed_as_with_scenery_off() {
    let (w, h) = (1024u32, 768u32);
    let (auto, off) = (Options { scenery: Scenery::Auto, ..Options::default() }, Options { scenery: Scenery::Off, ..Options::default() });
    let mut bit = 0;
    for sx in [0.15f32, 0.3, 0.7, 0.85] {
    let image = navy(sx);
    let analysis = scooch_core::analyze(&image);
    let mut scenes: Vec<Scene> = ["mac", "windows", "scattered", "cluster"].iter().map(|l| Scene { width: w, height: h, icons: layouts::layout(l, &analysis, w, h) }).collect();
    scenes.extend((1..12).map(|seed| Scene { width: w, height: h, icons: layouts::scattered(w, h, 6 + seed as usize % 10, seed) }));
    for scene in &scenes {
        let (raw, plain) = (scooch_core::solve(&analysis, scene, &auto, None), scooch_core::solve(&analysis, scene, &off, None));
        let mut session = Session::new();
        assert!(session.belongs(&image, &analysis, scene, &auto));
        assert!(session.solve(&image, &analysis, scene, &auto, None) == plain, "the session placed a picture with only mist unlike scenery off");
        assert!(session.options(&image, &analysis, scene, &auto) == auto, "the session draws a picture with only mist with scenery off");
        if raw != plain {
            bit += 1;
            println!("navy with its subject at {sx} at {w}x{h} with {} icons: raw auto zoom {:.3} shift {:?} against off zoom {:.3} shift {:?}", scene.icons.len(), raw.zoom, raw.shift, plain.zoom, plain.shift);
        }
    }
    }
    assert!(bit > 0, "no layout placed the navy picture differently with scenery on, so this test does not bite");
}

#[test]
fn belongs_says_what_the_bundle_carries() {
    let (w, h) = (960u32, 600u32);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    for (name, want) in [("navy", true), ("two-swans", true), ("flat-water", true), ("deep-sky", true)] {
        let image = picture(name);
        let analysis = scooch_core::analyze(&image);
        for layout in ["mac", "scattered"] {
            let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &analysis, w, h) };
            for call in ["still", "still_shared", "tables_shared"] {
                let mut session = Session::new();
                let belongs = session.belongs(&image, &analysis, &scene, &options);
                assert_eq!(belongs, want, "{name} {layout}");
                let kept = session.map_ids().0;
                let placement = session.solve(&image, &analysis, &scene, &options, None);
                let bundle = match call {
                    "still" => session.still(&image, &analysis, &placement, &scene, &options).0,
                    "still_shared" => (*session.still_shared(&image, &analysis, &placement, &scene, &options).0).clone(),
                    _ => (*session.tables_shared(&image, &analysis, &placement, &scene, &options)).clone(),
                };
                assert_eq!(bundle.bare(), !belongs, "{name} {layout} {call}");
                assert!(kept.is_some() && session.map_ids() == (kept, kept), "{name} {layout} {call}: the map was worked out again");
                let canvas = scooch_core::canvas(&image, w, h);
                let plain = scooch_core::bundle(&image, &analysis, &placement, &scene, &options);
                let back = scooch_core::Bundle::tables_from_bytes(&plain.tables_to_bytes(), canvas).expect("tables");
                assert_eq!(back.bare(), !belongs, "{name} {layout} read back");
            }
        }
    }
}

fn table_scene(w: u32, h: u32, layout: &str) -> Scene {
    let icons = if layout == "column" {
        (0..16).map(|k| Rect { x: w as f32 - 120.0, y: 20.0 + 110.0 * k as f32, w: 100.0, h: 100.0 }).collect()
    } else {
        layouts::scattered(w, h, 12, 2027).into_iter().map(|r| Rect { w: 100.0, h: 100.0, ..r }).collect()
    };
    Scene { width: w, height: h, icons }
}

fn good_file() -> Vec<u8> {
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let image = made("deep-sky");
    let analysis = scooch_core::analyze(&image);
    let mut session = Session::new();
    assert!(session.belongs(&image, &analysis, &table_scene(960, 600, "column"), &options));
    session.map().expect("a map").to_bytes()
}

#[test]
fn a_map_through_bytes_draws_as_the_cold_one() {
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    for name in ["deep-sky", "flat-water"] {
        let image = made(name);
        let analysis = scooch_core::analyze(&image);
        for layout in ["column", "scattered"] {
            let scene = table_scene(2880, 1800, layout);
            let placement = scooch_core::solve(&analysis, &scene, &options, None);
            let mut cold = Session::new();
            let tables = cold.tables_shared(&image, &analysis, &placement, &scene, &options);
            let (_, still) = cold.still_shared(&image, &analysis, &placement, &scene, &options);
            let file = cold.map().expect("a map").to_bytes();
            let mut kept = Session::new();
            kept.adopt(scooch_core::Map::from_bytes(&file).expect("the file reads back"));
            let again = kept.tables_shared(&image, &analysis, &placement, &scene, &options);
            let (_, again_still) = kept.still_shared(&image, &analysis, &placement, &scene, &options);
            println!("{name} {layout}: file {} bytes", file.len());
            assert!(*again == *tables && again_still.as_raw() == still.as_raw(), "{name} {layout}: a map read back from its bytes drew other tables or another still");
        }
    }
}

#[test]
fn a_map_file_it_cannot_trust_gives_nothing() {
    let good = good_file();
    assert!(scooch_core::Map::from_bytes(&good).is_some(), "the good file did not read back");
    let changed = |at: usize, by: u8| {
        let mut bad = good.clone();
        bad[at] ^= by;
        bad
    };
    let field = |at: usize, value: u64, width: usize| {
        let mut bad = good.clone();
        bad[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
        let sum = bad[..48].iter().chain(&bad[56..]).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3));
        bad[48..56].copy_from_slice(&sum.to_le_bytes());
        bad
    };
    let length = good.len() as u64 - 56;
    let mut long = good.clone();
    long.push(0);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("an empty slice", Vec::new()),
        ("shorter than the header", good[..30].to_vec()),
        ("the header alone", good[..56].to_vec()),
        ("one byte short", good[..good.len() - 1].to_vec()),
        ("one byte long", long),
        ("a header that says a shorter payload", field(40, length - 1, 8)),
        ("a header that says a longer payload", field(40, length + 1, 8)),
        ("a flipped bit in the payload", changed(good.len() - 5, 1)),
        ("a checksum that does not match", changed(48, 1)),
        ("another magic word", field(0, u64::from_le_bytes(*b"SCOOCHXX"), 8)),
        ("another format", field(8, scooch_core::BELONGING_MAP_FORMAT as u64 + 1, 4)),
        ("another belonging version", field(12, scooch_core::BELONGING_VERSION as u64 + 1, 4)),
    ];
    for (why, bytes) in cases {
        assert!(scooch_core::Map::from_bytes(&bytes).is_none(), "{why}: the file was trusted");
    }
}

#[test]
fn any_bytes_give_a_map_or_nothing() {
    let good = good_file();
    let mut state = 2027u64;
    let mut next = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize
    };
    let mut trusted = 0usize;
    for k in 0..3000 {
        let bytes = match k % 3 {
            0 => (0..next() % 200).map(|_| next() as u8).collect::<Vec<u8>>(),
            1 => good[..next() % good.len()].to_vec(),
            _ => {
                let mut bad = good.clone();
                let at = next() % bad.len();
                bad[at] ^= 1 + (next() % 255) as u8;
                bad
            }
        };
        let got = scooch_core::Map::from_bytes(&bytes);
        trusted += got.is_some() as usize;
        assert!(got.is_none() || bytes == good, "slice {k} of {} bytes was trusted", bytes.len());
    }
    println!("3000 slices, {trusted} trusted");
}

#[test]
fn a_map_file_from_another_picture_is_not_drawn_from() {
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let (a, b) = (made("deep-sky"), made("flat-water"));
    let (found_a, found_b) = (scooch_core::analyze(&a), scooch_core::analyze(&b));
    let scene = table_scene(2880, 1800, "scattered");
    let mut first = Session::new();
    assert!(first.belongs(&a, &found_a, &scene, &options));
    let file = first.map().expect("a map").to_bytes();
    let placement = scooch_core::solve(&found_b, &scene, &options, None);
    let mut fresh = Session::new();
    let cold = fresh.tables_shared(&b, &found_b, &placement, &scene, &options);
    let mut later = Session::new();
    later.adopt(scooch_core::Map::from_bytes(&file).expect("the file reads back"));
    let drawn = later.tables_shared(&b, &found_b, &placement, &scene, &options);
    assert!(*drawn == *cold, "a map file from another picture changed the tables of this one");
    let (handed, own) = (later.map().expect("a map"), fresh.map().expect("a map"));
    assert!(handed.to_bytes() == own.to_bytes() && handed.to_bytes() != file, "after another picture the session handed back the refused map");
    assert_eq!(handed.key(), own.key(), "after another picture the key is not the one of a cold session");
    let mut taller = scene.clone();
    taller.icons.iter_mut().for_each(|r| r.h *= 1.25);
    let lifted = scooch_core::solve(&found_a, &taller, &options, None);
    let mut fresh = Session::new();
    fresh.tables_shared(&a, &found_a, &lifted, &taller, &options);
    let mut later = Session::new();
    later.adopt(scooch_core::Map::from_bytes(&file).expect("the file reads back"));
    later.tables_shared(&a, &found_a, &lifted, &taller, &options);
    let (handed, own) = (later.map().expect("a map"), fresh.map().expect("a map"));
    assert!(handed.to_bytes() == own.to_bytes() && handed.to_bytes() != file, "after another icon unit the session handed back the refused map");
    assert_eq!(handed.key(), own.key(), "after another icon unit the key is not the one of a cold session");
}

#[test]
fn a_fitting_adopted_map_is_handed_on_unchanged() {
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let image = made("flat-water");
    let analysis = scooch_core::analyze(&image);
    let scene = table_scene(2880, 1800, "column");
    let mut first = Session::new();
    assert!(first.belongs(&image, &analysis, &scene, &options));
    let file = first.map().expect("a map").to_bytes();
    let placement = scooch_core::solve(&analysis, &scene, &options, None);
    let mut later = Session::new();
    later.adopt(scooch_core::Map::from_bytes(&file).expect("the file reads back"));
    later.tables_shared(&image, &analysis, &placement, &scene, &options);
    assert!(later.map().expect("a map").to_bytes() == file, "a map that fits came back as other bytes after one call");
}

#[test]
fn a_handed_map_is_used_only_where_it_fits() {
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let (image, other) = (made("deep-sky"), made("flat-water"));
    let (analysis, elsewhere) = (scooch_core::analyze(&image), scooch_core::analyze(&other));
    let at = |w: u32, h: u32, grow: f32| {
        let mut scene = Scene { width: w, height: h, icons: layouts::layout("scattered", &analysis, w, h) };
        scene.icons.iter_mut().for_each(|r| r.h *= grow);
        scene
    };
    let scene = at(2880, 1800, 1.0);
    let mut first = Session::new();
    assert!(first.belongs(&image, &analysis, &scene, &options));
    let map = first.map().expect("a map to hand on");
    let mut wide = Session::new();
    assert!(wide.belongs(&image, &analysis, &at(5120, 2880, 1.0), &options));
    println!("the map holds {} bytes at 2880 by 1800 and {} at 5120 by 2880", map.bytes(), wide.map().expect("map").bytes());
    let mut next = Session::new();
    next.adopt(map.clone());
    assert!(next.belongs(&image, &analysis, &scene, &options));
    assert_eq!(next.map_ids().0, first.map_ids().0, "the new session worked the handed map out again");
    for (what, picture, found, there) in [("picture", &other, &elsewhere, at(2880, 1800, 1.0)), ("screen", &image, &analysis, at(2560, 1600, 1.0)), ("icon unit", &image, &analysis, at(2880, 1800, 1.25))] {
        let mut later = Session::new();
        later.adopt(map.clone());
        later.belongs(picture, found, &there, &options);
        assert_ne!(later.map_ids().0, first.map_ids().0, "a map from another {what} was taken");
    }
}

#[test]
fn the_belonging_stamp_follows_what_the_map_depends_on() {
    let (w, h) = (960u32, 600u32);
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let (image, other) = (made("navy"), made("deep-sky"));
    let (analysis, elsewhere) = (scooch_core::analyze(&image), scooch_core::analyze(&other));
    let scene = Scene { width: w, height: h, icons: layouts::layout("scattered", &analysis, w, h) };
    let stamp = scooch_core::belonging_stamp(&analysis, &scene, &options);
    let mut moved = scene.clone();
    moved.icons[2].x += moved.icons[2].w;
    assert_eq!(scooch_core::belonging_stamp(&analysis, &moved, &options), stamp, "an icon move changed the stamp");
    let wider = Scene { width: w + 64, ..scene.clone() };
    let mut taller = scene.clone();
    for r in &mut taller.icons {
        r.h *= 1.25;
    }
    let islands = Options { scenery: Scenery::Islands, ..options };
    for (what, other) in [("screen", scooch_core::belonging_stamp(&analysis, &wider, &options)), ("icon height", scooch_core::belonging_stamp(&analysis, &taller, &options)), ("setting", scooch_core::belonging_stamp(&analysis, &scene, &islands)), ("analysis", scooch_core::belonging_stamp(&elsewhere, &scene, &options))] {
        assert_ne!(other, stamp, "the {what} did not change the stamp");
    }
    let mut session = scooch_core::Session::new();
    for (what, a, want) in [("first", &analysis, stamp), ("another analysis", &elsewhere, scooch_core::belonging_stamp(&elsewhere, &scene, &options)), ("back to the first", &analysis, stamp)] {
        assert_eq!(session.stamp(a, &scene, &options), want, "the session stamp for the {what} differs from belonging_stamp");
    }
}
