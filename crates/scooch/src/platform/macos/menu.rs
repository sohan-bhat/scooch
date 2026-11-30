use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSControlStateValueOn, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength, NSWorkspace};
use objc2_foundation::{NSData, NSSize, NSString, NSURL};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const OPEN: &str = "Open Scooch";
pub const ON: &str = "On";
pub const QUIT: &str = "Quit Scooch";
pub const FORCE: &str = "SCOOCH_MENU";
const TEMPLATE: &[u8] = include_bytes!("../../../../scooch-app/icons/tray-template.png");
const HEIGHT: f64 = 18.0;

pub struct Hooks {
    pub app: Option<PathBuf>,
    pub off: Box<dyn Fn() + Send + Sync>,
}

static HOOKS: OnceLock<Hooks> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ScoochMenuTarget"]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(open:))]
        fn open(&self, _sender: Option<&AnyObject>) {
            open_app();
        }

        #[unsafe(method(off:))]
        fn off(&self, _sender: Option<&AnyObject>) {
            if let Some(hooks) = HOOKS.get() {
                (hooks.off)();
            }
        }
    }
);

impl Target {
    fn new(marker: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(marker).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

struct Shown {
    item: Retained<NSStatusItem>,
    _menu: Retained<NSMenu>,
    _target: Retained<Target>,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

pub fn hooks(hooks: Hooks) {
    let _ = HOOKS.set(hooks);
}

pub fn has_app() -> bool {
    HOOKS.get().is_some_and(|hooks| hooks.app.is_some())
}

pub fn forced() -> bool {
    std::env::var_os(FORCE).is_some_and(|value| !value.is_empty() && value != "0")
}

pub fn show(marker: MainThreadMarker) {
    SHOWN.with(|shown| {
        if shown.borrow().is_some() {
            return;
        }
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(marker) {
            button.setImage(image().as_deref());
            button.setToolTip(Some(&NSString::from_str("Scooch")));
        }
        let target = Target::new(marker);
        let menu = NSMenu::new(marker);
        menu.setAutoenablesItems(false);
        let open = entry(marker, OPEN, sel!(open:), &target);
        open.setEnabled(HOOKS.get().is_some_and(|hooks| hooks.app.is_some()));
        let on = entry(marker, ON, sel!(off:), &target);
        on.setState(NSControlStateValueOn);
        menu.addItem(&open);
        menu.addItem(&on);
        menu.addItem(&NSMenuItem::separatorItem(marker));
        menu.addItem(&entry(marker, QUIT, sel!(off:), &target));
        item.setMenu(Some(&menu));
        *shown.borrow_mut() = Some(Shown { item, _menu: menu, _target: target });
    });
}

pub fn hide(_marker: MainThreadMarker) {
    SHOWN.with(|shown| {
        if let Some(gone) = shown.borrow_mut().take() {
            NSStatusBar::systemStatusBar().removeStatusItem(&gone.item);
        }
    });
}

pub fn showing() -> bool {
    SHOWN.with(|shown| shown.borrow().is_some())
}

fn entry(marker: MainThreadMarker, title: &str, action: Sel, target: &Target) -> Retained<NSMenuItem> {
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(marker), &NSString::from_str(title), Some(action), &NSString::from_str("")) };
    let target: &AnyObject = target;
    unsafe { item.setTarget(Some(target)) };
    item
}

fn image() -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(TEMPLATE))?;
    let size = image.size();
    let width = if size.height > 0.0 { size.width * HEIGHT / size.height } else { HEIGHT };
    image.setSize(NSSize::new(width, HEIGHT));
    image.setTemplate(true);
    Some(image)
}

fn open_app() {
    let Some(app) = HOOKS.get().and_then(|hooks| hooks.app.clone()) else { return };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&app.to_string_lossy()));
    NSWorkspace::sharedWorkspace().openURL(&url);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_words_are_the_app_words() {
        let copy: serde_json::Value = serde_json::from_str(include_str!("../../../../scooch-app/ui/src/copy/en.json")).unwrap();
        assert_eq!(copy["tray"]["open"], OPEN);
        assert_eq!(copy["tray"]["on"], ON);
        assert_eq!(copy["tray"]["quit"], QUIT);
    }

    #[test]
    fn the_icon_is_the_apps_template_at_the_menu_bar_height() {
        let image = image().unwrap();
        assert!(image.isTemplate());
        assert_eq!(image.size().height, HEIGHT);
        assert!(image.size().width > 10.0 && image.size().width < HEIGHT + 1.0, "{:?}", image.size());
    }
}
