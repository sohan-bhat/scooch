#[path = "../tests/support/layouts.rs"]
mod layouts;

use image::{imageops, GrayImage, Rgb, RgbImage};
use scooch_core::{Analysis, Options, Placement, Rect, Scene, Scenery, Session};
use std::path::{Path, PathBuf};
use std::time::Instant;

const SCREEN: (u32, u32) = (2880, 1800);
const LAYOUTS: [&str; 4] = ["mac", "windows", "scattered", "cluster"];
const TOP: f32 = 0.5;
const TILE: (u32, u32) = (480, 300);
const ZOOM_STEP: f64 = 0.05;
const PANS: usize = 33;
const RUNS: usize = 20;

fn options() -> Options {
    Options { scenery: Scenery::Auto, ..Options::default() }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> T {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).expect("json")
}

fn at(table: &[f32], t: f64) -> f64 {
    let f = t.clamp(0.0, 1.0) * (table.len() - 1) as f64;
    let k = (f as usize).min(table.len() - 2);
    table[k] as f64 + (table[k + 1] as f64 - table[k] as f64) * (f - k as f64)
}

fn back(table: &[f32], x: f64) -> f64 {
    let last = table.len() - 1;
    let rising = table[last] > table[0];
    let value = |k: usize| if rising { table[k] as f64 } else { table[last - k] as f64 };
    let k = (0..last).find(|k| x <= value(k + 1)).unwrap_or(last - 1);
    let (a, b) = (value(k), value(k + 1));
    let t = (k as f64 + (x - a) / (b - a).max(1e-12)) / last as f64;
    if rising {
        t
    } else {
        1.0 - t
    }
}

fn moved(old: &Placement, new: &Placement) -> f64 {
    let (w, h) = (SCREEN.0 as f64, SCREEN.1 as f64);
    let n = 33;
    let mut sum = 0.0;
    for i in 0..n {
        for j in 0..n {
            let (u, v) = (i as f64 / (n - 1) as f64, j as f64 / (n - 1) as f64);
            let (u0, v0) = (back(&old.fx, at(&new.fx, u)), back(&old.fy, at(&new.fy, v)));
            sum += (((u - u0) * w).powi(2) + ((v - v0) * h).powi(2)).sqrt();
        }
    }
    sum / (n * n) as f64
}

struct Reference {
    width: usize,
    height: usize,
    saliency: Vec<f32>,
}

impl Reference {
    fn of(analysis: &Analysis) -> Self {
        let saliency = if analysis.flat { vec![0.0; analysis.saliency.len()] } else { analysis.saliency.clone() };
        Self { width: analysis.width as usize, height: analysis.height as usize, saliency }
    }

    fn save(&self, path: &Path) {
        let mut bytes = Vec::with_capacity(8 + 4 * self.saliency.len());
        bytes.extend_from_slice(&(self.width as u32).to_le_bytes());
        bytes.extend_from_slice(&(self.height as u32).to_le_bytes());
        for v in &self.saliency {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, bytes).expect("reference");
    }

    fn load(path: &Path) -> Self {
        let bytes = std::fs::read(path).expect("reference");
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let saliency = bytes[8..].chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        Self { width: word(0) as usize, height: word(4) as usize, saliency }
    }

    fn on_top(&self, scene: &Scene, placement: &Placement) -> f64 {
        let (w, h) = (scene.width as f32, scene.height as f32);
        let (mut top, mut all) = (0usize, 0usize);
        for r in &scene.icons {
            let (x0, y0, x1, y1) = (r.x.max(0.0), r.y.max(0.0), (r.x + r.w).min(w), (r.y + r.h).min(h));
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            for a in 0..16 {
                for b in 0..16 {
                    let px = x0 + (x1 - x0) * (a as f32 + 0.5) / 16.0;
                    let py = y0 + (y1 - y0) * (b as f32 + 0.5) / 16.0;
                    let (sx, sy) = (at(&placement.fx, (px / w) as f64), at(&placement.fy, (py / h) as f64));
                    let cx = ((sx * self.width as f64) as usize).min(self.width - 1);
                    let cy = ((sy * self.height as f64) as usize).min(self.height - 1);
                    top += (self.saliency[cy * self.width + cx] >= TOP) as usize;
                    all += 1;
                }
            }
        }
        if all > 0 {
            top as f64 / all as f64
        } else {
            0.0
        }
    }
}

