//! The Xerox 6085 "Daybreak" (Dove): an 80186 I/O processor running the
//! "Opie" firmware, which loads microcode into and supervises a Daybreak Mesa
//! processor (a descendant of the Dandelion CP).  The IOP owns every device:
//! the display controller, 8272 floppy, rigid-disk controller, 82586
//! Ethernet, and the 8251-attached keyboard/mouse, which speaks at 9600 bps.

pub mod chips;
pub mod cp;
pub mod display;
pub mod format;
pub mod memory;
pub mod lpo;
pub mod proimager;
pub mod pce;
pub mod rdc;
pub mod sysconfig;

use crate::config::{BootDevice, Config};
use crate::cpu::i80186::{I80186, Pcb186};
use crate::cpu::Bus186;
use crate::input::{Key, MouseButton};
use crate::machine::{Machine, Failures};
use crate::host::media::floppy::FloppyImage;
use crate::video::Framebuffer;
use chips::i8251::I8251;
use chips::i8254::I8254;
use chips::i82586::{EnetMemory, I82586};
use chips::i8259::I8259;
use crate::host::serial::framing::Framer;
use chips::i8272::{FdcDma, I8272};
use chips::i8274::{I8274, MAX_FRAME};
use chips::i93c46::I93C46;
use cp::{ControlStore, CpMemory, DaybreakCp};
use display::Display;
use memory::IopMemory;
use rdc::Rdc;
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::time::Instant;

/// Interval of an idle keyboard's mouse reports.
const KBD_IDLE_NS: u64 = 450_000_000;

/// IOP clock (and the timebase for everything else on the board).
pub const CLOCK_HZ: u64 = 8_000_000;
const NS_PER_CLOCK: u64 = 125;
/// Display vertical event interrupt, raised at the end of each of the two
/// interlaced fields. The frame is 737 lines of 1120 bits at 29.4912 MHz on
/// the 15-inch monitor and 981 lines of 1520 bits at 54 MHz on the 19-inch
/// one, so a field takes 13.995 or 13.807 ms. The boot diagnostics (A400)
/// count 143-144 or 145-146 of them across a two-second delay loop.
const FIELD_CLOCKS_15: u32 = 111_958;
const FIELD_CLOCKS_19: u32 = 110_453;
/// Keyboard release flag.
const KEY_UP: u8 = 0x80;

/// Everything the 80186 reaches over its buses.
pub struct Io {
    pub mem: IopMemory,
    /// A 6085-2 (Duke): IOP-2 machine ID, 100 ns microcycle.
    pub duke: bool,
    /// The PC Emulation option board (when the configuration fits one).
    pub pce: pce::PceBoard,
    /// The laser printing or scanner/printer option board.
    pub lpo: lpo::Lpo,
    pub pic_master: I8259,
    pub pic_slave: I8259,
    pub pic_options: I8259,
    pub pit: I8254,
    pit_clocks: u32,
    pub kbd: I8251,
    pub fdc: I8272,
    pub eeprom: I93C46,
    /// RS232C ports (8274 MPSC).
    pub mpsc: I8274,
    /// Debugger port (8255A PPI at 70h-76h): ports A, B, C and the control word.
    pub ppi: [u8; 4],
    pub display: Display,
    pub fb: Framebuffer,
    pub rdc: Rdc,
    pub enet: I82586,
    host_prom: [u8; 8],
    pub led: u16,
    control_reg: u16,
    /// Master IR0 (memory parity error) as last driven.
    parity_irq: bool,
    reset_reg: u16,
    prev_reset: u8,
    cs_reg: u16,
    mesa_latch: bool,
    input_port: u16,
    retrace_accum: u32,
    pub retraces: u64,
    prev_fdc_int: bool,
    prev_rdc_ctlr: bool,
    prev_rdc_dma: bool,
    /// Snapshot of the PCB DMA channel 0 destination/count, taken before each
    /// IOP instruction (the FDC's DMA is serviced inside that instruction).
    dma_src: u32,
    dma_dst: u32,
    dma_count: u16,
    dma_done: Option<DmaDone>,
    diag_uart: Vec<u8>,
    /// Debug: log I/O port traffic (DUNNOCK_TRACE_IO=seconds).
    pub trace_io: bool,
    /// DUNNOCK_KBD_LOG: log keyboard UART traffic.
    pub kbd_log: bool,
    /// DUNNOCK_FDC_LOG: log floppy controller commands.
    pub fdc_log: bool,
    /// Inside DUNNOCK_EVENT_WINDOW.
    pub event_log: bool,
    /// Emulated time in seconds, for logs.
    pub now_s: f64,
    /// DUNNOCK_WATCH_MEM: IOP linear addresses whose writes are logged.
    pub watch_mem: Vec<u32>,
    pub trace_pc: u32,
}

impl Io {
    /// The IOP 8254 OUT pins are unconnected. Accumulate clocks until a
    /// port access or the end of the slice. The Mesa PIT is independent.
    fn sync_pit(&mut self) {
        self.pit.tick(std::mem::take(&mut self.pit_clocks));
    }

    /// A write to the reset-control register (C0/C1).  The controller resets
    /// are active low: the boot ROM releases each device by setting its bit.
    /// A bit going from 1 to 0 resets b1 the 8274, b8 the rigid disk
    /// controller, b9 its DMA FIFO and b0 the 82586, whose next channel
    /// attention then re-reads the SCP.  (b2-b6 are handled by the caller.)
    fn reset_bits(&mut self, new: u16) {
        let fell = self.reset_reg & !new;
        self.reset_reg = new;
        if fell & 0x0001 != 0 {
            self.enet.reset();
        }
        if fell & 0x0002 != 0 {
            self.mpsc.reset();
        }
        if fell & 0x0100 != 0 {
            self.rdc.reset();
        }
        if fell & 0x0200 != 0 {
            self.rdc.reset_fifo();
        }
    }

    fn raise_retrace(&mut self) {
        self.pic_slave.raise_irq(0);
        self.retraces += 1;
    }

    /// Fold device interrupt outputs into the 8259s.
    fn sync_irqs(&mut self, pcb: &Pcb186) {
        let fdc = self.fdc.interrupt();
        if fdc && !self.prev_fdc_int {
            self.pic_slave.raise_irq(4);
        }
        if !fdc {
            self.pic_slave.lower_irq(4);
        }
        self.prev_fdc_int = fdc;
        let c = self.rdc.ctlr_int;
        if c && !self.prev_rdc_ctlr {
            self.pic_slave.raise_irq(3);
        }
        if !c {
            self.pic_slave.lower_irq(3);
        }
        self.prev_rdc_ctlr = c;
        let d = self.rdc.dma_int;
        if d && !self.prev_rdc_dma {
            self.pic_slave.raise_irq(2);
        }
        if !d {
            self.pic_slave.lower_irq(2);
        }
        self.prev_rdc_dma = d;
        // The cascade and internal-controller inputs behave as levels.
        let lv = |p: &mut I8259, line: u8, high: bool| if high { p.raise_irq(line) } else { p.lower_irq(line) };
        self.pic_master.set_irq_line(3, self.kbd.rx_ready());
        let rs = self.mpsc.interrupt();
        lv(&mut self.pic_master, 4, rs);
        // The options 8259 (ports 60h/62h) cascades into slave IR6
        // (RAMData.asm: options0ICB at slave vector 6; HardOpie.asm).
        if self.lpo.kind != lpo::Kind::None {
            self.pic_options.set_requests(self.lpo.irq_lines());
        }
        let op = self.pic_options.has_pending().is_some();
        lv(&mut self.pic_slave, 6, op);
        let sp = self.pic_slave.has_pending().is_some();
        lv(&mut self.pic_master, 5, sp);
        lv(&mut self.pic_master, 6, pcb.slave_int_pending());
    }

    /// The 16-bit input port (80h): machine ID and status, with the 6085-2's
    /// echo of control-register bit 0800h on bit 1000h.
    fn input_port_hi(&self) -> u16 {
        self.input_port | if self.duke && self.control_reg & 0x0800 != 0 { 0x1000 } else { 0 }
    }

    fn host_prom_read(&self, port: u16) -> u8 {
        let i = ((port - 0x90) >> 1) as usize;
        self.host_prom.get(i).copied().unwrap_or(0xff)
    }
}

/// The FDC's DMA path: the 186 DMA channel 0 registers say where and how much.
struct FdcDmaPort<'a> {
    mem: &'a mut IopMemory,
    src: u32,
    dst: u32,
    count: u16,
    done: &'a mut Option<DmaDone>,
}

/// PCB updates owed after an FDC DMA (applied once the instruction completes).
#[derive(Clone, Copy, Default)]
struct DmaDone {
    src: u32,
    dst: u32,
    count: u16,
    bytes: u32,
    terminal: bool,
}

