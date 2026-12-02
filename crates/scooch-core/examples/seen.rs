#[path = "../tests/support/desk.rs"]
mod desk;
#[path = "../tests/support/layouts.rs"]
mod layouts;

use image::{imageops, Rgb, RgbImage};
use scooch_core::{Analysis, Options, Rect, Scene, Scenery, Session};
use std::path::{Path, PathBuf};

const SCREEN: (u32, u32) = (2880, 1800);
const LAYOUTS: [&str; 4] = ["mac", "windows", "scattered", "cluster"];
const TILE: (u32, u32) = (720, 450);
const RING: f32 = 0.5;
const CORE: f32 = 0.25;
const MOSTLY: f64 = 0.5;
const APART: f32 = 0.10;
const SHARE: f64 = 0.60;
const CONTRAST: f64 = 2.0;
const UNIT_FLOOR: f32 = 16.0;
const PAINT: usize = 16;
const LOOK: usize = 4;
const SALIENT: f32 = 0.35;
const COLOURED: f64 = 0.04;
const REACH_MOST: f64 = 1.6;
const TURN_MOST: f64 = 20.0;
const TINT_LEAST: f64 = 0.5;

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).expect("json")
}

fn linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn oklab(p: &[u8]) -> [f32; 3] {
    let (r, g, b) = (linear(p[0]), linear(p[1]), linear(p[2]));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s]
}

fn lightness(p: &[u8]) -> f32 {
    oklab(p)[0]
}

fn luminance(p: &[u8]) -> f32 {
    0.2126 * linear(p[0]) + 0.7152 * linear(p[1]) + 0.0722 * linear(p[2])
}

fn unit(scene: &Scene) -> f32 {
    let mut heights: Vec<f32> = scene.icons.iter().filter(|r| r.w > 0.0 && r.h > 0.0).map(|r| r.h).collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(UNIT_FLOOR).max(UNIT_FLOOR)
}

fn at(table: &[f32], t: f32) -> f32 {
    let f = t.clamp(0.0, 1.0) * (table.len() - 1) as f32;
    let k = (f as usize).min(table.len() - 2);
    table[k] + (table[k + 1] - table[k]) * (f - k as f32)
}

fn away(r: &Rect, x: f32, y: f32) -> f32 {
    let (dx, dy) = ((r.x - x).max(x - r.x - r.w).max(0.0), (r.y - y).max(y - r.y - r.h).max(0.0));
    (dx * dx + dy * dy).sqrt()
}

struct Seen {
    kind: &'static str,
    solid: f64,
    salient: f64,
    ring: f64,
    core: f64,
    contrast: f64,
    ground: f64,
    hue: f64,
    tint: f64,
    reach: f64,
}

impl Seen {
    fn cored(&self) -> bool {
        self.solid > MOSTLY
    }

    fn share(&self) -> f64 {
        if self.cored() {
            self.core
        } else {
            self.ring
        }
    }
}

const LONE: f32 = 1.8;
const RAYS: usize = 32;
const TRIM: i64 = 5;

fn reach_of(r: &Rect, cover: &scooch_core::RgbaImage, (solid, pw, ph): (&[bool], u32, u32), scene: &Scene, u: f32) -> f64 {
    let lone = scene.icons.iter().filter(|o| !std::ptr::eq(*o, r)).all(|o| {
        let (dx, dy) = ((o.x - r.x - r.w).max(r.x - o.x - o.w).max(0.0), (o.y - r.y - r.h).max(r.y - o.y - o.h).max(0.0));
        dx.hypot(dy) > LONE * u
    });
    if !lone || solid.is_empty() {
        return f64::NAN;
    }
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let near_solid = |x: f32, y: f32| {
        let (i, j) = ((x / PAINT as f32) as i64, (y / PAINT as f32) as i64);
        (j - TRIM..=j + TRIM).any(|b| (i - TRIM..=i + TRIM).any(|a| a >= 0 && b >= 0 && a < pw as i64 && b < ph as i64 && solid[(b * pw as i64 + a) as usize]))
    };
    let (mut farthest, mut nearest) = (0.0f32, f32::INFINITY);
    for k in 0..RAYS {
        let t = std::f32::consts::TAU * k as f32 / RAYS as f32;
        let (dx, dy) = (t.cos(), t.sin());
        let edge = (if dx.abs() > 1e-6 { r.w / 2.0 / dx.abs() } else { f32::INFINITY }).min(if dy.abs() > 1e-6 { r.h / 2.0 / dy.abs() } else { f32::INFINITY });
        let mut d = edge;
        let (mut trimmed, mut x, mut y) = (false, cx + dx * d, cy + dy * d);
        loop {
            if x < 0.0 || y < 0.0 || x >= scene.width as f32 || y >= scene.height as f32 {
                trimmed = true;
                break;
            }
            if cover.get_pixel(x as u32, y as u32).0[3] < 128 {
                break;
            }
            d += 2.0;
            (x, y) = (cx + dx * d, cy + dy * d);
        }
        trimmed |= near_solid(x, y);
        if std::env::var_os("SEEN_RAYS").is_some() {
            println!("icon at {:.0},{:.0} ray {k} reach {:.0} trimmed {trimmed}", r.x, r.y, d - edge);
        }
        farthest = farthest.max(d - edge);
        if !trimmed {
            nearest = nearest.min(d - edge);
        }
    }
    if nearest.is_finite() && nearest > 0.0 { (farthest / nearest) as f64 } else { f64::NAN }
}

