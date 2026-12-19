//! Intel 82586 LAN coprocessor (the 6085's Ethernet controller).
//!
//! The 82586 is a bus master: it reads its control structures from memory
//! and posts status there.  The guest rings Channel Attention by writing
//! port 0xA0/0xA1 (ENetAttn); the chip interrupts on slave 8259 IR1, which
//! the guest clears by reading port 0xC0 (ClrENetIntr).
//!
//! # From Doovke (command-completion model)
//! * The first CA after reset reads the SCP at 0xFFFF6 (ISCP pointer at +6,
//!   24 bits), the ISCP (busy byte, SCB offset at +2, SCB base at +4), clears
//!   the busy byte, writes SCB status = CNA and interrupts.
//! * **Addresses are masked with [`I82586::address_mask`]** (default 0xFFFFF,
//!   the IOP's 20-bit space).  The 6085 sets 24 bits and decodes them in its
//!   [`EnetMemory`]: the boot EPROM's SCP holds ISCP = 0xF000A0 (IOP memory
//!   0x000A0), while Pilot's driver uses buffers in main memory.
//! * Later CAs execute the SCB: ACK bits clear the matching status bits; CU
//!   Start walks the command list (EL ends it, S suspends it, a self-link or
//!   256 blocks stop it), marking each block C|OK, and sets status CX|CNA;
//!   RU Start sets RUS = ready.  The command word is cleared (that is how the
//!   chip says it took the command) and an interrupt follows.
//! * **The interrupt is delayed** [`I82586::interrupt_delay_clocks`] (2000
//!   clocks, ~250 us) after the CA: the driver rings CA and then waits, and
//!   answering inside the OUT instruction lets the interrupt land before the
//!   wait is armed, which hangs it.  Each CA restarts the delay.
//! * The SCB RESET bit is a software reset (82586 Reference Manual 2.3.2;
//!   Doovke ignored it): the chip stops both units, clears the command word
//!   without an interrupt, and the next CA re-reads SCP/ISCP.
//!
//! # Added: real frame I/O over a [`PacketLink`]
//! * IA-Setup, Configure (address-location AL-LOC, loopback, promiscuous,
//!   broadcast disable), MC-Setup, Transmit, TDR (reports link OK),
//!   Diagnose (passes), NOP, Dump (configuration and individual address only).
//! * Transmit gathers the TBD chain (EOF-terminated); with AL-LOC = 0 the chip
//!   prepends the destination and length/type from the TCB and its own
//!   address, in memory byte order.  No padding is added.
//! * Receive follows the RFA: frames passing the address filter fill the
//!   current RFD (header in the RFD when AL-LOC = 0) and its RBD chain; the
//!   chip links each RFD to the next free RBD.  An RFD with EL (or S) takes
//!   the RU to no-resources (suspended) and raises RNR; running out of RBDs
//!   truncates the frame and does the same.  FR is raised and an interrupt
//!   scheduled.  Frames arriving while the RU is not ready are dropped.
//! * The link is polled every [`I82586::poll_interval_clocks`].

use crate::host::net::PacketLink;

/// The chip's view of memory: the IOP's physical address space.  Addresses
/// passed in are already masked with [`I82586::address_mask`].
pub trait EnetMemory {
    fn read8(&mut self, addr: u32) -> u8;
    fn write8(&mut self, addr: u32, v: u8);
    fn read16(&mut self, addr: u32) -> u16 {
        self.read8(addr) as u16 | (self.read8(addr.wrapping_add(1)) as u16) << 8
    }
    fn write16(&mut self, addr: u32, v: u16) {
        self.write8(addr, v as u8);
        self.write8(addr.wrapping_add(1), (v >> 8) as u8);
    }
}

/// System configuration pointer: the fixed address fetched on the first CA.
pub const SCP_ADDRESS: u32 = 0xFFFFF6;

// SCB status.
const STAT_CX: u16 = 0x8000;
const STAT_FR: u16 = 0x4000;
const STAT_CNA: u16 = 0x2000;
const STAT_RNR: u16 = 0x1000;
const STAT_ACK_MASK: u16 = 0xF000;
const STAT_RUS_MASK: u16 = 0x0070;
const RUS_SUSPENDED: u16 = 0x0010;
const RUS_NO_RESOURCES: u16 = 0x0020;
const RUS_READY: u16 = 0x0040;

