//! The terminal Dunnock was started from.
//!
//! On Windows a release build with a window is not a console program, so
//! Windows opens no console beside it, and gives it no terminal either.
//! [`attach`] joins the terminal of the program that started it, for the
//! options that print and for headless runs. A redirected input or output is
//! used as it is.

/// The terminal joined by [`attach`].
pub struct Joined(());

/// Join the terminal of the program that started this one, if this one has
/// none of its own. Only Windows needs it.
pub fn attach() -> Option<Joined> {
    #[cfg(all(windows, feature = "gui"))]
    return platform::attach().then_some(Joined(()));
    #[cfg(not(all(windows, feature = "gui")))]
    None
}

impl Joined {
    /// Leave the terminal before a window opens: the shell there does not
    /// wait for the window, and Ctrl+C or closing the terminal would end the
    /// machines with their disks unsaved.
    pub fn leave(self) {
        #[cfg(all(windows, feature = "gui"))]
        platform::leave();
    }
}

/// Say why Dunnock does not start: on standard error, or in a message box
/// when it has none.
pub fn tell(message: &str) {
    eprintln!("{message}");
    #[cfg(all(windows, feature = "gui"))]
    platform::message_box_without_stderr(message);
}

#[cfg(all(windows, feature = "gui"))]
mod platform {
    use std::ptr::null_mut;
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_DISK, FILE_TYPE_PIPE};
    use windows_sys::Win32::System::Console::{AttachConsole, FreeConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    const STREAMS: [u32; 3] = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];

    /// The streams that are files or pipes, not a terminal.
    fn redirected() -> [Option<windows_sys::Win32::Foundation::HANDLE>; 3] {
        STREAMS.map(|stream| {
            // SAFETY: both calls only look a handle up, whatever its value.
            unsafe {
                let handle = GetStdHandle(stream);
                matches!(GetFileType(handle), FILE_TYPE_DISK | FILE_TYPE_PIPE).then_some(handle)
            }
        })
    }

    pub fn attach() -> bool {
        let before = redirected();
        // SAFETY: takes no pointers; fails when there is no terminal to join.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
            return false;
        }
        for (stream, handle) in STREAMS.into_iter().zip(before) {
            if let Some(handle) = handle {
                // SAFETY: the handle is this process's own and stays open.
                unsafe { SetStdHandle(stream, handle) };
            }
        }
        true
    }

    pub fn leave() {
        for (stream, handle) in STREAMS.into_iter().zip(redirected()) {
            if handle.is_none() {
                // SAFETY: a stream without a handle reads as empty and drops
                // what is written to it.
                unsafe { SetStdHandle(stream, null_mut()) };
            }
        }
        // SAFETY: no stream uses the terminal any more.
        unsafe { FreeConsole() };
    }

    pub fn message_box_without_stderr(message: &str) {
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        // SAFETY: both texts are NUL-terminated and outlive the call.
        unsafe {
            if GetStdHandle(STD_ERROR_HANDLE).is_null() {
                MessageBoxW(null_mut(), wide(message).as_ptr(), wide("Dunnock").as_ptr(), MB_OK | MB_ICONERROR);
            }
        }
    }
}
