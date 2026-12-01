#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let worker = std::thread::spawn(move || {
        let result = inside::check();
        flag.store(true, Ordering::SeqCst);
        result
    });
    while !done.load(Ordering::SeqCst) {
        inside::spin(0.05);
    }
    match worker.join() {
        Ok(Ok(said)) => println!("the glide parks inside this process and ends on a quit, {said}"),
        Ok(Err(error)) => panic!("{error:#}"),
        Err(_) => panic!("the check thread panicked"),
    }
}

#[cfg(target_os = "macos")]
mod inside {
    use anyhow::{bail, Result};
    use scooch::live::{Command, Helper, Reply};
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, after: u8) -> i32;
    }

    pub fn spin(seconds: f64) {
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, 0) };
    }

    pub fn check() -> Result<String> {
        let started = Instant::now();
        let mut helper = Helper::inner(None)?;
        helper.expect(Duration::from_secs(10), |reply| match reply {
            Reply::Hello { pid, .. } if *pid == std::process::id() => Some(Ok(())),
            Reply::Hello { pid, .. } => Some(Err(anyhow::anyhow!("the hello came from process {pid}"))),
            _ => None,
        })?;
        let hello = started.elapsed();
        let park = helper.ask_park()?;
        let ready = helper.ready_for(park, Duration::from_secs(60))?;
        let parked = started.elapsed();
        if helper.exited() || !helper.inside() {
            bail!("the glide is not held inside this process");
        }
        helper.send(&Command::Quit)?;
        helper.hang_up();
        let ending = Instant::now();
        while !helper.exited() {
            if ending.elapsed() > Duration::from_secs(10) {
                bail!("the glide inside this process did not end within 10 s of the quit");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(format!("hello after {} ms, parked on {} of kind {} after {} ms, ended {} ms after the quit", hello.as_millis(), ready.adapter, ready.kind, parked.as_millis(), ending.elapsed().as_millis()))
    }
}
