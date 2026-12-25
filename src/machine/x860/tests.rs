//! The machine with discs made up here: none of Xerox's software is in the
//! repository.

use std::path::Path;
use super::*;
use crate::host::media::floppy::{Mode, Track};
use crate::machine::Model;

/// Put the CRC a program's sector ends in.
fn seal(sector: &mut [u8]) {
    let crc = boot::crc(&sector[..510]);
    sector[510..].copy_from_slice(&crc.to_be_bytes());
}

/// A system disc whose program is these load records, over as many sectors
/// as they take from cylinder 1, sector 4 on.
fn system_disc(records: &[u8]) -> FloppyImage {
    let mut disc = FloppyImage::blank(Path::new("test.imd"), 0);
    let last = records.chunks(502).count() - 1;
    let mut chunks = records.chunks(502).enumerate();
    disc.set_track(0, 0, Track::formatted(Mode::Fm500, 0, 0, 26, 128, 0x40));
    for cylinder in 1..77 {
        let mut track = Track::formatted(Mode::Fm500, cylinder, 0, 8, 512, 0);
        if cylinder == 1 {
            for (sector, (i, chunk)) in track.sectors[3..].iter_mut().zip(&mut chunks) {
                let data = &mut sector.data;
                let ends = u8::from(i == last);
                data[..8].copy_from_slice(&[4, 0, 0, 1, sector.r + 1, 0x28, ends, 0xff]);
                data[8..8 + chunk.len()].copy_from_slice(chunk);
                seal(data);
            }
        }
        disc.set_track(usize::from(cylinder), 0, track);
    }
    assert!(chunks.next().is_none(), "the program is too long for this helper");
    // Nothing the tests make is written to a file.
    disc.modified = false;
    disc
}

/// Records that load `code` at 4000 and start it there.
fn records(code: &[u8]) -> Vec<u8> {
    let mut records = vec![0x09, 0x40, 0x00];
    for part in code.chunks(200) {
        records.extend([0x03, part.len() as u8]);
        records.extend(part);
    }
    records.extend([0x08, 0x40, 0x00, 0x10]);
    records
}

fn machine() -> X860 {
    X860::new(&Config { model: Model::X860, fast_disks: true, ..Config::default() }).unwrap()
}

fn machine_with(disc: FloppyImage) -> X860 {
    let mut m = machine();
    m.hw.discs.insert(0, Some(disc)).unwrap();
    m.reset();
    m
}

fn hardware() -> Hardware {
    Hardware::new(Ethernet::new(Box::new(crate::host::net::NullLink), [0; 6]), Page::Full)
}

const HALT: u8 = 0x76;

#[test]
fn a_system_disc_starts_and_draws_on_the_page() {
    let mut code = Vec::new();
    let mut out = |port: u8, v: u8| code.extend([0x3e, v, 0xd3, port]);
    // DMA channel 1 of the first chip: 16 bytes from 4100.
    for (port, v) in [(0xbd, 0), (0xb2, 0x00), (0xb2, 0x41), (0xb3, 15), (0xb3, 0), (0xba, 1)] {
        out(port, v);
    }
    // To video address 0210, which becomes the first row.
    for (port, v) in [(0x58, 0x10), (0x5a, 0x1b), (0x58, 0x82), (0x5a, 0x1a), (0x52, 0xa3), (0x57, 0x10), (0x58, 0x02), (0x54, 0x0b)] {
        out(port, v);
    }
    code.push(HALT);
    code.resize(0x100, 0);
    // The row: its next is at 0100, where the zeros of an empty row are.
    code.extend(b"\x08\x01\x00\x00H\x00E\x10L\x00L\x08O\x00\x0f\x00");
    let mut m = machine_with(system_disc(&records(&code)));
    m.run_for(10_000_000);
    assert_eq!(m.screen_text().lines().next(), Some("HELLO-"), "{}", m.status());
    let dark = |m: &X860| m.framebuffer().pixels.iter().filter(|p| **p == crate::video::BLACK).count();
    assert!((50..400).contains(&dark(&m)), "{}", dark(&m));
}

