//! Linux and the BSDs. X11: an active keyboard grab, which comes before
//! the window manager's own. Wayland: the compositor is asked to leave its
//! shortcuts alone; it may ask the user, or not know the request.

use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 as Manager,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1 as Inhibitor,
};
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use winit::window::WindowId;
use x11_dl::xlib;

pub enum Grab {
    X11 { lib: xlib::Xlib, display: *mut xlib::Display },
    Wayland { connection: Connection, manager: Manager, inhibitor: Inhibitor },
}

impl Grab {
    /// Take the keyboard for `window`, which has the focus. None if the
    /// desktop will not give it.
    pub fn new(event_loop: &ActiveEventLoop, window: WindowId) -> Option<Grab> {
        let window = u64::from(window);
        match event_loop.display_handle().ok()?.as_raw() {
            RawDisplayHandle::Xlib(handle) => x11(handle.display?.as_ptr().cast(), window),
            RawDisplayHandle::Wayland(handle) => wayland(handle.display.as_ptr(), window),
            _ => None,
        }
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        match self {
            Grab::X11 { lib, display } => {
                // SAFETY: winit's connection, open as long as the event loop.
                unsafe {
                    (lib.XUngrabKeyboard)(*display, xlib::CurrentTime);
                    (lib.XFlush)(*display);
                }
            }
            Grab::Wayland { connection, manager, inhibitor } => {
                inhibitor.destroy();
                manager.destroy();
                // A connection that fails here is gone, and the grab with it.
                let _ = connection.flush();
            }
        }
    }
}

/// On winit's own connection: the server sends a grabbed keyboard's events
/// to the client that grabbed it.
fn x11(display: *mut xlib::Display, window: u64) -> Option<Grab> {
    let lib = xlib::Xlib::open().ok()?;
    // SAFETY: the display is winit's, open as long as the event loop, and
    // on X11 a window's id is its XID.
    let status = unsafe { (lib.XGrabKeyboard)(display, window as xlib::Window, xlib::True, xlib::GrabModeAsync, xlib::GrabModeAsync, xlib::CurrentTime) };
    (status == xlib::GrabSuccess).then_some(Grab::X11 { lib, display })
}

fn wayland(display: *mut std::ffi::c_void, window: u64) -> Option<Grab> {
    // SAFETY: winit's connection, open as long as the event loop.
    let connection = Connection::from_backend(unsafe { Backend::from_foreign_display(display.cast()) });
    let (globals, queue) = registry_queue_init::<Ignore>(&connection).ok()?;
    let to = queue.handle();
    let manager: Manager = globals.bind(&to, 1..=1, ()).ok()?;
    let seat: WlSeat = globals.bind(&to, 1..=1, ()).ok()?;
    // SAFETY: on Wayland winit's window id is the address of its surface,
    // which lives while the window has the focus.
    let surface = unsafe { ObjectId::from_ptr(WlSurface::interface(), window as *mut _) }.ok()?;
    let surface = WlSurface::from_id(&connection, surface).ok()?;
    let inhibitor = manager.inhibit_shortcuts(&surface, &seat, &to, ());
    connection.flush().ok()?;
    Some(Grab::Wayland { connection, manager, inhibitor })
}

/// Nothing the compositor reports about these objects matters here.
struct Ignore;

impl Dispatch<WlRegistry, GlobalListContents> for Ignore {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Ignore: ignore WlSeat);
delegate_noop!(Ignore: Manager);
delegate_noop!(Ignore: ignore Inhibitor);
