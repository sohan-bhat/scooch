#[path = "../tests/support/desk.rs"]
mod desk;
#[path = "../tests/support/layouts.rs"]
mod layouts;

use scooch_core::{Options, Rect, Scene, Scenery};
use std::path::PathBuf;

const SCREEN: (u32, u32) = (1280, 800);
const FRAMES: usize = 9;

fn icon(x: f32, y: f32) -> Rect {
    Rect { x, y, w: 76.0, h: 94.0 }
}

fn pair(name: &str) -> (&'static str, Vec<Rect>, Vec<Rect>) {
    match name {
        "cross" => {
            let fixed = vec![icon(980.0, 120.0), icon(1060.0, 120.0), icon(150.0, 600.0)];
            let mut a = fixed.clone();
            a.push(icon(260.0, 330.0));
            let mut b = fixed;
            b.push(icon(700.0, 360.0));
            ("lone-canoe", a, b)
        }
        "split" => {
            let a = vec![icon(300.0, 380.0), icon(380.0, 380.0), icon(460.0, 380.0), icon(1100.0, 640.0)];
            let mut b = a.clone();
            b[2] = icon(700.0, 420.0);
            ("lone-canoe", a, b)
        }
        _ => {
            let column: Vec<Rect> = (0..6).map(|k| icon(1194.0, 20.0 + 100.0 * k as f32)).collect();
            let mut a = column.clone();
            a.push(icon(760.0, 160.0));
            let mut b = column;
            b.push(icon(1104.0, 120.0));
            ("balloon-sky", a, b)
        }
    }
}

fn read_scene(path: &str) -> Scene {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"))).expect("scene json")
}

fn sized(scene: &Scene, width: u32, height: u32) -> Scene {
    let (kx, ky) = (width as f32 / scene.width as f32, height as f32 / scene.height as f32);
    let k = layouts::scale(width, height) / layouts::scale(scene.width, scene.height);
    let icons = scene.icons.iter().map(|r| Rect { x: (r.x + r.w / 2.0) * kx - r.w * k / 2.0, y: (r.y + r.h / 2.0) * ky - r.h * k / 2.0, w: r.w * k, h: r.h * k }).collect();
    Scene { width, height, icons }
}

fn depths(b: &scooch_core::Bundle, area: [u32; 4]) -> String {
    let w = b.grid_width as usize;
    let mut cells: Vec<f32> = Vec::new();
    for y in area[1] as usize / 4..(area[3] as usize / 4).min(b.grid_height as usize) {
        for x in area[0] as usize / 4..(area[2] as usize / 4).min(w) {
            if b.field[y * w + x] < 0.0 {
                cells.push(-b.field[y * w + x]);
            }
        }
    }
    cells.sort_by(f32::total_cmp);
    let at = |q: f32| cells.get(((cells.len() as f32 - 1.0) * q) as usize).copied().unwrap_or(0.0);
    format!("{} cells inside, depth at 10 25 50 75 90 100 percent {:.2} {:.2} {:.2} {:.2} {:.2} {:.2}", cells.len(), at(0.1), at(0.25), at(0.5), at(0.75), at(0.9), at(1.0))
}

const STEPS: [f32; 9] = [0.05, 0.1, 0.25, 0.4, 0.5, 0.6, 0.75, 0.9, 0.95];