#[test]
fn a_disc_that_cannot_be_started_is_told_on_the_page() {
    let mut m = machine();
    assert!(m.screen_text().contains("Insert a system disc in the left disc station"));
    assert_eq!(m.mp_code(), Some(0), "its own test has passed");
    let good = || system_disc(&records(&[HALT]));
    let mut other = good();
    other.track_mut(1, 0).unwrap().sectors[3].data[5] = 0x80;
    let mut damaged = good();
    damaged.track_mut(1, 0).unwrap().sectors[3].data[100] ^= 1;
    let mut cut = system_disc(&[&records(&[HALT; 600])[..], &[0; 500]].concat());
    cut.track_mut(1, 0).unwrap().sectors.remove(4);
    for (disc, code, why) in [
        (other, 0xe599, "This is not a system disc"),
        (damaged, 0xe100, "Cylinder 1, sector 4 is damaged"),
        (cut, 0xe100, "The program goes on at cylinder 1, sector 5, which cannot be read"),
        (system_disc(&[0x03, 0x00]), 0xe100, "The program on this disc cannot be read"),
    ] {
        m.hw.discs.insert(0, Some(disc)).unwrap();
        m.boot();
        assert!(m.screen_text().contains(why), "{why}: {}", m.screen_text());
        assert_eq!((&m.state, m.mp_code()), (&State::Waiting, Some(code)), "{why}");
    }
    // Then the right one goes in.
    m.hw.discs.insert(0, Some(good())).unwrap();
    m.boot();
    assert_eq!((&m.state, m.mp_code()), (&State::Running, Some(0)));
}

/// As the diagnostics do when they pass: LXI H,9999, CALL 0084, HLT.
#[test]
fn the_diagnostic_panel_keeps_the_code_the_software_shows_until_restart() {
    let mut m = machine_with(system_disc(&records(&[0x31, 0x00, 0x90, 0x21, 0x99, 0x99, 0xcd, 0x84, 0x00, HALT])));
    m.run_for(1_000_000);
    assert_eq!((m.halted(), m.mp_code()), (None, Some(0x9999)));
    assert!(m.status().contains("MP 9999"), "{}", m.status());
    m.reset();
    assert_eq!(m.mp_code(), Some(0));
}

#[test]
fn each_load_record_does_its_part() {
    let mut records = vec![0x09, 0x12, 0x34, 0x03, 2, 0xaa, 0xbb, 0x06, 0x11, 3, 0x07, 0x22, 0x01, 0x02, 0x06, 0x33, 0];
    records.extend([0x08, 0x56, 0x78, 0x10]);
    let program = load(&system_disc(&records)).unwrap();
    assert_eq!(program.entry, 0x5678);
    assert_eq!(program.memory[0x1233..0x123a], [0, 0xaa, 0xbb, 0x11, 0x11, 0x11, 0x22]);
    assert_eq!((program.memory[0x133a], program.memory[0x133b]), (0x22, 0x33));
    assert_eq!((program.memory[0x143a], program.memory[0x143b]), (0x33, 0), "a count of 0 is 256");
}

/// A system disc works only on the machine it was made on, so the machine
/// is that one.
#[test]
fn the_machine_is_the_one_its_system_disc_was_made_on() {
    let mut disc = system_disc(&records(&[HALT]));
    assert_eq!(boot::identity(&disc), None);
    disc.track_mut(66, 0).unwrap().sectors[7].data[40..56].copy_from_slice(b"\xfcX123\xad456789 \xfc2?");
    assert_eq!(boot::identity(&disc), None, "the pattern is not whole");
    disc.track_mut(66, 0).unwrap().sectors[7].data[56] = 0xfc;
    assert_eq!(machine_with(disc).hw.identity, Some(0x2f));
}

#[test]
fn software_that_needs_the_missing_rom_stops_and_says_so() {
    let mut m = machine_with(system_disc(&records(&[0xc3, 0x7e, 0x00])));
    m.run_for(1_000_000);
    assert!(m.halted().is_some_and(|why| why.contains("007E")), "{:?}", m.halted());
    let before = m.now_ns();
    m.run_for(5_000_000);
    assert!(m.now_ns() >= before + 5_000_000, "time goes on");
    m.reset();
    assert_eq!(m.halted(), None);
}

