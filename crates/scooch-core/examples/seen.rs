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
const APART: f32 = 0.10;
const SHARE: f64 = 0.60;
const CONTRAST: f64 = 2.0;
const UNIT_FLOOR: f32 = 16.0;
const PAINT: usize = 16;
const LOOK: usize = 4;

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

fn lightness(p: &[u8]) -> f32 {
    let (r, g, b) = (linear(p[0]), linear(p[1]), linear(p[2]));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s
}

fn luminance(p: &[u8]) -> f32 {
    0.2126 * linear(p[0]) + 0.7152 * linear(p[1]) + 0.0722 * linear(p[2])
}

fn unit(scene: &Scene) -> f32 {
    let mut heights: Vec<f32> = scene.icons.iter().filter(|r| r.w > 0.0 && r.h > 0.0).map(|r| r.h).collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(UNIT_FLOOR).max(UNIT_FLOOR)
}

fn away(r: &Rect, x: f32, y: f32) -> f32 {
    let (dx, dy) = ((r.x - x).max(x - r.x - r.w).max(0.0), (r.y - y).max(y - r.y - r.h).max(0.0));
    (dx * dx + dy * dy).sqrt()
}

struct Seen {
    kind: &'static str,
    on_subject: bool,
    ring: f64,
    contrast: f64,
}

struct Shot {
    still: RgbImage,
    icons: Vec<Seen>,
    solid: (Vec<bool>, u32, u32),
}

fn shot(photo: &RgbImage, analysis: &Analysis, scene: &Scene, session: &mut Session) -> Shot {
    let auto = Options { scenery: Scenery::Auto, ..Options::default() };
    let options = session.options(photo, analysis, scene, &auto);
    let placement = scooch_core::solve(analysis, scene, &options, None);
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
    let icons = scene
        .icons
        .iter()
        .map(|r| {
            let (x0, y0) = ((r.x - reach).floor().max(0.0) as u32, (r.y - reach).floor().max(0.0) as u32);
            let (x1, y1) = (((r.x + r.w + reach).ceil().max(0.0) as u32).min(w), ((r.y + r.h + reach).ceil().max(0.0) as u32).min(h));
            let span = |lo: f32, hi: f32, n: u32| (((lo - reach) / PAINT as f32).floor().max(0.0) as usize, (((hi + reach) / PAINT as f32).ceil().max(0.0) as usize).min(n as usize));
            let ((i0, i1), (j0, j1)) = (span(r.x, r.x + r.w, pw), span(r.y, r.y + r.h, ph));
            let on_subject = (j0..j1).any(|j| (i0..i1).any(|i| solid[j * pw as usize + i]));
            let (mut differ, mut all) = (0usize, 0usize);
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = away(r, x as f32 + 0.5, y as f32 + 0.5);
                    if d <= 0.0 || d > reach {
                        continue;
                    }
                    all += 1;
                    differ += ((lightness(&still.get_pixel(x, y).0) - lightness(&plain.get_pixel(x, y).0)).abs() >= APART) as usize;
                }
            }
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
            } else if regions.get(cell).is_some_and(|c| c[2] >= 128) {
                "mist"
            } else if bundle.look.get(cell * 4).is_some_and(|k| *k >= 128) {
                "cloud"
            } else {
                "sand"
            };
            Seen { kind, on_subject, ring: if all > 0 { differ as f64 / all as f64 } else { 1.0 }, contrast: if count > 0 { 1.05 / (sum / count as f64 + 0.05) } else { f64::INFINITY } }
        })
        .collect();
    Shot { still, icons, solid: (solid, pw, ph) }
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
    let mut table = String::from("| group | picture | layout | icons | on subject | cloud | sand | mist | none | least ring | under 60% | least contrast on mist | least contrast |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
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
            let off: Vec<&Seen> = made.icons.iter().filter(|s| !s.on_subject).collect();
            let count = |kind: &str| off.iter().filter(|s| s.kind == kind).count();
            let least = |values: Vec<f64>| values.into_iter().fold(f64::INFINITY, f64::min);
            let ring = least(off.iter().map(|s| s.ring).collect());
            let under = off.iter().filter(|s| s.ring < SHARE).count();
            let mist = least(off.iter().filter(|s| s.kind == "mist").map(|s| s.contrast).collect());
            let any = least(off.iter().map(|s| s.contrast).collect());
            let show = |v: f64, digits: usize| if v.is_finite() { format!("{v:.digits$}") } else { "none".to_string() };
            let line = format!(
                "| {group} | {name} | {layout} | {} | {} | {} | {} | {} | {} | {} | {under} | {} | {} |",
                made.icons.len(),
                made.icons.len() - off.len(),
                count("cloud"),
                count("sand"),
                count("mist"),
                count("none"),
                show(ring, 2),
                show(mist, 2),
                show(any, 2)
            );
            println!("{line}{}", if under > 0 || mist < CONTRAST { " <- short" } else { "" });
            table.push_str(&line);
            table.push('\n');
            let mut drawn = made.still.clone();
            desk::draw_icons(&mut drawn, &scene.icons);
            imageops::resize(&drawn, TILE.0, TILE.1, imageops::FilterType::Triangle).save(tiles.join(format!("{layout}.png"))).expect("tile");
            rows.push(serde_json::json!({
                "group": group, "picture": name, "layout": layout,
                "icons": made.icons.iter().map(|s| serde_json::json!({"kind": s.kind, "on_subject": s.on_subject, "ring": s.ring, "contrast": if s.contrast.is_finite() { s.contrast } else { -1.0 }})).collect::<Vec<_>>(),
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
            let mut layouts: Vec<PathBuf> = std::fs::read_dir(&picture).expect("tiles").filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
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

fn desk_picture(args: &[String]) {
    let (picture, scene_path, out) = (Path::new(&args[0]), Path::new(&args[1]), Path::new(&args[2]));
    let photo = scooch_core::open(picture).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let scene: Scene = read_json(scene_path);
    let made = shot(&photo, &analysis, &scene, &mut Session::new());
    for (k, s) in made.icons.iter().enumerate() {
        println!("icon {k}: {} on subject {} ring {:.2} contrast {:.2}", s.kind, s.on_subject, s.ring, s.contrast);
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
        _ => eprintln!("seen sweep <out> [scene.json ...] -- <picture folders> | sheets <before> <after> <out> | desk <picture> <scene.json> <out.jpg>"),
    }
}