struct Shot {
    still: RgbImage,
    icons: Vec<Seen>,
    solid: (Vec<bool>, u32, u32),
    cover: image::GrayImage,
}

fn shot(photo: &RgbImage, analysis: &Analysis, scene: &Scene, session: &mut Session) -> Shot {
    let auto = Options { scenery: Scenery::Auto, ..Options::default() };
    let options = session.options(photo, analysis, scene, &auto);
    let placement = session.solve(photo, analysis, scene, &auto, None);
    let plain = scooch_core::render_with(photo, analysis, &placement, scene, &Options { scenery: Scenery::Off, ..options });
    let layers = scooch_core::render_layers(photo, analysis, &placement, scene, &options);
    let mut still = layers.picture.clone();
    scooch_core::composite(&mut still, &layers.scenery);
    let bundle = scooch_core::bundle(photo, analysis, &placement, scene, &options);
    let (regions, _, _) = scooch_core::regions(photo, analysis, &placement, scene, &options);
    let (solid, pw, ph) = scooch_core::solid_cells(photo, analysis, &placement, scene, &Options { scenery: Scenery::Clouds, ..options });
    let (w, h) = (scene.width, scene.height);
    let u = unit(scene);
    let reach = RING * u;
    let gw = bundle.grid_width as usize;
    let (aw, ah) = (analysis.width as usize, analysis.height as usize);
    let salient = |x: u32, y: u32| {
        let (fx, fy) = (at(&placement.fx, (x as f32 + 0.5) / w as f32), at(&placement.fy, (y as f32 + 0.5) / h as f32));
        !analysis.flat && analysis.saliency[((fy * ah as f32) as usize).min(ah - 1) * aw + ((fx * aw as f32) as usize).min(aw - 1)] >= SALIENT
    };
    let icons = scene
        .icons
        .iter()
        .map(|r| {
            let (x0, y0) = ((r.x - reach).floor().max(0.0) as u32, (r.y - reach).floor().max(0.0) as u32);
            let (x1, y1) = (((r.x + r.w + reach).ceil().max(0.0) as u32).min(w), ((r.y + r.h + reach).ceil().max(0.0) as u32).min(h));
            let (mut differ, mut all, mut hard, mut held) = (0usize, 0usize, 0usize, 0usize);
            let (mut under, mut over, mut tinted) = ([0.0f64; 2], [0.0f64; 2], 0usize);
            let (mut inner, mut within) = (0usize, 0usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = away(r, x as f32 + 0.5, y as f32 + 0.5);
                    if d > reach {
                        continue;
                    }
                    let apart = (lightness(&still.get_pixel(x, y).0) - lightness(&plain.get_pixel(x, y).0)).abs() >= APART;
                    let cell = (y as usize / LOOK) * gw + x as usize / LOOK;
                    if d > 0.0 && layers.scenery.get_pixel(x, y).0[3] >= 128 && regions.get(cell).is_some_and(|c| c[3] >= 128) && bundle.look.get(cell * 4).is_some_and(|k| *k >= 128) {
                        let (g, b) = (oklab(&plain.get_pixel(x, y).0), oklab(&still.get_pixel(x, y).0));
                        under = [under[0] + g[1] as f64, under[1] + g[2] as f64];
                        over = [over[0] + b[1] as f64, over[1] + b[2] as f64];
                        tinted += 1;
                    }
                    if d <= CORE * u {
                        within += 1;
                        inner += apart as usize;
                    }
                    if d > 0.0 {
                        all += 1;
                        differ += apart as usize;
                        hard += solid.get((y as usize / PAINT) * pw as usize + x as usize / PAINT).copied().unwrap_or(false) as usize;
                        held += salient(x, y) as usize;
                    }
                }
            }
            let share = |part: usize, whole: usize| if whole > 0 { part as f64 / whole as f64 } else { 1.0 };
            let (lx0, lx1) = (r.x.max(0.0) as u32, ((r.x + r.w).max(0.0) as u32).min(w));
            let (ly0, ly1) = ((r.y + r.h * 2.0 / 3.0).max(0.0) as u32, ((r.y + r.h).max(0.0) as u32).min(h));
            let (mut sum, mut count) = (0.0f64, 0usize);
            for y in ly0..ly1 {
                for x in lx0..lx1 {
                    sum += luminance(&still.get_pixel(x, y).0) as f64;
                    count += 1;
                }
            }
            let (cx, cy) = ((r.x + r.w / 2.0).clamp(0.0, w as f32 - 1.0) as u32, (r.y + r.h * 5.0 / 6.0).clamp(0.0, h as f32 - 1.0) as u32);
            let cell = (cy as usize / LOOK) * gw + cx as usize / LOOK;
            let kind = if layers.scenery.get_pixel(cx, cy).0[3] == 0 {
                "none"
            } else if bundle.look.get(cell * 4).is_none_or(|k| *k < 128) {
                "sand"
            } else if regions.get(cell).is_some_and(|c| c[3] >= 128) {
                "mist"
            } else {
                "cloud"
            };
            let (ground, hue, tint) = if tinted > 0 {
                let (g, b) = (under.map(|v| v / tinted as f64), over.map(|v| v / tinted as f64));
                let (gc, bc) = (g[0].hypot(g[1]), b[0].hypot(b[1]));
                let turn = (g[1].atan2(g[0]) - b[1].atan2(b[0])).to_degrees().rem_euclid(360.0);
                (gc, turn.min(360.0 - turn), bc / gc.max(1e-9))
            } else {
                (0.0, 0.0, 1.0)
            };
            let reach_ratio = reach_of(r, &layers.scenery, (&solid, pw, ph), scene, u);
            Seen { kind, solid: share(hard, all), salient: share(held, all), ring: share(differ, all), core: share(inner, within), contrast: if count > 0 { 1.05 / (sum / count as f64 + 0.05) } else { f64::INFINITY }, ground, hue, tint, reach: reach_ratio }
        })
        .collect();
    let cover = image::GrayImage::from_fn(w, h, |x, y| image::Luma([layers.scenery.get_pixel(x, y).0[3]]));
    Shot { still, icons, solid: (solid, pw, ph), cover }
}