/// The map's registers take the complement of a page, and FFFF is the same
/// byte whatever they say.
#[test]
fn the_map_moves_pages_but_not_the_mode_byte() {
    let mut hw = hardware();
    hw.kernel = true;
    hw.mem_write(0x30c0 + 0x3f, !(0x80 | 0x41));
    assert_eq!(hw.mem_read(0x30c0 + 0x3f), 0xc1);
    hw.mem_write(0xfffe, 0x12);
    hw.mem_write(0xffff, 0x34);
    assert_eq!((hw.memory[0x41 * PAGE + 0x3fe], hw.memory[0xffff], hw.memory[0x41 * PAGE + 0x3ff]), (0x12, 0x34, 0));
    // Kernel mode's memory is not the program's.
    hw.mem_write(0x3000, 0x56);
    hw.kernel = false;
    assert_eq!(hw.mem_read(0x3000), 0);
}

/// Set up DMA channel 0 as the disc driver does.
fn disc_dma(hw: &mut Hardware, address: u16, len: u16) {
    hw.io_write(0xbc, 0);
    for v in address.to_le_bytes() {
        hw.io_write(0xb0, v);
    }
    for v in (len - 1).to_le_bytes() {
        hw.io_write(0xb1, v);
    }
    hw.io_write(0xba, 0);
}

const LEFT: u8 = 0x34;
const RIGHT: u8 = 0x14;
const SECOND_SIDE: u8 = 0x40;

#[test]
fn a_sector_written_is_read_back_from_the_same_drive() {
    let mut hw = hardware();
    let blank = || system_disc(&records(&[HALT]));
    hw.discs.insert(0, Some(blank())).unwrap();
    hw.discs.insert(1, Some(blank())).unwrap();
    hw.io_write(0x64, RIGHT);
    hw.io_write(0x61, 9);
    hw.memory[0x5000..0x5200].fill(0xa5);
    disc_dma(&mut hw, 0x5000, 512);
    hw.io_write(0x62, 7);
    assert_eq!(hw.io_read(0x6e), 0);
    let at = |hw: &Hardware, drive| hw.discs.disc(drive).unwrap().track(9, 0).unwrap().sectors[6].data[0];
    assert_eq!((at(&hw, 0), at(&hw, 1)), (0, 0xa5));
    disc_dma(&mut hw, 0x6000, 512);
    hw.io_write(0x63, 7);
    assert_eq!(hw.memory[0x6000..0x6200], [0xa5; 512]);
    hw.io_write(0x63, 9);
    assert_ne!(hw.io_read(0x6e), 0, "there is no sector 9");
}

#[test]
fn the_drive_says_what_is_in_it() {
    const READY: u8 = 0x04;
    const CHANGED: u8 = 0x08;
    const PROTECTED: u8 = 0x10;
    let mut hw = hardware();
    hw.io_write(0x64, LEFT);
    assert_eq!(hw.io_read(0x6c) & READY, 0);
    let mut disc = system_disc(&records(&[HALT]));
    disc.write_protected = true;
    hw.discs.insert(0, Some(disc)).unwrap();
    assert_eq!(hw.io_read(0x6c) & (READY | CHANGED | PROTECTED), READY | CHANGED | PROTECTED);
    hw.io_write(0x62, 1);
    assert_ne!(hw.io_read(0x6e), 0, "it cannot be written");
    hw.io_write(0x64, LEFT | SECOND_SIDE);
    assert_eq!(hw.io_read(0x6c) & READY, 0, "the disc is single sided");
    hw.io_write(0x64, RIGHT);
    hw.io_write(0x64, LEFT);
    assert_eq!(hw.io_read(0x6c) & (READY | CHANGED), READY, "the change was seen");
}

