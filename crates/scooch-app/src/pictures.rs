use scooch::facade;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::SystemTime;
use tauri::http::{header, Request, Response, StatusCode};

pub const SCHEME: &str = "scooch";
const PREVIEW: u32 = 1800;
const LARGEST: u32 = 4096;
const KEEP: usize = 12;
const CACHED: usize = 96;
const AT_ONCE: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    thumb: bool,
    size: Option<(u32, u32)>,
}

type Key = (PathBuf, Asked, Option<SystemTime>);

static CACHE: Mutex<Vec<(Key, Vec<u8>)>> = Mutex::new(Vec::new());
static RUNNING: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

struct Slot;

impl Slot {
    fn take() -> Slot {
        let mut running = RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while *running >= AT_ONCE {
            running = FREED.wait(running).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *running += 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *running = running.saturating_sub(1);
        FREED.notify_one();
    }
}

fn decoded_path(request: &Request<Vec<u8>>) -> Option<(PathBuf, Asked)> {
    let raw = request.uri().path().trim_start_matches('/');
    let path = percent_encoding::percent_decode_str(raw).decode_utf8().ok()?.into_owned();
    let mut thumb = false;
    let (mut width, mut height) = (None, None);
    for pair in request.uri().query().unwrap_or_default().split('&') {
        match pair.split_once('=') {
            Some(("w", value)) => width = value.parse::<u32>().ok(),
            Some(("h", value)) => height = value.parse::<u32>().ok(),
            None if pair == "thumb" => thumb = true,
            _ => {}
        }
    }
    let size = match (width, height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => Some((width.min(LARGEST), height.min(LARGEST))),
        _ => None,
    };
    Some((PathBuf::from(path), Asked { thumb, size }))
}

fn cached(key: &Key) -> Option<Vec<u8>> {
    CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().find(|(seen, _)| seen == key).map(|(_, bytes)| bytes.clone())
}

fn made(path: &Path, asked: Asked) -> anyhow::Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    if let Some((width, height)) = asked.size {
        match quick::fitted(&quick::source(path, asked.thumb), width, height) {
            Ok(bytes) => return Ok(bytes),
            Err(error) => eprintln!("scooch-app the quick picture failed, {error:#}"),
        }
    }
    match (asked.thumb, asked.size) {
        (true, _) => facade::thumbnail(path),
        (false, Some((width, height))) => facade::preview(path, width.max(height)),
        (false, None) => facade::preview(path, PREVIEW),
    }
}

fn rendered(path: &Path, asked: Asked) -> anyhow::Result<Vec<u8>> {
    let key: Key = (path.to_path_buf(), asked, std::fs::metadata(path).and_then(|meta| meta.modified()).ok());
    if let Some(bytes) = cached(&key) {
        return Ok(bytes);
    }
    let _slot = asked.thumb.then(Slot::take);
    if let Some(bytes) = cached(&key) {
        return Ok(bytes);
    }
    let bytes = made(path, asked)?;
    let mut cache = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.retain(|(seen, _)| seen.0 != key.0 || seen.1 != key.1);
    cache.push((key, bytes.clone()));
    if cache.len() > CACHED {
        cache.remove(0);
    }
    Ok(bytes)
}

pub fn answer(request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let made = decoded_path(request).ok_or_else(|| anyhow::anyhow!("bad path")).and_then(|(path, asked)| rendered(&path, asked));
    match made {
        Ok(bytes) => Response::builder().status(StatusCode::OK).header(header::CONTENT_TYPE, "image/jpeg").header(header::CACHE_CONTROL, "no-cache").body(bytes),
        Err(_) => Response::builder().status(StatusCode::NOT_FOUND).body(Vec::new()),
    }
    .unwrap_or_else(|_| Response::new(Vec::new()))
}

fn held(error: &std::io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

pub fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let staged = path.with_file_name(format!(".{name}.{}", std::process::id()));
    std::fs::write(&staged, bytes)?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&staged, path) {
            Ok(()) => return Ok(()),
            Err(error) if held(&error) && tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(error) => {
                let _ = std::fs::remove_file(&staged);
                return Err(error);
            }
        }
    }
}

fn selection_file(folder: &Path) -> PathBuf {
    folder.join("selected.json")
}

pub fn selected(folder: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(selection_file(folder)).ok()?;
    let path: PathBuf = serde_json::from_slice(&bytes).ok()?;
    path.is_file().then_some(path)
}