impl FdcDmaPort<'_> {
    fn account(&mut self, n: usize) {
        let terminal = self.count > 0 && (self.count as usize) <= n;
        self.count = if (self.count as usize) > n { self.count - n as u16 } else { 0 };
        let prev = self.done.map(|d| d.bytes).unwrap_or(0);
        *self.done = Some(DmaDone {
            src: self.src & 0xfffff,
            dst: self.dst & 0xfffff,
            count: self.count,
            bytes: prev + n as u32,
            terminal: terminal || self.done.map(|d| d.terminal).unwrap_or(false),
        });
    }
}

impl FdcDma for FdcDmaPort<'_> {
    fn disk_to_memory(&mut self, data: &[u8]) -> usize {
        let mut n = data.len();
        if self.count > 0 && (self.count as usize) < n {
            n = self.count as usize;
        }
        for (i, &b) in data[..n].iter().enumerate() {
            self.mem.write8(self.dst + i as u32, b);
        }
        self.dst += n as u32;
        self.account(n);
        n
    }
    fn memory_to_disk(&mut self, buf: &mut [u8]) -> usize {
        let mut n = buf.len();
        if self.count > 0 && (self.count as usize) < n {
            n = self.count as usize;
        }
        for (i, b) in buf[..n].iter_mut().enumerate() {
            *b = self.mem.read8(self.src + i as u32);
        }
        self.src += n as u32;
        self.account(n);
        n
    }
}

/// The 82586 is a 24-bit bus master like the disk DMA: the boot ROM points it
/// at IOP memory (F0xxxx), Pilot's driver at buffers in main memory.
struct EnetMem<'a>(&'a mut IopMemory);

impl EnetMemory for EnetMem<'_> {
    fn read8(&mut self, a: u32) -> u8 {
        self.0.dma_read8(a)
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.0.dma_write8(a, v)
    }
}

/// The PC option board's 80186 on the shared bus: memory through map
/// registers E010h-E017h, every I/O instruction trapped to the IOP.
struct PcBus<'a> {
    io: &'a mut Io,
}

impl Bus186 for PcBus<'_> {
    #[inline]
    fn mem_read8(&mut self, a: u32) -> u8 {
        self.io.mem.pc_read8(a)
    }
    #[inline]
    fn mem_write8(&mut self, a: u32, v: u8) {
        if (0xb0000..0xc0000).contains(&a) {
            self.io.pce.display_write(a);
        }
        // The 80186's upper chip select takes the cycle away from mapped memory.
        if a >= self.io.pce.ucs_base {
            return;
        }
        self.io.mem.pc_write8(a, v)
    }
    fn io_read8(&mut self, port: u16) -> u8 {
        self.io.pce.trap(pce::Trap { port, is_in: true, word: false, data: 0 });
        0xff
    }
    fn io_write8(&mut self, port: u16, v: u8) {
        // A byte on an odd port travels on the high data lane.
        let data = if port & 1 != 0 { (v as u16) << 8 } else { v as u16 };
        self.io.pce.trap(pce::Trap { port, is_in: false, word: false, data });
    }
    fn io_read16(&mut self, port: u16) -> u16 {
        self.io.pce.trap(pce::Trap { port, is_in: true, word: true, data: 0 });
        0xffff
    }
    fn io_write16(&mut self, port: u16, v: u16) {
        self.io.pce.trap(pce::Trap { port, is_in: false, word: true, data: v });
    }
    /// The trapper sees the 80186's writes to its own registers too (the
    /// PCE diagnostic waits for the ones to FFA6h, FFA8h and FF38h).
    fn pcb_write(&mut self, port: u16, word: bool, v: u16) {
        if word && port & 0xff == 0xa0 {
            self.io.pce.ucs_base = (v as u32 & 0xffc0) << 4;
        }
        let data = if !word && port & 1 != 0 { v << 8 } else { v };
        self.io.pce.trap(pce::Trap { port, is_in: false, word, data });
    }
    fn cascade_ack(&mut self, pin: usize) -> u8 {
        let pic = &mut self.io.pce.pic;
        match (pin, pic.has_pending()) {
            (0, Some(line)) => pic.acknowledge(line),
            // Spurious: the 8259 answers with its IR7 vector.
            (0, None) => pic.vector_base().wrapping_add(7),
            _ => 12 + (pin as u8 & 1),
        }
    }
}

struct IopBus<'a> {
    io: &'a mut Io,
    cp: &'a mut DaybreakCp,
    cs: &'a mut ControlStore,
}