fn pictures(dirs: &[String]) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for dir in dirs {
        let group = Path::new(dir).file_name().unwrap().to_string_lossy().to_string();
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir).expect("dir").filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "jpg" || x == "jpeg" || x == "png")).collect();
        files.sort();
        out.extend(files.into_iter().map(|f| (group.clone(), f)));
    }
    out
}

fn sweep(args: &[String]) {
    let out = PathBuf::from(&args[0]);
    let split = args.iter().position(|a| a == "--").expect("-- before the picture folders");
    let owners: Vec<PathBuf> = args[1..split].iter().map(PathBuf::from).collect();
    let built = std::env::var_os("SEEN_LAYOUTS").is_none_or(|v| v != "owner");
    std::fs::create_dir_all(&out).expect("out");
    let mut rows = Vec::new();
    let mut table = String::from("| group | picture | layout | icons | measured on the core | cloud | sand | mist | none | least share | under 60% | of those beside the subject | least contrast on mist | least contrast | worst reach ratio | worst hue turn | least chroma share |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for (group, path) in pictures(&args[split + 1..]) {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let photo = scooch_core::open(&path).expect("picture");
        let analysis = scooch_core::analyze(&photo);
        let tiles = out.join("tiles").join(&group).join(&name);
        std::fs::create_dir_all(&tiles).expect("tiles");
        let mut scenes: Vec<(String, Scene)> = Vec::new();
        if built {
            scenes.extend(LAYOUTS.iter().map(|l| (l.to_string(), Scene { width: SCREEN.0, height: SCREEN.1, icons: layouts::layout(l, &analysis, SCREEN.0, SCREEN.1) })));
        }
        scenes.extend(owners.iter().map(|p| (p.file_stem().unwrap().to_string_lossy().to_string(), read_json::<Scene>(p))));
        let mut session = Session::new();
        for (layout, scene) in scenes {
            let made = shot(&photo, &analysis, &scene, &mut session);
            let count = |kind: &str| made.icons.iter().filter(|s| s.kind == kind).count();
            let least = |values: Vec<f64>| values.into_iter().fold(f64::INFINITY, f64::min);
            let share = least(made.icons.iter().map(Seen::share).collect());
            let under = made.icons.iter().filter(|s| s.share() < SHARE).count();
            let beside = made.icons.iter().filter(|s| s.share() < SHARE && s.salient > MOSTLY).count();
            let mist = least(made.icons.iter().filter(|s| s.kind == "mist").map(|s| s.contrast).collect());
            let any = least(made.icons.iter().map(|s| s.contrast).collect());
            let ratio = made.icons.iter().map(|s| s.reach).filter(|v| v.is_finite()).fold(f64::NAN, f64::max);
            let coloured: Vec<&Seen> = made.icons.iter().filter(|s| s.kind == "mist" && s.ground > COLOURED).collect();
            let turn = coloured.iter().map(|s| s.hue).fold(f64::NAN, f64::max);
            let tint = coloured.iter().map(|s| s.tint).fold(f64::NAN, f64::min);
            let show = |v: f64, digits: usize| if v.is_finite() { format!("{v:.digits$}") } else { "none".to_string() };
            let line = format!(
                "| {group} | {name} | {layout} | {} | {} | {} | {} | {} | {} | {} | {under} | {beside} | {} | {} | {} | {} | {} |",
                made.icons.len(),
                made.icons.iter().filter(|s| s.cored()).count(),
                count("cloud"),
                count("sand"),
                count("mist"),
                count("none"),
                show(share, 2),
                show(mist, 2),
                show(any, 2),
                show(ratio, 2),
                show(turn, 0),
                show(tint, 2)
            );
            println!("{line}{}", if under > beside || mist < CONTRAST || ratio > REACH_MOST || turn > TURN_MOST || tint < TINT_LEAST { " <- short" } else { "" });
            table.push_str(&line);
            table.push('\n');
            let mut drawn = made.still.clone();
            desk::draw_icons(&mut drawn, &scene.icons);
            if std::env::var_os("SEEN_FULL").is_some_and(|v| v.to_string_lossy() == name) {
                std::fs::write(tiles.join(format!("{layout}-full.jpg")), scooch_core::encode_jpeg(&drawn, 90).expect("jpeg")).expect("full");
            }
            let tile = imageops::resize(&drawn, TILE.0, TILE.1, imageops::FilterType::Triangle);
            std::fs::write(tiles.join(format!("{layout}.jpg")), scooch_core::encode_jpeg(&tile, 90).expect("jpeg")).expect("tile");
            rows.push(serde_json::json!({
                "group": group, "picture": name, "layout": layout,
                "icons": made.icons.iter().map(|s| serde_json::json!({"kind": s.kind, "solid": s.solid, "salient": s.salient, "ring": s.ring, "core": s.core, "contrast": if s.contrast.is_finite() { s.contrast } else { -1.0 }, "ground": s.ground, "hue": s.hue, "tint": s.tint, "reach": if s.reach.is_finite() { s.reach } else { -1.0 }})).collect::<Vec<_>>(),
            }));
        }
    }
    std::fs::write(out.join("results.json"), serde_json::to_string_pretty(&rows).expect("json")).expect("save");
    std::fs::write(out.join("table.md"), table).expect("save");
}

