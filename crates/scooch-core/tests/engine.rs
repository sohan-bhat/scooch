#[path = "support/layouts.rs"]
mod layouts;

use scooch_core::{Analysis, Options, Placement, Rect, RgbImage, Scene, Scenery, TABLE};
use std::sync::OnceLock;

struct Photo {
    name: String,
    image: RgbImage,
    analysis: Analysis,
}

fn photos() -> &'static [Photo] {
    static CELL: OnceLock<Vec<Photo>> = OnceLock::new();
    CELL.get_or_init(|| {
        layouts::photos()
            .into_iter()
            .map(|path| {
                let image = scooch_core::open(&path).expect("photo opens");
                let analysis = scooch_core::analyze(&image);
                Photo { name: path.file_stem().unwrap().to_string_lossy().into(), image, analysis }
            })
            .collect()
    })
}

fn small(image: &RgbImage, long: u32) -> RgbImage {
    let scale = long as f32 / image.width().max(image.height()) as f32;
    image::imageops::resize(image, (image.width() as f32 * scale).round() as u32, (image.height() as f32 * scale).round() as u32, image::imageops::FilterType::Triangle)
}

fn check_table(values: &[f32], falling: bool, label: &str) {
    assert_eq!(values.len(), TABLE, "{label}");
    assert!(values.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{label}");
    for pair in values.windows(2) {
        if falling {
            assert!(pair[1] < pair[0], "{label} not falling");
        } else {
            assert!(pair[1] > pair[0], "{label} not rising");
        }
    }
    let span = (values[TABLE - 1] - values[0]).abs() as f64;
    let steps: Vec<f64> = values.windows(2).map(|p| (p[1] as f64 - p[0] as f64).abs() * (TABLE - 1) as f64 / span).collect();
    let jump = steps.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0f64, f64::max);
    assert!(jump < 0.1, "{label} slope jumps by {jump}");
}

fn check_placement(placement: &Placement, label: &str) {
    check_table(&placement.fx, placement.mirrored, &format!("{label} fx"));
    check_table(&placement.fy, false, &format!("{label} fy"));
}

#[test]
fn every_photo_and_layout_keeps_tables_valid_and_never_hides_more() {
    let options = Options::default();
    let mut warped = 0;
    for photo in photos() {
        for (w, h) in layouts::SCREENS {
            for layout in layouts::NAMES {
                let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &photo.analysis, w, h) };
                let label = format!("{} {w}x{h} {layout}", photo.name);
                let placement = scooch_core::solve(&photo.analysis, &scene, &options, None);
                check_placement(&placement, &label);
                let rest = scooch_core::home(&photo.analysis, &scene);
                let after = scooch_core::hidden_share(&photo.analysis, &scene, &placement);
                let before = scooch_core::hidden_share(&photo.analysis, &scene, &rest);
                assert!(after <= before, "{label} hides {after} > {before}");
                if placement.shift != [0.0, 0.0] {
                    warped += 1;
                }
            }
        }
    }
    println!("warped placements: {warped}");
}

#[test]
fn a_warped_placement_has_valid_tables() {
    let image = RgbImage::from_fn(640, 400, |x, y| {
        let inside = (260..380).contains(&x) && (140..260).contains(&y);
        if inside {
            image::Rgb([230, 60, 40])
        } else {
            image::Rgb([40 + (y / 8) as u8, 90, 160])
        }
    });
    let analysis = scooch_core::analyze(&image);
    let icons: Vec<Rect> = (0..4).map(|i| Rect { x: 300.0 + 40.0 * (i % 2) as f32, y: 140.0 + 60.0 * (i / 2) as f32, w: 36.0, h: 56.0 }).collect();
    let scene = Scene { width: 640, height: 400, icons };
    let fixed = Options { max_zoom: 1.0, ..Options::default() };
    let placement = scooch_core::solve(&analysis, &scene, &fixed, None);
    check_placement(&placement, "block");
    assert_ne!(placement.shift, [0.0, 0.0], "{placement:?}");
    let centered = scooch_core::fill(640, 400, &scene);
    assert!(scooch_core::hidden_share(&analysis, &scene, &placement) < scooch_core::hidden_share(&analysis, &scene, &centered));
    let mirrored = scooch_core::solve(&analysis, &scene, &Options { mirror: true, ..fixed }, None);
    check_placement(&mirrored, "block mirrored");
    let gentle = scooch_core::solve(&analysis, &scene, &Options { strength: 0.0, ..fixed }, None);
    assert_eq!(gentle.shift, [0.0, 0.0]);
}