impl IopBus<'_> {
    fn port_read(&mut self, port: u16) -> u8 {
        let v = self.port_read_inner(port);
        if self.io.trace_io {
            eprintln!("{:05x} IN  {port:04x} -> {v:02x}", self.io.trace_pc);
        }
        v
    }

    fn port_read_inner(&mut self, port: u16) -> u8 {
        let io = &mut *self.io;
        if (0x8000..=0xdfff).contains(&port) {
            let nia = (io.cs_reg & 0x0400 != 0).then(|| self.cp.nia(self.cs));
            return self.cs.read_lane(port, nia);
        }
        if (0xe010..=0xe01f).contains(&port) {
            return io.mem.map[(port - 0xe010) as usize];
        }
        if Display::handles(port) {
            return io.display.read(port);
        }
        if Rdc::handles(port) {
            return io.rdc.read(port);
        }
        match port {
            0x00 => io.pic_master.read_command(),
            0x02 => io.pic_master.read_data(),
            0x10 => io.pic_slave.read_command(),
            0x12 => io.pic_slave.read_data(),
            0x60 => io.pic_options.read_command(),
            0x62 => io.pic_options.read_data(),
            0x20 | 0x22 | 0x24 => {
                io.sync_pit();
                io.pit.read(((port - 0x20) / 2) as usize)
            }
            0x30 => {
                let st = io.kbd.rx_ready();
                let v = io.kbd.read_data();
                if io.kbd_log {
                    eprintln!("kbd rx {v:02x}{}", if st { "" } else { " (not ready)" });
                }
                v
            }
            0x32 => io.kbd.read_status(),
            0x50 => io.fdc.read_main_status(),
            0x52 => io.fdc.read_data(),
            0x54 => io.fdc.read_dma_data(),
            0x40 | 0x42 | 0x44 | 0x46 => {
                let v = io.mpsc.read(port);
                if io.mpsc.log {
                    eprintln!("{:12.6}s 8274 IN  {port:02x} -> {v:02x}", io.now_s);
                }
                v
            }
            0x70 | 0x72 | 0x74 => io.ppi[((port - 0x70) / 2) as usize],
            0x80 => io.input_port as u8,
            0x81 => (io.input_port_hi() >> 8) as u8,
            0x90..=0x9f => io.host_prom_read(port & !1),
            0xd0 => {
                io.pic_slave.lower_irq(0);
                0
            }
            0xb0 => {
                if io.event_log && io.pic_slave.irr_bits() & 0x20 != 0 {
                    eprintln!("{:14.6}s  IN B0 clears a pending (unserviced) doorbell", io.now_s);
                } else if io.event_log {
                    eprintln!("{:14.6}s  IN B0", io.now_s);
                }
                io.mesa_latch = false;
                io.pic_slave.lower_irq(5);
                self.cp.mesa_int_request = false;
                0
            }
            0xc0 => {
                io.pic_slave.lower_irq(1);
                0
            }
            0xa0 => 0,
            0xf0..=0xff => {
                if port & 0x08 != 0 {
                    io.pce.allow_pc(io.now_s, io.trace_pc);
                }
                0
            }
            // The expansion channel (option slot C5): no PCO, LPO or SPO
            // board is fitted, so nothing drives the data bus.
            0x100..=0x1ff => io.pce.read(port, io.now_s, io.trace_pc),
            // Memory status registers of MCC #1-#3 (MCC #3 only with an MEB).
            0xed20..=0xed25 => {
                let m = ((port - 0xed20) / 2) as usize;
                if m == 2 && io.mem.top <= 1536 * 1024 {
                    0xff
                } else {
                    io.mem.parity.status(m, port & 1 == 0)
                }
            }
            _ => 0,
        }
    }

    fn port_write(&mut self, port: u16, v: u8) {
        if self.io.trace_io && !(0x8000..=0xdfff).contains(&port) {
            eprintln!("{:05x} OUT {port:04x} <- {v:02x}", self.io.trace_pc);
        }
        let io = &mut *self.io;
        if (0x8000..=0xdfff).contains(&port) {
            self.cs.write_lane(port, v);
            return;
        }
        if (0xed20..=0xed25).contains(&port) {
            let m = ((port - 0xed20) / 2) as usize;
            if port & 1 == 0 {
                self.io.mem.parity.even[m] = v & 1 != 0;
            } else {
                self.io.mem.parity.clear(m);
            }
            return;
        }
        if port == 0xe000 {
            self.cs.select_bank(v);
            return;
        }
        if (0xe010..=0xe01f).contains(&port) {
            io.mem.map[(port - 0xe010) as usize] = v;
            return;
        }
        if Display::handles(port) {
            io.display.write(port, v);
            return;
        }
        if Rdc::handles(port) {
            io.rdc.write(port, v as u16, &mut io.mem);
            return;
        }
        if (0x100..=0x1ff).contains(&port) {
            io.pce.write(port, v, io.now_s, io.trace_pc);
            return;
        }
        match port {
            0x00 | 0x02 if io.mpsc.log => {
                eprintln!("{:12.6}s PIC OUT {port:02x} <- {v:02x}  irr/isr/imr {:02x}/{:02x}/{:02x}", io.now_s, io.pic_master.irr(), io.pic_master.isr(), io.pic_master.imr());
                if port == 0 { io.pic_master.write_command(v) } else { io.pic_master.write_data(v) }
            }
            0x00 => io.pic_master.write_command(v),
            0x02 => io.pic_master.write_data(v),
            0x10 => io.pic_slave.write_command(v),
            0x12 => io.pic_slave.write_data(v),
            0x60 => io.pic_options.write_command(v),
            0x62 => io.pic_options.write_data(v),
            0x20 | 0x22 | 0x24 | 0x26 => {
                io.sync_pit();
                io.pit.write(((port - 0x20) / 2) as usize, v);
            }
            0x30 => {
                if io.kbd_log {
                    eprintln!("kbd tx {v:02x}");
                }
                io.kbd.write_data(v)
            }
            0x32 => io.kbd.write_control(v),
            0x52 => {
                let before = io.fdc.command_count;
                let mut port = FdcDmaPort { mem: &mut io.mem, src: io.dma_src, dst: io.dma_dst, count: io.dma_count, done: &mut io.dma_done };
                io.fdc.write_data(v, Some(&mut port));
                if io.fdc_log && io.fdc.command_count != before {
                    let (c, r) = io.fdc.last_command();
                    eprintln!("{:12.6}s FDC cmd {:02x?} -> {:02x?}  dma count {:04x}", io.now_s, c, r, io.dma_count);
                }
            }
            0x40 | 0x42 | 0x44 | 0x46 => {
                if io.mpsc.log {
                    eprintln!("{:12.6}s 8274 OUT {port:02x} <- {v:02x}", io.now_s);
                }
                io.mpsc.write(port, v);
                if std::env::var_os("DUNNOCK_RS232_LOG").is_some() && matches!(port, 0x40 | 0x42) {
                    eprint!("{}", v as char);
                }
            }
            0x70 => {
                io.ppi[0] = v;
                io.diag_uart.push(v);
            }
            0x72 | 0x74 | 0x76 => io.ppi[((port - 0x70) / 2) as usize] = v,
            0x90 => io.led = (io.led & 0xff00) | v as u16,
            0x91 => io.led = (io.led & 0x00ff) | (v as u16) << 8,
            0x80 => {
                io.control_reg = (io.control_reg & 0xff00) | v as u16;
                // b3: floppy data rate, 1 = 250 kb/s, 0 = 500 kb/s.
                io.fdc.high_rate = v & 0x08 == 0;
            }
            0x81 => io.control_reg = (io.control_reg & 0x00ff) | (v as u16) << 8,
            0xa0 | 0xa1 => {
                let mut m = EnetMem(&mut io.mem);
                io.enet.channel_attention(&mut m);
            }
            0xc0 => {
                io.reset_bits((io.reset_reg & 0xff00) | v as u16);
                if v & 0x08 != 0 {
                    io.kbd.reset();
                }
                if v & 0x04 != 0 && io.prev_reset & 0x04 == 0 {
                    io.fdc.reset();
                }
                if v & 0x04 == 0 && io.prev_reset & 0x04 != 0 {
                    io.fdc.assert_reset();
                }
                if (v ^ io.prev_reset) & 0x80 != 0 {
                    io.pce.note(if v & 0x80 == 0 { "reset asserted" } else { "reset released" }, io.now_s);
                    io.pce.set_reset(v & 0x80 == 0);
                }
                if (v ^ io.prev_reset) & 0x40 != 0 {
                    self.cp.set_reset(v & 0x40 == 0);
                }
                io.prev_reset = v;
            }
            0xc1 => {
                io.reset_bits((io.reset_reg & 0x00ff) | (v as u16) << 8);
                // b14 loops the keyboard UART's transmit line back to its
                // receiver (the boot ROM's self-test); otherwise what the
                // IOP sends goes to the keyboard's MP display and is not
                // heard back.
                io.kbd.loopback = v & 0x40 != 0;
            }
            0xf0..=0xff if port & 0x08 != 0 => io.pce.allow_pc(io.now_s, io.trace_pc),
            0xb0 => {
                io.cs_reg = (io.cs_reg & 0xff00) | v as u16;
                self.cp.write_cs_reg(io.cs_reg);
            }
            0xb1 => {
                io.cs_reg = (io.cs_reg & 0x00ff) | (v as u16) << 8;
                self.cp.write_cs_reg(io.cs_reg);
            }
            _ => {}
        }
    }
}

impl Bus186 for IopBus<'_> {
    #[inline]
    fn mem_read8(&mut self, a: u32) -> u8 {
        self.io.mem.read8(a)
    }
    #[inline]
    fn mem_write8(&mut self, a: u32, v: u8) {
        if self.io.watch_mem.contains(&(a & 0xfffff)) {
            eprintln!("{:12.6}s IOP {:05x} writes {v:02x} to {:05x}", self.io.now_s, self.io.trace_pc, a & 0xfffff);
        }
        self.io.mem.write8(a, v)
    }
    fn io_read8(&mut self, port: u16) -> u8 {
        if lpo::Lpo::handles(port) {
            return self.io.lpo.read(port, false) as u8;
        }
        self.port_read(port)
    }
    fn io_write8(&mut self, port: u16, v: u8) {
        if lpo::Lpo::handles(port) {
            return self.io.lpo.write(port, v as u16, false);
        }
        self.port_write(port, v)
    }
    fn io_read16(&mut self, port: u16) -> u16 {
        if Display::handles(port) {
            return self.io.display.read(port) as u16 | (self.io.display.read(port + 1) as u16) << 8;
        }
        if Rdc::handles(port) {
            return self.io.rdc.read16(port);
        }
        if lpo::Lpo::handles(port) {
            return self.io.lpo.read(port, true);
        }
        if (0xf0..=0xff).contains(&port) {
            // Arbiter commands decode address bits: 02h HoldIOP, 04h AllowRDC,
            // 08h AllowPC (the kernel's idle loop reads FCh = both).
            if port & 0x08 != 0 {
                self.io.pce.allow_pc(self.io.now_s, self.io.trace_pc);
            }
            return 0;
        }
        match port {
            0x80 => self.io.input_port_hi() | self.io.eeprom.input_port_bits(),
            0xb0 => {
                self.port_read(0xb0);
                0
            }
            _ => self.port_read(port) as u16 | (self.port_read(port.wrapping_add(1)) as u16) << 8,
        }
    }
    fn io_write16(&mut self, port: u16, v: u16) {
        if Rdc::handles(port) {
            self.io.rdc.write(port, v, &mut self.io.mem);
            return;
        }
        if port == 0xd0 {
            self.io.eeprom.write_config(v);
            return;
        }
        if lpo::Lpo::handles(port) {
            return self.io.lpo.write(port, v, true);
        }
        self.port_write(port, v as u8);
        self.port_write(port.wrapping_add(1), (v >> 8) as u8);
    }
    fn intr_line(&mut self, pcb: &Pcb186) -> bool {
        self.io.sync_irqs(pcb);
        self.io.pic_master.has_pending().is_some()
    }
    fn int_ack(&mut self, pcb: &mut Pcb186) -> u8 {
        self.io.sync_irqs(pcb);
        let io = &mut *self.io;
        match io.pic_master.has_pending() {
            Some(5) => {
                if let Some(s) = io.pic_slave.has_pending() {
                    io.pic_master.acknowledge(5);
                    return io.pic_slave.acknowledge(s);
                }
                io.pic_master.acknowledge(5)
            }
            Some(6) => match pcb.slave_acknowledge() {
                Some(v) => {
                    io.pic_master.acknowledge(6);
                    v
                }
                None => io.pic_master.acknowledge(6),
            },
            Some(l) => io.pic_master.acknowledge(l),
            None => (pcb.int_vector as u8 & 0xf8) | 7,
        }
    }
}