fn sheets(args: &[String]) {
    let (before, after, out) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    std::fs::create_dir_all(&out).expect("out");
    let folders = |root: &Path| -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(root).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()).collect()).unwrap_or_default();
        found.sort();
        found
    };
    for group in folders(&after.join("tiles")) {
        for picture in folders(&group) {
            let (g, name) = (group.file_name().unwrap().to_string_lossy().to_string(), picture.file_name().unwrap().to_string_lossy().to_string());
            let mut layouts: Vec<PathBuf> = std::fs::read_dir(&picture).expect("tiles").filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "jpg") && !p.to_string_lossy().ends_with("-full.jpg")).collect();
            layouts.sort();
            let mut tiles = Vec::new();
            for tile in &layouts {
                let old = before.join("tiles").join(&g).join(&name).join(tile.file_name().unwrap());
                tiles.push(image::open(&old).map(|i| i.to_rgb8()).unwrap_or_else(|_| RgbImage::from_pixel(TILE.0, TILE.1, Rgb([60, 60, 60]))));
                tiles.push(image::open(tile).expect("tile").to_rgb8());
            }
            let sheet = desk::grid(&tiles, 2, 10);
            let bytes = scooch_core::encode_jpeg(&sheet, 88).expect("jpeg");
            std::fs::write(out.join(format!("{g}-{name}.jpg")), bytes).expect("save");
        }
    }
}

