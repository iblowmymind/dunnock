//! The Xerox 860 Information Processing System of 1979: a word processor
//! with an Intel 8085, 128 KB of memory, two 8-inch drives and a page-sized
//! screen, and the CAT, a touch pad beside the keyboard.
//!
//! No hardware manual or boot ROM has turned up, so everything here is read
//! off the system software (revisions 6.0 to 6.3) by watching it run.
//! docs/xerox-860.md says what is known, what is guessed and what is
//! missing; keep the two together.

mod boot;
mod display;
mod dma;
mod ethernet;
mod floppy;
mod font;
mod keyboard;
mod printer;
#[cfg(test)]
mod tests;

pub use boot::{load, Refusal};
pub use display::Page;
pub use keyboard::{code as key_code, key_label};

use super::daybreak::chips::{i8254::I8254, i8259::I8259};
use super::sched::Scheduler;
use super::{Failures, FloppyDrive, Machine};
use crate::config::Config;
use crate::cpu::{i8085::I8085, Bus8085};
use crate::host::media::floppy::FloppyImage;
use crate::input::{Key, MouseButton};
use crate::video::Framebuffer;
use display::{Display, Request};
use dma::{Transfer, I8237};
use ethernet::Ethernet;
use floppy::{Action, Controller};
use printer::Printer;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

/// The 8085 runs at 3 MHz: 3000 counts of the timer it clocks are the
/// software's millisecond.
const CLOCKS_PER_US: u64 = 3;
const RETRACE_NS: u64 = 14_285_714;
/// How often the CAT reports.  The software drops what it says while it is
/// still moving the cursor, which takes it up to six retraces.
const CAT_NS: u64 = 90_000_000;

const MEMORY: usize = 0x20000;
const PAGE: usize = 1024;
/// The address space's top byte, which is no memory of the program's own:
/// it shadows the processor's mode and stays put whatever the map says.
const MODE_BYTE: u16 = 0xffff;
const SYSTEM_RAM: u16 = 0x3000;
const SYSTEM_END: u16 = 0x4000;
const MAP: std::ops::Range<u16> = 0x30c0..0x3100;

/// The interrupt controller's lines.
const IR_DMA_DONE: u8 = 0;
/// The second DMA chip's.
const IR_LINES_DMA_DONE: u8 = 1;
const IR_TIMER: u8 = 2;
const IR_CAT: u8 = 3;
const IR_RETRACE: u8 = 4;
const IR_DISC: u8 = 5;
const IR_PRINTER: u8 = 6;

/// The first DMA chip's channels.
const DMA_DISC: usize = 0;
const DMA_DISPLAY: usize = 1;
/// The second's.
const DMA_RECEIVE: usize = 0;
const DMA_SEND: usize = 1;
const DMA_PRINTER: usize = 3;

/// The boot ROM's routine that shows HL on the diagnostic panel.
const ROM_SHOW_CODE: u16 = 0x0084;

/// What a machine is where the disc does not say: a master disc makes a
/// system disc for the machine it runs on, which is that of the first
/// system disc put in.
const IDENTITY: u8 = 0x01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Retrace,
    /// The disc controller answers; the DMA chip too, if it finished.
    Disc { dma_done: bool },
    Cat,
    /// The printer has the commands the software sent.
    Printed { answered: bool },
    /// The packet is on the wire.
    Sent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    /// On the XEROX page, until a system disc goes into the left drive.
    Waiting,
    Running,
    /// The software went where only the missing boot ROM could take it.
    Stopped(String),
}

/// A finger on the CAT: how far it has moved that the software has not been
/// told, and the arrow keys that push it.
#[derive(Default)]
struct Cat {
    owed: [i32; 2],
    arrows: [i32; 2],
    /// What port E0 reads, and whether the software has yet to read it.
    report: u8,
    unread: bool,
}

impl Cat {
    /// The software moves the cursor by the square of what it is told, to
    /// about 120 to the inch and at most 7 each way, so this gives it the
    /// largest square owed.
    fn step(owed: &mut i32) -> i8 {
        let step = (1..=7).rev().find(|n| n * n <= owed.abs()).unwrap_or(0) * owed.signum();
        *owed -= step * step.abs();
        step as i8
    }