#[test]
fn no_icons_gives_the_centered_crop_and_the_plain_fill() {
    let options = Options::default();
    for photo in photos().iter().take(3) {
        let image = small(&photo.image, 900);
        let analysis = scooch_core::analyze(&image);
        for (w, h) in [(640u32, 400u32), (360, 640)] {
            let scene = Scene { width: w, height: h, icons: Vec::new() };
            let solved = scooch_core::solve(&analysis, &scene, &options, None);
            assert_eq!(solved, scooch_core::home(&analysis, &scene));
            if solved != scooch_core::fill(image.width(), image.height(), &scene) {
                continue;
            }
            let (image_aspect, screen_aspect) = (image.width() as f64 / image.height() as f64, w as f64 / h as f64);
            let (cw, ch) = if image_aspect >= screen_aspect { (screen_aspect / image_aspect, 1.0) } else { (1.0, image_aspect / screen_aspect) };
            let line = |span: f64| -> Vec<f32> {
                let start = (1.0 - span) / 2.0;
                let mut out: Vec<f32> = (0..TABLE).map(|k| (start + span * k as f64 / 256.0) as f32).collect();
                out[TABLE - 1] = (start + span) as f32;
                out
            };
            let identity = Placement {
                fx: line(cw),
                fy: line(ch),
                zoom: 1.0,
                mirrored: false,
                crop: [((1.0 - cw) / 2.0) as f32, ((1.0 - ch) / 2.0) as f32, cw as f32, ch as f32],
                shift: [0.0, 0.0],
            };
            assert_eq!(solved.zoom, 1.0);
            assert!(!solved.mirrored);
            assert_eq!(solved.shift, [0.0, 0.0]);
            for k in 0..TABLE {
                assert!((solved.fx[k] - identity.fx[k]).abs() < 1e-6 && (solved.fy[k] - identity.fy[k]).abs() < 1e-6);
            }
            let a = scooch_core::render(&image, &solved, &scene, &options);
            let b = scooch_core::render(&image, &identity, &scene, &options);
            assert_eq!(a.as_raw(), b.as_raw(), "{} {w}x{h}", photo.name);
        }
    }
}

#[test]
fn two_runs_give_identical_bytes() {
    let photo = &photos()[0];
    let image = small(&photo.image, 1200);
    let options = Options { mirror: true, ..Options::default() };
    let (w, h) = (960, 600);
    for layout in ["mac", "scattered", "cluster"] {
        let analysis = scooch_core::analyze(&image);
        let again = scooch_core::analyze(&image);
        assert_eq!(analysis, again);
        let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &analysis, w, h) };
        let first = scooch_core::solve(&analysis, &scene, &options, None);
        let second = scooch_core::solve(&again, &scene, &options, None);
        assert_eq!(first, second);
        let a = scooch_core::render(&image, &first, &scene, &options);
        let b = scooch_core::render(&image, &second, &scene, &options);
        assert_eq!(scooch_core::encode_png(&a).unwrap(), scooch_core::encode_png(&b).unwrap());
    }
}

#[test]
fn a_small_nudge_keeps_the_previous_placement() {
    let options = Options::default();
    let mut moved_any = false;
    for photo in photos() {
        for (w, h) in [(2880u32, 1800u32), (1920, 1080)] {
            for layout in ["mac", "windows", "scattered", "cluster"] {
                let icons = layouts::layout(layout, &photo.analysis, w, h);
                let scene = Scene { width: w, height: h, icons: icons.clone() };
                let first = scooch_core::solve(&photo.analysis, &scene, &options, None);
                for (i, (dx, dy)) in [(4.0f32, 0.0f32), (0.0, 4.0), (-4.0, 0.0), (0.0, -4.0)].into_iter().enumerate() {
                    let mut nudged = icons.clone();
                    let k = (i * 5) % nudged.len();
                    nudged[k].x += dx;
                    nudged[k].y += dy;
                    let next = Scene { width: w, height: h, icons: nudged };
                    let kept = scooch_core::solve(&photo.analysis, &next, &options, Some(&first));
                    assert_eq!(kept, first, "{} {w}x{h} {layout} nudge {i}", photo.name);
                    if scooch_core::solve(&photo.analysis, &next, &options, None) != first {
                        moved_any = true;
                    }
                }
            }
        }
    }
    println!("a fresh solve would have moved: {moved_any}");
}

#[test]
fn a_big_change_still_moves_the_picture() {
    let photo = photos().iter().find(|p| p.name == "dragonfly").unwrap_or(&photos()[0]);
    let options = Options::default();
    let (w, h) = (2880, 1800);
    let calm = Scene { width: w, height: h, icons: layouts::mac(w, h, 16) };
    let first = scooch_core::solve(&photo.analysis, &calm, &options, None);
    let crowded = Scene { width: w, height: h, icons: layouts::cluster(&photo.analysis, w, h) };
    let fresh = scooch_core::solve(&photo.analysis, &crowded, &options, None);
    let next = scooch_core::solve(&photo.analysis, &crowded, &options, Some(&first));
    assert_eq!(next, fresh);
    assert_ne!(next, first);
}

