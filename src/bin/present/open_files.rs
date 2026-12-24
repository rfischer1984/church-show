//! Files opened from Finder (double-clicking a .bcog, or dropping one on the Dock icon).
//!
//! macOS sends these to the app delegate's `application:openURLs:`. winit's delegate
//! doesn't implement it, so it's added to winit's delegate class here, once the event
//! loop (and with it the class) exists.

use std::path::PathBuf;
use std::sync::OnceLock;

type Handler = Box<dyn Fn(Vec<PathBuf>) + Send + Sync>;
static HANDLER: OnceLock<Handler> = OnceLock::new();

#[cfg(target_os = "macos")]
pub fn install(handler: Handler) {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::sel;
    use objc2_foundation::{NSArray, NSURL};

    unsafe extern "C-unwind" fn open_urls(_this: &AnyObject, _cmd: Sel, _app: &AnyObject, urls: &NSArray<NSURL>) {
        let paths: Vec<PathBuf> = urls.iter().filter_map(|u| u.to_file_path()).collect();
        if let (Some(h), false) = (HANDLER.get(), paths.is_empty()) {
            h(paths);
        }
    }

    if HANDLER.set(handler).is_err() {
        return;
    }
    let Some(cls) = AnyClass::get(c"WinitApplicationDelegate") else {
        return eprintln!("warning: can't receive files opened from Finder (no app delegate class)");
    };
    let f: unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) = open_urls;
    // SAFETY: the signature matches `- (void)application:(NSApplication *)app openURLs:(NSArray<NSURL *> *)urls`
    // ("v@:@@"); adding a method the class doesn't have yet is allowed at any time.
    unsafe {
        let imp: Imp = std::mem::transmute(f);
        objc2::ffi::class_addMethod(cls as *const AnyClass as *mut AnyClass, sel!(application:openURLs:), imp, c"v@:@@".as_ptr());
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install(handler: Handler) {
    let _ = HANDLER.set(handler);
}