// Command/frame descriptor status.
const CB_COMPLETE: u16 = 0x8000;
const CB_OK: u16 = 0x2000;
const RFD_NO_RESOURCES: u16 = 0x0200;
// Command word / descriptor flags.
const EL: u16 = 0x8000;
const SUSPEND: u16 = 0x4000;
const NIL: u16 = 0xFFFF;

const MAX_FRAME: usize = 1518;

pub struct I82586 {
    link: Box<dyn PacketLink>,

    initialised: bool,
    scb: u32,
    scb_base: u32,
    iscp: u32,
    countdown: Option<u32>,

    // Configuration.
    ia: [u8; 6],
    /// The Configure command's parameter bytes, as last written.
    config: [u8; 12],
    al_loc: bool,
    loopback: bool,
    promiscuous: bool,
    broadcast_disable: bool,
    multicast: Vec<[u8; 6]>,

    // Command unit.
    cu_suspended_at: Option<u16>,
    tx_buf: Vec<u8>,

    // Receive unit.
    ru_ready: bool,
    rfd: u16,
    next_rbd: u16,
    poll_accum: u32,

    /// Physical address mask.
    pub address_mask: u32,
    /// Clocks from Channel Attention (or frame reception) to the interrupt.
    pub interrupt_delay_clocks: u32,
    /// How often, in IOP clocks, the host link is polled for frames.
    pub poll_interval_clocks: u32,

    // Diagnostics.
    pub channel_attentions: u64,
    pub commands_executed: u64,
    pub frames_sent: u64,
    pub frames_received: u64,
    pub frames_dropped: u64,
    pub interrupts_raised: u64,
}

/// Configuration after reset (byte count, FIFO limit 8, ..., minimum frame 64).
const CONFIG_DEFAULT: [u8; 12] = [0x0C, 0x08, 0x00, 0x26, 0x00, 0x60, 0x00, 0xF2, 0x00, 0x00, 0x40, 0xFF];

impl I82586 {
    pub fn new(link: Box<dyn PacketLink>) -> I82586 {
        I82586 {
            link,
            initialised: false,
            scb: 0,
            scb_base: 0,
            iscp: 0,
            countdown: None,
            ia: [0; 6],
            al_loc: false,
            loopback: false,
            config: CONFIG_DEFAULT,
            promiscuous: false,
            broadcast_disable: false,
            multicast: Vec::new(),
            cu_suspended_at: None,
            tx_buf: Vec::with_capacity(MAX_FRAME),
            ru_ready: false,
            rfd: NIL,
            next_rbd: NIL,
            poll_accum: 0,
            address_mask: 0xFFFFF,
            interrupt_delay_clocks: 2000,
            poll_interval_clocks: 800,
            channel_attentions: 0,
            commands_executed: 0,
            frames_sent: 0,
            frames_received: 0,
            frames_dropped: 0,
            interrupts_raised: 0,
        }
    }

    /// Replace the network attachment.
    pub fn set_link(&mut self, link: Box<dyn PacketLink>) {
        self.link = link;
    }

    /// Hardware reset: the next CA re-reads SCP/ISCP.
    pub fn reset(&mut self) {
        self.initialised = false;
        self.scb = 0;
        self.scb_base = 0;
        self.iscp = 0;
        self.countdown = None;
        self.al_loc = false;
        self.loopback = false;
        self.config = CONFIG_DEFAULT;
        self.promiscuous = false;
        self.broadcast_disable = false;
        self.cu_suspended_at = None;
        self.ru_ready = false;
        self.rfd = NIL;
        self.next_rbd = NIL;
    }

    pub fn initialised(&self) -> bool {
        self.initialised
    }
    pub fn scb_address(&self) -> u32 {
        self.scb
    }
    pub fn iscp_address(&self) -> u32 {
        self.iscp
    }
    /// The individual address last set up.
    pub fn individual_address(&self) -> [u8; 6] {
        self.ia
    }
    pub fn receive_ready(&self) -> bool {
        self.ru_ready
    }

    fn addr(&self, a: u32) -> u32 {
        a & self.address_mask
    }

    /// SCB-relative offset to a physical address.
    fn off(&self, offset: u16) -> u32 {
        self.addr(self.scb_base.wrapping_add(offset as u32))
    }

    fn schedule_interrupt(&mut self) {
        self.countdown = Some(self.interrupt_delay_clocks);
    }