#[test]
fn odd_inputs_do_not_panic() {
    let options = Options::default();
    let tiny = RgbImage::from_pixel(1, 1, image::Rgb([200, 10, 10]));
    let thin = RgbImage::from_fn(8, 8000, |x, y| image::Rgb([(x * 30) as u8, (y % 251) as u8, 90]));
    let mut weird = vec![
        Rect { x: 10.0, y: 10.0, w: 0.0, h: 40.0 },
        Rect { x: 10.0, y: 10.0, w: -30.0, h: -40.0 },
        Rect { x: f32::NAN, y: 10.0, w: 30.0, h: 40.0 },
        Rect { x: 10.0, y: f32::INFINITY, w: 30.0, h: 40.0 },
        Rect { x: -5000.0, y: -5000.0, w: 30.0, h: 40.0 },
        Rect { x: 1e9, y: 1e9, w: 30.0, h: 40.0 },
        Rect { x: -20.0, y: -20.0, w: 50.0, h: 60.0 },
        Rect { x: 1.0, y: 1.0, w: 1e9, h: 1e9 },
    ];
    weird.extend(layouts::scattered(1600, 1000, 500, 99));
    let screens = [(16u32, 9000u32), (1, 1), (1600, 1000), (0, 0), (5, 0)];
    let odd_options = [options, Options { strength: f32::NAN, max_zoom: f32::INFINITY, mirror: true, pads: f32::NAN, scenery: Scenery::Clouds }, Options { strength: 99.0, max_zoom: -3.0, mirror: true, pads: 7.0, scenery: Scenery::Islands }];
    for image in [&tiny, &thin] {
        let analysis = scooch_core::analyze(image);
        assert_eq!(analysis.saliency.len(), (analysis.width * analysis.height) as usize);
        let _ = scooch_core::saliency_image(&analysis);
        for (w, h) in screens {
            for opts in &odd_options {
                let scene = Scene { width: w, height: h, icons: weird.clone() };
                let placement = scooch_core::solve(&analysis, &scene, opts, None);
                assert_eq!(placement.fx.len(), TABLE);
                let again = scooch_core::solve(&analysis, &scene, opts, Some(&placement));
                assert_eq!(again.fx.len(), TABLE);
                if w > 0 && h > 0 && (w as u64 * h as u64) <= 2_000_000 {
                    let out = scooch_core::render(image, &placement, &scene, opts);
                    assert_eq!(out.dimensions(), (w, h));
                }
            }
        }
    }
    let empty = RgbImage::new(0, 0);
    let analysis = scooch_core::analyze(&empty);
    let scene = Scene { width: 64, height: 40, icons: weird.clone() };
    let placement = scooch_core::solve(&analysis, &scene, &options, None);
    assert_eq!(scooch_core::render(&empty, &placement, &scene, &options).dimensions(), (64, 40));
    let photo = &photos()[0];
    let crowd = Scene { width: 2880, height: 1800, icons: layouts::scattered(2880, 1800, 500, 5) };
    let placement = scooch_core::solve(&photo.analysis, &crowd, &options, None);
    assert_eq!(placement.fx.len(), TABLE);
    let broken = Placement { fx: vec![f32::NAN; 4], fy: vec![], zoom: f32::NAN, mirrored: true, crop: [f32::NAN; 4], shift: [0.0; 2] };
    let fixed = scooch_core::solve(&photo.analysis, &crowd, &options, Some(&broken));
    assert_eq!(fixed, placement);
    let image = small(&photo.image, 400);
    assert_eq!(scooch_core::render(&image, &broken, &Scene { width: 50, height: 30, icons: weird }, &options).dimensions(), (50, 30));
}

#[test]
fn a_plain_gradient_is_flat_and_gets_no_pads() {
    let image = RgbImage::from_fn(1200, 800, |x, y| {
        let t = (x as f32 / 1199.0 + y as f32 / 799.0) / 2.0;
        image::Rgb([(30.0 + 180.0 * t) as u8, (60.0 + 120.0 * t) as u8, (150.0 + 90.0 * t) as u8])
    });
    let analysis = scooch_core::analyze(&image);
    assert!(analysis.flat);
    let (w, h) = (960, 600);
    let scene = Scene { width: w, height: h, icons: layouts::scattered(w, h, 25, 3) };
    let options = Options { scenery: Scenery::Off, ..Options::default() };
    let placement = scooch_core::solve(&analysis, &scene, &options, None);
    check_placement(&placement, "gradient");
    let padded = scooch_core::render(&image, &placement, &scene, &options);
    let plain = scooch_core::render(&image, &placement, &scene, &Options { pads: 0.0, ..options });
    assert_eq!(padded.as_raw(), plain.as_raw());
}

#[test]
fn busy_ground_under_icons_gets_pads() {
    let image = RgbImage::from_fn(1200, 800, |x, y| if ((x / 12) + (y / 12)) % 2 == 0 { image::Rgb([235, 235, 225]) } else { image::Rgb([25, 30, 40]) });
    let analysis = scooch_core::analyze(&image);
    let (w, h) = (960, 600);
    let scene = Scene { width: w, height: h, icons: layouts::mac(w, h, 8) };
    let options = Options { scenery: Scenery::Off, ..Options::default() };
    let placement = scooch_core::solve(&analysis, &scene, &options, None);
    let padded = scooch_core::render(&image, &placement, &scene, &options);
    let plain = scooch_core::render(&image, &placement, &scene, &Options { pads: 0.0, ..options });
    assert_ne!(padded.as_raw(), plain.as_raw());
    let far = (0..w / 3).all(|x| (0..h).all(|y| padded.get_pixel(x, y) == plain.get_pixel(x, y)));
    assert!(far, "pads reached pixels far from every icon");
}

