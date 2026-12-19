//! Front-end-neutral key identifiers.  Each machine maps these onto its own
//! keyboard's codes; front ends map host keys onto these.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9,
    Minus, Equals, LBracket, RBracket, Semicolon, Quote, Backquote, Backslash,
    Comma, Period, Slash, Space, Return, Backspace, Tab, Escape, CapsLock,
    LShift, RShift, LCtrl, RCtrl, LAlt, RAlt, LMeta, RMeta,
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Up, Down, Left, Right, Home, End, PageUp, PageDown, Insert, Delete,
    PrintScreen, ScrollLock, Pause, NumLock,
    KpDivide, KpMultiply, KpMinus, KpPlus, KpEnter, KpPeriod,
    Kp0, Kp1, Kp2, Kp3, Kp4, Kp5, Kp6, Kp7, Kp8, Kp9,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

impl Key {
    /// Parse a key name as used on the command line / in scripts (e.g. "F2", "a", "Return").
    pub fn from_name(s: &str) -> Option<Key> {
        use Key::*;
        let up = s.to_ascii_uppercase();
        Some(match up.as_str() {
            "A" => A, "B" => B, "C" => C, "D" => D, "E" => E, "F" => F, "G" => G, "H" => H, "I" => I,
            "J" => J, "K" => K, "L" => L, "M" => M, "N" => N, "O" => O, "P" => P, "Q" => Q, "R" => R,
            "S" => S, "T" => T, "U" => U, "V" => V, "W" => W, "X" => X, "Y" => Y, "Z" => Z,
            "0" => Num0, "1" => Num1, "2" => Num2, "3" => Num3, "4" => Num4,
            "5" => Num5, "6" => Num6, "7" => Num7, "8" => Num8, "9" => Num9,
            "-" | "MINUS" => Minus, "=" | "EQUALS" => Equals, "[" => LBracket, "]" => RBracket,
            ";" => Semicolon, "'" | "QUOTE" => Quote, "`" | "←" | "BACKQUOTE" => Backquote, "\\" => Backslash,
            "," => Comma, "." => Period, "/" => Slash, "SPACE" | " " => Space,
            "RETURN" | "ENTER" => Return, "BACKSPACE" | "BS" => Backspace, "TAB" => Tab, "ESC" | "ESCAPE" => Escape,
            "CAPSLOCK" => CapsLock, "LSHIFT" | "SHIFT" => LShift, "RSHIFT" => RShift,
            "LCTRL" | "CTRL" => LCtrl, "RCTRL" => RCtrl, "LALT" | "ALT" => LAlt, "RALT" => RAlt,
            "LMETA" | "META" | "CMD" | "WIN" => LMeta, "RMETA" => RMeta, "PAUSE" => Pause,
            "F1" => F1, "F2" => F2, "F3" => F3, "F4" => F4, "F5" => F5, "F6" => F6,
            "F7" => F7, "F8" => F8, "F9" => F9, "F10" => F10, "F11" => F11, "F12" => F12,
            "UP" => Up, "DOWN" => Down, "LEFT" => Left, "RIGHT" => Right, "HOME" => Home, "END" => End,
            "PAGEUP" => PageUp, "PAGEDOWN" => PageDown, "INSERT" => Insert, "DELETE" => Delete,
            _ => return None,
        })
    }

    /// The keys of a chord held at power-on, such as "BS RETURN X": names
    /// as `from_name` takes them, separated by spaces, commas or plus signs.
    /// Unknown names are left out.
    pub fn chord(s: &str) -> Vec<Key> {
        s.split([' ', ',', '+']).filter(|k| !k.is_empty()).filter_map(Key::from_name).collect()
    }

    /// US layout plus the Alto arrow key (open quotes on a Dandelion).
    pub fn from_char(c: char) -> Option<(Key, bool)> {
        use Key::*;
        let lower = c.to_ascii_lowercase();
        if lower.is_ascii_lowercase() {
            let k = Key::from_name(&lower.to_string())?;
            return Some((k, c.is_ascii_uppercase()));
        }
        Some(match c {
            '0'..='9' => (Key::from_name(&c.to_string())?, false),
            ')' => (Num0, true), '!' => (Num1, true), '@' => (Num2, true), '#' => (Num3, true),
            '$' => (Num4, true), '%' => (Num5, true), '^' => (Num6, true), '&' => (Num7, true),
            '*' => (Num8, true), '(' => (Num9, true),
            '-' => (Minus, false), '_' => (Minus, true), '=' => (Equals, false), '+' => (Equals, true),
            '[' => (LBracket, false), '{' => (LBracket, true), ']' => (RBracket, false), '}' => (RBracket, true),
            ';' => (Semicolon, false), ':' => (Semicolon, true), '\'' => (Quote, false), '"' => (Quote, true),
            '`' | '←' => (Backquote, false), '~' => (Backquote, true), '\\' => (Backslash, false), '|' => (Backslash, true),
            ',' => (Comma, false), '<' => (Comma, true), '.' => (Period, false), '>' => (Period, true),
            '/' => (Slash, false), '?' => (Slash, true), ' ' => (Space, false), '\n' | '\r' => (Return, false),
            '\t' => (Tab, false),
            _ => return None,
        })
    }
}