/// The software formats by giving every byte of a track with its clock
/// bits; what it writes is what later reads find.
#[test]
fn formatting_records_the_sectors_in_the_stream() {
    let gap = |stream: &mut Vec<u8>, len: usize| stream.extend([0xff, 0xff].repeat(len));
    let bytes = |stream: &mut Vec<u8>, bytes: &[u8]| bytes.iter().for_each(|b| stream.extend([*b, 0xff]));
    let mut stream = Vec::new();
    for r in [1, 3, 2] {
        gap(&mut stream, 20);
        stream.extend([0xfe, 0xc7]);
        bytes(&mut stream, &[5, 0, r, 2, 0, 0]);
        gap(&mut stream, 11);
        stream.extend([if r == 2 { 0xf8 } else { 0xfb }, 0xc7]);
        // Data that looks like a mark has ordinary clock bits.
        bytes(&mut stream, &[0xfe; 512]);
        bytes(&mut stream, &[0, 0]);
    }
    let mut hw = hardware();
    hw.discs.insert(0, Some(FloppyImage::blank(Path::new("new.imd"), 77))).unwrap();
    hw.io_write(0x64, LEFT);
    hw.io_write(0x61, 5);
    hw.memory[0x4000..0x4000 + stream.len()].copy_from_slice(&stream);
    disc_dma(&mut hw, 0x4000, stream.len() as u16);
    hw.io_write(0x64, 0x08);
    let track = hw.discs.disc(0).unwrap().track(5, 0).unwrap();
    let found: Vec<_> = track.sectors.iter().map(|s| (s.c, s.r, s.data.len(), s.data[511], s.deleted)).collect();
    assert_eq!(found, [(5, 1, 512, 0xfe, false), (5, 3, 512, 0xfe, false), (5, 2, 512, 0xfe, true)]);
    // A stream cut off anywhere, or longer than a track, is survived.
    for len in 0..stream.len() {
        assert!(floppy::recorded(&stream[..len]).sectors.len() <= 3);
    }
    assert!(floppy::recorded(&stream.repeat(20)).sectors.len() < 12);
}

/// The software moves its cursor by the square of what the CAT reports.
#[test]
fn the_cat_passes_on_every_step_of_the_mouse() {
    let mut cat = Cat { owed: [200, -90], ..Cat::default() };
    let mut moved = [0; 2];
    while cat.poll() {
        assert!(!cat.poll(), "the last report has not been read");
        let report = cat.read();
        for (moved, step) in moved.iter_mut().zip([report << 4, report & 0xf0]) {
            let step = i32::from(step as i8 >> 4);
            *moved += step * step.abs();
        }
    }
    assert_eq!(moved, [200, -90]);
}

#[test]
fn a_key_sends_its_code_and_again_with_the_top_bit_when_it_comes_up() {
    let mut m = machine_with(system_disc(&records(&[HALT])));
    m.key(Key::Return, true);
    m.key(Key::Return, false);
    assert_eq!([m.hw.io_read(0xd0), m.hw.io_read(0xd0)], [0x50, 0xd0]);
    // The arrow keys are a finger on the CAT.
    m.key(Key::Right, true);
    assert!(m.hw.keys.is_empty() && m.hw.cat.poll());
    assert!(m.hw.cat.read() & 0x0f > 0);
}

use Key::*;
const KEYS: [Key; 83] = [
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9,
    Minus, Equals, LBracket, RBracket, Semicolon, Quote, Backquote, Backslash,
    Comma, Period, Slash, Space, Return, Backspace, Tab, Escape, CapsLock,
    LShift, RShift, LCtrl, RCtrl, LAlt, RAlt, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Up, Down, Left, Right, Home, End, PageUp, PageDown, Insert, Delete,
    PrintScreen, Pause,
];

#[test]
fn every_key_of_the_860_has_a_host_key() {
    let mut codes: Vec<u8> = KEYS.iter().filter_map(|key| keyboard::code(*key)).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), 75, "{codes:02x?}");
    for key in KEYS {
        let arrow = matches!(key, Key::Up | Key::Down | Key::Left | Key::Right);
        assert_eq!(key_label(key).is_some(), arrow || keyboard::code(key).is_some(), "{key:?}");
    }
    for c in ('a'..='z').chain('0'..='9').chain("½¼¢[]!@#$%&*()-+=;:'\",./? \n".chars()) {
        let (key, _) = keyboard::key_for(c).unwrap_or_else(|| panic!("{c:?}"));
        assert!(keyboard::code(key).is_some(), "{c:?}");
    }
}

/// The software links the rows, so a broken list must not hang the machine.
#[test]
fn rows_that_link_to_themselves_fill_the_page_once() {
    let mut display = Display::new(Page::Full);
    display.memory[4] = b'A';
    assert_eq!(display.text(), "A\n".repeat(70));
    display.memory.fill(0xff);
    display.draw();
}