fn exif(orientation: u16) -> Vec<u8> {
    let mut out = vec![0x49, 0x49, 0x2A, 0x00, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0];
    out.extend_from_slice(&orientation.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    out
}

fn write_jpeg(path: &std::path::Path, picture: &RgbImage, orientation: Option<u16>) {
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 95);
    if let Some(value) = orientation {
        encoder.set_exif_metadata(exif(value)).unwrap();
    }
    encoder.write_image(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgb8).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn open_turns_the_picture_by_its_exif_orientation() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let marked = RgbImage::from_fn(64, 32, |x, y| if x < 12 && y < 12 { image::Rgb([230, 30, 30]) } else { image::Rgb([60, 90, 140]) });
    let red = |p: &image::Rgb<u8>| p[0] > 170 && p[1] < 100 && p[2] < 100;
    let plain = dir.join("scooch-orientation-none.jpg");
    write_jpeg(&plain, &marked, None);
    let opened = scooch_core::open(&plain).unwrap();
    assert_eq!(opened.as_raw(), image::open(&plain).unwrap().to_rgb8().as_raw());
    assert_eq!(opened.dimensions(), (64, 32));
    assert!(red(opened.get_pixel(3, 3)));
    let six = dir.join("scooch-orientation-6.jpg");
    write_jpeg(&six, &marked, Some(6));
    let turned = scooch_core::open(&six).unwrap();
    assert_eq!(turned.dimensions(), (32, 64));
    assert!(red(turned.get_pixel(28, 3)) && !red(turned.get_pixel(3, 3)) && !red(turned.get_pixel(3, 60)));
    let three = dir.join("scooch-orientation-3.jpg");
    write_jpeg(&three, &marked, Some(3));
    let flipped = scooch_core::open(&three).unwrap();
    assert_eq!(flipped.dimensions(), (64, 32));
    assert!(red(flipped.get_pixel(60, 28)) && !red(flipped.get_pixel(3, 3)));
}

#[test]
fn render_with_matches_render_byte_for_byte() {
    let options = Options::default();
    for photo in photos().iter().step_by(3) {
        let picture = small(&photo.image, 1200);
        let analysis = scooch_core::analyze(&picture);
        let (w, h) = (960, 600);
        for layout in ["mac", "scattered", "none"] {
            let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &analysis, w, h) };
            let placement = scooch_core::solve(&analysis, &scene, &options, None);
            let a = scooch_core::render(&picture, &placement, &scene, &options);
            let b = scooch_core::render_with(&picture, &analysis, &placement, &scene, &options);
            assert_eq!(a.as_raw(), b.as_raw(), "{} {layout}", photo.name);
        }
    }
}

#[test]
fn pads_active_never_misses_a_pad() {
    let options = Options { scenery: Scenery::Off, ..Options::default() };
    let bare = Options { pads: 0.0, ..options };
    let (w, h) = (960, 600);
    for photo in photos() {
        for layout in layouts::NAMES {
            let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &photo.analysis, w, h) };
            let placement = scooch_core::solve(&photo.analysis, &scene, &options, None);
            let active = scooch_core::pads_active(&photo.analysis, &placement, &scene, &options);
            assert!(!scooch_core::pads_active(&photo.analysis, &placement, &scene, &bare));
            if !active {
                let padded = scooch_core::render_with(&photo.image, &photo.analysis, &placement, &scene, &options);
                let plain = scooch_core::render_with(&photo.image, &photo.analysis, &placement, &scene, &bare);
                assert_eq!(padded.as_raw(), plain.as_raw(), "{} {layout}", photo.name);
            }
        }
    }
}

struct Shifted {
    label: String,
    before: f32,
    after: f32,
    rigid: usize,
}

const STRIP: f32 = 0.10;
const CALM_STRIP: usize = 10;

fn rigid_strip_columns(analysis: &Analysis, at: f32) -> usize {
    let (w, h) = (analysis.width as usize, analysis.height as usize);
    let columns: Vec<usize> = if at > 0.5 { ((w as f32 * (1.0 - STRIP)) as usize..w).collect() } else { (0..(w as f32 * STRIP).ceil() as usize).collect() };
    columns
        .into_iter()
        .filter(|&c| {
            let mut column: Vec<f32> = (0..h).map(|r| analysis.saliency[r * w + c]).collect();
            column.sort_by(f32::total_cmp);
            let peak = column[((h - 1) as f32 * 0.97).round() as usize];
            let t = ((peak - 0.12) / (0.35 - 0.12)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t) >= 0.5
        })
        .count()
}

fn shifted_set(edge: bool, options: Options) -> Vec<Shifted> {
    let (w, h) = (2880, 1800);
    let mut out = Vec::new();
    for photo in photos() {
        let spots = if edge { layouts::EDGES } else { layouts::SHIFTS };
        for (at, layout) in spots {
            let crop = if edge { layouts::edged(&photo.image, &photo.analysis, at) } else { layouts::shifted(&photo.image, &photo.analysis, at) };
            let Some(crop) = crop else { continue };
            let crop = small(&crop, 1600);
            let analysis = scooch_core::analyze(&crop);
            let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &analysis, w, h) };
            let placement = scooch_core::solve(&analysis, &scene, &options, None);
            let label = format!("{}@{}", photo.name, (at * 100.0).round());
            check_placement(&placement, &label);
            let centered = scooch_core::fill(crop.width(), crop.height(), &scene);
            let before = scooch_core::hidden_share(&analysis, &scene, &centered);
            let after = scooch_core::hidden_share(&analysis, &scene, &placement);
            let rigid = rigid_strip_columns(&analysis, at);
            println!("{label:20} hidden {before:.3} -> {after:.3} zoom {:.2} mirrored {} shift {:?} rigid strip columns {rigid}", placement.zoom, placement.mirrored, placement.shift);
            out.push(Shifted { label, before, after, rigid });
        }
    }
    out
}

