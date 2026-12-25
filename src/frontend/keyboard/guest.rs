//! The emulated machines' own keyboards, drawn as they were built.

use crate::machine::Model;
use eframe::egui::{Rect, pos2, vec2};

/// One key of a machine's keyboard: what is printed on it (lines separated
/// by \n), its number (`machine::key_id`) and its place in key units.
pub struct GuestKey {
    pub legend: &'static str,
    pub id: u16,
    pub place: Rect,
}

#[derive(Default)]
struct Board(Vec<GuestKey>);

impl Board {
    fn key(&mut self, x: f32, y: f32, w: f32, h: f32, legend: &'static str, id: u16) {
        self.0.push(GuestKey { legend, id, place: Rect::from_min_size(pos2(x, y), vec2(w, h)) });
    }

    /// Keys of one unit's height side by side from `x`: (legend, number, width).
    fn row(&mut self, mut x: f32, y: f32, keys: &[(&'static str, u16, f32)]) {
        for &(legend, id, w) in keys {
            self.key(x, y, w, 1.0, legend, id);
            x += w;
        }
    }

    /// As `row`, for keys one unit wide.
    fn letters(&mut self, x: f32, y: f32, keys: &[(&'static str, u16)]) {
        for (i, &(legend, id)) in keys.iter().enumerate() {
            self.key(x + i as f32, y, 1.0, 1.0, legend, id);
        }
    }
}

/// The keyboard of `model`; None for the ViewBoards, whose keyboard is the
/// PC's own.
pub fn keyboard(model: Model) -> Option<Vec<GuestKey>> {
    let board = match model {
        Model::Dandelion => star(),
        Model::Daybreak | Model::Duke => daybreak(),
        Model::Alto | Model::Dolphin | Model::Dorado => alto(),
        Model::X860 => x860(),
        Model::ViewBoard(_) => return None,
    };
    Some(board.0)
}

/// The 8010's, also the 1108's: bitsavers' photograph of a 1108 keyboard
/// and its 8010 key code chart.
fn star() -> Board {
    let mut b = Board::default();
    b.row(4.25, 0.0, &[
        ("CENTER", 0x1d, 1.5), ("BOLD", 0x1c, 1.5), ("ITALICS", 0x1b, 1.5), ("UNDER-\nLINE", 0x1a, 1.5),
        ("SUPER-\nSCRIPT", 0x16, 1.5), ("SUB-\nSCRIPT", 0x14, 1.5), ("LARGER/\nSMALLER", 0x13, 1.5), ("DEFAULTS", 0x12, 1.5),
    ]);
    b.row(0.0, 1.5, &[("AGAIN", 0x3a, 1.0), ("DELETE", 0x3b, 1.5)]);
    b.row(0.0, 2.5, &[("FIND", 0x39, 1.0), ("COPY", 0x19, 1.5)]);
    b.row(0.0, 3.5, &[("SAME", 0x38, 1.0), ("MOVE", 0x18, 1.5)]);
    b.row(0.0, 4.5, &[("OPEN", 0x37, 1.0), ("PROP'S", 0x17, 1.5)]);
    b.letters(3.0, 1.5, &[
        ("TAB", 0x7d), ("1", 0x7c), ("2", 0x7b), ("3", 0x7a), ("4", 0x79), ("5", 0x78), ("6", 0x77),
        ("7", 0x76), ("8", 0x75), ("9", 0x74), ("0", 0x73), ("-", 0x72), ("=", 0x71),
    ]);
    b.key(16.0, 1.5, 1.5, 1.0, "BACK\nSPACE", 0x70);
    b.key(3.0, 2.5, 1.5, 1.0, "PARA\nTAB", 0x6d);
    b.letters(4.5, 2.5, &[
        ("Q", 0x6c), ("W", 0x6b), ("E", 0x6a), ("R", 0x69), ("T", 0x68), ("Y", 0x67), ("U", 0x66), ("I", 0x65),
        ("O", 0x64), ("P", 0x63), ("[", 0x62), ("]", 0x61),
    ]);
    b.key(16.5, 2.5, 1.0, 2.0, "RETURN", 0x50);
    b.key(3.0, 3.5, 1.5, 1.0, "LOCK", 0x5e);
    b.letters(4.5, 3.5, &[
        ("A", 0x5c), ("S", 0x5b), ("D", 0x5a), ("F", 0x59), ("G", 0x58), ("H", 0x57), ("J", 0x56), ("K", 0x55),
        ("L", 0x54), (";", 0x53), ("'", 0x52), ("`", 0x51),
    ]);
    b.key(3.0, 4.5, 2.0, 1.0, "SHIFT", 0x5f);
    b.letters(5.0, 4.5, &[
        ("Z", 0x4c), ("X", 0x4b), ("C", 0x4a), ("V", 0x49), ("B", 0x48), ("N", 0x47), ("M", 0x46), (",", 0x45),
        (".", 0x44), ("/", 0x43),
    ]);
    b.key(15.0, 4.5, 2.5, 1.0, "SHIFT", 0x42);
    b.key(6.0, 5.5, 8.5, 1.0, "SPACE", 0x36);
    b.key(18.0, 1.5, 1.0, 2.0, "SKIP/\nNEXT", 0x22);
    b.key(19.0, 1.5, 1.5, 1.0, "HELP", 0x23);
    b.key(20.5, 1.5, 1.0, 2.0, "UNDO", 0x15);
    b.key(19.0, 2.5, 1.5, 1.0, "MARGINS", 0x24);
    b.key(18.0, 3.5, 1.0, 2.0, "DEF'N/\nEXPAND", 0x30);
    b.key(19.0, 3.5, 1.5, 1.0, "FONT", 0x33);
    b.key(20.5, 3.5, 1.0, 2.0, "STOP", 0x35);
    b.key(19.0, 4.5, 1.5, 1.0, "KEYBOARD", 0x32);
    b
}

/// The 6085's, with the 1186's legend in brackets where it differs:
/// bitsavers' photograph of a 1186 keyboard, the 1186 User's Guide.
fn daybreak() -> Board {
    let mut b = Board::default();
    b.row(3.0, 0.0, &[("CENTER", 99, 1.35), ("BOLD", 100, 1.35), ("ITALIC", 101, 1.35), ("CASE", 102, 1.35)]);
    b.row(9.1, 0.0, &[("STRIKE-\nOUT", 103, 1.35), ("UNDER-\nLINE", 104, 1.35), ("SUPER/\nSUB", 105, 1.35), ("LARGER/\nSMALLER", 106, 1.35)]);
    b.row(15.05, 0.0, &[("MARGINS", 107, 1.35), ("FONT\n(LOOKS)", 108, 1.35)]);
    b.row(0.0, 1.5, &[("STOP", 84, 1.0), ("DELETE", 85, 1.5)]);
    b.row(0.0, 2.5, &[("UNDO", 86, 1.0), ("AGAIN", 87, 1.5)]);
    b.row(0.0, 3.5, &[("FIND", 88, 1.0), ("COPY", 89, 1.5)]);
    b.row(0.0, 4.5, &[("SAME", 91, 1.0), ("MOVE", 92, 1.5)]);
    b.row(0.0, 5.5, &[("OPEN\n(HELP)", 93, 1.0), ("PROPS\n(EDIT)", 94, 1.5)]);
    b.letters(3.0, 1.5, &[
        ("ESC", 4), ("1", 5), ("2", 6), ("3", 7), ("4", 8), ("5", 9), ("6", 10), ("7", 11), ("8", 12), ("9", 13),
        ("0", 14), ("-", 15), ("=", 16),
    ]);
    b.key(16.0, 1.5, 1.75, 1.0, "BACK\nSPACE", 17);
    b.key(3.0, 2.5, 1.5, 1.0, "TAB", 18);
    b.letters(4.5, 2.5, &[
        ("Q", 19), ("W", 20), ("E", 21), ("R", 22), ("T", 23), ("Y", 24), ("U", 25), ("I", 26), ("O", 27), ("P", 28),
        ("[", 29), ("]", 30),
    ]);
    b.key(16.75, 2.5, 1.0, 2.0, "RETURN", 31);
    b.key(3.0, 3.5, 1.75, 1.0, "LOCK", 109);
    b.letters(4.75, 3.5, &[
        ("A", 33), ("S", 34), ("D", 35), ("F", 36), ("G", 37), ("H", 38), ("J", 39), ("K", 40), ("L", 41),
        (";", 42), ("'", 43), ("\\\n(`)", 44),
    ]);
    b.key(3.0, 4.5, 2.25, 1.0, "SHIFT", 45);
    b.letters(5.25, 4.5, &[
        ("Z", 47), ("X", 48), ("C", 49), ("V", 50), ("B", 51), ("N", 52), ("M", 53), (",", 54), (".", 55), ("/", 56),
    ]);
    b.key(15.25, 4.5, 2.5, 1.0, "SHIFT", 57);
    b.row(3.0, 5.5, &[("META", 46, 1.5), ("KEYBOARD", 58, 1.5), ("SPACE", 61, 9.75), ("EXPAND", 63, 2.0)]);
    b.letters(18.25, 1.5, &[("+", 64), ("−", 65), ("×", 66), ("÷", 67)]);
    b.letters(18.25, 2.5, &[("CLEAR\n(DO IT)", 68), ("7", 69), ("8", 70), ("9", 71)]);
    b.key(18.25, 3.5, 1.0, 2.0, "NEXT", 72);
    b.letters(19.25, 3.5, &[("4", 73), ("5", 74), ("6", 75)]);
    b.letters(19.25, 4.5, &[("1", 77), ("2", 78), ("3", 79)]);
    b.row(18.25, 5.5, &[("0", 80, 2.0), (".", 82, 1.0), (",", 83, 1.0)]);
    b
}

/// The 860's: bitsavers' photograph of one.
fn x860() -> Board {
    let mut b = Board::default();
    b.row(0.0, 0.0, &[("FORMAT", 0x2a, 1.5), ("DEL", 0x3a, 1.0), ("INDEX\n↧", 0x3b, 1.0)]);
    b.row(0.0, 1.0, &[("PROGRAM", 0x29, 1.5), ("COPY", 0x39, 1.0)]);
    b.row(0.0, 2.0, &[("SEARCH", 0x28, 1.5), ("MOVE", 0x38, 1.0)]);
    b.row(0.0, 3.0, &[("STORE", 0x27, 1.5), ("RPLCE", 0x37, 1.0)]);
    b.letters(4.0, 0.0, &[
        ("TAB\n→", 0x7d), ("1", 0x7c), ("2", 0x7b), ("3", 0x7a), ("4", 0x79), ("5", 0x78), ("6", 0x77), ("7", 0x76),
        ("8", 0x75), ("9", 0x74), ("0", 0x73), ("-", 0x72), ("=", 0x71),
    ]);
    b.key(17.0, 0.0, 1.5, 1.0, "BACK\nSPACE", 0x70);
    b.key(4.0, 1.0, 1.5, 1.0, "INDENT\n⇒", 0x6d);
    b.letters(5.5, 1.0, &[
        ("Q", 0x6c), ("W", 0x6b), ("E", 0x6a), ("R", 0x69), ("T", 0x68), ("Y", 0x67), ("U", 0x66), ("I", 0x65), ("O", 0x64),
        ("P", 0x63), ("° ¼\n! ½", 0x62), ("[\n]", 0x61),
    ]);
    b.key(17.5, 1.0, 1.0, 2.0, "RETURN", 0x50);
    b.key(4.0, 2.0, 1.75, 1.0, "LOCK", 0x5e);
    b.letters(5.75, 2.0, &[
        ("A", 0x5c), ("S", 0x5b), ("D", 0x5a), ("F", 0x59), ("G", 0x58), ("H", 0x57), ("J", 0x56), ("K", 0x55), ("L", 0x54),
        (";", 0x53), ("'", 0x52),
    ]);
    b.key(4.0, 3.0, 2.25, 1.0, "SHIFT", 0x5f);
    b.letters(6.25, 3.0, &[
        ("Z", 0x4c), ("X", 0x4b), ("C", 0x4a), ("V", 0x49), ("B", 0x48), ("N", 0x47), ("M", 0x46), (",", 0x45), (".", 0x44), ("/", 0x43),
    ]);
    b.key(16.25, 3.0, 2.25, 1.0, "SHIFT", 0x42);
    b.row(6.75, 4.0, &[("CODE", 0x3c, 1.5), ("SPACE", 0x36, 6.0), ("CODE", 0x2d, 1.5)]);
    b.row(19.0, 0.0, &[("MARK", 0x22, 1.0), ("PARA", 0x23, 1.5), ("PAGE", 0x25, 1.0)]);
    b.row(19.0, 1.0, &[("UND", 0x20, 1.0), ("LINE", 0x24, 1.5)]);
    b.key(21.5, 1.0, 1.0, 2.0, "ACCPT", 0x34);
    b.row(19.0, 2.0, &[("SCROLL", 0x30, 1.0), ("WORD", 0x33, 1.5)]);
    b.row(19.0, 3.0, &[("RVRSE", 0x31, 1.0), ("CHAR", 0x32, 1.5), ("STOP", 0x35, 1.0)]);
    b
}

/// The Alto II's Microswitch keyboard, as Xerox drawing 217166 has it: the
/// three keys at the right are blank. To its right, the boot button, the
/// five-finger keyset and the three keys only the ADL keyboard has.
fn alto() -> Board {
    const fn bit(word: u16, bit: u16) -> u16 {
        word * 16 + bit
    }
    let mut b = Board::default();
    b.letters(0.75, 0.0, &[
        ("ESC", bit(2, 1)), ("1", bit(2, 0)), ("2", bit(1, 1)), ("3", bit(1, 0)), ("4", bit(0, 1)), ("5", bit(0, 0)),
        ("6", bit(0, 2)), ("7", bit(0, 4)), ("8", bit(3, 5)), ("9", bit(1, 6)), ("0", bit(0, 8)), ("-", bit(0, 10)),
        ("=", bit(3, 11)), ("\\", bit(0, 13)), ("LF", bit(0, 14)), ("DEL", bit(2, 14)),
    ]);
    b.key(0.25, 1.0, 2.0, 1.0, "TAB", bit(2, 2));
    b.letters(2.25, 1.0, &[
        ("Q", bit(1, 3)), ("W", bit(1, 2)), ("E", bit(0, 3)), ("R", bit(3, 0)), ("T", bit(3, 1)), ("Y", bit(3, 3)),
        ("U", bit(0, 6)), ("I", bit(1, 7)), ("O", bit(1, 9)), ("P", bit(0, 11)), ("[", bit(3, 10)), ("]", bit(1, 13)),
        ("←", bit(2, 13)), ("BS", bit(0, 15)), ("", bit(1, 15)),
    ]);
    b.key(0.5, 2.0, 2.0, 1.0, "CTRL", bit(2, 4));
    b.letters(2.5, 2.0, &[
        ("A", bit(1, 5)), ("S", bit(1, 4)), ("D", bit(0, 5)), ("F", bit(2, 3)), ("G", bit(3, 2)), ("H", bit(3, 4)),
        ("J", bit(2, 6)), ("K", bit(0, 9)), ("L", bit(1, 10)), (";", bit(2, 11)), ("'", bit(1, 12)),
    ]);
    b.row(13.5, 2.0, &[("RETURN", bit(2, 12), 2.0), ("", bit(1, 14), 1.0)]);
    b.row(0.0, 3.0, &[("LOCK", bit(3, 8), 1.0), ("SHIFT", bit(2, 9), 2.0)]);
    b.letters(3.0, 3.0, &[
        ("Z", bit(2, 8)), ("X", bit(1, 8)), ("C", bit(2, 5)), ("V", bit(0, 7)), ("B", bit(2, 7)), ("N", bit(3, 6)),
        ("M", bit(3, 7)), (",", bit(1, 11)), (".", bit(2, 10)), ("/", bit(0, 12)),
    ]);
    b.row(13.0, 3.0, &[("SHIFT", bit(3, 12), 2.0), ("", bit(3, 13), 1.0)]);
    b.key(3.5, 4.0, 8.75, 1.0, "SPACE", bit(3, 9));
    b.letters(18.0, 4.0, &[("FL3", bit(2, 15)), ("FL4", bit(3, 14)), ("FR5", bit(3, 15))]);
    b.key(18.0, 0.0, 1.5, 1.0, "BOOT", crate::machine::alto_keyboard::BOOT_ID);
    for (i, legend) in ["KEYSET\n0", "KEYSET\n1", "KEYSET\n2", "KEYSET\n3", "KEYSET\n4"].into_iter().enumerate() {
        b.key(18.0 + i as f32, 1.5, 1.0, 2.0, legend, crate::machine::alto_keyboard::KEYSET_ID + i as u16);
    }
    b
}
