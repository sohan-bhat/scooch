use super::sys::{self, Ref, StreamContext};
use super::{DragHooks, Wake};
use anyhow::{bail, Context, Result};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDidChangeScreenParametersNotification, NSEvent, NSEventMask, NSEventType, NSRunningApplication, NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceApplicationKey, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidMountNotification, NSWorkspaceDidUnmountNotification, NSWorkspaceDidWakeNotification,
};
use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSNotificationName, NSString};
use std::ffi::{c_char, c_void, CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

type Shared = Arc<dyn Fn() + Send + Sync>;

pub static DROPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static DROPS: AtomicU64 = AtomicU64::new(0);
pub static FILES: AtomicU64 = AtomicU64::new(0);
static DROPPED_AT: Mutex<Option<Instant>> = Mutex::new(None);
pub static DRAG: OnceLock<DragHooks> = OnceLock::new();
static PRESSED: AtomicU64 = AtomicU64::new(0);

const KEY_DOWN: u32 = 10;
const KEYS_EVERY: Duration = Duration::from_secs(1);
const KEYS_QUIET: Duration = Duration::from_millis(200);
const KEYS_WINDOW: Duration = Duration::from_secs(5);

struct Keys {
    until: Mutex<Option<Instant>>,
    ready: Condvar,
}

static KEYS: OnceLock<Arc<Keys>> = OnceLock::new();

fn since(kind: u32) -> Duration {
    let seconds = unsafe { sys::CGEventSourceSecondsSinceLastEventType(super::COMBINED_SESSION, kind) };
    Duration::from_secs_f64(if seconds.is_finite() { seconds.clamp(0.0, 1e6) } else { 1e6 })
}

fn arm_keys(armed: bool) {
    if let Some(keys) = KEYS.get() {
        *keys.until.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = armed.then(|| Instant::now() + KEYS_WINDOW);
        keys.ready.notify_one();
    }
}

fn keys(wake: Shared) {
    let shared = Arc::new(Keys { until: Mutex::new(None), ready: Condvar::new() });
    if KEYS.set(shared.clone()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("scooch-keys".into()).spawn(move || loop {
        {
            let mut until = shared.until.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while until.is_none() {
                until = shared.ready.wait(until).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
        let mut last = Instant::now().checked_sub(since(KEY_DOWN));
        let mut pending = false;
        loop {
            std::thread::sleep(KEYS_EVERY);
            let key = since(KEY_DOWN);
            let at = Instant::now().checked_sub(key);
            if at.is_some_and(|at| last.is_none_or(|last| at > last + Duration::from_millis(20))) {
                last = at;
                if super::on_main(|_| finder_in_front()) {
                    pending = true;
                    let mut until = shared.until.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    if until.is_some() {
                        *until = Some(Instant::now() + KEYS_WINDOW);
                    }
                }
            }
            if pending && key >= KEYS_QUIET {
                pending = false;
                wake();
            }
            let mut until = shared.until.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if !pending && until.is_none_or(|until| Instant::now() >= until) {
                *until = None;
                break;
            }
        }
    });
}

pub fn last_drop() -> Option<Instant> {
    *DROPPED_AT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn drop_now() {
    *DROPPED_AT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
    DROPS.fetch_add(1, Ordering::SeqCst);
    DROPPED.store(true, Ordering::SeqCst);
}

const STREAM_LATENCY: f64 = 0.05;
const FINDER: &str = "com.apple.finder";
const LAYOUT: &str = ".DS_Store";
const INDEX: &str = "Library/Application Support/com.apple.wallpaper/Store/Index.plist";

struct Folder {
    wake: Shared,
    desktop: PathBuf,
}

struct File {
    wake: Shared,
    path: CString,
}

struct Armed {
    file: &'static File,
    source: Ref,
    fd: i32,
}

pub fn run(wake: Wake) -> Result<()> {
    let marker = MainThreadMarker::new().context("Scooch must watch from its main thread, so start it with scooch watch.")?;
    super::hurry();
    let home = super::real_home().context("Scooch could not find your home folder.")?;
    let wake: Shared = Arc::from(wake);
    let traced = crate::daemon::trace();
    let tag = |name: &'static str| -> Shared {
        let wake = wake.clone();
        if traced {
            Arc::new(move || {
                eprintln!("{} wake {name}", crate::daemon::stamp());
                wake()
            })
        } else {
            wake
        }
    };
    let application = NSApplication::sharedApplication(marker);
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    desktop_files(tag("desktop"), &home.join("Desktop"))?;
    keys(tag("keys"));
    mouse(tag("drag"));
    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    unsafe {
        for (name, kind) in workspace_notes() {
            observe(&workspace, name, tag(kind));
        }
        on_finder_launch(&workspace, tag("finder"));
        on_activate(&workspace);
        observe(&NSNotificationCenter::defaultCenter(), NSApplicationDidChangeScreenParametersNotification, tag("screens"));
    }
    wallpaper_file(tag("wallpaper"), &home.join(INDEX));
    application.run();
    Ok(())
}

fn workspace_notes() -> [(&'static NSNotificationName, &'static str); 5] {
    unsafe {
        [
            (NSWorkspaceActiveSpaceDidChangeNotification, "space"),
            (NSWorkspaceDidWakeNotification, "wake"),
            (NSWorkspaceDidMountNotification, "mount"),
            (NSWorkspaceDidUnmountNotification, "unmount"),
            (NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, "motion"),
        ]
    }
}

pub fn desktop_change(path: &Path, flags: u32, desktop: &Path) -> bool {
    (path.parent() == Some(desktop) && path.file_name().is_some_and(|name| name == LAYOUT)) || file_change(path, flags, desktop)
}

pub fn file_change(path: &Path, flags: u32, desktop: &Path) -> bool {
    path.parent() == Some(desktop) && path.file_name().is_some_and(|name| name.as_bytes().first() != Some(&b'.')) && flags & (sys::ITEM_CREATED | sys::ITEM_REMOVED | sys::ITEM_RENAMED) != 0
}

pub fn finder_launched(bundle: Option<&str>) -> bool {
    bundle == Some(FINDER)
}

fn desktop_files(wake: Shared, desktop: &Path) -> Result<()> {
    let desktop = desktop.canonicalize().unwrap_or_else(|_| desktop.to_path_buf());
    let watched = [NSString::from_str(&desktop.to_string_lossy())];
    let list = NSArray::from_retained_slice(&watched);
    let info = Box::into_raw(Box::new(Folder { wake, desktop }));
    let context = StreamContext { version: 0, info: info.cast(), retain: null(), release: null(), describe: null() };
    let flags = sys::STREAM_FILE_EVENTS | sys::STREAM_NO_DEFER | sys::STREAM_IGNORE_SELF;
    let stream = unsafe { sys::FSEventStreamCreate(null(), changed, &context, &*list as *const NSArray<NSString> as Ref, sys::STREAM_SINCE_NOW, STREAM_LATENCY, flags) };
    if stream.is_null() {
        bail!("macOS would not report Desktop changes, so restart Scooch with scooch.");
    }
    unsafe {
        sys::FSEventStreamSetDispatchQueue(stream, sys::main_queue());
        if sys::FSEventStreamStart(stream) == 0 {
            bail!("macOS would not start Desktop change reports, so restart Scooch with scooch.");
        }
    }
    Ok(())
}

extern "C" fn changed(_stream: Ref, info: *mut c_void, count: usize, paths: *const *const c_char, flags: *const u32, _ids: *const u64) {
    let folder = unsafe { &*(info as *const Folder) };
    let seen: Vec<(bool, bool)> = (0..count)
        .map(|index| {
            let (path, flags) = unsafe { (CStr::from_ptr(*paths.add(index)), *flags.add(index)) };
            let path = Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()));
            (desktop_change(path, flags, &folder.desktop), file_change(path, flags, &folder.desktop))
        })
        .collect();
    if seen.iter().any(|(_, file)| *file) {
        FILES.fetch_add(1, Ordering::SeqCst);
    }
    if seen.iter().any(|(hit, _)| *hit) {
        (folder.wake)();
    }
}

fn mouse(wake: Shared) {
    let traced = crate::daemon::trace();
    let on_mouse = RcBlock::new(move |event: NonNull<NSEvent>| {
        let kind = unsafe { event.as_ref() }.r#type();
        let press = PRESSED.fetch_add(1, Ordering::SeqCst) + 1;
        if kind == NSEventType::LeftMouseDown {
            pressed_down(press, traced);
        } else if kind == NSEventType::LeftMouseUp {
            let front = finder_in_front();
            if traced {
                eprintln!("{} mouse up, Finder in front {front}", crate::daemon::stamp());
            }
            if front {
                drop_now();
                arm_keys(true);
                wake();
            }
        }
    });
    std::mem::forget(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp, &on_mouse));
}

fn pressed_down(press: u64, traced: bool) {
    let Some(hooks) = DRAG.get() else { return };
    let Some(from) = crate::platform::pressed(super::pointer_now(), &hooks.on_icon) else { return };
    let _ = std::thread::Builder::new().name("scooch-press".into()).spawn(move || {
        let found = crate::platform::follow(from, |gap| {
            std::thread::sleep(gap);
            (PRESSED.load(Ordering::SeqCst) == press).then(|| (super::button_held(), super::pointer_now()))
        });
        if let Some(after) = found {
            drag_started(from, after, press, traced);
        }
    });
}

fn drag_started(from: (f32, f32), after: Duration, press: u64, traced: bool) {
    let front = || super::on_main(|_| finder_in_front());
    let late = if front() {
        Some(Duration::ZERO)
    } else {
        crate::platform::fronted(|gap| {
            std::thread::sleep(gap);
            (PRESSED.load(Ordering::SeqCst) == press && super::button_held()).then(front)
        })
    };
    let started = late.is_some() && std::env::var_os(crate::live::LATE_PRIME).is_none() && DRAG.get().is_some_and(|hooks| (hooks.start)(from));
    if traced {
        let came = late.filter(|late| !late.is_zero()).map(|late| format!(", Finder came to the front {} ms after that", late.as_millis())).unwrap_or_default();
        eprintln!("{} drag start at {:.0},{:.0} found {} ms after the down, Finder in front {}, an icon drag {started}{came}", crate::daemon::stamp(), from.0, from.1, after.as_millis(), late.is_some());
    }
}

unsafe fn on_finder_launch(center: &NSNotificationCenter, wake: Shared) {
    let block = RcBlock::new(move |note: NonNull<NSNotification>| {
        let note = unsafe { note.as_ref() };
        let application: Option<Retained<AnyObject>> = note.userInfo().and_then(|info| unsafe { msg_send![&*info, objectForKey: NSWorkspaceApplicationKey] });
        let bundle = application.as_deref().and_then(|object| object.downcast_ref::<NSRunningApplication>()).and_then(|application| application.bundleIdentifier()).map(|name| name.to_string());
        if finder_launched(bundle.as_deref()) {
            wake();
        }
    });
    std::mem::forget(unsafe { center.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceDidLaunchApplicationNotification), None, None, &block) });
}