fn touching() -> &'static [Shifted] {
    static CELL: OnceLock<Vec<Shifted>> = OnceLock::new();
    CELL.get_or_init(|| shifted_set(false, Options { mirror: true, scenery: Scenery::Off, ..Options::default() }))
}

fn behind_strip() -> &'static [Shifted] {
    static CELL: OnceLock<Vec<Shifted>> = OnceLock::new();
    CELL.get_or_init(|| shifted_set(true, Options { scenery: Scenery::Off, ..Options::default() }))
}

fn assert_most_clear(cases: &[Shifted]) {
    let collided: Vec<&Shifted> = cases.iter().filter(|c| c.before > 0.02).collect();
    let cleared = collided.iter().filter(|c| c.after < 0.5 * c.before).count();
    let missed: Vec<&str> = collided.iter().filter(|c| c.after >= 0.5 * c.before).map(|c| c.label.as_str()).collect();
    assert!(collided.len() >= 6, "only {} cases collide", collided.len());
    assert!(3 * cleared >= 2 * collided.len(), "{cleared} of {} cleared, missed {missed:?}", collided.len());
}

#[test]
fn shifted_subjects_never_hide_more() {
    for cases in [touching(), behind_strip()] {
        assert!(cases.len() >= 10, "{}", cases.len());
        for case in cases {
            assert!(case.after <= case.before, "{} {} > {}", case.label, case.after, case.before);
        }
    }
}

#[test]
fn subjects_touching_the_edge_clear_with_a_flip() {
    assert_most_clear(touching());
}

#[test]
fn subjects_with_a_calm_strip_behind_slide_clear() {
    let counted: Vec<&Shifted> = behind_strip().iter().filter(|c| c.before > 0.02 && c.rigid <= CALM_STRIP).collect();
    let cleared = counted.iter().filter(|c| c.after < 0.5 * c.before).count();
    let missed: Vec<&str> = counted.iter().filter(|c| c.after >= 0.5 * c.before).map(|c| c.label.as_str()).collect();
    assert!(counted.len() >= 4, "only {} cases collide with a calm strip", counted.len());
    assert!(3 * cleared >= 2 * counted.len(), "{cleared} of {} cleared, missed {missed:?}", counted.len());
}

const LOCALITY: f32 = 3.5;

fn on_screen_distance(px: f32, py: f32, r: &Rect) -> f32 {
    let dx = (r.x - px).max(px - (r.x + r.w)).max(0.0);
    let dy = (r.y - py).max(py - (r.y + r.h)).max(0.0);
    (dx * dx + dy * dy).sqrt()
}

const CLOUD_LABEL_MARGIN: f32 = 0.01;
const LAND_LABEL: f32 = 0.79;
const MIST_LABEL: f32 = 0.78;
const MIST_COVER: u8 = 200;
const LABEL_SHARE: f32 = 0.1;

fn lightness(p: [u8; 3]) -> f32 {
    let lin = p.map(|v| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    (0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]).cbrt()
}

fn label_grounds(picture: &RgbImage, layer: &scooch_core::RgbaImage, bundle: &scooch_core::Bundle, regions: &[[u8; 4]], r: &Rect) -> [Option<f32>; 3] {
    let (mut sums, mut counts) = ([0.0f32; 3], [0.0f32; 3]);
    let (x0, x1) = (r.x.max(0.0) as u32, ((r.x + r.w) as u32).min(picture.width()));
    let (y0, y1) = ((r.y + r.h * 2.0 / 3.0).max(0.0) as u32, ((r.y + r.h) as u32).min(picture.height()));
    let gw = bundle.grid_width as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let cell = (y as usize / 4) * gw + x as usize / 4;
            let (cover, kind) = (layer.get_pixel(x, y).0[3], bundle.look[cell * 4]);
            let [_, _, mist, hazy] = regions.get(cell).copied().unwrap_or([0; 4]);
            let k = if kind >= 200 && hazy >= 250 && cover >= MIST_COVER {
                2
            } else if kind >= 200 && hazy <= 5 && cover >= 230 {
                0
            } else if kind <= 55 && mist == 0 && cover >= 230 {
                1
            } else {
                continue;
            };
            sums[k] += lightness(picture.get_pixel(x, y).0);
            counts[k] += 1.0;
        }
    }
    let area = ((x1.saturating_sub(x0)) * (y1.saturating_sub(y0))) as f32;
    [0, 1, 2].map(|k| (counts[k] >= LABEL_SHARE * area && counts[k] > 0.0).then(|| sums[k] / counts[k]))
}