pub struct Daybreak {
    pub iop: I80186,
    /// Quarters of a 6085-2 microcycle carried between IOP instructions.
    clock_frac: u32,
    /// The PC option board's 80186 (runs only while it owns the bus).
    pub pc: I80186,
    /// The PC's last trapped IN, until it resumes (for the log).
    pc_pending_in: Option<pce::Trap>,
    pub cp: DaybreakCp,
    pub cs: ControlStore,
    pub io: Io,
    debt: i64,
    now_ns: u64,
    /// Host end of RS232C port A (8274 channel A) and its next poll time.
    rs232: crate::host::serial::Link,
    /// Frames of port A in the bit-synchronous mode.
    rs232_frames: Framer,
    /// Host end of the DCE port (8274 channel B): the local printer.
    dce: crate::host::serial::Link,
    rs232_next: u64,
    keys: VecDeque<(u64, u8)>,
    mouse_dx: i32,
    mouse_dy: i32,
    /// When the keyboard last had something to send.
    kbd_sent_ns: u64,
    last_render: Option<Instant>,
    dirty_frame: bool,
    trace_from: Option<u64>,
    /// A floppy waiting to be inserted (disk changes leave the drive empty briefly).
    pending_floppy: Option<(u64, FloppyImage)>,
    last_cursor: [u16; 16],
    watch_pcs: Vec<u32>,
    dumped: bool,
    /// DUNNOCK_PERF: per-emulated-second counters (next report time, doorbells, IOP interrupts).
    perf: Option<(u64, u64, u64, u64, u64)>,
    doorbells: u64,
    perf_fdc: u64,
    perf_enet: u64,
    upc_window: Option<(u64, u64)>,
    iop_instructions: u64,
    /// Insert floppies write-protected.
    pub floppy_wp: bool,
    /// DUNNOCK_EVENT_WINDOW=START:LEN (seconds): log doorbells, disk ops and Mesa interrupts.
    event_window: Option<(u64, u64)>,
    ev_prev: (bool, u64, u64),
}

impl Daybreak {
    pub fn new(cfg: &Config) -> io::Result<Daybreak> {
        let dir = crate::config::rom_dir().join("6085");
        let duke = cfg.model == crate::machine::Model::Duke;
        // The 6085's IOP boots from a 16 KB EPROM; the 6085-2's IOP-2 from a
        // 32 KB one (ROB2Duke, built from the same B2 sources).
        let default_rom = if duke { "iop-duke-b2.bin" } else { "iop-v2-1988.bin" };
        let rom_path = cfg.boot_rom.clone().unwrap_or_else(|| dir.join(default_rom));
        let rom = std::fs::read(&rom_path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", rom_path.display())))?;
        if rom.len() != memory::EPROM_SIZE && rom.len() != 2 * memory::EPROM_SIZE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{}: boot ROM must be 16384 or 32768 bytes", rom_path.display())));
        }
        let mut eeprom = I93C46::new();
        // The configuration EEPROM: an image file if one is given, otherwise
        // built from the configured system configuration.
        if let Some(p) = &cfg.eeprom {
            let img = std::fs::read(p).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", p.display())))?;
            eeprom.load(&img);
        }
        // System DRAM: 4 MB covers the 3.7 MB maximum configuration.
        let mem = IopMemory::new(rom, 4 << 20);
        let mac = cfg.host_mac();
        let mut host_prom = [0u8; 8];
        host_prom[..6].copy_from_slice(&mac);
        let mut ck = host_prom[0];
        for b in &host_prom[1..6] {
            ck ^= b;
            ck = ck.rotate_left(1);
        }
        host_prom[6] = ck;
        host_prom[7] = !ck;
        let link = crate::host::net::link_for(cfg, mac);
        let mut io = Io {
            mem,
            pce: pce::PceBoard::new(false),
            lpo: lpo::Lpo::new(lpo::Kind::None),
            pic_master: I8259::new(),
            pic_slave: I8259::new(),
            pic_options: I8259::new(),
            pit: I8254::new(),
            pit_clocks: 0,
            kbd: I8251::new(),
            fdc: I8272::with_timing(!cfg.fast_disks),
            eeprom,
            mpsc: I8274::new(),
            ppi: [0; 4],
            display: Display::new(),
            fb: Framebuffer::new(1216, 925),
            rdc: {
                let mut rdc = Rdc::with_timing(!cfg.fast_disks);
                rdc.track_read = duke;
                rdc
            },
            enet: {
                let mut enet = I82586::new(link);
                enet.address_mask = 0xFF_FFFF;
                enet
            },
            host_prom,
            led: 0,
            control_reg: 0,
            parity_irq: false,
            reset_reg: 0,
            prev_reset: 0,
            cs_reg: 0,
            mesa_latch: false,
            // Machine ID (port 80h bits 6-5): 11 = Daybreak; the 6085-2 reads
            // 10 and echoes control bit 0800h on input bit 1000h (MesaUpDn.asm
            // ReadMachineType / CheckDahlia).
            input_port: if duke { 0x0040 } else { 0x0060 },
            duke,
            retrace_accum: 0,
            retraces: 0,
            prev_fdc_int: false,
            prev_rdc_ctlr: false,
            prev_rdc_dma: false,
            dma_src: 0,
            dma_dst: 0,
            dma_count: 0,
            dma_done: None,
            diag_uart: Vec::new(),
            trace_io: false,
            kbd_log: std::env::var_os("DUNNOCK_KBD_LOG").is_some(),
            fdc_log: std::env::var_os("DUNNOCK_FDC_LOG").is_some(),
            event_log: false,
            now_s: 0.0,
            watch_mem: std::env::var("DUNNOCK_WATCH_MEM").map(|v| v.split(',').filter_map(|x| u32::from_str_radix(x, 16).ok()).collect()).unwrap_or_default(),
            trace_pc: 0,
        };
        // The rigid disk: a new pack takes the configured drive type.
        let mut sys = cfg.daybreak.clone();
        sys.normalize();
        if let Some(hd) = &cfg.hard_disk {
            let (c, h, s) = sys.disk_geometry();
            let configured = sysconfig::drive_type_for(rdc::Geometry { cylinders: c as usize, heads: h as usize, sectors: s as usize }, Some(sys.get(sysconfig::word::DISK_CODE)));
            let new_geom = configured.map(|d| d.geometry()).unwrap_or(rdc::Geometry::M1325);
            io.rdc.drive = if hd.exists() {
                rdc::RigidDrive::load(hd, new_geom, configured.map(|d| d.code))?
            } else {
                // A new pack, as the diagnostics' formatter would leave it.
                let t = configured.or_else(|| sysconfig::drive_type("m1325")).unwrap();
                let seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(1);
                format::diag_formatted(t, cfg.host_id, seq, duke, hd)
            };
            if sys.disk_auto {
                if let Some(d) = sysconfig::drive_type_for(io.rdc.drive.geom, io.rdc.drive.code) {
                    sys.set_drive_type(d);
                }
            }
        }
        if duke && cfg.eeprom.is_none() {
            // The 6085-2's fixed hardware: a 16K control store (the installer
            // refuses less) and 4.0 MB on the DCM-2 (memory code 0Ch = 12
            // units of 256 KB above the first megabyte, MesaVM.asm).
            sys.set_field(sysconfig::field_by_key("control_store"), 4);
            // (less only where memory is held back from Pilot).
            if cfg.installed_memory.is_none() {
                sys.set_field(sysconfig::field_by_key("memory"), 12);
            }
        }
        if cfg.eeprom.is_none() {
            io.eeprom.load(&sys.image());
        } else if let Some(p) = &cfg.eeprom {
            // The hardware below follows whatever the supplied EEPROM says.
            if let Ok(img) = std::fs::read(p) {
                sys = sysconfig::SysConfig::from_image(&img);
            }
        }
        // The hardware the configuration describes: installed memory (MEB
        // rows) and the monitor's size-sense pin (ECCC bit 0 = 15-inch).
        let mem_field = sysconfig::FIELDS.iter().find(|f| f.key == "memory").unwrap();
        // Fitted memory: as described, unless the configuration fits more
        // (or less) than the EEPROM tells the software.
        let fitted = if duke && cfg.eeprom.is_none() { 12 } else { cfg.installed_memory.unwrap_or_else(|| sys.field(mem_field)) };
        io.mem.top = memory::installed_bytes(fitted).min(io.mem.dram.len());
        let pc_field = sysconfig::FIELDS.iter().find(|f| f.key == "pc_board").unwrap();
        io.pce = pce::PceBoard::new(sys.flag(pc_field));
        io.lpo = lpo::Lpo::new(match sys.laser_option() {
            sysconfig::LaserOption::None => lpo::Kind::None,
            sysconfig::LaserOption::Lpo => lpo::Kind::Lpo,
            sysconfig::LaserOption::Spo => lpo::Kind::Spo,
        });
        let large = sysconfig::FIELDS.iter().find(|f| f.key == "display_large").unwrap();
        io.display.type_size = (io.display.type_size & !1) | (!sys.flag(large)) as u8;
        // Control store: one-hot 1 = 4K, 2 = 8K, 4 = 16K (6085-2; 3 before
        // Oct 1988), EEpromDefs.mesa.
        let cs_field = sysconfig::FIELDS.iter().find(|f| f.key == "control_store").unwrap();
        let cs_kwords = match sys.field(cs_field) {
            1 => 4,
            3 | 4 => 16,
            _ => 8,
        };
        if let Some(fd) = &cfg.floppy {
            let mut img = FloppyImage::load(fd)?;
            img.write_protected |= cfg.floppy_write_protect;
            io.fdc.set_disk(Some(img));
        }
        io.kbd.loopback_timed = true;
        io.kbd.loopback = false;
        let mut iop = I80186::new();
        iop.reset();
        let mut m = Daybreak {
            clock_frac: 0,
            iop,
            pc: {
                let mut pc = I80186::new();
                pc.reset();
                pc
            },
            pc_pending_in: None,
            cp: DaybreakCp::new(),
            cs: {
                let mut cs = ControlStore::default();
                cs.set_size(cs_kwords);
                cs
            },
            io,
            debt: 0,
            now_ns: 0,
            keys: VecDeque::new(),
            mouse_dx: 0,
            mouse_dy: 0,
            kbd_sent_ns: 0,
            last_render: None,
            dirty_frame: true,
            pending_floppy: None,
            last_cursor: [0; 16],
            dumped: false,
            rs232: crate::host::serial::Link::open(&cfg.rs232).unwrap_or_else(|e| {
                eprintln!("dunnock: {e}");
                crate::host::serial::Link::None
            }),
            dce: crate::host::serial::Link::open(&cfg.dce).unwrap_or_else(|e| {
                eprintln!("dunnock: serial.dce: {e}");
                crate::host::serial::Link::None
            }),
            rs232_frames: Framer::default(),
            rs232_next: 0,
            perf: std::env::var_os("DUNNOCK_PERF").map(|_| (1_000_000_000, 0, 0, 0, 0)),
            doorbells: 0,
            perf_fdc: 0,
            perf_enet: 0,
            upc_window: std::env::var("DUNNOCK_UPC_HIST").ok().and_then(|v| {
                let (a, b) = v.split_once(':')?;
                Some(((a.parse::<f64>().ok()? * 1e9) as u64, (b.parse::<f64>().ok()? * 1e9) as u64))
            }),
            iop_instructions: 0,
            floppy_wp: cfg.floppy_write_protect,
            event_window: std::env::var("DUNNOCK_EVENT_WINDOW").ok().and_then(|v| {
                let (a, b) = v.split_once(':')?;
                Some(((a.parse::<f64>().ok()? * 1e9) as u64, (b.parse::<f64>().ok()? * 1e9) as u64))
            }),
            ev_prev: (false, 0, 0),
            watch_pcs: std::env::var("DUNNOCK_WATCH_PC").map(|v| v.split(',').filter_map(|x| u32::from_str_radix(x, 16).ok()).collect()).unwrap_or_default(),
            trace_from: std::env::var("DUNNOCK_TRACE_IO").ok().and_then(|v| v.parse::<f64>().ok()).map(|s| (s * 1e9) as u64),
        };
        // The boot ROM accepts a boot-icon key once its self-tests are done (~8 s).
        let icon = match cfg.boot {
            BootDevice::Default => None,
            BootDevice::Rigid => Some(99),
            BootDevice::Floppy => Some(100),
            BootDevice::Ethernet | BootDevice::AlternateEthernet => Some(101),
            BootDevice::TridentDiagnostics1 | BootDevice::TridentDiagnostics2 | BootDevice::TridentDiagnostics3 | BootDevice::HeadCleaning => None,
            BootDevice::RigidDiagnostics => Some(103),
            BootDevice::FloppyDiagnostics => Some(104),
            BootDevice::EthernetDiagnostics => Some(105),
        };
        for &k in icon.iter().chain(&cfg.boot_keys) {
            m.keys.push_back((8_000_000_000, k));
            m.keys.push_back((8_200_000_000, k | KEY_UP));
        }
        Ok(m)
    }

