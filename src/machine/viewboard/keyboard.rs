//! TCALLEE's keyboard monitor (kbdmon.c): PC scan codes to the Level V
//! keyboard bitmap Mesa polls in the IORegion.
//!
//! The tables are TCALLEE's built-in ones (DS:2092h, 1DF2h, 1BC2h; no
//! KBDMAP.DAT ships with XGV-PC), giving each scan code's Level V key
//! number; 0x80 marks the one toggle key (CapsLock, the Lock key) and 0xFF
//! an unmapped code.  The monitor sees set-1 scan codes with E0/E1
//! prefixes; any key pressed while Ctrl or Alt is held goes to OS/2
//! instead, and Ctrl and Alt themselves are not mapped.

use crate::input::Key;

/// No prefix.
pub const KBD_A: [u8; 128] = [
    0xFF, 0x4D, 0x30, 0x21, 0x20, 0x11, 0x10, 0x12, 0x14, 0x45, 0x26, 0x18, 0x1A, 0x4B, 0x1F, 0x32,
    0x23, 0x22, 0x13, 0x40, 0x41, 0x43, 0x16, 0x27, 0x29, 0x1B, 0x4A, 0x2D, 0x3C, 0xFF, 0x25, 0x24,
    0x15, 0x33, 0x42, 0x44, 0x36, 0x19, 0x2A, 0x3B, 0x07, 0x01, 0x39, 0x6C, 0x38, 0x28, 0x35, 0x17,
    0x37, 0x46, 0x47, 0x2B, 0x3A, 0x1C, 0x4C, 0x0A, 0xFF, 0x49, 0xC8, 0x61, 0x63, 0x64, 0x03, 0x04,
    0x65, 0x02, 0x68, 0x50, 0x1D, 0x0C, 0x5C, 0x51, 0x52, 0x53, 0x09, 0x54, 0x55, 0x57, 0x08, 0x5E,
    0x05, 0x06, 0x62, 0x69, 0xFF, 0xFF, 0xFF, 0x2F, 0x34, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];

/// After E0.
pub const KBD_B: [u8; 84] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x6A, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x0B, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x1E, 0x2E, 0x59, 0xFF, 0x5D, 0xFF, 0x3F, 0xFF, 0x5A,
    0x4F, 0x4E, 0x5B, 0x3E,
];

/// Level V key names, by key number (for the help text).
pub const LEVEL_V: [&str; 112] = [
    "", "Bullet", "SuperSub", "Case", "Strikeout", "Keypad 2", "Keypad 3", "'", "Keypad +", "Keypad -",
    "Keypad *", "Keypad /", "Keypad Clear", "Point", "Adjust", "Menu", "5", "4", "6", "E", "7", "D", "U",
    "V", "0", "K", "-", "P", "/", "Font", "Same", "BS", "3", "2", "W", "Q", "S", "A", "9", "I", "X", "O",
    "L", ",", "Quote", "]", "Open", "Special", "1", "Tab", "ParaTab", "F", "Props", "C", "J", "B", "Z",
    "Shift", ".", ";", "NewPara", "OpenQuote", "Delete", "Next", "R", "T", "G", "Y", "H", "8", "N", "M",
    "Lock", "Space", "[", "=", "Shift", "Stop", "Move", "Undo", "Margins", "Keypad 7", "Keypad 8",
    "Keypad 9", "Keypad 4", "Keypad 5", "English", "Keypad 6", "Katakana", "Copy", "Find", "Again", "Help",
    "Expand", "Keypad 1", "Diag 2", "Diag 1", "Center", "Keypad 0", "Bold", "Italic", "Underline",
    "Superscript", "Subscript", "Smaller", "Keypad .", "Keypad ,", "LeftShiftAlt", "\"", "Defaults",
    "Hiragana", "RightShiftAlt",
];