    /// Channel Attention (OUT to 0xA0/0xA1).
    pub fn channel_attention(&mut self, mem: &mut dyn EnetMemory) {
        self.channel_attentions += 1;
        if !self.initialised {
            self.initialise(mem);
        } else {
            self.execute_scb(mem);
        }
    }

    /// Advance by `clocks` IOP clocks, polling the link for frames.  Returns
    /// true when the interrupt line should be raised (slave 8259 IR1).
    pub fn tick(&mut self, clocks: u32, mem: &mut dyn EnetMemory) -> bool {
        self.poll_accum = self.poll_accum.saturating_add(clocks);
        if self.poll_accum >= self.poll_interval_clocks {
            self.poll_accum = 0;
            for _ in 0..8 {
                let Some(frame) = self.link.poll() else { break };
                self.receive(mem, &frame);
            }
        }
        match self.countdown {
            Some(n) if n > clocks => {
                self.countdown = Some(n - clocks);
                false
            }
            Some(_) => {
                self.countdown = None;
                self.interrupts_raised += 1;
                true
            }
            None => false,
        }
    }

    fn initialise(&mut self, mem: &mut dyn EnetMemory) {
        let scp = self.addr(SCP_ADDRESS);
        let iscp = self.addr(
            mem.read16(self.addr(scp + 6)) as u32 | (mem.read16(self.addr(scp + 8)) as u32) << 16,
        );
        let scb_offset = mem.read16(self.addr(iscp + 2));
        self.scb_base =
            self.addr(mem.read16(self.addr(iscp + 4)) as u32 | (mem.read16(self.addr(iscp + 6)) as u32) << 16);
        self.iscp = iscp;
        self.scb = self.off(scb_offset);
        mem.write8(iscp, 0); // busy <- 0
        self.initialised = true;
        mem.write16(self.scb, STAT_CNA);
        self.schedule_interrupt();
    }

    fn execute_scb(&mut self, mem: &mut dyn EnetMemory) {
        let scb = self.scb;
        let mut status = mem.read16(scb);
        let command = mem.read16(self.addr(scb + 2));
        status &= !(command & STAT_ACK_MASK);

        if command & 0x0080 != 0 {
            mem.write16(self.addr(scb + 2), 0);
            self.reset();
            return;
        }

        match (command >> 4) & 7 {
            1 => {
                self.rfd = mem.read16(self.addr(scb + 6));
                self.next_rbd = if self.rfd == NIL { NIL } else { mem.read16(self.off(self.rfd) + 6) };
                self.ru_ready = true;
                status = (status & !STAT_RUS_MASK) | RUS_READY;
            }
            2 => {
                self.ru_ready = self.rfd != NIL;
                status = (status & !STAT_RUS_MASK) | RUS_READY;
            }
            3 => {
                self.ru_ready = false;
                status = (status & !STAT_RUS_MASK) | RUS_SUSPENDED;
            }
            4 => {
                self.ru_ready = false;
                status &= !STAT_RUS_MASK;
            }
            _ => {}
        }

        // A frame transmitted in loopback is received while the list runs,
        // and posts its own status.
        mem.write16(scb, status);
        match (command >> 8) & 7 {
            1 => {
                let first = mem.read16(self.addr(scb + 4));
                self.run_command_list(mem, first);
                status = mem.read16(scb) | STAT_CX | STAT_CNA;
            }
            2 => {
                if let Some(next) = self.cu_suspended_at.take() {
                    self.run_command_list(mem, next);
                }
                status = mem.read16(scb) | STAT_CX | STAT_CNA;
            }
            4 => {
                self.cu_suspended_at = None;
                status |= STAT_CNA;
            }
            _ => {}
        }

        mem.write16(self.addr(scb + 2), 0);
        mem.write16(scb, status);
        // INT follows the four event bits: acknowledging them all drops it.
        if status & STAT_ACK_MASK != 0 {
            self.schedule_interrupt();
        } else {
            self.countdown = None;
        }
    }

    fn run_command_list(&mut self, mem: &mut dyn EnetMemory, first: u16) {
        let mut offset = first;
        for _ in 0..256 {
            let cb = self.off(offset);
            let cmd = mem.read16(self.addr(cb + 2));
            let ok = self.execute_command(mem, cb, cmd & 7);
            mem.write16(cb, CB_COMPLETE | if ok { CB_OK } else { 0 });
            self.commands_executed += 1;
            let next = mem.read16(self.addr(cb + 4));
            if cmd & EL != 0 {
                break;
            }
            if cmd & SUSPEND != 0 {
                self.cu_suspended_at = Some(next);
                break;
            }
            if next == offset {
                break;
            }
            offset = next;
        }
    }