#[test]
fn scenery_off_adds_nothing_and_layers_rebuild_the_render() {
    let (w, h) = (960, 600);
    let mut drew = 0;
    for photo in photos().iter().step_by(4) {
        let picture = small(&photo.image, 1200);
        let analysis = scooch_core::analyze(&picture);
        for layout in ["mac", "scattered"] {
            let scene = Scene { width: w, height: h, icons: layouts::layout(layout, &analysis, w, h) };
            for scenery in [Scenery::Off, Scenery::Auto, Scenery::Islands, Scenery::Clouds] {
                let options = Options { scenery, ..Options::default() };
                let placement = scooch_core::solve(&analysis, &scene, &options, None);
                let whole = scooch_core::render_with(&picture, &analysis, &placement, &scene, &options);
                let layers = scooch_core::render_layers(&picture, &analysis, &placement, &scene, &options);
                let mut rebuilt = layers.picture.clone();
                scooch_core::composite(&mut rebuilt, &layers.scenery);
                assert_eq!(rebuilt.as_raw(), whole.as_raw(), "{} {layout} {scenery:?}", photo.name);
                if scenery == Scenery::Off {
                    assert!(layers.scenery.pixels().all(|p| p.0[3] == 0));
                } else if layers.scenery.pixels().any(|p| p.0[3] > 0) {
                    drew += 1;
                }
            }
        }
    }
    assert!(drew > 0);
}

#[test]
fn scenery_is_deterministic_and_local() {
    for name in ["lone-canoe", "balloon-sky"] {
        let photo = photos().iter().find(|p| p.name == name).expect("photo");
        let picture = small(&photo.image, 1200);
        let analysis = scooch_core::analyze(&picture);
        let (w, h) = (1440, 900);
        let icons: Vec<Rect> = [(500.0, 380.0), (580.0, 380.0), (660.0, 380.0), (1200.0, 150.0), (300.0, 680.0)].iter().map(|(x, y)| Rect { x: *x, y: *y, w: 76.0, h: 94.0 }).collect();
        let u = 94.0;
        let scene = Scene { width: w, height: h, icons: icons.clone() };
        let options = Options { scenery: Scenery::Auto, ..Options::default() };
        let placement = scooch_core::fill(picture.width(), picture.height(), &scene);
        let first = scooch_core::render_with(&picture, &analysis, &placement, &scene, &options);
        let again = scooch_core::render_with(&picture, &analysis, &placement, &scene, &options);
        assert_eq!(first.as_raw(), again.as_raw());
        let mut moved = icons.clone();
        moved[1].y += 2.0 * u;
        let next = scooch_core::render_with(&picture, &analysis, &placement, &Scene { icons: moved.clone(), ..scene.clone() }, &options);
        let mut farthest = 0.0f32;
        for y in 0..h {
            for x in 0..w {
                if first.get_pixel(x, y) != next.get_pixel(x, y) {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    farthest = farthest.max(on_screen_distance(px, py, &icons[1]).min(on_screen_distance(px, py, &moved[1])));
                }
            }
        }
        eprintln!("{name} farthest change {:.2} u", farthest / u);
        assert!(farthest > 0.0 && farthest <= LOCALITY * u, "{name} changed {:.2} u from the moved icon", farthest / u);
    }
}

#[test]
fn scenery_survives_odd_scenes() {
    let picture = RgbImage::from_fn(300, 200, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 120]));
    let analysis = scooch_core::analyze(&picture);
    let mut weird = vec![
        Rect { x: 10.0, y: 10.0, w: 0.0, h: 40.0 },
        Rect { x: f32::NAN, y: 10.0, w: 30.0, h: 40.0 },
        Rect { x: -5000.0, y: -5000.0, w: 30.0, h: 40.0 },
        Rect { x: 1e9, y: 1e9, w: 30.0, h: 40.0 },
        Rect { x: 10.0, y: 10.0, w: -30.0, h: 40.0 },
    ];
    weird.extend(layouts::scattered(1600, 1000, 500, 4));
    for (w, h) in [(16u32, 9000u32), (1600, 1000), (1, 1)] {
        for scenery in [Scenery::Auto, Scenery::Islands, Scenery::Clouds] {
            let scene = Scene { width: w, height: h, icons: weird.clone() };
            let options = Options { scenery, ..Options::default() };
            let placement = scooch_core::solve(&analysis, &scene, &options, None);
            assert_eq!(scooch_core::render_with(&picture, &analysis, &placement, &scene, &options).dimensions(), (w, h));
            assert_eq!(scooch_core::scenery_field(&scene, w, h).dimensions(), (w, h));
        }
    }
}