    /// Make the next report, if the finger has moved and the last one was
    /// taken.
    fn poll(&mut self) -> bool {
        const ARROW: i32 = 9;
        if self.unread {
            return false;
        }
        let [x, y] = std::array::from_fn(|i| {
            self.owed[i] += self.arrows[i] * ARROW;
            Cat::step(&mut self.owed[i])
        });
        self.report = (y as u8) << 4 | x as u8 & 0x0f;
        self.unread = self.report != 0;
        self.unread
    }

    fn read(&mut self) -> u8 {
        self.unread = false;
        self.report
    }
}

/// Everything but the processor.
struct Hardware {
    memory: Vec<u8>,
    /// Kernel mode's ROM and memory at 0000-3FFF.
    rom: Vec<u8>,
    system: Vec<u8>,
    /// The memory page behind each page of the address space.
    map: [u8; 64],
    kernel: bool,
    pic: I8259,
    /// Counters 0 and 1 count the processor's clock, and counter 2 counts
    /// counter 0's milliseconds.
    timer: I8254,
    ms_timer: I8254,
    dma: [I8237; 2],
    discs: Controller,
    ethernet: Ethernet,
    /// Whether the communications board may interrupt.
    lines_on: bool,
    display: Display,
    printer: Printer,
    keys: VecDeque<u8>,
    cat: Cat,
    /// What port 31 tells, once a system disc has said.
    identity: Option<u8>,
    events: Scheduler<Event>,
}

impl Hardware {
    fn new(ethernet: Ethernet, page: Page) -> Hardware {
        let mut events = Scheduler::new();
        events.schedule(RETRACE_NS, Event::Retrace);
        events.schedule(CAT_NS, Event::Cat);
        Hardware {
            memory: vec![0; MEMORY],
            rom: vec![0xff; usize::from(SYSTEM_RAM)],
            system: vec![0; usize::from(SYSTEM_END - SYSTEM_RAM)],
            map: std::array::from_fn(|page| page as u8),
            kernel: false,
            pic: I8259::new(),
            timer: I8254::new(),
            ms_timer: I8254::new(),
            dma: [I8237::new(), I8237::new()],
            discs: Controller::default(),
            ethernet,
            lines_on: false,
            display: Display::new(page),
            printer: Printer::new(),
            keys: VecDeque::new(),
            cat: Cat::default(),
            identity: None,
            events,
        }
    }

    /// Put a program where the boot ROM would leave it, and in place of the
    /// ROM what little of it the program needs: the first 64 bytes, which
    /// send the restarts to the software's own vectors at 3805-3828.
    fn start(&mut self, program: &boot::Program) {
        self.kernel = true;
        self.memory.fill(0);
        self.memory[..program.memory.len()].copy_from_slice(&program.memory);
        // The diagnostics expect the part the ROM hides here as well.
        self.system.copy_from_slice(&program.memory[usize::from(SYSTEM_RAM)..usize::from(SYSTEM_END)]);
        self.rom.fill(0xff);
        self.rom[..0x40].copy_from_slice(&program.memory[..0x40]);
        const PUSH_PSW: u8 = 0xf5;
        const JMP: u8 = 0xc3;
        const RET: u8 = 0xc9;
        self.rom[0x24..0x27].copy_from_slice(&[JMP, 0x26, 0x38]);
        for (restart, vector) in [(0x2c, 0x17), (0x34, 0x1d), (0x3c, 0x23)] {
            self.rom[restart..restart + 4].copy_from_slice(&[PUSH_PSW, JMP, vector, 0x38]);
        }
        self.rom[usize::from(ROM_SHOW_CODE)] = RET;
    }

    /// Where the map puts `address` in memory.
    fn physical(&self, address: u16) -> usize {
        if address == MODE_BYTE {
            return usize::from(MODE_BYTE);
        }
        let page = self.map[usize::from(address) / PAGE] & 0x7f;
        usize::from(page) * PAGE + usize::from(address) % PAGE
    }