fn pick(args: &[String]) {
    let (before, after, out) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    let mut tiles = Vec::new();
    for wanted in &args[3..] {
        let (group, rest) = wanted.split_once('/').expect("group/picture:layout");
        let (name, layout) = rest.split_once(':').expect("group/picture:layout");
        for root in [&before, &after] {
            let tile = root.join(group).join("tiles").join(group).join(name).join(format!("{layout}.jpg"));
            tiles.push(image::open(&tile).map(|i| i.to_rgb8()).unwrap_or_else(|_| RgbImage::from_pixel(TILE.0, TILE.1, Rgb([60, 60, 60]))));
        }
    }
    std::fs::write(&out, scooch_core::encode_jpeg(&desk::grid(&tiles, 2, 10), 88).expect("jpeg")).expect("save");
}

fn glide(args: &[String]) {
    let (picture, out) = (Path::new(&args[0]), Path::new(&args[3]));
    let photo = scooch_core::open(picture).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let auto = Options { scenery: Scenery::Auto, ..Options::default() };
    let mut session = Session::new();
    let (first, last): (Scene, Scene) = (read_json(Path::new(&args[1])), read_json(Path::new(&args[2])));
    let mut state = |scene: &Scene| {
        let placement = session.solve(&photo, &analysis, scene, &auto, None);
        scooch_core::bundle(&photo, &analysis, &placement, scene, &session.options(&photo, &analysis, scene, &auto))
    };
    let (a, b) = (state(&first), state(&last));
    let tiles: Vec<RgbImage> = [0.0f32, 0.25, 0.5, 0.75, 1.0]
        .iter()
        .map(|s| {
            let mut frame = scooch_core::frame(&a, &b, *s);
            desk::draw_icons(&mut frame, if *s < 0.5 { &first.icons } else { &last.icons });
            imageops::resize(&frame, TILE.0, TILE.1, imageops::FilterType::Triangle)
        })
        .collect();
    std::fs::write(out, scooch_core::encode_jpeg(&desk::grid(&tiles, 1, 10), 88).expect("jpeg")).expect("save");
}

fn desk_picture(args: &[String]) {
    let (picture, scene_path, out) = (Path::new(&args[0]), Path::new(&args[1]), Path::new(&args[2]));
    let photo = scooch_core::open(picture).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let scene: Scene = read_json(scene_path);
    let made = shot(&photo, &analysis, &scene, &mut Session::new());
    for (k, s) in made.icons.iter().enumerate() {
        println!("icon {k}: {} ring {:.2} of it solid {:.2} salient {:.2} core {:.2} contrast {:.2} reach ratio {:.2} ground chroma {:.3} hue turn {:.0} chroma share {:.2}", s.kind, s.ring, s.solid, s.salient, s.core, s.contrast, s.reach, s.ground, s.hue, s.tint);
    }
    if let Some(path) = std::env::var_os("SEEN_COVER") {
        made.cover.save(path).expect("cover");
    }
    let mut drawn = made.still;
    if std::env::var_os("SEEN_SOLID").is_some() {
        let (solid, pw, _) = &made.solid;
        for (x, y, p) in drawn.enumerate_pixels_mut() {
            if solid.get((y as usize / PAINT) * *pw as usize + x as usize / PAINT).copied().unwrap_or(false) {
                p.0 = [(p.0[0] as u16 / 2 + 127) as u8, p.0[1] / 2, p.0[2] / 2];
            }
        }
    }
    desk::draw_icons(&mut drawn, &scene.icons);
    std::fs::write(out, scooch_core::encode_jpeg(&drawn, 92).expect("jpeg")).expect("save");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("sweep") => sweep(&args[1..]),
        Some("sheets") => sheets(&args[1..]),
        Some("desk") => desk_picture(&args[1..]),
        Some("pick") => pick(&args[1..]),
        Some("glide") => glide(&args[1..]),
        _ => eprintln!("seen sweep <out> [scene.json ...] -- <picture folders> | sheets <before> <after> <out> | desk <picture> <scene.json> <out.jpg> | pick <before> <after> <out.jpg> <group/picture:layout ...> | glide <picture> <from.json> <to.json> <out.jpg>"),
    }
}