    /// One instruction of the PC option board's 80186, which owns the bus
    /// while the IOP waits in its AllowPC read. An I/O instruction ends its
    /// turn: the cycle is latched for the IOP (master IR7), and an IN is
    /// completed by an NMI when the PC next runs.
    fn step_pc(&mut self) -> u32 {
        if let Some(t) = self.pc_pending_in.take() {
            // The IOP's answer, in the BIOS mailbox at F000:D004 (D006 = FFh: word).
            let m = |a: u32| self.io.mem.pc_read8(a);
            let v = m(0xfd004) as u16 | (m(0xfd005) as u16) << 8;
            let word = m(0xfd006) == 0xff;
            eprintln!("{:12.6}s PC IN  {:04x} = {}", self.now_ns as f64 / 1e9, t.port, if word { format!("{v:04x}") } else { format!("{:02x}", v & 0xff) });
        }
        if std::mem::take(&mut self.io.pce.nmi) {
            self.pc.raise_nmi();
        }
        let int0 = self.io.pce.pic.has_pending().is_some();
        self.pc.set_int_pin(0, int0);
        let clocks = {
            let mut bus = PcBus { io: &mut self.io };
            self.pc.step(&mut bus)
        };
        // The IOP's own timers keep counting while it is held.
        self.iop.tick_peripherals(clocks);
        if let Some(t) = self.io.pce.trapped.take() {
            self.io.pce.running = false;
            if t.is_in {
                self.pc.raise_nmi();
                if self.io.pce.log && !matches!(t.port, 0x20 | 0x61) {
                    self.pc_pending_in = Some(t);
                }
            }
            self.io.pic_master.raise_irq(7);
            if self.io.pce.log && !matches!(t.port, 0x20 | 0x61) && self.io.pce.traps < 200_000 {
                eprintln!(
                    "{:12.6}s PC {:05x} trap {} {:04x}{} {:04x}",
                    self.now_ns as f64 / 1e9,
                    self.pc.pc(),
                    if t.is_in { "IN " } else { "OUT" },
                    t.port,
                    if t.word { "w" } else { " " },
                    t.data
                );
            }
        }
        clocks
    }

    /// One IOP instruction plus the CP cycles and device time it covers.
    #[inline]
    pub fn step(&mut self) -> u32 {
        let clocks = self.step_inner();
        self.io.sync_pit();
        clocks
    }

