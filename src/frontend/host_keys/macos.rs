//! macOS, in two parts, neither of which needs a permission.
//!
//! The system's hot keys (Ctrl+F2, Ctrl+Up, Cmd+Tab, Cmd+Space) are
//! switched off for as long as Dunnock asks, with the call SDL uses for
//! the same purpose. It is not a public one, so it is looked up when
//! wanted, and a macOS without it refuses the grab. The menu's keys
//! (Cmd+Q, Cmd+H) are kept from it by handing every key straight to the
//! machine's window. What a keyboard's top row does without fn, the globe
//! key and the power button are not hot keys and stay the system's.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::NonNull;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

pub struct Grab {
    hot_keys: HotKeys,
    monitor: Retained<AnyObject>,
}

impl Grab {
    pub fn new(_event_loop: &ActiveEventLoop, _window: WindowId) -> Option<Grab> {
        let hot_keys = HotKeys::find()?;
        if !hot_keys.set(DISABLE) {
            return None;
        }
        let straight_to_the_window = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: the event is AppKit's, valid during the call.
            let key = unsafe { event.as_ref() };
            let window = MainThreadMarker::new().and_then(|main| NSApplication::sharedApplication(main).keyWindow());
            match window.and_then(|w| w.firstResponder()) {
                Some(view) => {
                    view.keyDown(key);
                    std::ptr::null_mut()
                }
                None => event.as_ptr(),
            }
        });
        // SAFETY: the block returns the event it was given, or null.
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &straight_to_the_window) };
        if monitor.is_none() {
            hot_keys.set(ENABLE);
        }
        Some(Grab { monitor: monitor?, hot_keys })
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        self.hot_keys.set(ENABLE);
        // SAFETY: the monitor added in `new`.
        unsafe { NSEvent::removeMonitor(&self.monitor) };
    }
}

const ENABLE: c_int = 0;
const DISABLE: c_int = 1;

/// The window server's switch for the system's hot keys.
struct HotKeys {
    connection: c_int,
    set_mode: unsafe extern "C" fn(c_int, c_int) -> c_int,
}

impl HotKeys {
    fn find() -> Option<HotKeys> {
        let connection = symbol(c"_CGSDefaultConnection")?;
        let set_mode = symbol(c"CGSSetGlobalHotKeyOperatingMode")?;
        // SAFETY: their signatures as SDL (SDL_cocoakeyboard.m) declares them.
        unsafe {
            let connection = std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn() -> c_int>(connection)();
            Some(HotKeys { connection, set_mode: std::mem::transmute::<NonNull<c_void>, unsafe extern "C" fn(c_int, c_int) -> c_int>(set_mode) })
        }
    }

    /// Whether the window server agreed.
    fn set(&self, mode: c_int) -> bool {
        // SAFETY: as in `find`.
        unsafe { (self.set_mode)(self.connection, mode) == 0 }
    }
}

/// A function of a library AppKit has loaded.
fn symbol(name: &CStr) -> Option<NonNull<c_void>> {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    // SAFETY: a lookup by name in what is loaded already.
    NonNull::new(unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) })
}
