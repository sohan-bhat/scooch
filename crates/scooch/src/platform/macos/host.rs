use super::{layer, picture, sys};
use crate::live::helper::{self, Build, Commit, Platform, Waker};
use crate::live::{Hints, Reveal};
use crate::platform::Screen;
use anyhow::Result;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use scooch_core::RgbImage;
use scooch_live::Target;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PERIOD: Duration = Duration::from_micros(16_667);
const SETTLE_IN: Duration = Duration::from_millis(34);
const COMPOSITIONS: u32 = 2;

pub struct Host {
    marker: MainThreadMarker,
    busy: Option<super::Busy>,
    app: bool,
    reveal: Reveal,
    revealed: Vec<(&'static str, u64)>,
    inner: bool,
}

impl Platform for Host {
    type Layer = layer::Layer;
    type Making = layer::Making;

    fn composition(&self, _hints: &Hints) -> Result<bool> {
        Ok(false)
    }

    fn make(&mut self, screen: &Screen, _hints: &Hints, making: Option<layer::Making>) -> Result<Build<layer::Making, layer::Layer>> {
        let making = match making {
            Some(making) => making,
            None if !self.app => {
                self.begin();
                return Ok(Build::Partly(layer::Making::Start, "app"));
            }
            None => layer::Making::Start,
        };
        layer::step(self.marker, screen, making)
    }

    fn present(&mut self, layer: &layer::Layer) -> Result<()> {
        objc2::rc::autoreleasepool(|_| {
            if self.reveal == Reveal::Transaction {
                layer.transact(true);
            }
            layer.order()
        });
        Ok(())
    }

    fn visible(&mut self, layer: &layer::Layer, waited: Duration) -> Result<bool> {
        objc2::rc::autoreleasepool(|_| layer.waited(waited))
    }

    fn begin(&mut self) {
        if !self.app {
            objc2::rc::autoreleasepool(|_| {
                NSApplication::sharedApplication(self.marker).setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            });
            self.app = true;
        }
    }

    fn target(&self, layer: &layer::Layer) -> Target {
        Target::Layer(layer.surface())
    }

    fn pixels(&self, layer: &layer::Layer) -> (u32, u32) {
        layer.pixels
    }

    fn period(&self, layer: &layer::Layer) -> Duration {
        layer::period(layer.display).unwrap_or(PERIOD)
    }

    fn refresh(&self) -> Duration {
        layer::period(layer::main_display()).unwrap_or(PERIOD)
    }

    fn show(&mut self, layer: &layer::Layer) -> Result<()> {
        let started = Instant::now();
        match self.reveal {
            Reveal::Transaction => {
                layer.transact(false);
                layer.reveal();
                self.revealed = vec![("unhide", started.elapsed().as_millis() as u64)];
            }
            Reveal::Spin => {
                layer::spin(SETTLE_IN.as_secs_f64());
                let spun = started.elapsed();
                layer.reveal();
                self.revealed = vec![("spin", spun.as_millis() as u64), ("unhide", started.elapsed().saturating_sub(spun).as_millis() as u64)];
            }
        }
        Ok(())
    }

    fn revealed(&mut self) -> Vec<(&'static str, u64)> {
        std::mem::take(&mut self.revealed)
    }

    fn hide(&mut self, layer: &layer::Layer) {
        objc2::rc::autoreleasepool(|_| layer.hide());
    }

    fn room(&mut self, screen: &Screen, layer: &layer::Layer) -> Result<bool> {
        objc2::rc::autoreleasepool(|_| layer::room(screen, layer))
    }

    fn screen_gpu(&self, layer: &layer::Layer) -> Option<String> {
        objc2::rc::autoreleasepool(|_| layer::display_gpu(layer.display))
    }

    fn ticks(&self, layer: &layer::Layer) -> Option<Box<dyn helper::Ticks>> {
        layer::Beats::new(layer.display).map(|ticks| Box::new(ticks) as Box<dyn helper::Ticks>)
    }

    fn committer(&self) -> Option<Commit> {
        (self.reveal == Reveal::Transaction).then(|| Box::new(layer::commit) as Commit)
    }

    fn close(&mut self, layer: layer::Layer) {
        layer.close();
    }

    fn abandon(&mut self, layer: layer::Layer) {
        layer.abandon();
    }

    fn wait(&mut self, timeout: Duration) {
        objc2::rc::autoreleasepool(|_| layer::wait(timeout));
    }

    fn waker(&self) -> Waker {
        if self.inner {
            Arc::new(post)
        } else {
            Arc::new(layer::nudge)
        }
    }

    fn composed() {
        std::thread::sleep(layer::period(layer::main_display()).unwrap_or(PERIOD) * COMPOSITIONS);
    }

    fn prepare(&mut self) {
        self.busy = Some(super::busy());
    }

    fn rest(&mut self) {
        self.busy = None;
        if self.inner {
            crate::cache::let_pictures_go(&crate::state::Store::open());
        }
    }

    fn decode(path: &Path) -> Result<RgbImage> {
        objc2::rc::autoreleasepool(|_| picture::decode(path))
    }

    fn picture(path: &Path) -> Result<Arc<RgbImage>> {
        if !INSIDE.load(Ordering::SeqCst) {
            return Self::decode(path).map(Arc::new);
        }
        match crate::cache::key(path) {
            Ok(key) => crate::cache::picture_once(&crate::state::Store::open(), key, || Self::decode(path)),
            Err(_) => Self::decode(path).map(Arc::new),
        }
    }