    fn read_bytes(&self, mem: &mut dyn EnetMemory, at: u32, out: &mut [u8]) {
        for (i, b) in out.iter_mut().enumerate() {
            *b = mem.read8(self.addr(at + i as u32));
        }
    }

    fn execute_command(&mut self, mem: &mut dyn EnetMemory, cb: u32, op: u16) -> bool {
        let p = cb + 6;
        match op {
            1 => {
                let mut ia = [0u8; 6];
                self.read_bytes(mem, p, &mut ia);
                self.ia = ia;
            }
            2 => {
                let count = (mem.read8(self.addr(p)) & 0x0F) as u32;
                for i in 0..count.min(12) {
                    self.config[i as usize] = mem.read8(self.addr(p + i));
                }
                if count > 3 {
                    let b3 = mem.read8(self.addr(p + 3));
                    self.al_loc = b3 & 0x08 != 0;
                    self.loopback = b3 & 0xC0 != 0;
                }
                if count > 8 {
                    let b8 = mem.read8(self.addr(p + 8));
                    self.promiscuous = b8 & 0x01 != 0;
                    self.broadcast_disable = b8 & 0x02 != 0;
                }
            }
            3 => {
                let bytes = (mem.read16(self.addr(p)) & 0x3FFF) as u32;
                self.multicast.clear();
                for i in 0..bytes / 6 {
                    let mut a = [0u8; 6];
                    self.read_bytes(mem, p + 2 + i * 6, &mut a);
                    self.multicast.push(a);
                }
            }
            4 => self.transmit(mem, cb),
            5 => mem.write16(self.addr(p), 0x8000), // TDR: link OK
            6 => {
                // Dump: the configuration and individual address lead the
                // 170-byte register image; the rest is internal state.
                let buf = self.off(mem.read16(self.addr(p)));
                let mut image = [0u8; 170];
                image[1] = self.config[1] & 0x0F;
                image[2..12].copy_from_slice(&self.config[2..12]);
                // The unused bit 3 of bytes 4 and 7 reads as one (the boot
                // diagnostics compare the dump with 08h and FAh there).
                image[4] |= 0x08;
                image[7] |= 0x08;
                image[12..18].copy_from_slice(&self.ia);
                for (i, b) in image.iter().enumerate() {
                    mem.write8(self.addr(buf + i as u32), *b);
                }
            }
            _ => {}                                  // NOP, Diagnose
        }
        true
    }

    fn transmit(&mut self, mem: &mut dyn EnetMemory, cb: u32) {
        let mut frame = std::mem::take(&mut self.tx_buf);
        frame.clear();
        if !self.al_loc {
            let mut hdr = [0u8; 6];
            self.read_bytes(mem, cb + 8, &mut hdr);
            frame.extend_from_slice(&hdr);
            frame.extend_from_slice(&self.ia);
            frame.push(mem.read8(self.addr(cb + 14)));
            frame.push(mem.read8(self.addr(cb + 15)));
        }
        let mut tbd_off = mem.read16(self.addr(cb + 6));
        for _ in 0..64 {
            if tbd_off == NIL {
                break;
            }
            let tbd = self.off(tbd_off);
            let cnt = mem.read16(tbd);
            let len = (cnt & 0x3FFF) as u32;
            let buf = mem.read16(self.addr(tbd + 4)) as u32 | (mem.read8(self.addr(tbd + 6)) as u32) << 16;
            for i in 0..len {
                if frame.len() >= MAX_FRAME {
                    break;
                }
                frame.push(mem.read8(self.addr(buf + i)));
            }
            if cnt & 0x8000 != 0 {
                break;
            }
            tbd_off = mem.read16(self.addr(tbd + 2));
        }
        self.frames_sent += 1;
        if self.loopback {
            self.receive(mem, &frame);
        } else {
            self.link.send(&frame);
        }
        self.tx_buf = frame;
    }

    fn accepts(&self, frame: &[u8]) -> bool {
        if frame.len() < 14 {
            return false;
        }
        if self.promiscuous {
            return true;
        }
        let dst: [u8; 6] = frame[..6].try_into().unwrap();
        if dst == self.ia {
            return true;
        }
        if dst == [0xFF; 6] {
            return !self.broadcast_disable;
        }
        dst[0] & 1 != 0 && self.multicast.contains(&dst)
    }

