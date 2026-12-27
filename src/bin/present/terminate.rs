//! Dock → Quit, app-switcher Quit, logout and shutdown.
//!
//! macOS asks the app delegate's `applicationShouldTerminate:` before quitting this
//! way. winit's delegate doesn't implement it (and winit panics if its delegate is
//! replaced), so the method is added to winit's delegate class here, like
//! `open_files`. It answers "later", asks the workspace page the usual quit question
//! (through `handler`), and `reply` gives AppKit the answer.
//!
//! While the answer is pending AppKit runs the main run loop in its modal-panel mode.
//! winit's observers and the event-loop proxy are registered for all common modes,
//! so the WebView, the API and user events keep working meanwhile.

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};

    type Handler = Box<dyn Fn()>;

    thread_local! {
        static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
        /// AppKit is waiting for `replyToApplicationShouldTerminate:`.
        static PENDING: Cell<bool> = const { Cell::new(false) };
    }

    // NSApplicationTerminateReply
    const TERMINATE_NOW: usize = 1;
    const TERMINATE_LATER: usize = 2;

    /// `handler` runs on the main thread when macOS wants to quit the app; it must not
    /// call into winit directly (send an event instead), then call `reply`.
    pub fn install(handler: Handler) {
        HANDLER.set(Some(handler));
    }

    /// Starts answering macOS. Call it once the event loop (and with it winit's delegate class) exists.
    pub fn attach() {
        use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
        use objc2::sel;

        unsafe extern "C-unwind" fn should_terminate(_this: &AnyObject, _cmd: Sel, _app: &AnyObject) -> usize {
            let asked = HANDLER.with_borrow(|h| match h {
                Some(h) => {
                    PENDING.set(true);
                    // Dock Quit and logout come while the app may be in the background,
                    // where WebKit throttles the page: bring it forward so the question
                    // shows (and gets answered) right away.
                    if let Some(mtm) = objc2::MainThreadMarker::new() {
                        #[allow(deprecated)]
                        objc2_app_kit::NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
                    }
                    h();
                    true
                }
                None => false,
            });
            if asked { TERMINATE_LATER } else { TERMINATE_NOW }
        }

        let Some(cls) = AnyClass::get(c"WinitApplicationDelegate") else {
            return eprintln!("warning: Dock Quit and logout won't ask to save (no app delegate class)");
        };
        let f: unsafe extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize = should_terminate;
        // SAFETY: the signature matches
        // `- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender`
        // ("Q@:@"; NSApplicationTerminateReply is an NSUInteger). Adding a method the class
        // doesn't have yet is allowed at any time; class_addMethod refuses to replace one.
        let added = unsafe {
            let imp: Imp = std::mem::transmute(f);
            objc2::ffi::class_addMethod(cls as *const AnyClass as *mut AnyClass, sel!(applicationShouldTerminate:), imp, c"Q@:@".as_ptr())
        };
        if !added.as_bool() {
            eprintln!("warning: Dock Quit and logout won't ask to save (the app delegate already answers)");
        }
    }

    /// Whether macOS is waiting to hear if the app may quit.
    pub fn pending() -> bool {
        PENDING.get()
    }

    /// Tells macOS whether the app may quit (true: it quits right away, ending the
    /// process; false: it stays open and a logout or shutdown is cancelled).
    ///
    /// The reply is queued for the run loop rather than sent from here: quitting runs
    /// winit's `applicationWillTerminate:`, which would re-enter winit's event handler
    /// (and panic) if sent from inside it.
    pub fn reply(ok: bool) {
        use objc2_core_foundation::{CFRunLoop, kCFRunLoopCommonModes};
        if !PENDING.replace(false) {
            return;
        }
        let block = block2::RcBlock::new(move || {
            let Some(mtm) = objc2::MainThreadMarker::new() else { return };
            objc2_app_kit::NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(ok);
        });
        let Some(rl) = CFRunLoop::main() else { return };
        // SAFETY: kCFRunLoopCommonModes is a valid mode string (it includes the
        // modal-panel mode AppKit waits in), and the block is 'static.
        unsafe {
            rl.perform_block(kCFRunLoopCommonModes.map(|m| &**m), Some(&block));
        }
        rl.wake_up();
    }
}

#[cfg(target_os = "macos")]
pub use mac::{attach, install, pending, reply};

#[cfg(not(target_os = "macos"))]
pub fn install(_handler: Box<dyn Fn()>) {}
#[cfg(not(target_os = "macos"))]
pub fn attach() {}
#[cfg(not(target_os = "macos"))]
pub fn pending() -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn reply(_ok: bool) {}
