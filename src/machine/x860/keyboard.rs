//! The 860's keyboard.  It sends one code for each key, with bit 7 set when
//! the key comes up; the codes are the 8010's, whose keyboard descends from
//! this one.  Which key each code is comes from the table the software
//! keeps at FD00.

use crate::input::Key;

pub const KEY_UP: u8 = 0x80;

/// A key of the 860: its code, and its name where the host key says
/// something else.
struct Mapped(u8, &'static str);

fn map(key: Key) -> Option<Mapped> {
    use Key::*;
    // The numeric keypad types the main keys, but its Enter is ACCPT.
    Some(match if key == KpEnter { key } else { key.without_keypad() } {
        A => Mapped(0x5c, ""), B => Mapped(0x48, ""), C => Mapped(0x4a, ""), D => Mapped(0x5a, ""), E => Mapped(0x6a, ""),
        F => Mapped(0x59, ""), G => Mapped(0x58, ""), H => Mapped(0x57, ""), I => Mapped(0x65, ""), J => Mapped(0x56, ""),
        K => Mapped(0x55, ""), L => Mapped(0x54, ""), M => Mapped(0x46, ""), N => Mapped(0x47, ""), O => Mapped(0x64, ""),
        P => Mapped(0x63, ""), Q => Mapped(0x6c, ""), R => Mapped(0x69, ""), S => Mapped(0x5b, ""), T => Mapped(0x68, ""),
        U => Mapped(0x66, ""), V => Mapped(0x49, ""), W => Mapped(0x6b, ""), X => Mapped(0x4b, ""), Y => Mapped(0x67, ""),
        Z => Mapped(0x4c, ""),
        Num1 => Mapped(0x7c, ""), Num2 => Mapped(0x7b, ""), Num3 => Mapped(0x7a, ""), Num4 => Mapped(0x79, ""),
        Num5 => Mapped(0x78, ""), Num6 => Mapped(0x77, ""), Num7 => Mapped(0x76, ""), Num8 => Mapped(0x75, ""),
        Num9 => Mapped(0x74, ""), Num0 => Mapped(0x73, ""),
        Minus => Mapped(0x72, ""), Equals => Mapped(0x71, ""), Backspace => Mapped(0x70, "BACK\nSPACE"),
        Backquote | ArrowTab => Mapped(0x7d, "TAB\n→"), Tab => Mapped(0x6d, "INDENT\n⇒"),
        LBracket => Mapped(0x62, "° ¼\n! ½"), RBracket => Mapped(0x61, "[\n]"),
        Semicolon => Mapped(0x53, ""), Quote => Mapped(0x52, ""), Return => Mapped(0x50, "RETURN"),
        Comma => Mapped(0x45, ""), Period => Mapped(0x44, ""), Slash => Mapped(0x43, ""), Space => Mapped(0x36, ""),
        LShift => Mapped(0x5f, "SHIFT"), RShift => Mapped(0x42, "SHIFT"), CapsLock => Mapped(0x5e, "LOCK"),
        LCtrl | LAlt => Mapped(0x3c, "CODE"), RCtrl => Mapped(0x2d, "CODE"),
        // The keys left of the main block.
        F1 => Mapped(0x2a, "FORMAT"), F2 => Mapped(0x29, "PROGRAM"), F3 => Mapped(0x28, "SEARCH"), F4 => Mapped(0x27, "STORE"),
        Delete => Mapped(0x3a, "DEL"), F5 => Mapped(0x39, "COPY"), F6 => Mapped(0x38, "MOVE"), F7 => Mapped(0x37, "RPLCE"),
        Home => Mapped(0x3b, "INDEX\n↧"),
        // Those right of it.
        F8 => Mapped(0x22, "MARK"), F9 => Mapped(0x23, "PARA"), F10 => Mapped(0x24, "LINE"), F11 => Mapped(0x33, "WORD"), F12 => Mapped(0x32, "CHAR"),
        PageUp => Mapped(0x25, "PAGE"), PageDown => Mapped(0x30, "SCROLL"), End | Insert => Mapped(0x20, "UND"),
        RAlt => Mapped(0x31, "RVRSE"), Backslash | KpEnter => Mapped(0x34, "ACCPT"), Escape => Mapped(0x35, "STOP"),
        _ => return None,
    })
}

pub fn code(key: Key) -> Option<u8> {
    map(key).map(|m| m.0)
}

/// For Help ▸ Keyboard.  The arrow keys are a finger on the CAT.
pub fn key_label(key: Key) -> Option<&'static str> {
    match key {
        Key::Up | Key::Down | Key::Left | Key::Right => Some("CAT"),
        _ => map(key).map(|m| m.1),
    }
}

/// The key that types `c`, and whether with SHIFT.
pub fn key_for(c: char) -> Option<(Key, bool)> {
    match c {
        ']' => Some((Key::RBracket, false)),
        '[' => Some((Key::RBracket, true)),
        '½' => Some((Key::LBracket, false)),
        '¼' => Some((Key::LBracket, true)),
        '¢' => Some((Key::Num6, true)),
        // No key of the 860 types these.
        '{' | '}' | '<' | '>' | '\\' | '|' | '^' | '~' | '`' | '←' => None,
        _ => Key::from_char(c),
    }
}