unsafe fn on_activate(center: &NSNotificationCenter) {
    let block = RcBlock::new(move |note: NonNull<NSNotification>| {
        let note = unsafe { note.as_ref() };
        let application: Option<Retained<AnyObject>> = note.userInfo().and_then(|info| unsafe { msg_send![&*info, objectForKey: NSWorkspaceApplicationKey] });
        let bundle = application.as_deref().and_then(|object| object.downcast_ref::<NSRunningApplication>()).and_then(|application| application.bundleIdentifier()).map(|name| name.to_string());
        arm_keys(finder_launched(bundle.as_deref()));
    });
    std::mem::forget(unsafe { center.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceDidActivateApplicationNotification), None, None, &block) });
}

fn finder_in_front() -> bool {
    NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|application| application.bundleIdentifier()).is_some_and(|name| name.to_string() == FINDER)
}

unsafe fn observe(center: &NSNotificationCenter, name: &NSNotificationName, wake: Shared) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| wake());
    std::mem::forget(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) });
}

fn wallpaper_file(wake: Shared, path: &Path) {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return };
    let file: &'static File = Box::leak(Box::new(File { wake, path }));
    arm(file);
}

fn arm(file: &'static File) -> bool {
    let fd = unsafe { libc::open(file.path.as_ptr(), libc::O_EVTONLY) };
    if fd < 0 {
        return false;
    }
    let mask = sys::NOTE_WRITE | sys::NOTE_EXTEND | sys::NOTE_DELETE | sys::NOTE_RENAME;
    let source = unsafe { sys::dispatch_source_create(&sys::_dispatch_source_type_vnode as *const c_void, fd as usize, mask, sys::main_queue()) };
    if source.is_null() {
        unsafe { libc::close(fd) };
        return false;
    }
    let armed = Box::into_raw(Box::new(Armed { file, source, fd }));
    unsafe {
        sys::dispatch_set_context(source, armed.cast());
        sys::dispatch_source_set_event_handler_f(source, touched);
        sys::dispatch_source_set_cancel_handler_f(source, disarmed);
        sys::dispatch_resume(source);
    }
    true
}