fn even(args: &[String]) {
    let photo = scooch_core::open(std::path::Path::new(&args[0])).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let (first, second) = (read_scene(&args[1]), read_scene(&args[2]));
    let out = PathBuf::from(&args[3]);
    let size: Vec<u32> = args[4..].iter().take(2).filter_map(|v| v.parse().ok()).collect();
    let (w, h) = if size.len() == 2 { (size[0], size[1]) } else { (first.width, first.height) };
    let (first, second) = (sized(&first, w, h), sized(&second, w, h));
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let mut session = scooch_core::Session::new();
    let mut state = |scene: &Scene, previous: Option<&scooch_core::Placement>| {
        let placement = session.solve(&photo, &analysis, scene, &options, previous);
        let drawn = session.options(&photo, &analysis, scene, &options);
        (scooch_core::bundle(&photo, &analysis, &placement, scene, &drawn), placement)
    };
    let moved: Vec<usize> = (0..second.icons.len().min(first.icons.len())).filter(|k| first.icons[*k] != second.icons[*k]).collect();
    let k = moved.first().copied().unwrap_or(0);
    let (from, to) = (first.icons[k], second.icons[k]);
    let u = to.h;
    let (a, pa) = state(&first, None);
    let (b, _) = state(&second, Some(&pa));
    let mut without = second.clone();
    without.icons.remove(k);
    let (none, _) = state(&without, Some(&pa));
    let clear = |x: f32, y: f32| x >= 1.5 * u && y >= 1.5 * u && x + to.w + 1.5 * u <= w as f32 && y + to.h + 1.5 * u <= h as f32;
    let apart = |x: f32, y: f32| second.icons.iter().map(|r| (r.x - x).abs().max((r.y - y).abs())).fold(f32::MAX, f32::min);
    let spots: Vec<(f32, f32)> = (0..24).flat_map(|i| (0..16).map(move |j| (i as f32, j as f32))).map(|(i, j)| (w as f32 * (i + 0.5) / 24.0, h as f32 * (j + 0.5) / 16.0)).filter(|(x, y)| clear(*x, *y)).collect();
    let lone = spots.iter().copied().max_by(|p, q| apart(p.0, p.1).total_cmp(&apart(q.0, q.1))).unwrap_or((to.x, to.y));
    let place = |x: f32, y: f32| {
        let mut scene = second.clone();
        (scene.icons[k].x, scene.icons[k].y) = (x, y);
        scene
    };
    let (far_scene, short_scene) = (place(lone.0, lone.1), place(to.x + if clear(to.x + 0.5 * u, to.y) { 0.5 * u } else { -0.5 * u }, to.y));
    println!("far spot [{:.0} {:.0}] is {:.1} units from the nearest icon", lone.0, lone.1, apart(lone.0, lone.1) / u);
    let (far, _) = state(&far_scene, Some(&pa));
    let (short, _) = state(&short_scene, Some(&pa));
    println!("{w}x{h} unit {u} icon {k} from [{:.0} {:.0}] to [{:.0} {:.0}] compatible {}", from.x, from.y, to.x, to.y, scooch_core::compatible(&a, &b));
    let reach = 1.6 * u;
    let here = desk::near(&to, reach, w, h);
    println!("new bank: {}", depths(&b, here));
    let line = |label: &str, a: &scooch_core::Bundle, b: &scooch_core::Bundle, areas: &[[u32; 4]]| {
        for area in areas {
            let banks = scooch_core::banks(a, b, *area, &STEPS);
            if banks.came > 0 {
                println!("{label:28} new bank {:7} px, share there at {STEPS:?}: {:.3?}", banks.came, banks.there);
            }
            if banks.went > 0 {
                println!("{label:28} old bank {:7} px, share left  at {STEPS:?}: {:.3?}", banks.went, banks.left);
            }
        }
    };
    line("new icon", &none, &b, &[here]);
    line("deleted icon", &b, &none, &[here]);
    line("far drag, old then new", &b, &far, &[here, desk::near(&far_scene.icons[k], reach, w, h)]);
    line("short drag, old then new", &b, &short, &[here, desk::near(&short_scene.icons[k], reach, w, h)]);
    line("the given drag, old then new", &a, &b, &[desk::near(&from, reach, w, h), here]);
    let strip = |name: &str, a: &scooch_core::Bundle, b: &scooch_core::Bundle, icons: &[Rect], (from, to): (&Rect, &Rect)| {
        let (x0, y0) = ((from.x.min(to.x) - 1.3 * u).max(0.0) as u32, (from.y.min(to.y) - 1.3 * u).max(0.0) as u32);
        let (x1, y1) = (((from.x + from.w).max(to.x + to.w) + 1.3 * u).min(w as f32) as u32, ((from.y + from.h).max(to.y + to.h) + 1.3 * u).min(h as f32) as u32);
        let tiles: Vec<image::RgbImage> = (0..FRAMES)
            .map(|n| {
                let mut picture = scooch_core::frame(a, b, n as f32 / (FRAMES - 1) as f32);
                desk::draw_icons(&mut picture, icons);
                desk::fit(&image::imageops::crop_imm(&picture, x0, y0, x1 - x0, y1 - y0).to_image(), 480, 480)
            })
            .collect();
        let path = if name.is_empty() { out.clone() } else { out.with_file_name(format!("{}-{name}.jpg", out.file_stem().unwrap_or_default().to_string_lossy())) };
        desk::grid(&tiles, FRAMES, 6).save(&path).expect("save strip");
        println!("strip {} crop [{x0} {y0} {x1} {y1}]", path.display());
    };
    strip("", &a, &b, &second.icons, (&from, &to));
    if std::env::var_os("STRIPS_ALL").is_some() {
        strip("new", &none, &b, &second.icons, (&to, &to));
        strip("gone", &b, &none, &without.icons, (&to, &to));
        strip("short", &b, &short, &short_scene.icons, (&to, &short_scene.icons[k]));
        strip("far-old", &b, &far, &far_scene.icons, (&to, &to));
        strip("far-new", &b, &far, &far_scene.icons, (&far_scene.icons[k], &far_scene.icons[k]));
    }
}