fn cover(analysis: &Analysis, zoom: f64) -> (f64, f64) {
    let image = analysis.source_width as f64 / analysis.source_height as f64;
    let screen = SCREEN.0 as f64 / SCREEN.1 as f64;
    if image >= screen {
        ((screen / image / zoom).min(1.0), 1.0 / zoom)
    } else {
        (1.0 / zoom, (image / screen / zoom).min(1.0))
    }
}

fn pans(slack: f64) -> Vec<f64> {
    if slack > 1e-9 {
        (0..PANS).map(|i| slack * i as f64 / (PANS - 1) as f64).collect()
    } else {
        vec![0.0]
    }
}

fn straight(zoom: f64, x0: f64, y0: f64, cw: f64, ch: f64) -> Placement {
    let line = |a: f64, span: f64| (0..scooch_core::TABLE).map(|k| (a + span * k as f64 / (scooch_core::TABLE - 1) as f64) as f32).collect();
    Placement { fx: line(x0, cw), fy: line(y0, ch), zoom: zoom as f32, mirrored: false, crop: [x0 as f32, y0 as f32, cw as f32, ch as f32], shift: [0.0, 0.0] }
}

fn outline(picture: &mut RgbImage, icons: &[Rect]) {
    let (w, h) = (picture.width() as i64, picture.height() as i64);
    for r in icons {
        let (x0, y0, x1, y1) = (r.x as i64, r.y as i64, (r.x + r.w) as i64, (r.y + r.h) as i64);
        for y in (y0 - 6)..(y1 + 6) {
            for x in (x0 - 6)..(x1 + 6) {
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let d = (x0 - x).max(x - x1 + 1).max(y0 - y).max(y - y1 + 1);
                let inner = (x - x0).min(x1 - 1 - x).min(y - y0).min(y1 - 1 - y);
                let line = d.max(-inner);
                if (-3..=0).contains(&line) {
                    picture.put_pixel(x as u32, y as u32, Rgb([255, 214, 0]));
                } else if (1..=6).contains(&line) || (-7..=-4).contains(&line) {
                    picture.put_pixel(x as u32, y as u32, Rgb([0, 0, 0]));
                }
            }
        }
    }
}

fn shot(photo: &RgbImage, analysis: &Analysis, placement: &Placement, scene: &Scene, options: &Options) -> RgbImage {
    let mut picture = scooch_core::render_with(photo, analysis, placement, scene, options);
    outline(&mut picture, &scene.icons);
    picture
}

fn map(values: &[f32], analysis: &Analysis) -> RgbImage {
    let gray = GrayImage::from_fn(analysis.width, analysis.height, |x, y| image::Luma([(values[(y * analysis.width + x) as usize].clamp(0.0, 1.0) * 255.0).round() as u8]));
    let big = imageops::resize(&gray, analysis.width * 4, analysis.height * 4, imageops::FilterType::Nearest);
    RgbImage::from_fn(big.width(), big.height(), |x, y| {
        let v = big.get_pixel(x, y).0[0];
        Rgb([v, v, v])
    })
}

fn describe(p: &Placement) -> String {
    format!("zoom {:.2} crop [{:.4} {:.4} {:.4} {:.4}] shift [{:+.3} {:+.3}]", p.zoom, p.crop[0], p.crop[1], p.crop[2], p.crop[3], p.shift[0], p.shift[1])
}