extern "C" fn touched(context: *mut c_void) {
    let armed = unsafe { &*(context as *const Armed) };
    let flags = unsafe { sys::dispatch_source_get_data(armed.source) };
    (armed.file.wake)();
    if flags & (sys::NOTE_DELETE | sys::NOTE_RENAME) != 0 {
        unsafe { sys::dispatch_source_cancel(armed.source) };
        arm(armed.file);
    }
}

extern "C" fn disarmed(context: *mut c_void) {
    let armed = unsafe { Box::from_raw(context as *mut Armed) };
    unsafe {
        libc::close(armed.fd);
        sys::dispatch_release(armed.source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODIFIED: u32 = 0x1000;
    const INODE: u32 = 0x400;
    const IS_FILE: u32 = 0x10000;

    fn desktop() -> PathBuf {
        PathBuf::from("/Users/someone/Desktop")
    }

    #[test]
    fn a_change_of_reduce_motion_wakes_the_daemon() {
        let center = NSNotificationCenter::new();
        let heard: Arc<std::sync::Mutex<Vec<&'static str>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        for (name, kind) in workspace_notes() {
            let heard = heard.clone();
            unsafe { observe(&center, name, Arc::new(move || heard.lock().unwrap().push(kind))) };
        }
        unsafe { center.postNotificationName_object(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, None) };
        assert_eq!(*heard.lock().unwrap(), vec!["motion"]);
    }

    #[test]
    fn files_coming_and_going_on_the_desktop_wake() {
        for flag in [sys::ITEM_CREATED, sys::ITEM_REMOVED, sys::ITEM_RENAMED] {
            assert!(desktop_change(&desktop().join("notes.txt"), flag | IS_FILE, &desktop()));
        }
    }

    #[test]
    fn a_file_being_written_does_not_wake() {
        assert!(!desktop_change(&desktop().join("download.zip"), MODIFIED | INODE | IS_FILE, &desktop()));
    }

    #[test]
    fn only_a_file_that_comes_or_goes_counts_as_a_file_change() {
        assert!(file_change(&desktop().join("notes.txt"), sys::ITEM_CREATED | IS_FILE, &desktop()));
        assert!(file_change(&desktop().join("notes.txt"), sys::ITEM_REMOVED | IS_FILE, &desktop()));
        assert!(!file_change(&desktop().join(".DS_Store"), sys::ITEM_RENAMED | IS_FILE, &desktop()));
        assert!(!file_change(&desktop().join("download.zip"), MODIFIED | INODE | IS_FILE, &desktop()));
        assert!(!file_change(&desktop().join("project/notes.txt"), sys::ITEM_CREATED | IS_FILE, &desktop()));
    }

    #[test]
    fn hidden_files_and_nested_files_do_not_wake() {
        assert!(!desktop_change(&desktop().join(".localized"), sys::ITEM_CREATED | IS_FILE, &desktop()));
        assert!(!desktop_change(&desktop().join("project/build.o"), sys::ITEM_CREATED | IS_FILE, &desktop()));
        assert!(!desktop_change(&desktop().join("project/.DS_Store"), MODIFIED | IS_FILE, &desktop()));
    }

    #[test]
    fn a_rearranged_desktop_wakes_through_its_layout_file() {
        assert!(desktop_change(&desktop().join(".DS_Store"), MODIFIED | INODE | IS_FILE, &desktop()));
        assert!(desktop_change(&desktop().join(".DS_Store"), sys::ITEM_RENAMED | IS_FILE, &desktop()));
    }

    #[test]
    fn only_finder_launching_wakes() {
        assert!(finder_launched(Some("com.apple.finder")));
        assert!(!finder_launched(Some("com.apple.Safari")));
        assert!(!finder_launched(None));
    }
}