fn timed(args: &[String]) {
    let photo = scooch_core::open(std::path::Path::new(&args[0])).expect("picture");
    let analysis = scooch_core::analyze(&photo);
    let (first, second) = (read_scene(&args[1]), read_scene(&args[2]));
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    for (w, h) in [(2880u32, 1800u32), (1920, 1080), (1024, 768)] {
        let scenes = [sized(&first, w, h), sized(&second, w, h)];
        let mut session = scooch_core::Session::new();
        let placement = session.solve(&photo, &analysis, &scenes[0], &options, None);
        let started = std::time::Instant::now();
        let mut hash = scooch_core::fingerprint(w, h, session.still(&photo, &analysis, &placement, &scenes[0], &options).1.as_raw());
        let cold = started.elapsed().as_secs_f64() * 1000.0;
        let (mut tables, mut stills) = (Vec::new(), Vec::new());
        for round in 1..=16 {
            let scene = &scenes[round % 2];
            let started = std::time::Instant::now();
            let bundle = session.tables_shared(&photo, &analysis, &placement, scene, &options);
            tables.push(started.elapsed().as_secs_f64() * 1000.0);
            let started = std::time::Instant::now();
            let still = session.still_shared(&photo, &analysis, &placement, scene, &options).1;
            stills.push(started.elapsed().as_secs_f64() * 1000.0);
            hash ^= scooch_core::fingerprint(w, h, still.as_raw()).rotate_left(round as u32);
            std::hint::black_box(bundle);
        }
        tables.sort_by(f64::total_cmp);
        stills.sort_by(f64::total_cmp);
        println!("{w}x{h}: first still {cold:.1} ms, 16 moves, tables median {:.1} ms most {:.1} ms, still after the tables median {:.1} ms most {:.1} ms, stills print {hash:016x}", tables[8], tables[15], stills[8], stills[15]);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "even") {
        return even(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "time") {
        return timed(&args[1..]);
    }
    let out = PathBuf::from(args.first().cloned().unwrap_or_else(|| "bundle".into()));
    std::fs::create_dir_all(&out).expect("out folder");
    let (w, h) = SCREEN;
    let options = Options { scenery: Scenery::Auto, ..Options::default() };
    let mut tiles = Vec::new();
    for name in ["cross", "split", "join"] {
        let (photo_name, first, second) = pair(name);
        let path = layouts::photos().into_iter().find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == photo_name)).expect("photo");
        let photo = scooch_core::open(&path).expect("open");
        let analysis = scooch_core::analyze(&photo);
        let (sa, sb) = (Scene { width: w, height: h, icons: first }, Scene { width: w, height: h, icons: second.clone() });
        let mut session = scooch_core::Session::new();
        let (oa, ob) = (session.options(&photo, &analysis, &sa, &options), session.options(&photo, &analysis, &sb, &options));
        let pa = scooch_core::solve(&analysis, &sa, &oa, None);
        let pb = scooch_core::solve(&analysis, &sb, &ob, Some(&pa));
        let (a, b) = (scooch_core::bundle(&photo, &analysis, &pa, &sa, &oa), scooch_core::bundle(&photo, &analysis, &pb, &sb, &ob));
        println!("{name}: {photo_name} compatible {} moved picture {}", scooch_core::compatible(&a, &b), pa != pb);
        for k in 0..FRAMES {
            let s = k as f32 / (FRAMES - 1) as f32;
            let mut picture = scooch_core::frame(&a, &b, s);
            desk::draw_icons(&mut picture, &second);
            tiles.push(desk::fit(&picture, 640, 400));
        }
    }
    desk::grid(&tiles, FRAMES, 8).save(out.join("strips.png")).expect("save strips");
}