fn land(args: &[String]) {
    let (picture, scene_path, out) = (Path::new(&args[0]), Path::new(&args[1]), PathBuf::from(&args[2]));
    let on_screen: Option<Placement> = args.get(3).map(|p| read_json(Path::new(p)));
    std::fs::create_dir_all(&out).expect("out");
    let photo = scooch_core::open(picture).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let scene: Scene = read_json(scene_path);
    let options = match std::env::var("MOVES_SCENERY").as_deref() {
        Ok("auto") => options(),
        Ok("off") => Options { scenery: Scenery::Off, ..options() },
        _ => Session::new().options(&photo, &analysis, &scene, &options()),
    };
    let options = Options { mirror: std::env::var_os("MOVES_MIRROR").is_some(), ..options };
    let reference = Reference::of(&analysis);
    let solid = reference.saliency.iter().filter(|s| **s >= TOP).count();
    let mean = |v: &[f32]| v.iter().map(|x| *x as f64).sum::<f64>() / v.len() as f64;
    println!(
        "picture {} {}x{} grid {}x{} flat {} scenery {:?} saliency mean {:.3} cells at or over {TOP} {:.3} busy mean {:.3} subject [{:.3} {:.3} {:.3} {:.3}]",
        picture.display(),
        analysis.source_width,
        analysis.source_height,
        analysis.width,
        analysis.height,
        analysis.flat,
        options.scenery,
        mean(&reference.saliency),
        solid as f64 / reference.saliency.len() as f64,
        mean(&analysis.busy),
        analysis.subject.x,
        analysis.subject.y,
        analysis.subject.w,
        analysis.subject.h
    );
    let home = scooch_core::home(&analysis, &scene);
    let fresh = scooch_core::solve(&analysis, &scene, &options, None);
    let cost = |p: &Placement| scooch_core::placement_cost(&analysis, &scene, &options, p);
    let line = |label: &str, p: &Placement, from: &Placement| {
        let parts = scooch_core::placement_parts(&analysis, &scene, &options, p);
        println!(
            "{label:22} cost {:.4} = busy {:.3} zoom {:.3} off {:.3} hidden {:.3} cover {:.3} cropped {:.3} cut {:.3} | hidden share {:.4} on top {:.3} move {:5.1} px {}",
            cost(p),
            parts[0],
            parts[1],
            parts[2],
            parts[3],
            parts[4],
            parts[5],
            parts[6],
            scooch_core::hidden_share(&analysis, &scene, p),
            reference.on_top(&scene, p),
            moved(from, p),
            describe(p)
        );
    };
    line("home", &home, &home);
    let chosen = match &on_screen {
        Some(screen) => {
            line("on screen", screen, &home);
            let kept = scooch_core::solve(&analysis, &scene, &options, Some(screen));
            line("solve with previous", &kept, screen);
            kept
        }
        None => fresh.clone(),
    };
    line("solve fresh", &fresh, &home);
    let zooms = ((options.max_zoom as f64 - 1.0) / ZOOM_STEP + 1e-6).floor() as usize + 1;
    let mut best_far: Option<Placement> = None;
    for zi in 0..zooms {
        let z = 1.0 + ZOOM_STEP * zi as f64;
        let (cw, ch) = cover(&analysis, z);
        let mut best: Option<(f64, Placement)> = None;
        let mut least: Option<(f64, Placement)> = None;
        for x0 in pans(1.0 - cw) {
            for y0 in pans(1.0 - ch) {
                let p = straight(z, x0, y0, cw, ch);
                let c = cost(&p);
                let hid = scooch_core::hidden_share(&analysis, &scene, &p) as f64;
                if best.as_ref().is_none_or(|b| c < b.0) {
                    best = Some((c, p.clone()));
                }
                if least.as_ref().is_none_or(|b| hid < b.0) {
                    least = Some((hid, p));
                }
            }
        }
        let (slack_x, slack_y) = ((1.0 - cw) * SCREEN.0 as f64 / cw, (1.0 - ch) * SCREEN.1 as f64 / ch);
        println!("zoom {z:.2} pan room {slack_x:5.0} x {slack_y:5.0} px");
        if let Some((_, p)) = &best {
            line("  least cost pan", p, &home);
        }
        if let Some((_, p)) = &least {
            line("  least hidden pan", p, &home);
        }
        if zi + 1 == zooms {
            best_far = best.map(|b| b.1);
        }
    }
    let total: f64 = reference.saliency.iter().map(|s| *s as f64).sum::<f64>().max(1e-9);
    let area: f64 = scene.icons.iter().map(|r| (r.w * r.h) as f64).sum::<f64>() / (SCREEN.0 * SCREEN.1) as f64 * (analysis.width * analysis.height) as f64;
    let weight: Vec<f32> = reference.saliency.iter().zip(&analysis.busy).map(|(s, b)| (4.0 * *s as f64 / total + 0.35 * *b as f64 / area.max(1.0)) as f32).collect();
    let top = weight.iter().copied().fold(0.0f32, f32::max).max(1e-9);
    println!("weight per cell: hidden 4 x s / {total:.1}, busy 0.35 x b / {area:.1} icon cells, largest {top:.5}");
    map(&reference.saliency, &analysis).save(out.join("saliency.png")).expect("save");
    map(&analysis.busy, &analysis).save(out.join("busy.png")).expect("save");
    map(&weight.iter().map(|w| w / top).collect::<Vec<f32>>(), &analysis).save(out.join("weight.png")).expect("save");
    let half = |p: &RgbImage| imageops::resize(p, SCREEN.0 / 2, SCREEN.1 / 2, imageops::FilterType::Triangle);
    half(&shot(&photo, &analysis, &home, &scene, &options)).save(out.join("home.png")).expect("save");
    half(&shot(&photo, &analysis, &chosen, &scene, &options)).save(out.join("chosen.png")).expect("save");
    if let Some(p) = best_far {
        half(&shot(&photo, &analysis, &p, &scene, &options)).save(out.join("best-at-most-zoom.png")).expect("save");
    }
    std::fs::write(out.join("chosen.json"), serde_json::to_string(&chosen).expect("json")).expect("save");
}