    /// Whether `pc` is in the part of the boot ROM that is missing.
    fn in_missing_rom(&self, pc: u16) -> bool {
        self.kernel && pc < SYSTEM_RAM && !(0x08..0x40).contains(&pc) && pc != ROM_SHOW_CODE
    }

    /// The bytes of a transfer from memory.
    fn bytes_of(&self, t: Transfer) -> Vec<u8> {
        (0..t.len).map(|i| self.memory[self.physical(t.address.wrapping_add(i as u16))]).collect()
    }

    /// The bytes of a transfer into memory.
    fn store(&mut self, t: Transfer, bytes: &[u8]) {
        for (i, byte) in bytes.iter().enumerate().take(t.len) {
            let at = self.physical(t.address.wrapping_add(i as u16));
            self.memory[at] = *byte;
        }
    }

    fn disc_command(&mut self, action: Action) {
        let (after, dma_done) = match action {
            Action::None => return,
            Action::Answer(ns) => (ns, false),
            Action::Read(r) => {
                let after = self.discs.transfer_ns(self.events.now(), r);
                let transfer = self.discs.read_sector(r).and_then(|data| Some((self.dma[0].take(DMA_DISC, data.len())?, data)));
                if let Some((t, data)) = &transfer {
                    self.store(*t, data);
                }
                (after, transfer.is_some_and(|(t, _)| t.complete))
            }
            Action::Write(r) => {
                let after = self.discs.transfer_ns(self.events.now(), r);
                let transfer = self.discs.writable(r).and_then(|len| self.dma[0].take(DMA_DISC, len));
                if let Some(t) = transfer {
                    let bytes = self.bytes_of(t);
                    self.discs.write_sector(r, &bytes);
                }
                (after, transfer.is_some_and(|t| t.complete))
            }
            Action::Format => {
                let after = self.discs.format_ns(self.events.now());
                let transfer = self.dma[0].take(DMA_DISC, usize::MAX);
                if let Some(t) = transfer {
                    let stream = self.bytes_of(t);
                    self.discs.format(&stream);
                }
                (after, transfer.is_some())
            }
        };
        self.events.schedule(after, Event::Disc { dma_done });
    }

    /// Commands go to the printer, once the software has set up their
    /// transfer and lets it go.
    fn send_to_printer(&mut self) {
        if let Some(t) = self.dma[1].take(DMA_PRINTER, usize::MAX) {
            let commands = self.bytes_of(t);
            let answered = self.printer.receive(&commands, self.events.now());
            self.events.schedule(commands.len() as u64 * printer::BYTE_NS, Event::Printed { answered });
        }
    }

    /// Send the packet the software put together, once it has one.
    fn send_packet(&mut self) {
        if !self.ethernet.wants_packet() {
            return;
        }
        if let Some(t) = self.dma[1].take(DMA_SEND, usize::MAX) {
            let bytes = self.bytes_of(t);
            let after = self.ethernet.send(&bytes);
            self.events.schedule(after, Event::Sent);
        }
    }

    fn receive_packet(&mut self) {
        if let Some(packet) = self.ethernet.next_packet() {
            let transfer = self.dma[1].take(DMA_RECEIVE, packet.len());
            if let Some(t) = transfer {
                self.store(t, &packet);
            }
            self.ethernet.received(transfer.is_some_and(|t| t.len == packet.len()));
        }
    }

    /// Time passes: `clocks` of the processor's. Returns whether the
    /// millisecond tick came.
    fn advance(&mut self, clocks: u32, ns: u64) -> bool {
        let tick = self.timer.tick(clocks) & 1 != 0;
        if tick && self.ms_timer.tick(1) & 4 != 0 {
            self.pic.raise_irq(IR_TIMER);
        }
        if tick {
            self.send_packet();
            self.receive_packet();
        }
        self.events.advance(ns);
        while let Some((event, _)) = self.events.pop_due() {
            match event {
                Event::Retrace => {
                    self.pic.raise_irq(IR_RETRACE);
                    self.events.schedule(RETRACE_NS, Event::Retrace);
                }
                Event::Disc { dma_done } => {
                    if dma_done {
                        self.pic.raise_irq(IR_DMA_DONE);
                    }
                    self.pic.raise_irq(IR_DISC);
                }
                Event::Printed { answered } => {
                    self.pic.raise_irq(IR_LINES_DMA_DONE);
                    if answered {
                        self.pic.raise_irq(IR_PRINTER);
                    }
                }
                Event::Sent => self.ethernet.sent(),
                Event::Cat => {
                    if self.cat.poll() {
                        self.pic.raise_irq(IR_CAT);
                    }
                    self.events.schedule(CAT_NS, Event::Cat);
                }
            }
        }
        tick
    }
}