    fn frame<T>(work: impl FnOnce() -> T) -> T {
        layer::present(work)
    }
}

pub fn serve() -> ExitCode {
    let Some(marker) = MainThreadMarker::new() else {
        return helper::refuse("the helper has to run on the main thread");
    };
    helper::serve(Host { marker, busy: None, app: false, reveal: Reveal::chosen(), revealed: Vec::new(), inner: false })
}

const FAR: Duration = Duration::from_secs(1 << 19);
const LEEWAY: u64 = 1_000_000;

struct Hosted {
    served: helper::Served<Host>,
    ended: Arc<AtomicBool>,
}

thread_local! {
    static HOSTED: RefCell<Vec<Hosted>> = const { RefCell::new(Vec::new()) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
    static TURNING: Cell<bool> = const { Cell::new(false) };
    static AGAIN: Cell<bool> = const { Cell::new(false) };
}

static POSTED: AtomicBool = AtomicBool::new(false);
static INSIDE: AtomicBool = AtomicBool::new(false);

pub fn start(input: Box<dyn Read + Send>, out: helper::Out, (ended, gone): (Arc<AtomicBool>, Arc<AtomicBool>)) {
    let waiting = gone.clone();
    let job: Box<dyn FnOnce() + Send> = Box::new(move || {
        if gone.load(Ordering::SeqCst) {
            ended.store(true, Ordering::SeqCst);
            return;
        }
        host(input, out, ended);
    });
    let context = Box::into_raw(Box::new(job)) as usize;
    let Some(late) = helper::hello_lag() else { return post_job(context) };
    let delayed = std::thread::Builder::new().name("scooch-live-late".into()).spawn(move || {
        let begun = Instant::now();
        while begun.elapsed() < late && !waiting.load(Ordering::SeqCst) {
            std::thread::sleep(LATE_STEP);
        }
        post_job(context);
    });
    if delayed.is_err() {
        post_job(context);
    }
}

const LATE_STEP: Duration = Duration::from_millis(20);

fn post_job(context: usize) {
    unsafe { sys::dispatch_async_f(sys::main_queue(), context as *mut c_void, run_job) };
}

extern "C" fn run_job(context: *mut c_void) {
    let job = unsafe { Box::from_raw(context as *mut Box<dyn FnOnce() + Send>) };
    job();
}

fn host(input: Box<dyn Read + Send>, out: helper::Out, ended: Arc<AtomicBool>) {
    let Some(marker) = MainThreadMarker::new() else {
        ended.store(true, Ordering::SeqCst);
        return;
    };
    INSIDE.store(true, Ordering::SeqCst);
    let platform = Host { marker, busy: None, app: false, reveal: Reveal::chosen(), revealed: Vec::new(), inner: true };
    match objc2::rc::autoreleasepool(|_| helper::begin(platform, input, out)) {
        Some(served) => {
            HOSTED.with(|hosted| hosted.borrow_mut().push(Hosted { served, ended }));
            post();
        }
        None => ended.store(true, Ordering::SeqCst),
    }
}

fn post() {
    if !POSTED.swap(true, Ordering::SeqCst) {
        unsafe { sys::dispatch_async_f(sys::main_queue(), std::ptr::null_mut(), posted) };
    }
}

extern "C" fn posted(_context: *mut c_void) {
    POSTED.store(false, Ordering::SeqCst);
    step();
}

extern "C" fn timed(_context: *mut c_void) {
    step();
}

fn step() {
    if TURNING.get() {
        AGAIN.set(true);
        return;
    }
    TURNING.set(true);
    let mut done = Vec::new();
    loop {
        AGAIN.set(false);
        objc2::rc::autoreleasepool(|_| {
            layer::refresh();
            HOSTED.with(|hosted| {
                let mut hosted = hosted.borrow_mut();
                let mut index = 0;
                while index < hosted.len() {
                    if hosted[index].served.turn() {
                        index += 1;
                    } else {
                        done.push(hosted.remove(index));
                    }
                }
            });
        });
        if !AGAIN.get() {
            break;
        }
    }
    let pause = HOSTED.with(|hosted| hosted.borrow().iter().map(|hosted| hosted.served.pause()).min());
    arm(pause);
    TURNING.set(false);
    for Hosted { served, ended } in done {
        objc2::rc::autoreleasepool(|_| drop(served));
        ended.store(true, Ordering::SeqCst);
    }
}

fn arm(pause: Option<Duration>) {
    let mut timer = TIMER.get() as sys::Ref;
    if timer.is_null() {
        if pause.is_none() {
            return;
        }
        timer = unsafe { sys::dispatch_source_create(&sys::_dispatch_source_type_timer as *const c_void, 0, 0, sys::main_queue()) };
        if timer.is_null() {
            return;
        }
        unsafe {
            sys::dispatch_source_set_event_handler_f(timer, timed);
            sys::dispatch_source_set_timer(timer, sys::DISPATCH_TIME_FOREVER, sys::DISPATCH_TIME_FOREVER, LEEWAY);
            sys::dispatch_resume(timer);
        }
        TIMER.set(timer as usize);
    }
    let start = match pause {
        Some(pause) if pause < FAR => unsafe { sys::dispatch_time(sys::DISPATCH_TIME_NOW, pause.as_nanos().min(i64::MAX as u128) as i64) },
        _ => sys::DISPATCH_TIME_FOREVER,
    };
    unsafe { sys::dispatch_source_set_timer(timer, start, sys::DISPATCH_TIME_FOREVER, LEEWAY) };
}