fn shift_one(scene: &Scene, k: usize) -> Scene {
    let mut icons = scene.icons.clone();
    let r = &mut icons[k];
    r.x = if r.x + 2.0 * r.w < scene.width as f32 { r.x + r.w } else { r.x - r.w };
    Scene { icons, ..scene.clone() }
}

fn time(args: &[String]) {
    let picture = Path::new(&args[0]);
    let photo = scooch_core::open(picture).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let scene = match args[1].as_str() {
        name if LAYOUTS.contains(&name) => Scene { width: SCREEN.0, height: SCREEN.1, icons: layouts::layout(name, &analysis, SCREEN.0, SCREEN.1) },
        path => read_json(Path::new(path)),
    };
    let options = Session::new().solving(&photo, &analysis, &scene, &options());
    let previous = match args.get(2) {
        Some(path) => read_json(Path::new(path)),
        None => scooch_core::solve(&analysis, &scene, &options, None),
    };
    let next = shift_one(&scene, scene.icons.len() / 2);
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(scooch_core::solve(&analysis, &next, &options, Some(&previous)));
            started.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let placed = scooch_core::solve(&analysis, &next, &options, Some(&previous));
    println!("{} {} icons {} | median {:.1} ms min {:.1} ms max {:.1} ms | {}", picture.file_stem().unwrap().to_string_lossy(), args[1].rsplit('/').next().unwrap_or(""), scene.icons.len(), times[RUNS / 2], times[0], times[RUNS - 1], describe(&placed));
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
    let (label, out, reference_dir) = (args[0].as_str(), PathBuf::from(&args[1]), PathBuf::from(&args[2]));
    let split = args.iter().position(|a| a == "--").expect("-- before the picture folders");
    let owners: Vec<PathBuf> = args[3..split].iter().map(PathBuf::from).collect();
    std::fs::create_dir_all(&out).expect("out");
    std::fs::create_dir_all(&reference_dir).expect("reference");
    let mut rows = Vec::new();
    for (group, path) in pictures(&args[split + 1..]) {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let photo = scooch_core::open(&path).expect("picture");
        let analysis = scooch_core::analyze(&photo);
        let saved = reference_dir.join(format!("{group}-{name}.saliency"));
        let cluster_file = reference_dir.join(format!("{group}-{name}.cluster.json"));
        let reference = if label == "main" {
            let made = Reference::of(&analysis);
            made.save(&saved);
            std::fs::write(&cluster_file, serde_json::to_string(&layouts::cluster(&analysis, SCREEN.0, SCREEN.1)).expect("json")).expect("save");
            made
        } else {
            Reference::load(&saved)
        };
        let tiles = out.join("tiles").join(&group).join(&name);
        std::fs::create_dir_all(&tiles).expect("tiles");
        let mut scenes: Vec<(String, Scene)> = LAYOUTS
            .iter()
            .map(|l| {
                let icons = if *l == "cluster" { read_json(&cluster_file) } else { layouts::layout(l, &analysis, SCREEN.0, SCREEN.1) };
                (l.to_string(), Scene { width: SCREEN.0, height: SCREEN.1, icons })
            })
            .collect();
        scenes.extend(owners.iter().map(|p| (p.file_stem().unwrap().to_string_lossy().to_string(), read_json::<Scene>(p))));
        let mut session = Session::new();
        for (layout, scene) in scenes {
            let options = session.options(&photo, &analysis, &scene, &options());
            let home = scooch_core::home(&analysis, &scene);
            let started = Instant::now();
            let placement = scooch_core::solve(&analysis, &scene, &session.solving(&photo, &analysis, &scene, &options), None);
            let spent = started.elapsed().as_secs_f64() * 1000.0;
            let (before, after) = (reference.on_top(&scene, &home), reference.on_top(&scene, &placement));
            let shift = moved(&home, &placement);
            let hidden = scooch_core::hidden_share(&analysis, &scene, &placement);
            println!("{label:6} {group:7} {name:22} {layout:15} top {before:.3} -> {after:.3} move {shift:6.1} px hidden {hidden:.4} {} scenery {:?} {spent:.0} ms", describe(&placement), options.scenery);
            if std::env::var_os("MOVES_FAST").is_none() {
                let tile = imageops::resize(&shot(&photo, &analysis, &placement, &scene, &options), TILE.0, TILE.1, imageops::FilterType::Triangle);
                tile.save(tiles.join(format!("{layout}.png"))).expect("tile");
            }
            rows.push(serde_json::json!({
                "group": group, "picture": name, "layout": layout, "top_home": before, "top": after, "move": shift,
                "zoom": placement.zoom, "crop": placement.crop, "shift": placement.shift, "hidden": hidden, "ms": spent,
                "scenery": format!("{:?}", options.scenery), "flat": analysis.flat, "source": [analysis.source_width, analysis.source_height],
            }));
        }
    }
    std::fs::write(out.join("results.json"), serde_json::to_string_pretty(&rows).expect("json")).expect("save");
}