impl Bus8085 for Hardware {
    fn mem_read(&mut self, address: u16) -> u8 {
        match address {
            0..SYSTEM_RAM if self.kernel => self.rom[usize::from(address)],
            SYSTEM_RAM..SYSTEM_END if self.kernel => self.system[usize::from(address - SYSTEM_RAM)],
            _ => self.memory[self.physical(address)],
        }
    }

    fn mem_write(&mut self, address: u16, v: u8) {
        match address {
            0..SYSTEM_RAM if self.kernel => {}
            SYSTEM_RAM..SYSTEM_END if self.kernel => {
                // The map's registers take the complement, and read back
                // as what it stands for.
                let v = if MAP.contains(&address) {
                    self.map[usize::from(address - MAP.start)] = !v;
                    !v
                } else {
                    v
                };
                self.system[usize::from(address - SYSTEM_RAM)] = v;
            }
            _ => {
                let at = self.physical(address);
                self.memory[at] = v;
            }
        }
    }

    fn io_read(&mut self, port: u8) -> u8 {
        match port {
            0x31 => self.identity.unwrap_or(IDENTITY),
            0x40..=0x4f => self.ethernet.read(port),
            0x5e => self.display.status(),
            0x60..=0x6f => self.discs.read(port),
            0x70 | 0x71 => self.timer.read(usize::from(port & 3)),
            0x72 => self.ms_timer.read(2),
            0x80 | 0x81 => self.pic.read(port & 1 != 0),
            0xa0..=0xaf => self.dma[1].read(port & 15),
            0xb0..=0xbf => self.dma[0].read(port & 15),
            0xc4..=0xc7 => self.printer.timer.read(usize::from(port & 3)),
            0xcd => self.printer.answer,
            0xd0 => self.keys.pop_front().unwrap_or(keyboard::KEY_UP),
            0xe0 => self.cat.read(),
            // Nothing there: the communications and debugging
            // boards, which the software looks for.
            _ => 0xff,
        }
    }

    fn io_write(&mut self, port: u8, v: u8) {
        match port {
            0x23 => {
                self.display.set_blink(v);
                self.lines_on = v & 0x20 != 0;
            }
            0x2b => self.kernel = true,
            0x2c => self.kernel = false,
            0x37 if v & 1 != 0 => self.send_to_printer(),
            0x40 => self.ethernet.control_receiver(v),
            0x41 => self.ethernet.control_transmitter(v),
            0x50..=0x5f => {
                if self.display.write(port, v) == Request::Copy {
                    if let Some(t) = self.dma[0].take(DMA_DISPLAY, usize::MAX) {
                        let bytes = self.bytes_of(t);
                        self.display.copy(bytes.into_iter());
                        self.pic.raise_irq(IR_DMA_DONE);
                    }
                }
            }
            0x60..=0x6f => {
                let action = self.discs.write(port, v);
                self.disc_command(action);
            }
            0x70 | 0x71 => self.timer.write(usize::from(port & 3), v),
            0x72 => self.ms_timer.write(2, v),
            // A control word names its counter in bits 7-6.
            0x73 if v >> 6 == 2 => self.ms_timer.write(3, v),
            0x73 => self.timer.write(3, v),
            0x80 | 0x81 => self.pic.write(port & 1 != 0, v),
            0xa0..=0xaf => self.dma[1].write(port & 15, v),
            0xb0..=0xbf => self.dma[0].write(port & 15, v),
            0xc4..=0xc7 => self.printer.timer.write(usize::from(port & 3), v),
            _ => {}
        }
    }

    fn int_ack(&mut self) -> Option<u16> {
        let line = self.pic.has_pending()?;
        self.pic.acknowledge(line);
        Some(self.pic.call_address(line))
    }
}