    #[inline]
    fn step_inner(&mut self) -> u32 {
        if !self.watch_pcs.is_empty() {
            let pc = self.iop.pc();
            if self.watch_pcs.contains(&pc) {
                let sp = ((self.iop.sregs[2] as u32) << 4) + self.iop.regs[4] as u32;
                let st: Vec<String> = (0..6).map(|i| format!("{:04x}", self.io.mem.read8(sp + 2 * i) as u16 | (self.io.mem.read8(sp + 2 * i + 1) as u16) << 8)).collect();
                eprintln!("[{:.4}s] PC {pc:05x} AX={:04x} BX={:04x} CX={:04x} DX={:04x} DI={:04x} ES={:04x} DS={:04x} stack {}", self.now_ns as f64 / 1e9, self.iop.regs[0], self.iop.regs[3], self.iop.regs[1], self.iop.regs[2], self.iop.regs[7], self.iop.sregs[0], self.iop.sregs[3], st.join(" "));
            }
        }
        if self.io.pce.log || !self.io.watch_mem.is_empty() {
            self.io.trace_pc = self.iop.pc();
            self.io.now_s = self.now_ns as f64 / 1e9;
        }
        if let Some(t) = self.trace_from {
            if self.now_ns >= t {
                self.io.trace_io = true;
                self.io.trace_pc = self.iop.pc();
            }
        }
        let pcb = &self.iop.pcb;
        self.io.dma_src = ((pcb.peek16(0xc2) as u32 & 0xf) << 16) | pcb.peek16(0xc0) as u32;
        self.io.dma_dst = ((pcb.peek16(0xc6) as u32 & 0xf) << 16) | pcb.peek16(0xc4) as u32;
        self.io.dma_count = pcb.peek16(0xc8);
        if self.io.pce.reset_cpu {
            self.io.pce.reset_cpu = false;
            self.pc.reset();
        }
        let cpu_clocks = if self.io.pce.running {
            self.step_pc()
        } else {
            let mut bus = IopBus { io: &mut self.io, cp: &mut self.cp, cs: &mut self.cs };
            let mut c = self.iop.step(&mut bus);
            if bus.io.lpo.dma_request() && self.iop.dma_request(1, &mut bus) {
                c += 8;
            }
            c
        };
        let clocks = cpu_clocks;
        self.iop_instructions += 1;
        if let Some(d) = self.io.dma_done.take() {
            let pcb = &mut self.iop.pcb;
            pcb.write16(0xc0, d.src as u16);
            pcb.write16(0xc2, ((d.src >> 16) & 0xf) as u16);
            pcb.write16(0xc4, d.dst as u16);
            pcb.write16(0xc6, ((d.dst >> 16) & 0xf) as u16);
            pcb.write16(0xc8, d.count);
            pcb.timer_pulse(1, d.bytes);
            if d.terminal {
                pcb.write16(0x58, 0);
            }
        }
        let io = &mut self.io;
        io.pit_clocks += clocks;
        if io.pit_clocks >= 1 << 30 {
            io.sync_pit();
        }
        io.kbd.tick(clocks);
        io.rdc.tick(clocks);
        io.lpo.tick(clocks as u64);
        {
            let mut m = EnetMem(&mut io.mem);
            if io.enet.tick(clocks, &mut m) {
                io.pic_slave.raise_irq(1);
            }
        }
        io.retrace_accum += clocks;
        let field = if io.display.type_size & 1 != 0 { FIELD_CLOCKS_15 } else { FIELD_CLOCKS_19 };
        if io.retrace_accum >= field {
            io.retrace_accum -= field;
            io.raise_retrace();
            self.dirty_frame = true;
        }
        if io.mem.parity.active() || io.parity_irq {
            let pe = io.mem.parity.interrupt();
            if pe != io.parity_irq {
                io.parity_irq = pe;
                io.pic_master.set_irq_line(0, pe);
            }
        }
        io.sync_irqs(&self.iop.pcb);
        if io.pce.fitted {
            io.pce.tick(self.now_ns);
            // Any pending IOP interrupt takes the bus back from the PC.
            if io.pce.running && (io.pic_master.has_pending().is_some() || io.pce.in_reset) {
                io.pce.running = false;
            }
        }
        // The 6085-2's MPB-2 runs a 100 ns microcycle against the 6085's 125,
        // and the Mesa-bus 8254 is clocked with it (Pilot: 1280 us per hundred
        // pulses and 40 ms ticks, against 1600 and 50, ProcessorHeadDove.mesa).
        // The IOP keeps its 8 MHz: the boot diagnostics time the display's
        // retrace and the CP against 80186 loops with the 6085's limits.
        let cp_clocks = if self.io.duke {
            self.clock_frac += clocks * 5;
            let c = self.clock_frac / 4;
            self.clock_frac %= 4;
            c
        } else {
            clocks
        };
        self.cp.advance_pit(cp_clocks);
        {
            let mut mem = CpMemory { top: self.io.mem.top, ram: &mut self.io.mem.dram, parity: &mut self.io.mem.parity, keys: &self.io.mem.keys };
            self.cp.run_cycles(cp_clocks, &self.cs, &mut mem);
        }
        if let Some((start, len)) = self.event_window {
            if self.now_ns >= start && self.now_ns < start + len {
                let t = (self.now_ns - start) as f64 / 1e3;
                let (pm, pops, pbells) = self.ev_prev;
                if self.cp.mint != pm {
                    eprintln!("{t:10.1}us  CP interrupt from IOP {}", if self.cp.mint { "raised" } else { "taken (IntStat)" });
                }
                if self.io.rdc.ops != pops {
                    eprintln!("{t:10.1}us  disk op #{}", self.io.rdc.ops);
                }
                if self.cp.mesa_int_edge && self.doorbells == pbells {
                    eprintln!("{t:10.1}us  doorbell CP->IOP");
                }
                self.ev_prev = (self.cp.mint, self.io.rdc.ops, self.doorbells);
            }
        }
        if self.cp.mesa_int_edge {
            self.cp.mesa_int_edge = false;
            self.doorbells += 1;
            if !self.io.mesa_latch {
                self.io.mesa_latch = true;
                self.io.pic_slave.raise_irq(5);
            }
        }
        self.now_ns += clocks as u64 * NS_PER_CLOCK;
        self.io.fdc.poll(self.now_ns);
        self.io.mpsc.tick(self.now_ns);
        if self.io.mpsc.log {
            self.io.now_s = self.now_ns as f64 / 1e9;
        }
        if self.now_ns >= self.rs232_next {
            self.poll_rs232();
        }
        if let Some((start, len)) = self.event_window {
            self.io.event_log = self.now_ns >= start && self.now_ns < start + len;
        }
        if self.io.fdc_log || self.io.event_log {
            self.io.now_s = self.now_ns as f64 / 1e9;
        }
        clocks
    }

    /// Exchange RS232C port A traffic with the host, once per emulated
    /// millisecond: about one character time at 9600 baud, so host input is
    /// paced like a real line and never overruns the 8274.  The far end of
    /// the link is the modem: its signals are on while one is connected.
    fn poll_rs232(&mut self) {
        self.rs232_next = self.now_ns + 1_000_000;
        let on = self.rs232.connected();
        self.io.mpsc.set_carrier(false, on);
        // Input port bit 10: data set ready, active low.
        self.io.input_port = self.io.input_port & !0x0400 | if on { 0 } else { 0x0400 };
        let out = std::mem::take(&mut self.io.mpsc.a.output);
        self.rs232.send(&out);
        if self.io.mpsc.synchronous(false) {
            Framer::send(&mut self.rs232, &self.io.mpsc.take_frames(false));
            if self.io.mpsc.wants_frame(false) {
                if let Some(frame) = self.rs232_frames.receive(&mut self.rs232, MAX_FRAME) {
                    self.io.mpsc.receive_frame(false, &frame);
                }
            }
        } else if self.io.mpsc.rx_pending(false) == 0 {
            if let Some(&b) = self.rs232.receive(1).first() {
                self.io.mpsc.receive(false, b);
            }
        }
        self.poll_dce();
    }

    /// The DCE port (channel B): the local printer.
    fn poll_dce(&mut self) {
        let out = std::mem::take(&mut self.io.mpsc.b.output);
        if matches!(self.dce, crate::host::serial::Link::None) {
            return;
        }
        self.dce.send(&out);
        if self.io.mpsc.rx_pending(true) == 0 {
            if let Some(&b) = self.dce.receive(1).first() {
                self.io.mpsc.receive(true, b);
            }
        }
    }

    /// Feed the keyboard UART: timed key events first, then mouse reports.
    fn pump_input(&mut self) {
        while let Some(&(at, code)) = self.keys.front() {
            if at > self.now_ns {
                break;
            }
            self.keys.pop_front();
            if self.io.kbd_log {
                eprintln!("kbd host {code:02x} at {:.3}s backlog {}", self.now_ns as f64 / 1e9, self.io.kbd.rx_backlog());
            }
            self.io.kbd.push_rx(code);
        }
        if self.io.kbd.rx_backlog() == 0 && (self.mouse_dx != 0 || self.mouse_dy != 0) {
            // The host delivers motion once a frame; a real mouse reports
            // small steps as it goes.  Sending a quarter of what is pending
            // per report spreads a frame's motion over about 12 ms of
            // reports instead of one jump (which Pilot's acceleration would
            // also magnify).
            let step = |p: i32| if p == 0 { 0 } else { p.signum() * ((p.abs() + 3) / 4).clamp(1, 127) };
            let dx = step(self.mouse_dx);
            let dy = step(self.mouse_dy);
            self.mouse_dx -= dx;
            self.mouse_dy -= dy;
            let sm = |d: i32| if d < 0 { 0x80 | (-d) as u8 } else { d as u8 };
            self.io.kbd.push_rx(0xff);
            self.io.kbd.push_rx(sm(dx));
            self.io.kbd.push_rx(sm(dy));
        }
        // An idle keyboard re-sends the mouse coordinates every 400-500 ms
        // (IOP-TR ch. 9); the boot diagnostics' system test uses these
        // interrupts as its time base and reports fault 0080 without them.
        // The keyboard is silent while held in reset, and cut off from the
        // UART while that is looped back.
        let connected = self.io.reset_reg & 0x4020 == 0x0020;
        if !connected || self.io.kbd.rx_backlog() != 0 {
            self.kbd_sent_ns = self.now_ns;
        } else if self.now_ns - self.kbd_sent_ns >= KBD_IDLE_NS {
            self.kbd_sent_ns = self.now_ns;
            for b in [0xff, 0, 0] {
                self.io.kbd.push_rx(b);
            }
        }
    }

    pub fn render(&mut self) {
        let io = &mut self.io;
        io.display.render(&io.mem.dram, &mut io.fb);
        self.dirty_frame = false;
        self.last_render = Some(Instant::now());
    }