/// Each master disc says where its program starts, and that can be on the
/// second side.
#[test]
fn a_program_starts_where_the_label_says_and_goes_on_over_both_sides() {
    let mut disc = FloppyImage::blank(Path::new("test.imd"), 0);
    let mut label = Track::formatted(Mode::Fm500, 0, 0, 26, 128, 0x40);
    label.sectors[7].data[85..90].copy_from_slice(b"\xf0\xf3\xf1\xf0\xf2");
    disc.set_track(0, 0, label);
    let mut sides = [0, 1].map(|side| Track::formatted(Mode::Fm500, 3, side, 8, 512, 0));
    let program = records(&[HALT; 700]);
    let (first, second) = program.split_at(502);
    for (side, r, next, ends, part) in [(1, 2, 5, 0, first), (0, 5, 0, 1, second)] {
        let data = &mut sides[side].sectors[r - 1].data;
        data[..8].copy_from_slice(&[4, 0, 0, 3, next, 0x28, ends, 0xff]);
        data[8..8 + part.len()].copy_from_slice(part);
        seal(data);
    }
    let [one, two] = sides;
    disc.set_track(3, 0, one);
    disc.set_track(3, 1, two);
    let program = load(&disc).unwrap();
    assert_eq!((program.entry, &program.memory[0x4000..0x42bd]), (0x4000, &[&[HALT; 700][..], &[0]].concat()[..]));
}

/// A master disc makes a system disc only for the machine of the disc it
/// finds in the right drive.
#[test]
fn a_disc_without_an_identity_leaves_it_to_the_one_in_the_right_drive() {
    let mut made = system_disc(&records(&[HALT]));
    made.track_mut(66, 0).unwrap().sectors[7].data[40..57].copy_from_slice(b"\xfcX123\xad456789 \xfc2?\xfc");
    let mut m = machine();
    m.hw.discs.insert(1, Some(made)).unwrap();
    m.hw.discs.insert(0, Some(system_disc(&records(&[HALT])))).unwrap();
    m.boot();
    assert_eq!(m.hw.io_read(0x31), 0x2f);
}

/// Set up a channel of the second DMA chip.
fn line_dma(hw: &mut Hardware, channel: u8, address: u16, len: u16) {
    hw.io_write(0xac, 0);
    for v in address.to_le_bytes() {
        hw.io_write(0xa0 + channel * 2, v);
    }
    for v in (len - 1).to_le_bytes() {
        hw.io_write(0xa1 + channel * 2, v);
    }
    hw.io_write(0xaa, channel);
}

/// Give the printer commands as the software does, and wait for them to
/// have gone down the line.  Returns whether it answered.
fn print(hw: &mut Hardware, commands: &[u8]) -> bool {
    hw.memory[0x5000..0x5000 + commands.len()].copy_from_slice(commands);
    line_dma(hw, DMA_PRINTER as u8, 0x5000, commands.len() as u16);
    // Only the lines that concern it may interrupt.
    for (port, v) in [(0x80, 0x12), (0x81, 0xfe), (0x81, !(1 << IR_LINES_DMA_DONE | 1 << IR_PRINTER))] {
        hw.io_write(port, v);
    }
    hw.io_write(0x37, 1);
    assert_eq!(hw.pic.has_pending(), None, "the bytes are still on their way");
    for _ in 0..commands.len() * 3 {
        hw.advance(3000, 1_000_000);
    }
    let mut lines = Vec::new();
    while let Some(line) = hw.pic.has_pending() {
        hw.pic.acknowledge(line);
        hw.io_write(0x80, 0x20);
        lines.push(line);
    }
    assert_eq!(lines.first(), Some(&IR_LINES_DMA_DONE), "{lines:?}");
    lines.contains(&IR_PRINTER)
}

#[test]
fn the_printer_answers_what_it_is_asked() {
    let mut hw = hardware();
    for (command, answer) in [([0x01, 0, 0], 0x80), ([0x40, 0x12, 0x34], 0x34), ([0x80, 0, 0], 0xc0)] {
        assert!(print(&mut hw, &command));
        assert_eq!(hw.io_read(0xcd), answer, "{command:02x?}");
    }
    assert!(!print(&mut hw, &[0x10, 12, 0]), "a move has no answer");
}