    /// Deliver one frame into the receive frame area.
    fn receive(&mut self, mem: &mut dyn EnetMemory, frame: &[u8]) {
        if !self.accepts(frame) {
            return;
        }
        if !self.ru_ready || self.rfd == NIL {
            self.frames_dropped += 1;
            return;
        }
        let rfd = self.off(self.rfd);
        let rfd_cmd = mem.read16(self.addr(rfd + 2));
        let payload = if self.al_loc {
            frame
        } else {
            for (i, &b) in frame[..14].iter().enumerate() {
                mem.write8(self.addr(rfd + 8 + i as u32), b);
            }
            &frame[14..]
        };

        // Fill the RBD chain.
        let mut out_of_buffers = false;
        let mut rbd = self.next_rbd;
        mem.write16(self.addr(rfd + 6), if payload.is_empty() { NIL } else { rbd });
        let mut done = 0usize;
        let mut guard = 0;
        while done < payload.len() {
            if rbd == NIL {
                out_of_buffers = true;
                break;
            }
            let a = self.off(rbd);
            let size_word = mem.read16(self.addr(a + 8));
            let size = (size_word & 0x3FFF) as usize;
            let buf = mem.read16(self.addr(a + 4)) as u32 | (mem.read8(self.addr(a + 6)) as u32) << 16;
            let n = size.min(payload.len() - done);
            for (i, &b) in payload[done..done + n].iter().enumerate() {
                mem.write8(self.addr(buf + i as u32), b);
            }
            done += n;
            let eof = if done == payload.len() { 0x8000 } else { 0 };
            mem.write16(a, n as u16 | 0x4000 | eof);
            rbd = if size_word & EL != 0 { NIL } else { mem.read16(self.addr(a + 2)) };
            guard += 1;
            if guard >= 1024 {
                // Zero-sized buffers on a circular list: give up.
                out_of_buffers = true;
                break;
            }
        }
        self.next_rbd = rbd;

        let mut rfd_status = CB_COMPLETE;
        rfd_status |= if out_of_buffers { RFD_NO_RESOURCES } else { CB_OK };
        mem.write16(rfd, rfd_status);
        self.frames_received += 1;

        let mut status = mem.read16(self.scb) | STAT_FR;
        let next_rfd = mem.read16(self.addr(rfd + 4));
        if rfd_cmd & EL != 0 || out_of_buffers {
            self.ru_ready = false;
            status = (status & !STAT_RUS_MASK) | RUS_NO_RESOURCES | STAT_RNR;
        } else if rfd_cmd & SUSPEND != 0 {
            self.ru_ready = false;
            status = (status & !STAT_RUS_MASK) | RUS_SUSPENDED | STAT_RNR;
        }
        self.rfd = next_rfd;
        mem.write16(self.scb, status);
        if self.countdown.is_none() {
            self.schedule_interrupt();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Ram(Vec<u8>);
    impl EnetMemory for Ram {
        fn read8(&mut self, a: u32) -> u8 {
            self.0[a as usize]
        }
        fn write8(&mut self, a: u32, v: u8) {
            self.0[a as usize] = v;
        }
    }

    #[derive(Default)]
    struct Wire {
        sent: Vec<Vec<u8>>,
        inbound: Vec<Vec<u8>>,
    }
    struct MockLink(Arc<Mutex<Wire>>);
    impl PacketLink for MockLink {
        fn send(&mut self, frame: &[u8]) {
            self.0.lock().unwrap().sent.push(frame.to_vec());
        }
        fn poll(&mut self) -> Option<Vec<u8>> {
            let mut w = self.0.lock().unwrap();
            if w.inbound.is_empty() {
                None
            } else {
                Some(w.inbound.remove(0))
            }
        }
    }

    const ISCP: u32 = 0x000A0;
    const BASE: u32 = 0x10000;
    const SCB: u16 = 0x0100;

    fn w16(m: &mut Ram, a: u32, v: u16) {
        m.write16(a, v);
    }
    fn r16(m: &mut Ram, a: u32) -> u16 {
        m.read16(a)
    }

    /// Memory with SCP -> ISCP (pointer written as 0xF000A0, as the boot
    /// EPROM does) -> SCB at BASE + 0x100.
    fn setup() -> (I82586, Ram, Arc<Mutex<Wire>>) {
        let wire = Arc::new(Mutex::new(Wire::default()));
        let chip = I82586::new(Box::new(MockLink(wire.clone())));
        let mut m = Ram(vec![0; 0x100000]);
        w16(&mut m, 0xFFFF6 + 6, 0x00A0);
        w16(&mut m, 0xFFFF6 + 8, 0x00F0);
        m.write8(ISCP, 1);
        w16(&mut m, ISCP + 2, SCB);
        w16(&mut m, ISCP + 4, BASE as u16);
        w16(&mut m, ISCP + 6, (BASE >> 16) as u16);
        (chip, m, wire)
    }

    fn run_until_irq(c: &mut I82586, m: &mut Ram) -> u32 {
        let mut t = 0;
        while !c.tick(100, m) {
            t += 100;
            assert!(t < 100_000, "no interrupt");
        }
        t + 100
    }

    fn init(c: &mut I82586, m: &mut Ram) {
        c.channel_attention(m);
        assert!(c.initialised());
        assert_eq!(m.read8(ISCP), 0, "busy cleared");
        assert_eq!(c.scb_address(), BASE + SCB as u32);
        assert_eq!(r16(m, BASE + SCB as u32), STAT_CNA);
        assert!(run_until_irq(c, m) >= 2000, "interrupt is delayed");
    }

    /// Write a command block at `off`; returns its address.
    fn cb(m: &mut Ram, off: u16, cmd: u16, link: u16) -> u32 {
        let a = BASE + off as u32;
        w16(m, a, 0);
        w16(m, a + 2, cmd);
        w16(m, a + 4, link);
        a
    }

    fn cu_start(c: &mut I82586, m: &mut Ram, first: u16) {
        let scb = BASE + SCB as u32;
        w16(m, scb + 4, first);
        w16(m, scb + 2, 0x0100);
        c.channel_attention(m);
        assert_eq!(r16(m, scb + 2), 0, "command word taken");
    }

    #[test]
    fn init_configure_ia_and_transmit() {
        let (mut c, mut m, wire) = setup();
        init(&mut c, &mut m);

        // Configure (12 bytes, AL-LOC=0) -> IA-Setup -> Transmit (EL).
        let a = cb(&mut m, 0x200, 2, 0x220);
        for (i, b) in [0x0C, 0x08, 0x40, 0x26, 0, 0x60, 0, 0xF2, 0, 0, 0x40, 0].iter().enumerate() {
            m.write8(a + 6 + i as u32, *b);
        }
        let a = cb(&mut m, 0x220, 1, 0x240);
        for (i, b) in [0x00, 0x00, 0xAA, 0x01, 0x02, 0x03].iter().enumerate() {
            m.write8(a + 6 + i as u32, *b);
        }
        let a = cb(&mut m, 0x240, 0x8000 | 0x2000 | 4, 0xFFFF);
        w16(&mut m, a + 6, 0x300); // TBD
        for (i, b) in [0xFF; 6].iter().enumerate() {
            m.write8(a + 8 + i as u32, *b);
        }
        m.write8(a + 14, 0x06);
        m.write8(a + 15, 0x00);
        let tbd = BASE + 0x300;
        w16(&mut m, tbd, 0x8000 | 50);
        w16(&mut m, tbd + 2, 0xFFFF);
        w16(&mut m, tbd + 4, 0x4000);
        m.write8(tbd + 6, 0x02); // buffer at 0x24000
        for i in 0..50 {
            m.write8(0x24000 + i, i as u8);
        }

        cu_start(&mut c, &mut m, 0x200);
        assert_eq!(c.commands_executed, 3);
        for off in [0x200u32, 0x220, 0x240] {
            assert_eq!(r16(&mut m, BASE + off), 0xA000);
        }
        let st = r16(&mut m, BASE + SCB as u32);
        assert_eq!(st & 0xF000, STAT_CX | STAT_CNA);
        run_until_irq(&mut c, &mut m);

        assert_eq!(c.individual_address(), [0, 0, 0xAA, 1, 2, 3]);
        let sent = &wire.lock().unwrap().sent;
        assert_eq!(sent.len(), 1);
        let f = &sent[0];
        assert_eq!(f.len(), 14 + 50);
        assert_eq!(&f[..6], &[0xFF; 6]);
        assert_eq!(&f[6..12], &[0, 0, 0xAA, 1, 2, 3]);
        assert_eq!(&f[12..14], &[0x06, 0x00]);
        assert_eq!(f[14 + 49], 49);
    }

    #[test]
    fn transmit_al_loc_multiple_tbds_and_ack() {
        let (mut c, mut m, wire) = setup();
        init(&mut c, &mut m);
        let a = cb(&mut m, 0x200, 2, 0x240);
        for (i, b) in [0x04, 0x08, 0x40, 0x2E].iter().enumerate() {
            m.write8(a + 6 + i as u32, *b);
        }
        let a = cb(&mut m, 0x240, 0x8000 | 4, 0xFFFF);
        w16(&mut m, a + 6, 0x300);
        let t1 = BASE + 0x300;
        w16(&mut m, t1, 10);
        w16(&mut m, t1 + 2, 0x310);
        w16(&mut m, t1 + 4, 0x5000);
        m.write8(t1 + 6, 0);
        let t2 = BASE + 0x310;
        w16(&mut m, t2, 0x8000 | 6);
        w16(&mut m, t2 + 2, 0xFFFF);
        w16(&mut m, t2 + 4, 0x6000);
        m.write8(t2 + 6, 0);
        for i in 0..10 {
            m.write8(0x5000 + i, 0x10 + i as u8);
        }
        for i in 0..6 {
            m.write8(0x6000 + i, 0x80 + i as u8);
        }
        cu_start(&mut c, &mut m, 0x200);
        let f = wire.lock().unwrap().sent[0].clone();
        assert_eq!(f.len(), 16);
        assert_eq!(f[0], 0x10);
        assert_eq!(f[15], 0x85);

        // ACK CX|CNA clears them.
        let scb = BASE + SCB as u32;
        w16(&mut m, scb + 2, 0xA000);
        c.channel_attention(&mut m);
        assert_eq!(r16(&mut m, scb) & 0xF000, 0);
    }

    /// RFA: two RFDs (second with EL), three 64-byte RBDs (last EL).
    fn rfa(m: &mut Ram) {
        let r1 = BASE + 0x400;
        w16(m, r1, 0);
        w16(m, r1 + 2, 0);
        w16(m, r1 + 4, 0x420);
        w16(m, r1 + 6, 0x500);
        let r2 = BASE + 0x420;
        w16(m, r2, 0);
        w16(m, r2 + 2, 0x8000);
        w16(m, r2 + 4, 0x400);
        w16(m, r2 + 6, 0xFFFF);
        for i in 0..3u32 {
            let b = BASE + 0x500 + i * 0x10;
            w16(m, b, 0);
            w16(m, b + 2, (0x510 + i * 0x10) as u16);
            w16(m, b + 4, (0x7000 + i * 0x100) as u16);
            m.write8(b + 6, 0);
            w16(m, b + 8, 64 | if i == 2 { 0x8000 } else { 0 });
        }
    }

    #[test]
    fn receive_into_rfa() {
        let (mut c, mut m, wire) = setup();
        init(&mut c, &mut m);
        // IA-Setup.
        let a = cb(&mut m, 0x200, 0x8000 | 1, 0xFFFF);
        for (i, b) in [0x02, 0, 0, 0, 0, 0x07].iter().enumerate() {
            m.write8(a + 6 + i as u32, *b);
        }
        cu_start(&mut c, &mut m, 0x200);
        rfa(&mut m);
        let scb = BASE + SCB as u32;
        w16(&mut m, scb + 6, 0x400);
        w16(&mut m, scb + 2, 0x0010); // RU start
        c.channel_attention(&mut m);
        assert_eq!(r16(&mut m, scb) & STAT_RUS_MASK, RUS_READY);
        assert!(c.receive_ready());
        run_until_irq(&mut c, &mut m);

        let mut frame = vec![0x02, 0, 0, 0, 0, 0x07, 0x02, 0, 0, 0, 0, 0x09, 0x06, 0x00];
        frame.extend((0..100).map(|i| i as u8));
        {
            let mut w = wire.lock().unwrap();
            w.inbound.push(vec![0x02, 0, 0, 0, 0, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 1]); // not ours
            w.inbound.push(frame.clone());
        }
        run_until_irq(&mut c, &mut m);
        assert_eq!(c.frames_received, 1);
        let r1 = BASE + 0x400;
        assert_eq!(r16(&mut m, r1), 0xA000);
        assert_eq!(m.read8(r1 + 8 + 5), 0x07, "dest in RFD");
        assert_eq!(m.read8(r1 + 14 + 5), 0x09, "source in RFD");
        assert_eq!(m.read8(r1 + 20), 0x06);
        // 100 bytes over RBDs 0 (64) and 1 (36, EOF).
        assert_eq!(r16(&mut m, BASE + 0x500), 0x4000 | 64);
        assert_eq!(r16(&mut m, BASE + 0x510), 0xC000 | 36);
        assert_eq!(m.read8(0x7000 + 63), 63);
        assert_eq!(m.read8(0x7100), 64);
        let st = r16(&mut m, scb);
        assert_ne!(st & STAT_FR, 0);
        assert_eq!(st & STAT_RUS_MASK, RUS_READY);

        // Second frame lands in RFD 2 (EL): RBD link filled in by the chip,
        // RU goes to no-resources.  Broadcast is accepted.
        let mut bc = vec![0xFF; 6];
        bc.extend_from_slice(&[0x02, 0, 0, 0, 0, 0x09, 0x06, 0x00, 0xAB]);
        wire.lock().unwrap().inbound.push(bc);
        run_until_irq(&mut c, &mut m);
        let r2 = BASE + 0x420;
        assert_eq!(r16(&mut m, r2), 0xA000);
        assert_eq!(r16(&mut m, r2 + 6), 0x520);
        assert_eq!(r16(&mut m, BASE + 0x520), 0xC001);
        assert_eq!(m.read8(0x7200), 0xAB);
        let st = r16(&mut m, scb);
        assert_eq!(st & STAT_RUS_MASK, RUS_NO_RESOURCES);
        assert_ne!(st & STAT_RNR, 0);

        // Not ready: dropped.
        let mut f3 = frame.clone();
        f3[14] = 0x55;
        wire.lock().unwrap().inbound.push(f3);
        for _ in 0..100 {
            c.tick(100, &mut m);
        }
        assert_eq!(c.frames_dropped, 1);
    }

    #[test]
    fn loopback_configuration() {
        let (mut c, mut m, wire) = setup();
        init(&mut c, &mut m);
        rfa(&mut m);
        // Configure loopback + AL-LOC, promiscuous; then RU start; then transmit.
        let a = cb(&mut m, 0x200, 2, 0x240);
        for (i, b) in [0x09, 0x08, 0x40, 0x4E, 0, 0x60, 0, 0xF2, 0x01].iter().enumerate() {
            m.write8(a + 6 + i as u32, *b);
        }
        let a = cb(&mut m, 0x240, 0x8000 | 4, 0xFFFF);
        w16(&mut m, a + 6, 0x300);
        let t = BASE + 0x300;
        w16(&mut m, t, 0x8000 | 20);
        w16(&mut m, t + 2, 0xFFFF);
        w16(&mut m, t + 4, 0x5000);
        m.write8(t + 6, 0);
        for i in 0..20 {
            m.write8(0x5000 + i, 0x30 + i as u8);
        }
        let scb = BASE + SCB as u32;
        w16(&mut m, scb + 6, 0x400);
        w16(&mut m, scb + 4, 0x200);
        w16(&mut m, scb + 2, 0x0110); // CU start + RU start
        c.channel_attention(&mut m);
        assert!(wire.lock().unwrap().sent.is_empty(), "looped back, not sent");
        assert_eq!(c.frames_received, 1);
        // AL-LOC=1: the whole frame is in the buffers.
        assert_eq!(m.read8(0x7000), 0x30);
        assert_eq!(m.read8(0x7000 + 19), 0x30 + 19);
        assert_eq!(r16(&mut m, BASE + 0x500), 0xC000 | 20);
        // The looped-back frame is reported along with the command.
        assert_eq!(r16(&mut m, scb) & 0xF000, 0xE000);
    }

    /// The RESET bit used to be ignored, so the chip never re-read its
    /// configuration pointers.
    #[test]
    fn an_scb_reset_waits_for_the_next_ca_to_reinitialise() {
        let (mut c, mut m, _) = setup();
        init(&mut c, &mut m);
        let scb = BASE + SCB as u32;
        w16(&mut m, scb + 2, 0x0080 | 0x0010); // RESET with an RU start
        c.channel_attention(&mut m);
        assert_eq!(r16(&mut m, scb + 2), 0, "command word cleared");
        assert!(!c.initialised());
        assert!(!c.receive_ready(), "the rest of the command is ignored");
        assert!(!c.tick(100_000, &mut m), "no interrupt for the reset");
        m.write8(ISCP, 1);
        init(&mut c, &mut m);
    }
}