#[test]
fn old_option_files_load_with_scenery_off() {
    let old: Options = serde_json::from_str(r#"{"strength":1.0,"max_zoom":1.3,"mirror":false,"pads":0.7}"#).unwrap();
    assert_eq!(old.scenery, Scenery::Off);
    assert_eq!(Options::default().scenery, Scenery::Off);
    let named: Options = serde_json::from_str(r#"{"scenery":"clouds"}"#).unwrap();
    assert_eq!(named.scenery, Scenery::Clouds);
}

#[test]
fn labels_stay_readable_on_the_scenery() {
    let (w, h) = (960, 600);
    let mut grounds = [0usize; 3];
    let mut failures = Vec::new();
    let mut worst = [0.0f32; 3];
    for photo in photos() {
        let picture = small(&photo.image, 1200);
        let analysis = scooch_core::analyze(&picture);
        for layout in ["mac", "windows", "scattered", "cluster"] {
            for scenery in [Scenery::Clouds, Scenery::Islands, Scenery::Auto] {
                let icons = layouts::layout(layout, &analysis, w, h);
                let scene = Scene { width: w, height: h, icons: icons.clone() };
                let options = Options { scenery, ..Options::default() };
                let placement = scooch_core::solve(&analysis, &scene, &options, None);
                let layers = scooch_core::render_layers(&picture, &analysis, &placement, &scene, &options);
                let bundle = scooch_core::bundle(&picture, &analysis, &placement, &scene, &options);
                let (regions, _, _) = scooch_core::regions(&picture, &analysis, &placement, &scene, &options);
                let mut shown = layers.picture.clone();
                scooch_core::composite(&mut shown, &layers.scenery);
                for r in &icons {
                    let [cloud, land, mist] = label_grounds(&shown, &layers.scenery, &bundle, &regions, r);
                    if let Some(l) = mist {
                        if l > MIST_LABEL {
                            failures.push(format!("{} {layout} {scenery:?} mist label ground lightness {l:.3}", photo.name));
                        }
                        worst[2] = worst[2].max(l);
                        grounds[2] += 1;
                    }
                    if let Some(l) = cloud {
                        let (pw, ph) = (bundle.paint_width as usize, bundle.paint_height as usize);
                        let (i0, i1) = (((r.x / 16.0).max(0.0) as usize).min(pw - 1), (((r.x + r.w) / 16.0) as usize).min(pw - 1));
                        let (j0, j1) = ((((r.y + r.h * 2.0 / 3.0) / 16.0).max(0.0) as usize).min(ph - 1), (((r.y + r.h) / 16.0) as usize).min(ph - 1));
                        let shaded = (j0..=j1)
                            .flat_map(|j| (i0..=i1).map(move |i| (4 * pw * ph + j * pw + i) * 4))
                            .map(|at| lightness([bundle.paints[at], bundle.paints[at + 1], bundle.paints[at + 2]]))
                            .fold(0.0f32, f32::max);
                        println!("cloud label {} {layout} {scenery:?}: {l:.3} against shaded {shaded:.3}", photo.name);
                        if l > shaded + CLOUD_LABEL_MARGIN {
                            failures.push(format!("{} {layout} {scenery:?} cloud label ground {l:.3} above the shaded tone {shaded:.3}", photo.name));
                        }
                        worst[0] = worst[0].max(l);
                        grounds[0] += 1;
                    }
                    if let Some(l) = land {
                        println!("land label {} {layout} {scenery:?}: {l:.3}", photo.name);
                        if l > LAND_LABEL {
                            failures.push(format!("{} {layout} {scenery:?} land label ground lightness {l:.3}", photo.name));
                        }
                        worst[1] = worst[1].max(l);
                        grounds[1] += 1;
                    }
                }
            }
        }
    }
    println!("labels checked on cloud {}, on land {} and on mist {}, worst {:.3}, {:.3} and {:.3}", grounds[0], grounds[1], grounds[2], worst[0], worst[1], worst[2]);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(grounds.iter().all(|g| *g >= 200), "too few label grounds checked: {grounds:?}");
}

fn find(map: &[f64], f: f64) -> Option<usize> {
    let rising = map.len() < 2 || map[map.len() - 1] >= map[0];
    let (lo, hi) = (map[0].min(map[map.len() - 1]), map[0].max(map[map.len() - 1]));
    let pad = (hi - lo) / map.len() as f64;
    if f < lo - pad || f > hi + pad {
        return None;
    }
    let k = map.partition_point(|v| if rising { *v < f } else { *v > f });
    let near = [k.saturating_sub(1), k.min(map.len() - 1)];
    near.into_iter().min_by(|p, q| (map[*p] - f).abs().total_cmp(&(map[*q] - f).abs()))
}

fn travel(a: &[f64], b: &[f64]) -> f32 {
    (0..b.len()).filter_map(|i| find(a, b[i]).map(|k| k.abs_diff(i))).max().unwrap_or(0) as f32
}

const CORE_REACH: f32 = 0.6;
const CORE_SLACK: f32 = 32.0;

fn solid_seen(bundle: &scooch_core::Bundle, cells: &(Vec<bool>, u32, u32), columns: &[f64], rows: &[f64]) -> Vec<bool> {
    let (c, cw, ch) = cells;
    let xs: Vec<Option<usize>> = columns.iter().map(|f| find(&bundle.xmap, *f)).collect();
    let ys: Vec<Option<usize>> = rows.iter().map(|f| find(&bundle.ymap, *f)).collect();
    let mut out = vec![false; columns.len() * rows.len()];
    if c.is_empty() {
        return out;
    }
    for (j, y) in ys.iter().enumerate() {
        for (i, x) in xs.iter().enumerate() {
            if let (Some(x), Some(y)) = (x, y) {
                let (gi, gj) = ((*x as u32 / 16).min(cw - 1), (*y as u32 / 16).min(ch - 1));
                out[j * columns.len() + i] = c[(gj * cw + gi) as usize];
            }
        }
    }
    out
}

fn reach_of(solid: &[bool], w: usize, h: usize, reach: usize) -> Vec<bool> {
    let mut across = vec![false; solid.len()];
    for y in 0..h {
        let row = &solid[y * w..(y + 1) * w];
        let mut last: Option<usize> = None;
        let mut next = row.iter().position(|s| *s);
        for x in 0..w {
            if row[x] {
                last = Some(x);
                next = row[x + 1..].iter().position(|s| *s).map(|p| p + x + 1);
            }
            let close = last.is_some_and(|l| x - l <= reach) || next.is_some_and(|n| n - x <= reach);
            across[y * w + x] = close;
        }
    }
    let mut out = vec![false; solid.len()];
    for x in 0..w {
        let mut last: Option<usize> = None;
        let mut next = (0..h).find(|y| across[y * w + x]);
        for y in 0..h {
            if across[y * w + x] {
                last = Some(y);
                next = (y + 1..h).find(|q| across[q * w + x]);
            }
            out[y * w + x] = last.is_some_and(|l| y - l <= reach) || next.is_some_and(|n| n - y <= reach);
        }
    }
    out
}

#[test]
fn scenery_covers_the_solid_subject_only_in_an_icon_core() {
    let (w, h) = (960usize, 600usize);
    let (mut seen, mut cores) = (0usize, 0usize);
    let mut failures = Vec::new();
    for scenery in [Scenery::Clouds, Scenery::Islands, Scenery::Auto] {
        let options = Options { scenery, ..Options::default() };
        let mut near_all = 0usize;
        for photo in photos() {
            let picture = small(&photo.image, 1200);
            let analysis = scooch_core::analyze(&picture);
            let mut near_photo = 0usize;
            for layout in ["mac", "scattered"] {
                let icons = layouts::layout(layout, &analysis, w as u32, h as u32);
                let scene = Scene { width: w as u32, height: h as u32, icons: icons.clone() };
                let mut moved = icons.clone();
                moved[3].x = (moved[3].x - 2.0 * moved[3].w).max(0.0);
                moved[3].y = (moved[3].y + moved[3].h).min(h as f32 - moved[3].h);
                let next = Scene { width: w as u32, height: h as u32, icons: moved.clone() };
                let (pa, pb) = (scooch_core::solve(&analysis, &scene, &options, None), scooch_core::solve(&analysis, &next, &options, None));
                let (ca, cb) = (scooch_core::solid_cells(&picture, &analysis, &pa, &scene, &options), scooch_core::solid_cells(&picture, &analysis, &pb, &next, &options));
                let (a, b) = (scooch_core::bundle(&picture, &analysis, &pa, &scene, &options), scooch_core::bundle(&picture, &analysis, &pb, &next, &options));
                let u = a.constants.unit as usize;
                let slide = travel(&a.xmap, &b.xmap).hypot(travel(&a.ymap, &b.ymap));
                for s in [0.0f32, 0.25, 0.5, 0.75] {
                    let reach = CORE_REACH * a.constants.unit + CORE_SLACK + if s > 0.0 { slide } else { 0.0 };
                    let core = |k: usize| {
                        let (px, py) = ((k % w) as f32 + 0.5, (k / w) as f32 + 0.5);
                        icons.iter().chain(moved.iter().filter(|_| s > 0.0)).any(|r| on_screen_distance(px, py, r) <= reach)
                    };
                    let columns: Vec<f64> = a.xmap.iter().zip(&b.xmap).map(|(p, q)| p + (q - p) * s as f64).collect();
                    let rows: Vec<f64> = a.ymap.iter().zip(&b.ymap).map(|(p, q)| p + (q - p) * s as f64).collect();
                    let from_a = solid_seen(&a, &ca, &columns, &rows);
                    let from_b = if s > 0.0 { solid_seen(&b, &cb, &columns, &rows) } else { vec![false; w * h] };
                    let solid: Vec<bool> = from_a.iter().zip(&from_b).map(|(p, q)| *p || *q).collect();
                    let layer = if s == 0.0 { scooch_core::render_layers(&picture, &analysis, &pa, &scene, &options).scenery } else { scooch_core::frame_layers(&a, &b, s).scenery };
                    let around = reach_of(&solid, w, h, u);
                    let (mut on, mut count, mut near, mut held) = (0usize, 0usize, 0usize, 0usize);
                    for (k, p) in layer.pixels().enumerate() {
                        let drawn = p.0[3] > 0;
                        if solid[k] {
                            count += 1;
                            if drawn && core(k) {
                                held += 1;
                            } else {
                                on += drawn as usize;
                            }
                        } else if drawn && around[k] {
                            near += 1;
                        }
                    }
                    println!("{} {layout} {scenery:?} at {s}: {on} of {count} solid subject pixels under scenery outside every icon core, {held} inside one, {near} scenery pixels within 1u", photo.name);
                    if on > 0 {
                        failures.push(format!("{} {layout} {scenery:?} at {s}: {on} of {count} solid subject pixels under scenery outside every icon core", photo.name));
                    }
                    seen += count;
                    cores += held;
                    near_photo += near;
                }
            }
            near_all += near_photo;
            println!("{} {scenery:?}: {near_photo} scenery pixels within 1u of the solid subject", photo.name);
        }
        println!("{scenery:?}: {near_all} scenery pixels within 1u of the solid subject");
        assert!(near_all >= 100_000, "{scenery:?}: only {near_all} scenery pixels sit within 1u of the solid subject");
    }
    println!("{seen} solid subject pixels checked, {cores} of them under scenery inside an icon core");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(seen > 0, "no solid subject pixels were checked");
    assert!(cores > 0, "no icon core put scenery on the solid subject, so the core rule was not checked");
}
