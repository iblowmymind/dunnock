//! The Alto keyboard, which the Dolphin and the Dorado have as well: where
//! each host key is in its four words, and what it is called.

use crate::input::Key;

/// The host key standing for the keyboard's boot button.
pub const BOOT_KEY: Key = Key::Pause;

/// What a host key is on the keyboard, for Help ▸ Keyboard: "" for
/// the key printed on the host key.
pub fn key_label(k: Key) -> Option<&'static str> {
    use Key::*;
    if k == BOOT_KEY {
        return Some("BOOT\nbutton");
    }
    alto_key(k)?;
    Some(match k {
        Insert | F4 => "LF",
        Backspace => "BS",
        F1 => "BLANK\nTOP",
        F2 => "BLANK\nMIDDLE",
        F3 => "BLANK\nBOTTOM",
        Escape => "ESC",
        Tab => "TAB",
        LCtrl | RCtrl => "CTRL",
        LShift | RShift => "SHIFT",
        Return | KpEnter => "RETURN",
        Backquote => "←",
        Delete => "DEL",
        CapsLock => "LOCK",
        _ => "",
    })
}

/// Alto keyboard word and bit (MSB = 0) for a host key.
pub fn alto_key(k: Key) -> Option<(usize, u8)> {
    use Key::*;
    Some(match k {
        Num5 => (0, 0), Num4 => (0, 1), Num6 => (0, 2), E => (0, 3), Num7 => (0, 4), D => (0, 5),
        U => (0, 6), V => (0, 7), Num0 => (0, 8), K => (0, 9), Minus => (0, 10), P => (0, 11),
        Slash => (0, 12), Backslash => (0, 13), Insert | F4 => (0, 14), Backspace => (0, 15),
        Num3 => (1, 0), Num2 => (1, 1), W => (1, 2), Q => (1, 3), S => (1, 4), A => (1, 5),
        Num9 => (1, 6), I => (1, 7), X => (1, 8), O => (1, 9), L => (1, 10), Comma => (1, 11),
        Quote => (1, 12), RBracket => (1, 13), F2 => (1, 14), F1 => (1, 15),
        Num1 => (2, 0), Escape => (2, 1), Tab => (2, 2), F => (2, 3), LCtrl | RCtrl => (2, 4),
        C => (2, 5), J => (2, 6), B => (2, 7), Z => (2, 8), LShift => (2, 9), Period => (2, 10),
        Semicolon => (2, 11), Return | KpEnter => (2, 12), Backquote => (2, 13), Delete => (2, 14),
        R => (3, 0), T => (3, 1), G => (3, 2), Y => (3, 3), H => (3, 4), Num8 => (3, 5),
        N => (3, 6), M => (3, 7), CapsLock => (3, 8), Space => (3, 9), LBracket => (3, 10),
        Equals => (3, 11), RShift => (3, 12), F3 => (3, 13),
        _ => return None,
    })
}