fn maps(args: &[String]) {
    let out = PathBuf::from(&args[0]);
    std::fs::create_dir_all(&out).expect("out");
    for path in &args[1..] {
        let photo = scooch_core::open(Path::new(path)).expect("picture");
        let analysis = scooch_core::analyze(&photo);
        let name = Path::new(path).file_stem().unwrap().to_string_lossy().to_string();
        Reference { width: analysis.width as usize, height: analysis.height as usize, saliency: analysis.busy.clone() }.save(&out.join(format!("{name}.busy")));
        Reference::of(&analysis).save(&out.join(format!("{name}.saliency")));
        imageops::resize(&photo, analysis.width, analysis.height, imageops::FilterType::Triangle).save(out.join(format!("{name}.small.png"))).expect("save");
        let small = imageops::resize(&photo, analysis.width * 4, analysis.height * 4, imageops::FilterType::Triangle);
        let top: Vec<f32> = Reference::of(&analysis).saliency.iter().map(|s| if *s >= TOP { 1.0 } else { 0.0 }).collect();
        let tiles = [small, map(&Reference::of(&analysis).saliency, &analysis), map(&top, &analysis), map(&analysis.busy, &analysis)];
        let (w, h) = (tiles[0].width(), tiles[0].height());
        let mut sheet = RgbImage::from_pixel(2 * w + 10, 2 * h + 10, Rgb([30, 30, 30]));
        for (i, t) in tiles.iter().enumerate() {
            imageops::replace(&mut sheet, t, ((i % 2) as u32 * (w + 10)) as i64, ((i / 2) as u32 * (h + 10)) as i64);
        }
        imageops::resize(&sheet, sheet.width() / 2, sheet.height() / 2, imageops::FilterType::Triangle).save(out.join(format!("{name}.png"))).expect("save");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("maps") => maps(&args[1..]),
        Some("land") => land(&args[1..]),
        Some("time") => time(&args[1..]),
        Some("sweep") => sweep(&args[1..]),
        _ => eprintln!("moves land <picture> <scene.json> <out> [placement.json] | time <picture> <layout or scene.json> [placement.json] | sweep <label> <out> <reference> [scene.json ...] -- <picture folders>"),
    }
}