#[test]
fn a_letter_is_printed_where_the_carriage_and_the_paper_were_moved_to() {
    let mut printer = Printer::new();
    let mut commands = vec![0x20, 48, 0];
    let position = |c: char| printer::WHEEL.chars().position(|w| w == c).unwrap() as u8;
    // An inch in, "ab" at 12 to the inch; then back over the "a", a line down.
    commands.extend([0x10, 120, 0, 0x08, position('a'), 0, 0x10, 10, 0, 0x08, position('b'), 0]);
    commands.extend([0x10, 10, 0x80, 0x20, 8, 0, 0x08, position('c'), 0]);
    // Commands that come in pieces, and one nobody knows.
    for piece in commands.chunks(4) {
        assert!(!printer.receive(piece, 0));
    }
    assert!(!printer.receive(&[0x02, 0, 0, 0x06, 0, 0], 0));
    let pages = printer.daisy.take_pages_for_test();
    let [crate::host::print::Page::Glyphs { glyphs }] = &pages[..] else { panic!("a page, got {}", pages.len()) };
    let at = |i: usize| (glyphs[i].ch, (glyphs[i].x - glyphs[0].x).round(), (glyphs[i].y - glyphs[0].y).round());
    assert_eq!((glyphs.len(), at(0), at(1), at(2)), (3, ('a', 0.0, 0.0), ('b', 6.0, 0.0), ('c', 0.0, 12.0)));
}

/// A wire whose ends the test holds.
struct Wire {
    sent: std::sync::mpsc::Sender<Vec<u8>>,
    coming: std::sync::mpsc::Receiver<Vec<u8>>,
}

impl crate::host::net::PacketLink for Wire {
    fn send(&mut self, frame: &[u8]) {
        self.sent.send(frame.to_vec()).unwrap();
    }
    fn poll(&mut self) -> Option<Vec<u8>> {
        self.coming.try_recv().ok()
    }
}

const ADDRESS: [u8; 6] = [0, 0, 0xaa, 0x12, 0x34, 0x56];

/// A machine on a wire, what it sends, and what it is sent.
fn on_a_wire() -> (Hardware, std::sync::mpsc::Receiver<Vec<u8>>, std::sync::mpsc::Sender<Vec<u8>>) {
    let (sent, out) = std::sync::mpsc::channel();
    let (into, coming) = std::sync::mpsc::channel();
    (Hardware::new(Ethernet::new(Box::new(Wire { sent, coming }), ADDRESS), Page::Full), out, into)
}

/// Two of the software's milliseconds.
fn wait(hw: &mut Hardware) {
    for (port, v) in [(0x73, 0x34), (0x70, 0xb8), (0x70, 0x0b)] {
        hw.io_write(port, v);
    }
    for _ in 0..60 {
        hw.advance(300, 100_000);
    }
}

#[test]
fn the_ethernet_board_tells_its_address_with_its_checks() {
    let (mut hw, _out, _into) = on_a_wire();
    let read: Vec<u8> = (0x48..=0x4f).map(|port| hw.io_read(port)).collect();
    assert_eq!(read, [0, 0, 0xaa, 0x12, 0x34, 0x56, !(0xaa ^ 0x12 ^ 0x34 ^ 0x56), 0xaa ^ 0x12 ^ 0x34 ^ 0x56]);
}

/// The software starts the transmitter first and gives it the packet after.
#[test]
fn a_packet_goes_out_once_the_transmitter_and_its_dma_are_both_on() {
    let (mut hw, out, _into) = on_a_wire();
    hw.io_write(0x41, 0xc0);
    wait(&mut hw);
    assert!(out.try_recv().is_err() && !hw.ethernet.interrupt());
    let packet: Vec<u8> = (1..=70).collect();
    let bytes = [&[0x55; 7][..], &[0xd5], &packet].concat();
    hw.memory[0x5000..0x5000 + bytes.len()].copy_from_slice(&bytes);
    line_dma(&mut hw, DMA_SEND as u8, 0x5000, bytes.len() as u16);
    wait(&mut hw);
    assert_eq!(out.try_recv().unwrap(), packet);
    assert!(hw.ethernet.interrupt());
    assert_eq!((hw.io_read(0x41), hw.io_read(0x43), hw.io_read(0x43)), (0xc8, 0x40, 0), "sent, and told once");
}

