//! Makes the slide plates of one picture and prints the seconds of each step.
//!
//! plates LIBRARY MODELS PICTURE OUT [THREADS]
//!
//! LIBRARY is the ONNX Runtime library file, MODELS the folder with model_quantized.onnx and migan_pipeline_v2.onnx, PICTURE a picture that covers the screen and OUT the file for the encoded plates.

use scooch_core::slide;
use scooch_plates::{Runner, THREADS};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

fn run(args: &[String]) -> Result<(), String> {
    let (library, models, picture, out) = match args {
        [library, models, picture, out] | [library, models, picture, out, _] => {
            (library, models, picture, out)
        }
        _ => return Err("plates LIBRARY MODELS PICTURE OUT [THREADS]".into()),
    };
    let threads = match args.get(4) {
        Some(text) => text
            .parse::<usize>()
            .map_err(|_| format!("THREADS is a number from 1 to {THREADS}, not {text}"))?,
        None => THREADS,
    };
    let models = Path::new(models);
    let runner = Runner::open(
        Path::new(library),
        &models.join("model_quantized.onnx"),
        &models.join("migan_pipeline_v2.onnx"),
    )
    .map_err(|e| e.to_string())?
    .with_threads(threads);
    let source = scooch_core::open(Path::new(picture))
        .map_err(|e| format!("the picture at {picture} did not open, {e}"))?;
    let (plates, timing) = runner.make(&source).map_err(|e| e.to_string())?;
    let clock = Instant::now();
    let bytes = slide::encode(&plates);
    let encode = clock.elapsed().as_secs_f32();
    let part = format!("{out}.part");
    std::fs::write(&part, &bytes)
        .and_then(|()| std::fs::rename(&part, out))
        .map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("the plates did not reach {out}, {e}")
        })?;
    println!(
        "picture {} by {}, {} cuts, depth {:.2} s, plan {:.2} s, heal {:.2} s for {} squares, finish {:.2} s, encode {:.2} s, {} bytes",
        plates.width,
        plates.height,
        plates.cuts.len(),
        timing.depth,
        timing.plan,
        timing.heal,
        timing.squares,
        timing.finish,
        encode,
        bytes.len()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(text) => {
            eprintln!("{text}");
            ExitCode::FAILURE
        }
    }
}