pub struct X860 {
    cpu: I8085,
    hw: Hardware,
    state: State,
    /// The processor's clocks since the machine was made.
    clocks: u64,
    /// How far behind `run_for` the machine is, in nanoseconds.
    debt: i64,
    write_protect: bool,
    /// The four hexadecimal figures on the diagnostic panel, which the boot
    /// ROM sets: 0000 once its own test has passed.
    panel: u16,
}

impl X860 {
    pub fn new(cfg: &Config) -> io::Result<X860> {
        let ethernet = Ethernet::new(crate::host::net::link_for(cfg, cfg.host_mac()), cfg.host_mac());
        let mut machine = X860 {
            cpu: I8085::new(),
            hw: Hardware::new(ethernet, Page::from_config(cfg)),
            state: State::Waiting,
            clocks: 0,
            debt: 0,
            write_protect: cfg.floppy_write_protect,
            panel: 0,
        };
        machine.hw.discs.fast = cfg.fast_disks;
        for drive in FloppyDrive::ALL {
            machine.insert_floppy(drive, cfg.floppy_in(drive))?;
        }
        Ok(machine)
    }

    /// The boot ROM's part: start the disc in the left drive, or show the
    /// XEROX page and why it is still there.
    fn boot(&mut self) {
        let disc = self.hw.discs.disc(FloppyDrive::First as usize);
        self.panel = 0;
        let why = match disc.map(boot::load) {
            None => "Insert a system disc in the left disc station".into(),
            Some(Err(refusal)) => {
                self.panel = refusal.code();
                refusal.to_string()
            }
            Some(Ok(program)) => {
                self.hw.identity = self.hw.discs.identity();
                self.hw.start(&program);
                self.cpu = I8085::new();
                self.cpu.set_pc(program.entry);
                self.state = State::Running;
                return;
            }
        };
        self.hw.display.say(&["XEROX".into(), String::new(), why]);
    }

    /// One instruction, or one interrupt.
    fn step(&mut self) -> u64 {
        let clocks = if self.state == State::Running {
            let pc = self.cpu.pc();
            if self.hw.kernel && pc == ROM_SHOW_CODE {
                self.panel = u16::from_be_bytes([self.cpu.regs().h, self.cpu.regs().l]);
            }
            if self.hw.in_missing_rom(pc) {
                self.state = State::Stopped(format!("The software called the boot ROM at {pc:04X}, and no copy of that ROM is known"));
            }
            self.cpu.step(&mut self.hw)
        } else {
            // Nothing runs, but time passes.
            (CLOCKS_PER_US * 1000) as u32
        };
        let before = self.now_ns();
        self.clocks += u64::from(clocks);
        let ns = self.now_ns() - before;
        if self.hw.advance(clocks, ns) {
            self.cpu.pulse_rst75();
        }
        self.cpu.set_rst55(self.hw.lines_on && self.hw.ethernet.interrupt());
        self.cpu.set_rst65(!self.hw.keys.is_empty());
        self.cpu.set_intr(self.hw.pic.has_pending().is_some(), 0xff);
        ns
    }

    /// What is on the screen, as text.
    pub fn screen_text(&self) -> String {
        self.hw.display.text()
    }
}