#[test]
fn the_receiver_takes_one_packet_at_a_time_and_only_its_own() {
    let (mut hw, _out, into) = on_a_wire();
    let packet = |to: [u8; 6], fill: u8| [&to[..], &[fill; 60]].concat();
    for (to, fill) in [([2, 0, 0, 0, 0, 1], 1), (ADDRESS, 2), ([0xff; 6], 3)] {
        into.send(packet(to, fill)).unwrap();
    }
    into.send(vec![0xff; 3]).unwrap();
    for fill in [2, 3] {
        line_dma(&mut hw, DMA_RECEIVE as u8, 0x6000, 1518);
        hw.io_write(0x40, 0xc0);
        wait(&mut hw);
        assert_eq!((hw.io_read(0x43), hw.io_read(0x40), hw.memory[0x6010]), (0x80, 0xc4, fill));
    }
    let mut crc = crate::host::net::Crc32::default();
    hw.memory[0x6000..0x6042].iter().for_each(|b| crc.add_byte(*b));
    assert_eq!(hw.memory[0x6042..0x6046], crc.value().to_le_bytes(), "the CRC is behind the packet");
    hw.io_write(0x40, 0xc0);
    wait(&mut hw);
    assert_eq!(hw.io_read(0x43), 0, "nothing else was for it");
    // A packet longer than there is room for is not a good one.
    into.send(packet(ADDRESS, 4)).unwrap();
    line_dma(&mut hw, DMA_RECEIVE as u8, 0x6000, 20);
    wait(&mut hw);
    assert_eq!(hw.io_read(0x40), 0xc6);
}

/// The first row links to one at 0100: both on the screen, "A" in each.
fn two_rows(page: Page, first: u8) -> Display {
    let mut display = Display::new(page);
    display.memory[..5].copy_from_slice(&[first, 1, 0, 0, b'A']);
    display.memory[0x100..0x105].copy_from_slice(&[0x08, 2, 0, 0, b'A']);
    display.memory[0x203] = 0x06;
    display.write(0x54, 0x0b);
    display.draw();
    display
}

/// The scan lines of the first column that have black dots.
fn inked(display: &Display) -> Vec<usize> {
    let frame = &display.frame;
    let dark = |line: &[u32]| line[..display::CELL_WIDTH].contains(&crate::video::BLACK);
    frame.pixels.chunks(frame.width).enumerate().filter(|(_, line)| dark(line)).map(|(y, _)| y).collect()
}

#[test]
fn a_zoomed_row_is_twice_as_tall_and_moves_the_rest_down() {
    let one = inked(&two_rows(Page::Full, 0x08));
    let (letter, next) = one.split_at(one.len() / 2);
    assert_eq!(next[0], letter[0] + display::CELL_HEIGHT);
    let zoomed = inked(&two_rows(Page::Full, 0x88));
    let tall: Vec<usize> = letter.iter().flat_map(|y| [2 * y, 2 * y + 1]).collect();
    let below: Vec<usize> = next.iter().map(|y| y + display::CELL_HEIGHT).collect();
    assert_eq!(zoomed, [tall, below].concat());
}

/// The software asks which display there is, and gives a partial-page one
/// the address of a copy with the command.
#[test]
fn a_partial_page_has_25_rows_and_takes_addresses_its_own_way() {
    let mut display = Display::new(Page::Partial);
    assert_eq!((display.status() & 1, Display::new(Page::Full).status() & 1), (1, 0));
    assert_eq!(display.text().lines().count(), 25);
    display.write(0x58, 0x34);
    assert_eq!(display.write(0x52, 0x12), display::Request::Copy);
    display.copy([7, 8].into_iter());
    assert_eq!(display.memory[0x1234..0x1236], [7, 8]);
}

/// Only the zero and the capital O look the same, as far as the pictures of
/// the real screen show.
#[test]
fn the_characters_fit_their_cells_and_differ() {
    let set = font::character_set();
    assert!(set.iter().flatten().all(|dots| *dots >> display::CELL_WIDTH == 0));
    let mut letters: Vec<_> = (b'!'..=b'~').filter(|c| *c != b'O').map(|c| set[usize::from(c)]).collect();
    letters.sort_unstable();
    let count = letters.len();
    letters.dedup();
    assert_eq!(letters.len(), count);
}