    /// What a host key is on the 6085, for Help ▸ Keyboard: the 6085 name,
    /// then the 1186's label where it differs.
    pub fn key_label(k: Key) -> Option<&'static str> {
        use Key::*;
        Some(match k {
            Backspace => "BACK\nSPACE",
            Tab => "TAB",
            Return => "RETURN",
            LShift | RShift => "SHIFT",
            CapsLock => "LOCK",
            Backquote => "ESC\n(symbol)",
            Backslash => "\\ |\n(` ~)",
            Escape => "STOP",
            Delete => "DELETE",
            RAlt | Left => "EXPAND",
            LAlt => "META",
            LCtrl | RCtrl => "PROPS\n(CTRL)",
            F11 => "KEYBOARD",
            F12 => "PROPS\n(EDIT)",
            Up => "OPEN\n(HELP)",
            Down => "UNDO",
            Right => "NEXT",
            PageUp => "COPY",
            PageDown => "MOVE",
            Home => "SAME",
            End => "FIND",
            Insert => "AGAIN",
            NumLock => "CLEAR\n(DO IT)",
            KpEnter => ",",
            F1 => "CENTER",
            F2 => "BOLD",
            F3 => "ITALIC",
            F4 => "CASE",
            F5 => "STRIKE-\nOUT",
            F6 => "UNDER-\nLINE",
            F7 => "SUPER/\nSUB",
            F8 => "LARGER/\nSMALLER",
            F9 => "MARGINS",
            F10 => "FONT\n(LOOKS)",
            Space => "",
            _ if Self::key_code(k).is_some() => "",
            _ => return None,
        })
    }

    /// Host key to 6085 keyboard station code.  Station codes were read off
    /// the machine: each was held down and the bit it sets in Pilot's
    /// keyboard bitmap identified. Names in comments are the 6085's; the 1186 relabels a few.
    /// The layout is GVWin's (gvwin-port), as the 8010's and the ViewBoards'
    /// is; Ctrl and Alt are what Lisp takes for them.
    pub(crate) fn key_code(k: Key) -> Option<u8> {
        use Key::*;
        Some(match k {
            Q => 19, W => 20, E => 21, R => 22, T => 23, Y => 24, U => 25, I => 26, O => 27, P => 28,
            A => 33, S => 34, D => 35, F => 36, G => 37, H => 38, J => 39, K => 40, L => 41,
            Z => 47, X => 48, C => 49, V => 50, B => 51, N => 52, M => 53,
            Num1 => 5, Num2 => 6, Num3 => 7, Num4 => 8, Num5 => 9,
            Num6 => 10, Num7 => 11, Num8 => 12, Num9 => 13, Num0 => 14,
            Minus => 15, Equals => 16, LBracket => 29, RBracket => 30, Semicolon => 42, Quote => 43,
            Comma => 54, Period => 55, Slash => 56, Space => 61,
            Backspace => 17,          // Back Space
            Tab => 18,                // (Para)Tab
            Return => 31,             // NewPara (Return)
            LShift => 45, RShift => 57, CapsLock => 109,
            Backquote => 4,           // the key left of 1 (ESC on the 1186, a symbol key)
            Backslash => 44,          // \ |, beside RETURN, as seen in ViewPoint (` ~ on the 1186)
            Escape => 84,             // STOP
            Delete => 85,             // DELETE
            RAlt | Left => 63,        // DEFINE/EXPAND ("EXPAND")
            LAlt => 46,               // META (the 1186's left Alt)
            LCtrl | RCtrl | F12 => 94, // PROPS ("EDIT"): Lisp's CTRL (1186 User's Guide)
            F11 => 58,                // KEYBOARD: Ctrl in PC Emulation (pcetrain: <KEYBOARD> = Ctrl)
            Up => 93,                 // OPEN ("HELP")
            Down => 86,               // UNDO
            Right => 72,              // SKIP/NEXT ("NEXT", keypad)
            PageUp => 89,             // COPY
            PageDown => 92,           // MOVE
            Home => 91,               // SAME
            End => 88,                // FIND
            Insert => 87,             // AGAIN
            F1 => 99,                 // CENTER
            F2 => 100,                // BOLD
            F3 => 101,                // ITALIC
            F4 => 102,                // CASE
            F5 => 103,                // STRIKEOUT
            F6 => 104,                // UNDERLINE
            F7 => 105,                // SUPER/SUB
            F8 => 106,                // LARGER/SMALLER
            F9 => 107,                // MARGINS
            F10 => 108,               // FONT ("LOOKS")
            NumLock => 68,            // CLEAR ("PrtSc / DO IT", keypad)
            Kp7 => 69, Kp8 => 70, Kp9 => 71, Kp4 => 73, Kp5 => 74, Kp6 => 75,
            Kp1 => 77, Kp2 => 78, Kp3 => 79, Kp0 => 80, KpPeriod => 82,
            KpEnter => 83,            // the keypad's comma
            KpPlus => 64, KpMinus => 65, KpMultiply => 66, KpDivide => 67,
            _ => return None,
        })
    }
}

impl Machine for Daybreak {
    fn scanner(&self) -> Option<std::sync::Arc<crate::host::scan::Glass>> {
        self.io.lpo.scanner.as_ref().map(|s| s.glass.clone())
    }

    fn reconnect(&mut self, old: &Config, new: &Config) -> Result<(), String> {
        let mut failures = Failures::default();
        crate::machine::replug(&mut failures, "Serial", &old.rs232, &new.rs232, &mut self.rs232);
        crate::machine::replug(&mut failures, "Printer", &old.dce, &new.dce, &mut self.dce);
        self.io.fdc.timed = !new.fast_disks;
        if old.network_differs(new) {
            self.io.enet.set_link(Box::new(crate::host::net::NullLink));
            self.io.enet.set_link(crate::host::net::link_for(new, new.host_mac()));
        }
        failures.finish()
    }

    fn consoles(&self) -> Vec<(&'static str, std::sync::Arc<crate::host::serial::ConsolePipe>)> {
        let ports = [("RS232C port A", &self.rs232), ("DCE port", &self.dce)];
        ports.into_iter().filter_map(|(name, l)| l.console().map(|p| (name, p))).collect()
    }