impl Machine for X860 {
    fn name(&self) -> &'static str {
        super::Model::X860.label()
    }

    fn run_for(&mut self, ns: u64) {
        self.debt += ns as i64;
        while self.debt > 0 {
            self.debt -= self.step() as i64;
        }
        self.hw.discs.flush_due();
        self.hw.display.draw();
        self.hw.printer.poll(self.now_ns());
    }

    fn now_ns(&self) -> u64 {
        self.clocks * 1000 / CLOCKS_PER_US
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.hw.display.frame
    }

    fn key(&mut self, key: Key, down: bool) {
        let push = i32::from(down);
        match key {
            Key::Left => self.hw.cat.arrows[0] = -push,
            Key::Right => self.hw.cat.arrows[0] = push,
            Key::Up => self.hw.cat.arrows[1] = -push,
            Key::Down => self.hw.cat.arrows[1] = push,
            _ => {
                if let Some(code) = keyboard::code(key) {
                    self.raw_key(code, down);
                }
            }
        }
    }

    fn key_for(&self, c: char) -> Option<(Key, bool)> {
        keyboard::key_for(c)
    }

    fn raw_key(&mut self, code: u8, down: bool) {
        // Nobody types ahead of a machine that takes no keys.
        const MOST: usize = 64;
        if self.state == State::Running && self.hw.keys.len() < MOST {
            self.hw.keys.push_back(if down { code & !keyboard::KEY_UP } else { code | keyboard::KEY_UP });
        }
    }

    fn mouse_move(&mut self, dx: i32, dy: i32) {
        // A few screens' worth is as far as a finger gets.
        const MOST: i32 = 4000;
        for (owed, d) in self.hw.cat.owed.iter_mut().zip([dx, dy]) {
            *owed = owed.saturating_add(d).clamp(-MOST, MOST);
        }
    }

    /// The CAT has no buttons.
    fn mouse_button(&mut self, _button: MouseButton, _down: bool) {}

    fn mp_code(&self) -> Option<u16> {
        Some(self.panel)
    }

    fn insert_floppy(&mut self, drive: FloppyDrive, path: Option<&Path>) -> io::Result<()> {
        let disc = path.map(FloppyImage::load).transpose()?.map(|mut disc| {
            disc.write_protected |= self.write_protect;
            disc
        });
        self.hw.discs.insert(drive as usize, disc)?;
        if self.hw.identity.is_none() {
            self.hw.identity = self.hw.discs.identity();
        }
        if drive == FloppyDrive::First && self.state == State::Waiting {
            self.boot();
        }
        Ok(())
    }

    fn floppy_file(&self, drive: FloppyDrive) -> Option<PathBuf> {
        self.hw.discs.file(drive as usize)
    }

    fn save(&mut self) -> Result<(), String> {
        let mut unsaved = Failures::default();
        for (drive, name) in [(FloppyDrive::First, "left disc"), (FloppyDrive::Second, "right disc")] {
            unsaved.check(name, self.hw.discs.save(drive as usize));
        }
        unsaved.finish()
    }

    fn peek(&mut self, addr: u32, len: usize) -> Vec<u8> {
        self.hw.memory.iter().copied().cycle().skip(addr as usize % MEMORY).take(len).collect()
    }

    /// `dumpmem PATH`: the main memory (PATH.memory), the display's
    /// (PATH.video) and what is on the screen as text (PATH.txt).
    fn dump_memory(&mut self, path: &str) {
        let _ = std::fs::write(format!("{path}.memory"), &self.hw.memory);
        let _ = std::fs::write(format!("{path}.video"), &self.hw.display.memory);
        let _ = std::fs::write(format!("{path}.txt"), self.screen_text());
    }

    fn halted(&self) -> Option<String> {
        match &self.state {
            State::Stopped(why) => Some(why.clone()),
            State::Waiting | State::Running => None,
        }
    }

    fn status(&self) -> String {
        let state = match &self.state {
            State::Waiting => "waiting for a system disc",
            State::Running => "running",
            State::Stopped(why) => why,
        };
        format!("{}: MP {}, {state}", self.name(), super::Model::X860.mp_figures(self.mp_code()))
    }

    fn reconnect(&mut self, old: &Config, new: &Config) -> Result<(), String> {
        if old.network_differs(new) {
            self.hw.ethernet.connect(Box::new(crate::host::net::NullLink));
            self.hw.ethernet.connect(crate::host::net::link_for(new, new.host_mac()));
        }
        self.hw.discs.fast = new.fast_disks;
        Ok(())
    }

    /// The RESTART button on the diagnostic panel.
    fn reset(&mut self) {
        let mut discs = std::mem::take(&mut self.hw.discs);
        discs.reset();
        let nowhere = Ethernet::new(Box::new(crate::host::net::NullLink), [0; 6]);
        let ethernet = std::mem::replace(&mut self.hw.ethernet, nowhere).reset();
        self.hw = Hardware { discs, ..Hardware::new(ethernet, self.hw.display.page) };
        self.cpu = I8085::new();
        self.state = State::Waiting;
        self.boot();
    }
}

