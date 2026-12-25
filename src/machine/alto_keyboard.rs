//! The Alto keyboard, mouse buttons and five-finger keyset, which the
//! Dolphin and the Dorado have as well: where each host key is in its four
//! words or in UTILIN (177030B), and what it is called.

use crate::input::{Key, MouseButton};

/// The address of the first of the keyboard's four words.
pub const KEYBOARD: u32 = 0o177034;

/// The host key standing for the keyboard's boot button.
pub const BOOT_KEY: Key = Key::Pause;

/// What a host key is on the keyboard, for Help ▸ Keyboard: "" for
/// the key printed on the host key.
pub fn key_label(k: Key) -> Option<&'static str> {
    use Key::*;
    let k = k.without_keypad();
    if k == BOOT_KEY {
        return Some("BOOT\nbutton");
    }
    if let Some(i) = KEYSET_KEYS.iter().position(|&p| p == k) {
        return Some(["KEYSET\n0", "KEYSET\n1", "KEYSET\n2", "KEYSET\n3", "KEYSET\n4"][i]);
    }
    alto_key(k)?;
    Some(match k {
        Insert | F4 => "LF",
        Backspace => "BS",
        F1 => "BLANK\nTOP",
        F2 => "BLANK\nMIDDLE",
        F3 => "BLANK\nBOTTOM",
        F10 => "FL3",
        F11 => "FL4",
        F12 => "FR5",
        Escape => "ESC",
        Tab => "TAB",
        LCtrl | RCtrl => "CTRL",
        LShift | RShift => "SHIFT",
        Return => "RETURN",
        Backquote => "←",
        Delete => "DEL",
        CapsLock => "LOCK",
        _ => "",
    })
}

/// The key that types `c`, and whether with Shift: as `Key::from_char`,
/// but the Alto has `~` over 6 and the up arrow, which is its `^`, over the
/// left arrow. It has no backquote (seen in BravoX and Cedar).
pub fn key_for(c: char) -> Option<(Key, bool)> {
    match c {
        '~' => Some((Key::Num6, true)),
        '^' | '↑' => Some((Key::Backquote, true)),
        '`' => None,
        _ => Key::from_char(c),
    }
}

/// Alto keyboard word and bit (MSB = 0) for a host key. FL3, FL4 and FR5
/// are on the larger ADL keyboard only (Alto HM figure 6).
pub fn alto_key(k: Key) -> Option<(usize, u8)> {
    use Key::*;
    Some(match k.without_keypad() {
        Num5 => (0, 0), Num4 => (0, 1), Num6 => (0, 2), E => (0, 3), Num7 => (0, 4), D => (0, 5),
        U => (0, 6), V => (0, 7), Num0 => (0, 8), K => (0, 9), Minus => (0, 10), P => (0, 11),
        Slash => (0, 12), Backslash => (0, 13), Insert | F4 => (0, 14), Backspace => (0, 15),
        Num3 => (1, 0), Num2 => (1, 1), W => (1, 2), Q => (1, 3), S => (1, 4), A => (1, 5),
        Num9 => (1, 6), I => (1, 7), X => (1, 8), O => (1, 9), L => (1, 10), Comma => (1, 11),
        Quote => (1, 12), RBracket => (1, 13), F2 => (1, 14), F1 => (1, 15),
        Num1 => (2, 0), Escape => (2, 1), Tab => (2, 2), F => (2, 3), LCtrl | RCtrl => (2, 4),
        C => (2, 5), J => (2, 6), B => (2, 7), Z => (2, 8), LShift => (2, 9), Period => (2, 10),
        Semicolon => (2, 11), Return => (2, 12), Backquote => (2, 13), Delete => (2, 14),
        R => (3, 0), T => (3, 1), G => (3, 2), Y => (3, 3), H => (3, 4), Num8 => (3, 5),
        N => (3, 6), M => (3, 7), CapsLock => (3, 8), Space => (3, 9), LBracket => (3, 10),
        Equals => (3, 11), RShift => (3, 12), F3 => (3, 13),
        F10 => (2, 15), F11 => (3, 14), F12 => (3, 15),
        _ => return None,
    })
}

/// The numbers in `key_id` of the keyset's first paddle and the boot button,
/// after the keyboard's four words.
pub const KEYSET_ID: u16 = 64;
pub const BOOT_ID: u16 = 80;

/// The number of the key a host key presses: 16 times its word plus its bit
/// on the keyboard, or its paddle or the boot button.
pub fn key_id(k: Key) -> Option<u16> {
    if k == BOOT_KEY {
        return Some(BOOT_ID);
    }
    if let Some(i) = KEYSET_KEYS.iter().position(|&p| p == k) {
        return Some(KEYSET_ID + i as u16);
    }
    alto_key(k).map(|(word, bit)| word as u16 * 16 + u16::from(bit))
}

/// The host keys standing for the keyset's five paddles, leftmost first.
/// F5-F9 are a row of five that the keyboard itself leaves free.
pub const KEYSET_KEYS: [Key; 5] = [Key::F5, Key::F6, Key::F7, Key::F8, Key::F9];

/// The UTILIN (177030B) bit for a keyset paddle's host key: key 0, the
/// leftmost, is bit 8 and key 4 bit 12, MSB = 0 (Alto HM 5.3).
pub fn keyset_bit(k: Key) -> Option<u16> {
    let i = KEYSET_KEYS.iter().position(|&p| p == k)?;
    Some(0x80 >> i)
}

/// The UTILIN bit for a mouse button: red (left) bit 13, blue (right) bit
/// 14, yellow (middle) bit 15 (Alto HM 5.2).
pub fn mouse_bit(b: MouseButton) -> u16 {
    match b {
        MouseButton::Left => 4,
        MouseButton::Right => 2,
        MouseButton::Middle => 1,
    }
}

/// Press (clear) or release (set) `mask` in an active-low word.
pub fn press(word: &mut u16, mask: u16, down: bool) {
    if down {
        *word &= !mask;
    } else {
        *word |= mask;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyset_paddles_are_utilin_bits_8_to_12_leftmost_first() {
        let bits: Vec<u16> = KEYSET_KEYS.iter().filter_map(|&k| keyset_bit(k)).collect();
        assert_eq!(bits, [0o200, 0o100, 0o40, 0o20, 0o10]);
    }

    #[test]
    fn the_alto_types_its_own_arrows_and_tilde() {
        assert_eq!(key_for('^'), Some((Key::Backquote, true)));
        assert_eq!(key_for('←'), Some((Key::Backquote, false)));
        assert_eq!(key_for('~'), Some((Key::Num6, true)));
        assert_eq!(key_for('`'), None);
        for c in (' '..='~').filter(|&c| c != '`') {
            assert!(key_for(c).is_some_and(|(k, _)| alto_key(k).is_some()), "{c}");
        }
    }

    #[test]
    fn keyset_keys_are_free_on_the_keyboard_and_labelled() {
        for k in KEYSET_KEYS {
            assert_eq!(alto_key(k), None, "{k:?}");
            assert!(key_label(k).is_some_and(|l| l.starts_with("KEYSET")), "{k:?}");
        }
    }
}
