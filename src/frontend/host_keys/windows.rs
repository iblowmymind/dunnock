//! Windows: a low-level keyboard hook, which sees keys before the shell
//! does. Every key but the modifiers and locks is taken there and posted
//! to the machine's window as a plain key, so that neither the shell
//! (Win, Alt+Tab, Ctrl+Esc) nor the window's own menu (Alt+F4, Alt+Space)
//! nor another program's hot key acts on it. Ctrl+Alt+Del and Win+L are
//! the system's, out of any program's reach.

use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_NUMLOCK, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SCROLL, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
};
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

pub struct Grab(HHOOK);

/// The window the keys go to and the keys taken for it that are down. The
/// hook runs on the thread that set it, the event loop's.
struct Taken {
    window: HWND,
    down: Vec<u32>,
}

thread_local! {
    static TAKEN: RefCell<Option<Taken>> = const { RefCell::new(None) };
}

impl Grab {
    pub fn new(_event_loop: &ActiveEventLoop, window: WindowId) -> Option<Grab> {
        TAKEN.set(Some(Taken { window: u64::from(window) as HWND, down: Vec::new() }));
        // SAFETY: a hook of this program's own, taken off in `drop`.
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), std::ptr::null_mut(), 0) };
        (!hook.is_null()).then_some(Grab(hook))
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        // SAFETY: the hook set in `new`.
        unsafe { UnhookWindowsHookEx(self.0) };
        TAKEN.set(None);
    }
}

/// Keys whose state Windows itself has to follow: Shift and the locks
/// decide what others type, and AltGr is Ctrl and Alt.
fn stays_with_windows(vk: u32) -> bool {
    const KEYS: [u16; 12] = [
        VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU, VK_RMENU, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
    ];
    KEYS.iter().any(|&k| u32::from(k) == vk)
}

/// The key message's second parameter for a key the hook saw.
fn message_bits(scan: u32, extended: bool, was_down: bool, down: bool) -> LPARAM {
    let bits = 1 | (scan & 0xFF) << 16 | u32::from(extended) << 24 | u32::from(was_down) << 30 | u32::from(!down) << 31;
    bits as i32 as LPARAM
}

unsafe extern "system" fn hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: with HC_ACTION, `data` points to the key's description.
        let key = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        if take(key, matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN)) {
            return 1;
        }
    }
    // SAFETY: the parameters as they came.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, message, data) }
}

/// Send a key to the machine's window in place of where it was going.
/// False leaves it alone.
fn take(key: &KBDLLHOOKSTRUCT, down: bool) -> bool {
    TAKEN.with_borrow_mut(|taken| {
        let Some(taken) = taken.as_mut().filter(|_| !stays_with_windows(key.vkCode)) else { return false };
        let held = taken.down.iter().position(|&vk| vk == key.vkCode);
        match (held, down) {
            // Pressed before the capture: its release goes where that went.
            (None, false) => return false,
            (None, true) => taken.down.push(key.vkCode),
            (Some(i), false) => {
                taken.down.swap_remove(i);
            }
            (Some(_), true) => {}
        }
        let bits = message_bits(key.scanCode, key.flags & LLKHF_EXTENDED != 0, held.is_some(), down);
        // SAFETY: a message to this program's own window.
        unsafe { PostMessageW(taken.window, if down { WM_KEYDOWN } else { WM_KEYUP }, key.vkCode as WPARAM, bits) != 0 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_key_reads_as_the_message_windows_would_have_sent() {
        // Alt+F4's F4, pressed, repeated and let go; then the right arrow.
        assert_eq!(message_bits(0x3E, false, false, true) as u32, 0x003E_0001);
        assert_eq!(message_bits(0x3E, false, true, true) as u32, 0x403E_0001);
        assert_eq!(message_bits(0x3E, false, true, false) as u32, 0xC03E_0001);
        assert_eq!(message_bits(0x4D, true, false, true) as u32, 0x014D_0001);
    }
}