    fn name(&self) -> &'static str {
        "Xerox 6085 (Daybreak)"
    }

    fn run_for(&mut self, ns: u64) {
        self.run_for_deferred(ns);
        if self.dirty_frame && self.last_render.map(|t| t.elapsed().as_millis() >= 15).unwrap_or(true) {
            self.render();
        }
    }

    fn run_for_deferred(&mut self, ns: u64) {
        self.debt += ns as i64;
        // Rigid-disk sectors are written through as they are written; a
        // changed floppy is written back at most a second later.
        if let Some(d) = self.io.fdc.disk.as_mut() {
            d.flush_due();
        }
        if let Ok(spec) = std::env::var("DUNNOCK_DUMP_MEM") {
            // "SECONDS:PATH" -- dump IOP SRAM and DRAM once.
            if let Some((t, p)) = spec.split_once(':') {
                let t: f64 = t.parse().unwrap_or(0.0);
                if !self.dumped && self.now_ns as f64 / 1e9 >= t {
                    self.dumped = true;
                    let _ = std::fs::write(format!("{p}.sram"), &self.io.mem.sram);
                    let _ = std::fs::write(format!("{p}.dram"), &self.io.mem.dram);
                    eprintln!("dumped memory at {:.3}s", self.now_ns as f64 / 1e9);
                }
            }
        }
        if let Some((at, _)) = &self.pending_floppy {
            if self.now_ns >= *at {
                let (_, img) = self.pending_floppy.take().unwrap();
                self.io.fdc.set_disk(Some(img));
            }
        }
        if let Some((start, len)) = self.upc_window {
            if self.now_ns >= start && self.cp.upc_hist.is_none() && self.now_ns < start + len {
                self.cp.upc_hist = Some(vec![0; cp::BANKS * cp::BANK_WORDS]);
            }
            if self.now_ns >= start + len {
                if let Some(h) = self.cp.upc_hist.take() {
                    let total: u64 = h.iter().sum();
                    let mut v: Vec<(usize, u64)> = h.into_iter().enumerate().filter(|(_, c)| *c > 0).collect();
                    v.sort_by_key(|e| std::cmp::Reverse(e.1));
                    eprintln!("uPC histogram ({} microinstructions, {} distinct):", total, v.len());
                    for (a, c) in v.iter().take(40) {
                        eprintln!("  bank {} {:03x}: {:5.2}%", a / cp::BANK_WORDS, a % cp::BANK_WORDS, *c as f64 * 100.0 / total as f64);
                    }
                }
                self.upc_window = None;
            }
        }
        if let Some((next, ops, bells, cp, iop)) = self.perf {
            if self.now_ns >= next {
                eprintln!(
                    "perf {:.0}s: rdc ops {} floppy {} KB enet tx {} doorbells {} CP {}k uinstr IOP {}k instr  IOP cs:ip {:04x}:{:04x}",
                    self.now_ns as f64 / 1e9,
                    self.io.rdc.ops - ops,
                    (self.io.fdc.bytes_moved - self.perf_fdc) / 1024,
                    self.io.enet.frames_sent - self.perf_enet,
                    self.doorbells - bells,
                    (self.cp.instructions - cp) / 1000,
                    (self.iop_instructions - iop) / 1000,
                    self.iop.sregs[1],
                    self.iop.ip
                );
                self.perf = Some((next + 1_000_000_000, self.io.rdc.ops, self.doorbells, self.cp.instructions, self.iop_instructions));
                self.perf_fdc = self.io.fdc.bytes_moved;
                self.perf_enet = self.io.enet.frames_sent;
            }
        }
        while self.debt > 0 {
            self.pump_input();
            let c = self.step_inner();
            self.debt -= c as i64 * NS_PER_CLOCK as i64;
        }
        self.io.sync_pit();
    }

    fn now_ns(&self) -> u64 {
        self.now_ns
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.io.fb
    }

    fn refresh_display(&mut self) {
        self.render();
    }

    fn key(&mut self, key: Key, down: bool) {
        if let Some(c) = Self::key_code(key) {
            self.keys.push_back((0, if down { c } else { c | KEY_UP }));
        }
    }

    fn peek(&mut self, addr: u32, len: usize) -> Vec<u8> {
        (0..len as u32).map(|i| self.io.mem.read8(addr + i)).collect()
    }

    fn dump_memory(&mut self, p: &str) {
        let _ = std::fs::write(format!("{p}.sram"), &self.io.mem.sram);
        let _ = std::fs::write(format!("{p}.dram"), &self.io.mem.dram);
    }

    fn raw_key(&mut self, code: u8, down: bool) {
        let c = code & 0x7f;
        self.keys.push_back((0, if down { c } else { c | KEY_UP }));
    }

    fn key_watch(&self) -> Option<&crate::machine::key_watch::KeyWatch> {
        Some(&self.io.mem.keys)
    }

    fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.mouse_dx += dx;
        self.mouse_dy += dy;
    }

    fn mouse_button(&mut self, b: MouseButton, down: bool) {
        let c = match b {
            MouseButton::Left => 1,
            MouseButton::Right => 2,
            MouseButton::Middle => 3,
        };
        self.keys.push_back((0, if down { c } else { c | KEY_UP }));
    }

    /// The speaker: 80186 timer 0 (2 MHz) toggles it, gated by control
    /// register bit 14 (EnSpkr); in dual max-count mode the output is high
    /// for max-count A and low for max-count B.
    fn beeper(&self) -> Option<f64> {
        if self.io.control_reg & 0x4000 == 0 {
            return None;
        }
        let t = &self.iop.pcb.timers[0];
        if t.mode & 0x8000 == 0 {
            return None;
        }
        let a = if t.max_a == 0 { 65536.0 } else { t.max_a as f64 };
        let period = if t.mode & 0x0002 != 0 {
            a + if t.max_b == 0 { 65536.0 } else { t.max_b as f64 }
        } else {
            2.0 * a
        };
        let f = 2_000_000.0 / period;
        (20.0..=20_000.0).contains(&f).then_some(f)
    }

    fn mp_code(&self) -> Option<u16> {
        Some(self.io.led)
    }

    fn insert_floppy(&mut self, _drive: super::FloppyDrive, path: Option<&Path>) -> io::Result<()> {
        let new = match path {
            Some(p) => {
                let mut img = FloppyImage::load(p)?;
                img.write_protected |= self.floppy_wp;
                Some(img)
            }
            None => None,
        };
        // Eject now; the new disk goes in three seconds later, as an
        // operator would.  A disk that cannot be saved stays in the drive:
        // its changes are only in memory.
        if let Some(old) = self.io.fdc.disk_mut() {
            old.save_if_modified()?;
        }
        self.io.fdc.set_disk(None);
        self.pending_floppy = new.map(|img| (self.now_ns + 3_000_000_000, img));
        Ok(())
    }

    fn floppy_file(&self, _drive: super::FloppyDrive) -> Option<std::path::PathBuf> {
        self.io.fdc.disk().map(|d| d.path.clone())
    }

    /// The last save, after the developer's traces and counts, if any
    /// were asked for, are printed.
    fn shutdown(&mut self) -> Result<(), String> {
        if let (Some(f), Ok(p)) = (&self.cp.feat, std::env::var("DUNNOCK_FEAT")) {
            let out: String = f.iter().map(|(k, v)| format!("{k}\t{v:04x}\n")).collect();
            let _ = std::fs::write(p, out);
        }
        if let Some(c) = &self.cp.op_count {
            eprintln!("opcode dispatch counts (opcode=count):");
            for (i, n) in c.iter().enumerate().filter(|(_, n)| **n > 0) {
                eprint!("{i:02x}={n} ");
            }
            eprintln!();
        }
        if let Some(h) = &self.cp.op_hist {
            eprintln!("last {} opcode dispatches (uPC: opcode):", h.len());
            for (i, (pc, op, ib)) in h.iter().enumerate() {
                eprint!("{pc:03x}:{op:02x}@{ib:05x}{}", if i % 8 == 7 { "\n" } else { " " });
            }
            eprintln!();
        }
        if let Ok(p) = std::env::var("DUNNOCK_DUMP_CS") {
            let mut out = Vec::new();
            for w in &self.cs.words {
                out.extend_from_slice(&w.to_le_bytes());
            }
            let _ = std::fs::write(p, out);
        }
        if let Some(h) = &self.cp.map_hist {
            eprintln!("last {} Map<- references (uPC vpage=entry):", h.len());
            for (i, (pc, va, e)) in h.iter().enumerate() {
                eprint!("{pc:03x}:{va:05x}={e:04x}{}", if i % 8 == 7 { "\n" } else { " " });
            }
            eprintln!();
        }
        if let Some(h) = &self.cp.flag_hist {
            eprintln!("last {} map-flag dispatches (uPC kind xbus; kind 0 XRefBr 1 XwdDisp 2 XWtOKDisp):", h.len());
            for (i, (pc, k, x, va)) in h.iter().enumerate() {
                eprint!("{pc:03x}:{k}:{x:04x}@{va:05x}{}", if i % 8 == 7 { "\n" } else { " " });
            }
            eprintln!();
        }
        self.save()
    }

    fn save(&mut self) -> Result<(), String> {
        let mut unsaved = Failures::default();
        unsaved.check("rigid disk", self.io.rdc.drive.save());
        unsaved.check("floppy", self.io.fdc.disk_mut().map_or(Ok(()), |d| d.save_if_modified()));
        unsaved.finish()
    }

    fn status(&self) -> String {
        format!(
            "6085  MP {:04x}  DCtl {:02x}  CP {}M uinstr{}  IOP {:04x}:{:04x}  disk ops {}  PIC m irr/isr/imr {:02x}/{:02x}/{:02x} s {:02x}/{:02x}/{:02x}",
            self.io.led,
            self.io.display.control(),
            self.cp.instructions / 1_000_000,
            if self.cp.running() { "" } else { " (halted)" },
            self.iop.sregs[crate::cpu::i80186::CS],
            self.iop.ip,
            self.io.rdc.ops,
            self.io.pic_master.irr(), self.io.pic_master.isr(), self.io.pic_master.imr(),
            self.io.pic_slave.irr(), self.io.pic_slave.isr(), self.io.pic_slave.imr()
        )
    }

    fn take_tty_output(&mut self) -> Vec<u8> {
        let mut v = std::mem::take(&mut self.io.diag_uart);
        if std::env::var("DUNNOCK_SHOW_CURSOR").is_ok() {
            let rows = self.io.display.cursor_rows();
            if rows != self.last_cursor {
                self.last_cursor = rows;
                let mut t = format!("[{:.3}s] cursor sprite:\n", self.now_ns as f64 / 1e9);
                for r in rows {
                    for b in 0..16 {
                        t.push(if r & (0x8000 >> b) != 0 { '#' } else { '.' });
                    }
                    t.push('\n');
                }
                v.extend_from_slice(t.as_bytes());
            }
        }
        v
    }

    fn reset(&mut self) {
        self.iop.reset();
        self.cp.reset();
        self.cp.reset_held = true;
        self.io.pic_master.reset();
        self.io.pic_slave.reset();
        self.io.pic_options.reset();
        self.io.pit.reset();
        self.io.kbd.reset();
        self.io.kbd.loopback = self.io.reset_reg & 0x4000 != 0;
        self.io.fdc.reset();
        self.io.enet.reset();
        self.io.mem.map = [0xff; 16];
        self.io.prev_reset = 0;
    }
}