pub fn select(folder: &Path, path: Option<&Path>) {
    match path {
        Some(path) => {
            if std::fs::create_dir_all(folder).is_ok() {
                if let Ok(bytes) = serde_json::to_vec(path) {
                    if let Err(error) = save(&selection_file(folder), &bytes) {
                        eprintln!("scooch-app the selection was not kept, {error}");
                    }
                }
            }
        }
        None => {
            let _ = std::fs::remove_file(selection_file(folder));
        }
    }
}

pub fn shown(view: &mut facade::View, selection: Option<&Path>) {
    if view.on {
        return;
    }
    if let Some(selection) = selection {
        put(selection, &mut view.current, view.monitors.iter_mut().map(|monitor| (&mut monitor.picture, &mut monitor.stamp)));
    }
}

fn put<'a>(selection: &Path, current: &mut Option<PathBuf>, monitors: impl Iterator<Item = (&'a mut Option<PathBuf>, &'a mut Option<u64>)>) {
    *current = Some(selection.to_path_buf());
    for (picture, stamp) in monitors {
        *picture = Some(selection.to_path_buf());
        *stamp = facade::stamp(Some(selection));
    }
}

fn history_file(folder: &Path) -> PathBuf {
    folder.join("pictures.json")
}

pub fn history(folder: &Path) -> Vec<PathBuf> {
    std::fs::read(history_file(folder)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn remember(folder: &Path, path: &Path) {
    let mut kept = history(folder);
    kept.retain(|seen| seen != path);
    kept.insert(0, path.to_path_buf());
    kept.truncate(KEEP);
    if std::fs::create_dir_all(folder).is_ok() {
        if let Ok(bytes) = serde_json::to_vec(&kept) {
            if let Err(error) = save(&history_file(folder), &bytes) {
                eprintln!("scooch-app the picture list was not kept, {error}");
            }
        }
    }
}

pub fn listed(folder: &Path) -> Vec<String> {
    facade::pictures(&history(folder)).into_iter().map(|path| path.to_string_lossy().into_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_is_kept_across_openings_until_it_is_cleared_or_its_file_is_gone() {
        let folder = std::env::temp_dir().join(format!("scooch-selected-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let picture = folder.join("sky.jpg");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&picture, b"x").unwrap();
        assert_eq!(selected(&folder), None);
        select(&folder, Some(&picture));
        assert_eq!(selected(&folder), Some(picture.clone()));
        select(&folder, None);
        assert_eq!(selected(&folder), None);
        select(&folder, Some(&picture));
        std::fs::remove_file(&picture).unwrap();
        assert_eq!(selected(&folder), None);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_save_replaces_the_file_and_leaves_nothing_staged() {
        let folder = std::env::temp_dir().join(format!("scooch-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("pictures.json");
        std::fs::write(&file, b"old").unwrap();
        save(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(windows)]
    #[test]
    fn a_save_waits_while_another_process_holds_the_file_without_delete_sharing() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = std::env::temp_dir().join(format!("scooch-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("selected.json");
        std::fs::write(&file, b"old").unwrap();
        let holder = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
        let releasing = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(holder);
        });
        save(&file, b"new").unwrap();
        releasing.join().unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_selection_becomes_the_current_picture_and_every_preview_with_its_own_stamp() {
        let folder = std::env::temp_dir().join(format!("scooch-put-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let sky = folder.join("sky.jpg");
        std::fs::write(&sky, b"x").unwrap();
        std::fs::File::options().write(true).open(&sky).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_789)).unwrap();
        let (mut current, mut left, mut right) = (Some(PathBuf::from("/old.jpg")), (None, None), (Some(PathBuf::from("/old.jpg")), Some(1_600_000_000_000)));
        put(&sky, &mut current, [(&mut left.0, &mut left.1), (&mut right.0, &mut right.1)].into_iter());
        let _ = std::fs::remove_dir_all(&folder);
        let stamped = (Some(sky.clone()), Some(1_700_000_000_789));
        assert_eq!((current, left, right), (Some(sky.clone()), stamped.clone(), stamped));
    }

    fn request(uri: &str) -> Request<Vec<u8>> {
        Request::builder().uri(uri).body(Vec::new()).unwrap()
    }

    #[test]
    fn the_stamp_after_a_picture_path_changes_neither_the_path_nor_the_thumbnail_flag() {
        let path = PathBuf::from("/home/ada/.local/share/scooch/out/main-shown.jpg");
        let at = |query: &str| decoded_path(&request(&format!("scooch://localhost/%2Fhome%2Fada%2F.local%2Fshare%2Fscooch%2Fout%2Fmain-shown.jpg{query}")));
        let plain = Asked { thumb: false, size: None };
        let thumb = Asked { thumb: true, size: None };
        assert_eq!(at(""), Some((path.clone(), plain)));
        assert_eq!(at("?v=123"), Some((path.clone(), plain)));
        assert_eq!(at("?thumb"), Some((path.clone(), thumb)));
        assert_eq!(at("?thumb&v=123"), Some((path.clone(), thumb)));
        assert_eq!(at("?v=123&thumb"), Some((path, thumb)));
    }

    #[test]
    fn a_picture_is_asked_at_the_size_it_is_drawn_and_never_past_the_largest() {
        let at = |query: &str| decoded_path(&request(&format!("scooch://localhost/%2Fp%2Fsky.jpg{query}"))).map(|(_, asked)| asked);
        assert_eq!(at("?v=9&w=1152&h=748"), Some(Asked { thumb: false, size: Some((1152, 748)) }));
        assert_eq!(at("?thumb&w=224&h=140"), Some(Asked { thumb: true, size: Some((224, 140)) }));
        assert_eq!(at("?w=99999&h=50000"), Some(Asked { thumb: false, size: Some((LARGEST, LARGEST)) }));
        assert_eq!(at("?w=0&h=140"), Some(Asked { thumb: false, size: None }));
        assert_eq!(at("?w=224"), Some(Asked { thumb: false, size: None }));
        assert_eq!(at("?w=wide&h=140"), Some(Asked { thumb: false, size: None }));
    }

    #[test]
    fn thumbnails_never_decode_more_than_two_pictures_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let (now, most) = (now.clone(), most.clone());
                std::thread::spawn(move || {
                    let _slot = Slot::take();
                    let inside = now.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(inside, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    now.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), AT_ONCE);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_quick_picture_is_exactly_the_size_asked_and_never_larger_than_its_source() {
        let fox = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/photos/fox.jpg");
        let size = |width: u32, height: u32| jpeg_size(&quick::fitted(&fox, width, height).unwrap());
        assert_eq!(size(224, 140), (224, 140));
        assert_eq!(size(100, 300), (100, 300));
        assert_eq!(size(4000, 3000), (2272, 1704));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_picture_that_is_gone_or_no_picture_fails_without_ending_the_window() {
        let folder = std::env::temp_dir().join(format!("scooch-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let notes = folder.join("notes.jpg");
        std::fs::write(&notes, b"not a picture").unwrap();
        let gone = quick::fitted(&folder.join("gone.jpg"), 224, 140);
        let broken = quick::fitted(&notes, 224, 140);
        let _ = std::fs::remove_dir_all(&folder);
        assert!(gone.is_err());
        assert!(broken.is_err());
    }

    #[cfg(target_os = "macos")]
    fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
        let mut at = 2;
        while at + 9 < bytes.len() {
            let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
            if (0xC0..=0xC2).contains(&bytes[at + 1]) {
                let height = u16::from_be_bytes([bytes[at + 5], bytes[at + 6]]);
                let width = u16::from_be_bytes([bytes[at + 7], bytes[at + 8]]);
                return (u32::from(width), u32::from(height));
            }
            at += 2 + length;
        }
        (0, 0)
    }
}

#[cfg(target_os = "macos")]
#[allow(dead_code, non_upper_case_globals, non_snake_case)]
mod quick {
    use anyhow::{anyhow, bail, Result};
    use std::ffi::{c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{addr_of, null};

    type Ref = *const c_void;

    const QUALITY: f64 = 0.84;
    const NUMBER_INT64: isize = 4;
    const NUMBER_FLOAT64: isize = 6;
    const UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Size,
    }

    #[repr(C)]
    struct KeyCallbacks {
        version: isize,
        retain: Ref,
        release: Ref,
        describe: Ref,
        equal: Ref,
        hash: Ref,
    }

    #[repr(C)]
    struct ValueCallbacks {
        version: isize,
        retain: Ref,
        release: Ref,
        describe: Ref,
        equal: Ref,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeDictionaryKeyCallBacks: KeyCallbacks;
        static kCFTypeDictionaryValueCallBacks: ValueCallbacks;
        static kCFBooleanTrue: Ref;
        fn CFRelease(object: Ref);
        fn CFDataCreateMutable(allocator: Ref, capacity: isize) -> Ref;
        fn CFDataGetLength(data: Ref) -> isize;
        fn CFDataGetBytePtr(data: Ref) -> *const u8;
        fn CFURLCreateFromFileSystemRepresentation(allocator: Ref, buffer: *const u8, length: isize, directory: u8) -> Ref;
        fn CFDictionaryCreate(allocator: Ref, keys: *const Ref, values: *const Ref, count: isize, key_callbacks: *const KeyCallbacks, value_callbacks: *const ValueCallbacks) -> Ref;
        fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
        fn CFNumberCreate(allocator: Ref, kind: isize, value: *const c_void) -> Ref;
        fn CFNumberGetValue(number: Ref, kind: isize, value: *mut c_void) -> u8;
        fn CFStringCreateWithCString(allocator: Ref, text: *const c_char, encoding: u32) -> Ref;
    }

    #[link(name = "ImageIO", kind = "framework")]
    extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: Ref;
        static kCGImageSourceCreateThumbnailWithTransform: Ref;
        static kCGImageSourceThumbnailMaxPixelSize: Ref;
        static kCGImagePropertyPixelWidth: Ref;
        static kCGImagePropertyPixelHeight: Ref;
        static kCGImagePropertyOrientation: Ref;
        static kCGImageDestinationLossyCompressionQuality: Ref;
        fn CGImageSourceCreateWithURL(url: Ref, options: Ref) -> Ref;
        fn CGImageSourceCopyPropertiesAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
        fn CGImageSourceCreateThumbnailAtIndex(source: Ref, index: usize, options: Ref) -> Ref;
        fn CGImageDestinationCreateWithData(data: Ref, kind: Ref, count: usize, options: Ref) -> Ref;
        fn CGImageDestinationAddImage(destination: Ref, image: Ref, properties: Ref);
        fn CGImageDestinationFinalize(destination: Ref) -> bool;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGImageGetWidth(image: Ref) -> usize;
        fn CGImageGetHeight(image: Ref) -> usize;
        fn CGImageCreateWithImageInRect(image: Ref, rect: Rect) -> Ref;
    }

    struct Owned(Ref);

    impl Owned {
        fn new(raw: Ref) -> Option<Owned> {
            (!raw.is_null()).then(|| Owned(raw))
        }
    }

    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) }
        }
    }

    fn number(value: f64) -> Result<Owned> {
        Owned::new(unsafe { CFNumberCreate(null(), NUMBER_FLOAT64, (&value as *const f64).cast()) }).ok_or_else(|| anyhow!("macOS made no number"))
    }

    fn whole(dictionary: &Owned, key: Ref) -> Option<i64> {
        let value = unsafe { CFDictionaryGetValue(dictionary.0, key) };
        if value.is_null() {
            return None;
        }
        let mut read: i64 = 0;
        (unsafe { CFNumberGetValue(value, NUMBER_INT64, (&mut read as *mut i64).cast()) } != 0).then_some(read)
    }

    fn options(pairs: &[(Ref, Ref)]) -> Result<Owned> {
        let keys: Vec<Ref> = pairs.iter().map(|pair| pair.0).collect();
        let values: Vec<Ref> = pairs.iter().map(|pair| pair.1).collect();
        let made = unsafe { CFDictionaryCreate(null(), keys.as_ptr(), values.as_ptr(), keys.len() as isize, addr_of!(kCFTypeDictionaryKeyCallBacks), addr_of!(kCFTypeDictionaryValueCallBacks)) };
        Owned::new(made).ok_or_else(|| anyhow!("macOS made no options"))
    }

    pub fn source(path: &Path, thumb: bool) -> PathBuf {
        if thumb {
            if let (Some(folder), Some(name)) = (path.parent(), path.file_name()) {
                let ready = folder.join(".thumbnails").join(name);
                if ready.is_file() {
                    return ready;
                }
            }
        }
        path.to_path_buf()
    }

    pub fn crop(made: (usize, usize), asked: (u32, u32)) -> (usize, usize) {
        let (made_w, made_h) = made;
        let (asked_w, asked_h) = (asked.0 as usize, asked.1 as usize);
        let wide = made_w.min(asked_w).min((made_h * asked_w).div_ceil(asked_h.max(1)));
        let tall = made_h.min(asked_h).min((made_w * asked_h).div_ceil(asked_w.max(1)));
        (wide.max(1), tall.max(1))
    }

    pub fn fitted(path: &Path, width: u32, height: u32) -> Result<Vec<u8>> {
        let bytes = path.as_os_str().as_bytes();
        let url = Owned::new(unsafe { CFURLCreateFromFileSystemRepresentation(null(), bytes.as_ptr(), bytes.len() as isize, 0) }).ok_or_else(|| anyhow!("{} is not a usable path", path.display()))?;
        let source = Owned::new(unsafe { CGImageSourceCreateWithURL(url.0, null()) }).ok_or_else(|| anyhow!("{} is not a picture macOS reads", path.display()))?;
        let properties = Owned::new(unsafe { CGImageSourceCopyPropertiesAtIndex(source.0, 0, null()) }).ok_or_else(|| anyhow!("{} has no readable size", path.display()))?;
        let (wide, tall, turn) = unsafe { (whole(&properties, kCGImagePropertyPixelWidth), whole(&properties, kCGImagePropertyPixelHeight), whole(&properties, kCGImagePropertyOrientation)) };
        let (Some(wide), Some(tall)) = (wide, tall) else { bail!("{} has no readable size", path.display()) };
        let (wide, tall) = if turn.is_some_and(|turn| turn >= 5) { (tall, wide) } else { (wide, tall) };
        let (wide, tall) = (wide.max(1) as f64, tall.max(1) as f64);
        let scale = (f64::from(width) / wide).max(f64::from(height) / tall).min(1.0);
        let longest = number((wide.max(tall) * scale - 0.001).ceil().max(1.0))?;
        let pairs = unsafe { [(kCGImageSourceCreateThumbnailFromImageAlways, kCFBooleanTrue), (kCGImageSourceCreateThumbnailWithTransform, kCFBooleanTrue), (kCGImageSourceThumbnailMaxPixelSize, longest.0)] };
        let asked = options(&pairs)?;
        let image = Owned::new(unsafe { CGImageSourceCreateThumbnailAtIndex(source.0, 0, asked.0) }).ok_or_else(|| anyhow!("{} could not be decoded", path.display()))?;
        let made = unsafe { (CGImageGetWidth(image.0), CGImageGetHeight(image.0)) };
        let (crop_w, crop_h) = crop(made, (width, height));
        let image = if (crop_w, crop_h) == made {
            image
        } else {
            let rect = Rect { origin: Point { x: ((made.0 - crop_w) / 2) as f64, y: ((made.1 - crop_h) / 2) as f64 }, size: Size { width: crop_w as f64, height: crop_h as f64 } };
            Owned::new(unsafe { CGImageCreateWithImageInRect(image.0, rect) }).ok_or_else(|| anyhow!("{} could not be cropped", path.display()))?
        };
        let data = Owned::new(unsafe { CFDataCreateMutable(null(), 0) }).ok_or_else(|| anyhow!("macOS made no buffer"))?;
        let kind = Owned::new(unsafe { CFStringCreateWithCString(null(), c"public.jpeg".as_ptr(), UTF8) }).ok_or_else(|| anyhow!("macOS made no type name"))?;
        let quality = number(QUALITY)?;
        let saving = options(&unsafe { [(kCGImageDestinationLossyCompressionQuality, quality.0)] })?;
        {
            let destination = Owned::new(unsafe { CGImageDestinationCreateWithData(data.0, kind.0, 1, null()) }).ok_or_else(|| anyhow!("macOS made no JPEG writer"))?;
            unsafe { CGImageDestinationAddImage(destination.0, image.0, saving.0) };
            if !unsafe { CGImageDestinationFinalize(destination.0) } {
                bail!("{} could not be written as JPEG", path.display());
            }
        }
        let length = usize::try_from(unsafe { CFDataGetLength(data.0) }).unwrap_or(0);
        let start = unsafe { CFDataGetBytePtr(data.0) };
        if start.is_null() || length == 0 {
            bail!("{} made an empty JPEG", path.display());
        }
        Ok(unsafe { std::slice::from_raw_parts(start, length) }.to_vec())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_crop_keeps_the_asked_shape_and_never_grows_past_what_was_made() {
            assert_eq!(crop((224, 224), (224, 140)), (224, 140));
            assert_eq!(crop((249, 140), (224, 140)), (224, 140));
            assert_eq!(crop((640, 360), (1600, 1000)), (576, 360));
            assert_eq!(crop((120, 360), (100, 300)), (100, 300));
            assert_eq!(crop((214, 130), (224, 140)), (208, 130));
        }

        #[test]
        fn a_gallery_thumbnail_comes_from_the_ready_made_one_beside_it() {
            let folder = std::env::temp_dir().join(format!("scooch-ready-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join(".thumbnails")).unwrap();
            let picture = folder.join("Sonoma.heic");
            std::fs::write(&picture, b"x").unwrap();
            let plain = source(&picture, true);
            std::fs::write(folder.join(".thumbnails").join("Sonoma.heic"), b"x").unwrap();
            let ready = source(&picture, true);
            let preview = source(&picture, false);
            let _ = std::fs::remove_dir_all(&folder);
            assert_eq!(plain, picture);
            assert_eq!(ready, folder.join(".thumbnails").join("Sonoma.heic"));
            assert_eq!(preview, picture);
        }
    }
}