/// The PC (set 1) scan code a host key sends: (E0 prefix, code).
pub fn scan_code(k: Key) -> Option<(bool, u8)> {
    use Key::*;
    Some(match k {
        Escape => (false, 0x01), Num1 => (false, 0x02), Num2 => (false, 0x03), Num3 => (false, 0x04),
        Num4 => (false, 0x05), Num5 => (false, 0x06), Num6 => (false, 0x07), Num7 => (false, 0x08),
        Num8 => (false, 0x09), Num9 => (false, 0x0A), Num0 => (false, 0x0B), Minus => (false, 0x0C),
        Equals => (false, 0x0D), Backspace => (false, 0x0E), Tab => (false, 0x0F), Q => (false, 0x10),
        W => (false, 0x11), E => (false, 0x12), R => (false, 0x13), T => (false, 0x14), Y => (false, 0x15),
        U => (false, 0x16), I => (false, 0x17), O => (false, 0x18), P => (false, 0x19),
        LBracket => (false, 0x1A), RBracket => (false, 0x1B), Return => (false, 0x1C), LCtrl => (false, 0x1D),
        A => (false, 0x1E), S => (false, 0x1F), D => (false, 0x20), F => (false, 0x21), G => (false, 0x22),
        H => (false, 0x23), J => (false, 0x24), K => (false, 0x25), L => (false, 0x26),
        Semicolon => (false, 0x27), Quote => (false, 0x28), Backquote => (false, 0x29), LShift => (false, 0x2A),
        Backslash => (false, 0x2B), Z => (false, 0x2C), X => (false, 0x2D), C => (false, 0x2E),
        V => (false, 0x2F), B => (false, 0x30), N => (false, 0x31), M => (false, 0x32), Comma => (false, 0x33),
        Period => (false, 0x34), Slash => (false, 0x35), RShift => (false, 0x36), KpMultiply => (false, 0x37),
        LAlt => (false, 0x38), Space => (false, 0x39), CapsLock => (false, 0x3A), F1 => (false, 0x3B),
        F2 => (false, 0x3C), F3 => (false, 0x3D), F4 => (false, 0x3E), F5 => (false, 0x3F), F6 => (false, 0x40),
        F7 => (false, 0x41), F8 => (false, 0x42), F9 => (false, 0x43), F10 => (false, 0x44),
        NumLock => (false, 0x45), ScrollLock => (false, 0x46), Kp7 => (false, 0x47), Kp8 => (false, 0x48),
        Kp9 => (false, 0x49), KpMinus => (false, 0x4A), Kp4 => (false, 0x4B), Kp5 => (false, 0x4C),
        Kp6 => (false, 0x4D), KpPlus => (false, 0x4E), Kp1 => (false, 0x4F), Kp2 => (false, 0x50),
        Kp3 => (false, 0x51), Kp0 => (false, 0x52), KpPeriod => (false, 0x53), F11 => (false, 0x57),
        F12 => (false, 0x58),
        KpEnter => (true, 0x1C), RCtrl => (true, 0x1D), KpDivide => (true, 0x35), PrintScreen => (true, 0x37),
        RAlt => (true, 0x38), Home => (true, 0x47), Up => (true, 0x48), PageUp => (true, 0x49),
        Left => (true, 0x4B), Right => (true, 0x4D), End => (true, 0x4F), Down => (true, 0x50),
        PageDown => (true, 0x51), Insert => (true, 0x52), Delete => (true, 0x53),
        LMeta | RMeta | Pause | ArrowTab => return None,
    })
}

/// The Level V key (and whether it toggles) for a scan code.
pub fn translate(e0: bool, code: u8) -> Option<(u8, bool)> {
    let v = if e0 { *KBD_B.get(code as usize)? } else { *KBD_A.get(code as usize)? };
    if v == 0xFF {
        None
    } else {
        Some((v & 0x7F, v & 0x80 != 0))
    }
}

/// The Level V key a host key presses (and whether it toggles).
pub fn level_v(k: Key) -> Option<(u8, bool)> {
    let (e0, code) = scan_code(k)?;
    translate(e0, code)
}

/// The key a host key produces, for Help ▸ Keyboard.
pub fn key_label(k: Key) -> Option<&'static str> {
    let (n, _) = level_v(k)?;
    let name = LEVEL_V[n as usize];
    // Keys printed the same on both keyboards show as "".
    let host = format!("{k:?}");
    Some(if name.eq_ignore_ascii_case(&host) { "" } else { name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcallee_tables() {
        assert_eq!(translate(false, 0x10), Some((35, false))); // Q
        assert_eq!(translate(false, 0x12), Some((19, false))); // E
        assert_eq!(translate(false, 0x3A), Some((72, true))); // CapsLock -> Lock, toggle
        assert_eq!(translate(true, 0x53), Some((62, false))); // Delete
        assert_eq!(translate(false, 0x1D), None); // Ctrl
        assert_eq!(LEVEL_V[77], "Stop");
    }
}
