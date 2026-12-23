//! Dorado memory system: base registers, map, cache, storage, pipe and
//! fault reporting (Dorado Hardware Manual, Sep 1981, "Memory Section").
//!
//! Data lives in `storage` only. A cache entry remembers the real munch it
//! was loaded from, so a hit uses that munch without consulting the map,
//! as the hardware does; stores write through to it. Cache flags (Dirty,
//! Vacant, WP), victim selection and map Ref/Dirty updates follow the
//! hardware, so Pipe5, the map flags and the fault reports behave as on a
//! real machine. Timing is modelled per reference: a hit delivers Md in the
//! next cycle, a miss after the storage pipeline (28 cycles).

use crate::machine::alto_keyboard::KEYBOARD;
use crate::machine::key_watch::KeyWatch;

pub const MISS_CYCLES: u64 = 28;

/// Map size: 64K entries of 256-word pages (`VA[8:23]`).
pub const MAP_ENTRIES: usize = 1 << 16;

#[derive(Clone, Copy, Debug, Default)]
pub struct MapEntry {
    pub rp: u16,
    pub wp: bool,
    pub dirty: bool,
    pub refd: bool,
}

impl MapEntry {
    pub fn vacant(&self) -> bool {
        self.wp && self.dirty
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CacheEntry {
    tag: u16,
    dirty: bool,
    vacant: bool,
    wp: bool,
    being_loaded_until: u64,
    /// Real word address of the munch (aligned to 16).
    real: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Row {
    col: [CacheEntry; 4],
    victim: u8,
    nextv: u8,
}

/// One pipe entry; fields in their high-true logical layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct PipeEntry {
    pub va: u32,
    /// Pipe2 RefType(2),,SubTask(2),,Task(4) in bits 0:7.
    pub reftype: u8,
    pub subtask: u8,
    pub task: u8,
    /// Pipe3: real page (old contents for Map←).
    pub rp: u16,
    /// Pipe4 logical bits 0:7: Ref, MapTrouble, WP, Dirty, MemError, EcFault, Quadword.
    pub errs: u8,
    pub syndrome: u8,
    /// Pipe5 bits 1:7: FlushStore, ProcTag, CacheRef, Store', IFURef, ColVic.
    pub p5: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ref {
    Fetch,
    Store,
    PreFetch,
    DummyRef,
    Flush,
    Map { read_only: bool },
    IoFetch,
    IoStore,
    Ifu,
}

/// What a reference did, for the processor's hold bookkeeping.
#[derive(Clone, Copy, Debug, Default)]
pub struct Outcome {
    pub hit: bool,
    /// Cycle at which the data is available (deferred Md use).
    pub ready: u64,
    /// The reference faulted (page or write-protect fault, or a map
    /// fault on an IFU fetch).
    pub fault: bool,
    /// Wake the fault task.
    pub wake_fault: bool,
    /// Real munch address for an IOFetch/IOStore (None when faulted).
    pub munch: Option<u32>,
}

pub struct Memory {
    /// DORADOMAPLOG: log map writes and map faults (debugging aid).
    pub log: bool,
    pub storage: Vec<u16>,
    pub modules: u8,
    /// 0 = 4k, 1 = 16k, 2 = 64k, 3 = 256k chips.
    pub chip_size: u8,
    pub map: Vec<MapEntry>,
    rows: Vec<Row>,
    pub br: [u32; 32],
    pub pipe: [PipeEntry; 16],
    pub proc_srn: u8,
    pub asrn: u8,
    pub mcr: u16,
    pub test_syndrome: u16,
    pub dbuf: u16,
    pub mapbuf_busy_until: u64,
    pending_map: Option<(u64, usize, MapEntry)>,
    // FaultInfo
    pub emu_fault: bool,
    /// Number of faults minus one; 7 = none.
    pub nfaults: u8,
    pub first_fault_srn: u8,
    /// `Pipe5[8:15]` of the last reference: flags of row/column touched.
    last_row: usize,
    last_col: usize,
    /// Address section busy until this cycle.
    pub busy_until: u64,
    /// The storage pipeline: next cycle a storage reference may start.
    /// Cycle at which storage can start the next munch (8-cycle storage cycles).
    pub storage_free: u64,
    now: u64,
    /// Where the microcode puts the keyboard, by virtual address.
    pub keys: KeyWatch,
}

const MCR_DISBR: u16 = 1 << (15 - 7);
const MCR_DISCF: u16 = 1 << (15 - 8);
const MCR_NOREF: u16 = 1 << (15 - 10);
const MCR_WMISS: u16 = 1 << (15 - 13);
const MCR_NOWAKE: u16 = 1;
const MCR_USEMCRV: u16 = 1 << (15 - 2);

impl Memory {
    /// `words` of storage (a multiple of the module size).
    pub fn new(words: usize) -> Memory {
        let words = words.next_power_of_two().clamp(1 << 18, 1 << 24);
        // Config reports up to four modules and the chip size n (storage
        // chips of 2^(12+2n) bits): a module holds 64K words of 4K chips,
        // 256K of 16K chips, 1M of 64K chips (InitMem GetMemConfig).
        let (modules, chip) = match words {
            w if w <= 1 << 18 => ((w >> 16) as u8, 0),
            w if w <= 1 << 20 => ((w >> 18) as u8, 1),
            w if w <= 1 << 22 => ((w >> 20) as u8, 2),
            w => ((w >> 22) as u8, 3),
        };
        let vac = MapEntry { rp: 0, wp: true, dirty: true, refd: false };
        let mut rows = vec![Row::default(); 64];
        for r in rows.iter_mut() {
            for c in r.col.iter_mut() {
                c.vacant = true;
            }
            r.nextv = 1;
        }
        Memory {
            storage: vec![0; words],
            modules,
            chip_size: chip,
            map: vec![vac; MAP_ENTRIES],
            log: std::env::var_os("DORADOMAPLOG").is_some(),
            rows,
            br: [0; 32],
            pipe: [PipeEntry::default(); 16],
            proc_srn: 0,
            asrn: 2,
            mcr: 0,
            test_syndrome: 0,
            dbuf: 0,
            mapbuf_busy_until: 0,
            pending_map: None,
            emu_fault: false,
            nfaults: 7,
            first_fault_srn: 0,
            last_row: 0,
            last_col: 0,
            busy_until: 0,
            storage_free: 0,
            now: 0,
            keys: KeyWatch::new(KEYBOARD),
        }
    }

    fn mask(&self) -> u32 {
        self.storage.len() as u32 - 1
    }

    pub fn va(&self, base: usize, d: u32) -> u32 {
        if self.mcr & MCR_DISBR != 0 {
            d & 0x0FFF_FFFF
        } else {
            self.br[base & 31].wrapping_add(d) & 0x0FFF_FFFF
        }
    }

    fn page(va: u32) -> usize {
        ((va >> 8) & 0xFFFF) as usize
    }

    fn row_tag(va: u32) -> (usize, u16) {
        (((va >> 4) & 0x3F) as usize, ((va >> 10) & 0x7FFF) as u16)
    }

    fn lookup(&self, va: u32) -> Option<usize> {
        let (r, tag) = Self::row_tag(va);
        if self.mcr & (1 << 14) != 0 {
            return None; // FDMiss
        }
        (0..4).find(|&c| {
            let e = &self.rows[r].col[c];
            !e.vacant && e.tag == tag
        })
    }

    /// Victim/NextV update for a miss (col = None) or hit in `col`.
    fn vnv(&mut self, r: usize, hit: Option<usize>) {
        let row = &mut self.rows[r];
        let (v, nv) = (row.victim, row.nextv);
        let upd_victim = hit.is_none() || hit == Some(v as usize);
        let upd_next = upd_victim || hit == Some(nv as usize);
        if upd_victim {
            row.victim = nv;
        }
        if upd_next {
            row.nextv = (((v >> 1) ^ 1) << 1) | ((nv & 1) ^ 1);
        }
    }

    fn victim(&self, r: usize) -> usize {
        if self.mcr & MCR_USEMCRV != 0 {
            ((self.mcr >> (15 - 4)) & 3) as usize
        } else {
            self.rows[r].victim as usize
        }
    }

    fn srn_for(&mut self, task: u8, private: bool, starts_map: bool) -> usize {
        if private && (task == 0 || task == 15) {
            self.proc_srn as usize
        } else {
            let s = self.asrn as usize;
            if starts_map {
                self.asrn = if self.asrn >= 15 { 2 } else { self.asrn + 1 };
            }
            s
        }
    }

    fn note_fault(&mut self, srn: usize) -> bool {
        if srn == self.proc_srn as usize && srn < 2 {
            self.emu_fault = true;
        }
        if self.nfaults == 7 || self.first_fault_srn == 0 {
            self.first_fault_srn = srn as u8;
        }
        self.nfaults = (self.nfaults + 1) & 7;
        if self.nfaults == 7 {
            self.nfaults = 6;
        }
        self.mcr & MCR_NOWAKE == 0
    }

    /// Commit a delayed Map← write when its time has come.
    pub fn tick(&mut self, now: u64) {
        if let Some((t, p, e)) = self.pending_map {
            if now >= t {
                self.map[p] = e;
                self.pending_map = None;
            }
        }
    }

    pub fn read_real(&self, real: u32) -> u16 {
        self.storage[(real & self.mask()) as usize]
    }

    pub fn write_real(&mut self, real: u32, v: u16) {
        let m = self.mask();
        self.storage[(real & m) as usize] = v;
    }

    /// Translate for a storage reference, recording map info in the pipe
    /// entry. Returns the real munch address or None on MapTrouble.
    fn map_ref(&mut self, srn: usize, va: u32, store: bool) -> Option<u32> {
        let p = Self::page(va);
        let e = self.map[p];
        let pe = &mut self.pipe[srn];
        pe.rp = e.rp;
        let mut errs = 0u8;
        if e.refd {
            errs |= 0x80;
        }
        if e.wp {
            errs |= 0x20;
        }
        if e.dirty {
            errs |= 0x10;
        }
        let trouble = e.vacant() || (store && e.wp);
        if trouble {
            errs |= 0x40;
        }
        pe.errs = errs;
        pe.syndrome = 0;
        if trouble {
            if self.log {
                eprintln!("map fault va {:o} page {:o} entry {:?} store {}", va, p, e, store);
            }
            return None;
        }
        self.map[p].refd = true;
        Some(((e.rp as u32) << 8 | (va & 0xF0)) & self.mask())
    }

    fn set_pipe_head(&mut self, srn: usize, va: u32, task: u8, subtask: u8, reftype: u8, p5: u8) {
        let pe = &mut self.pipe[srn];
        pe.va = va;
        pe.task = task;
        pe.subtask = subtask;
        pe.reftype = reftype;
        pe.p5 = p5;
    }

    /// Write back a dirty victim (sets the map's Ref and Dirty for its page).
    fn evict(&mut self, r: usize, c: usize) {
        let e = self.rows[r].col[c];
        if !e.vacant && e.dirty {
            let va = ((e.tag as u32) << 10) | ((r as u32) << 4);
            let p = Self::page(va);
            self.map[p].refd = true;
            self.map[p].dirty = true;
        }
    }

    /// Bring the munch of `va` into the cache; returns (column, faulted).
    fn fill(&mut self, srn: usize, va: u32, store: bool, now: u64) -> (usize, bool) {
        let (r, tag) = Self::row_tag(va);
        let c = self.victim(r);
        self.evict(r, c);
        self.vnv(r, None);
        let real = self.map_ref(srn, va, store);
        // A map fault ends the reference before storage starts a cycle.
        let start = now.max(self.storage_free);
        if real.is_some() {
            self.storage_free = start + 8;
        }
        let e = &mut self.rows[r].col[c];
        e.tag = tag;
        e.dirty = false;
        match real {
            Some(real) => {
                e.vacant = false;
                e.wp = self.pipe[srn].errs & 0x20 != 0;
                e.real = real;
                e.being_loaded_until = start + MISS_CYCLES;
                (c, false)
            }
            None => {
                e.vacant = true;
                e.wp = false;
                (c, true)
            }
        }
    }

    /// A processor or IFU reference. `d` is Mar (or the long address);
    /// `task`/`subtask` identify the issuer; `data` is B for stores and Map←.
    /// `tioa` supplies WP/Dirty for Map←.
    pub fn reference(&mut self, kind: Ref, va: u32, task: u8, subtask: u8, data: u16, tioa: u8, now: u64) -> (Outcome, u16) {
        let (r, _) = Self::row_tag(va);
        let hitc = self.lookup(va);
        let mut out = Outcome { hit: hitc.is_some(), ready: now + 1, ..Default::default() };
        let mut word = 0u16;
        let colvic = |c: usize| c as u8 & 3;
        match kind {
            Ref::Fetch | Ref::Store | Ref::Ifu => {
                let store = kind == Ref::Store;
                let mut col = hitc;
                if let Some(c) = col {
                    if store && self.rows[r].col[c].wp {
                        // Store into a write-protected entry: invalidate, then miss.
                        self.rows[r].col[c].vacant = true;
                        col = None;
                    }
                }
                let ifu = kind == Ref::Ifu;
                let starts_map = col.is_none();
                let srn = self.srn_for(task, !ifu, starts_map);
                let p5 = if ifu { 0x04 } else { 0x10 | if store { 0 } else { 0x08 } };
                let c = match col {
                    Some(c) => {
                        self.vnv(r, Some(c));
                        let e = self.rows[r].col[c];
                        out.ready = (now + 1).max(e.being_loaded_until);
                        out.hit = e.being_loaded_until <= now;
                        self.set_pipe_head(srn, va, task, subtask, 3, p5 | colvic(c));
                        c
                    }
                    None => {
                        self.set_pipe_head(srn, va, task, subtask, 1, p5);
                        let (c, fault) = self.fill(srn, va, store, now);
                        self.pipe[srn].p5 |= colvic(c);
                        out.ready = self.rows[r].col[c].being_loaded_until.max(now + MISS_CYCLES);
                        if fault {
                            out.fault = true;
                            if !ifu {
                                out.wake_fault = self.note_fault(srn);
                            }
                            self.last_row = r;
                            self.last_col = c;
                            if store {
                                // The entry is made dirty even if the miss faults (HM 3162-3166);
                                // the data never reaches storage.
                                self.dbuf = data;
                            }
                            return (out, 0);
                        }
                        if self.mcr & MCR_WMISS != 0 && !ifu {
                            out.wake_fault = self.mcr & MCR_NOWAKE == 0;
                        }
                        c
                    }
                };
                self.last_row = r;
                self.last_col = c;
                let real = self.rows[r].col[c].real | (va & 0xF);
                if store {
                    self.dbuf = data;
                    if self.read_real(real) != data {
                        self.keys.changed(va);
                    }
                    self.write_real(real, data);
                    self.rows[r].col[c].dirty = true;
                } else {
                    self.keys.read(va);
                    word = self.read_real(real);
                }
            }
            Ref::PreFetch => {
                let srn = self.srn_for(task, hitc.is_some(), hitc.is_none());
                self.set_pipe_head(srn, va, task, subtask, if hitc.is_some() { 3 } else { 1 }, 0x08);
                let c = match hitc {
                    Some(c) => {
                        self.vnv(r, Some(c));
                        c
                    }
                    None => self.fill(srn, va, false, now).0,
                };
                self.pipe[srn].p5 |= colvic(c);
                self.last_row = r;
                self.last_col = c;
            }
            Ref::DummyRef => {
                let srn = self.srn_for(task, true, false);
                self.set_pipe_head(srn, va, task, subtask, 3, 0x08);
            }
            Ref::Flush => {
                let srn = self.srn_for(task, true, false);
                self.set_pipe_head(srn, va, task, subtask, 3, 0x08);
                let row = &mut self.rows[r];
                let (v, nv) = (row.victim, row.nextv);
                row.nextv = (((v >> 1) ^ 1) << 1) | ((nv & 1) ^ 1);
                match hitc {
                    Some(c) => {
                        row.victim = c as u8;
                        self.pipe[srn].p5 |= colvic(c);
                        if self.rows[r].col[c].dirty {
                            self.pipe[srn].p5 |= 0x40;
                            self.evict(r, c);
                            self.vnv(r, None);
                            self.busy_until = now + 2;
                        }
                        self.rows[r].col[c].vacant = true;
                        self.rows[r].col[c].dirty = false;
                        self.last_col = c;
                    }
                    None => {
                        row.victim = 0;
                    }
                }
                self.last_row = r;
                self.busy_until = self.busy_until.max(now + 1);
            }
            Ref::Map { read_only } => {
                let srn = self.srn_for(task, true, true);
                self.set_pipe_head(srn, va, task, subtask, 3, 0x08);
                let p = Self::page(va);
                let old = self.map[p];
                let pe = &mut self.pipe[srn];
                pe.rp = old.rp;
                pe.errs = (if old.refd { 0x80 } else { 0 })
                    | (if old.vacant() { 0x40 } else { 0 })
                    | (if old.wp { 0x20 } else { 0 })
                    | (if old.dirty { 0x10 } else { 0 });
                self.mapbuf_busy_until = now + 9;
                if !read_only {
                    let e = MapEntry { rp: data, wp: tioa & 0x80 != 0, dirty: tioa & 0x40 != 0, refd: false };
                    if self.log {
                        eprintln!("map write va {:o} page {:o} rp {:o} tioa {:o}", va, p, data, tioa);
                    }
                    self.pending_map = Some((now + 9, p, e));
                    self.map[p] = e; // visible to later references immediately
                    self.pending_map = None;
                }
                self.busy_until = now + 1;
            }
            Ref::IoFetch | Ref::IoStore => {
                let store = kind == Ref::IoStore;
                let srn = self.srn_for(task, false, true);
                self.set_pipe_head(srn, va, task, subtask, if store { 2 } else { 1 }, 0x08);
                if self.mcr & MCR_NOREF != 0 {
                    return (out, 0);
                }
                if store {
                    if let Some(c) = hitc {
                        self.rows[r].col[c].vacant = true;
                        self.rows[r].col[c].dirty = false;
                    }
                }
                let real = self.map_ref(srn, va, store);
                match real {
                    Some(real) => {
                        if store {
                            let p = Self::page(va);
                            self.map[p].dirty = true;
                        }
                        out.munch = Some(real & !0xF);
                    }
                    None => {
                        out.fault = true;
                        out.wake_fault = self.note_fault(srn);
                    }
                }
                let start = now.max(self.storage_free);
                self.storage_free = start + 8;
                out.ready = start + MISS_CYCLES;
                self.busy_until = now + 1;
            }
        }
        (out, word)
    }

    /// B←Pipe0..5 (raw values as the hardware puts them on B).
    pub fn read_pipe(&self, n: u8) -> u16 {
        let e = &self.pipe[self.proc_srn as usize];
        match n {
            // HM: VA[4:15] in bits 4:15. Later boards return ones in bits 0:3
            // (fault handlers mask them); InitMem's map enumeration needs 0s.
            0 => (e.va >> 16) as u16 & 0x0FFF,
            1 => e.va as u16,
            2 => {
                let w = ((e.reftype as u16 & 3) << 14) | ((e.subtask as u16 & 3) << 12) | ((e.task as u16 & 15) << 8) | self.fault_low();
                !w
            }
            3 => !e.rp,
            4 => {
                let logical = ((e.errs as u16) << 8) | e.syndrome as u16;
                logical ^ 0o130361
            }
            5 => {
                let busy = if self.mapbuf_busy_until > self.now_hint() { 0x8000 } else { 0 };
                let row = &self.rows[self.last_row];
                let ce = &row.col[self.last_col];
                let flags = if self.mcr & MCR_DISCF != 0 {
                    0
                } else {
                    ((ce.dirty as u16) << 7) | ((ce.vacant as u16) << 6) | ((ce.wp as u16) << 5)
                };
                busy | ((e.p5 as u16 & 0x7F) << 8) | flags | ((row.nextv as u16 & 3) << 2) | (row.victim as u16 & 3)
            }
            _ => 0,
        }
    }

    fn fault_low(&self) -> u16 {
        ((self.emu_fault as u16) << 7) | ((self.nfaults as u16 & 7) << 4) | (self.first_fault_srn as u16 & 15)
    }

    /// The memory has no clock of its own; the processor keeps `now` here
    /// for MapBufBusy reads.
    fn now_hint(&self) -> u64 {
        self.now
    }

    /// B←FaultInfo' (resets EmuFault and the fault count).
    pub fn read_fault_info(&mut self) -> u16 {
        let w = ((self.proc_srn as u16) << 12) | ((self.asrn as u16) << 8) | self.fault_low();
        self.emu_fault = false;
        self.nfaults = 7;
        self.first_fault_srn = 0;
        !w
    }

    pub fn config(&self) -> u16 {
        let mods: u16 = (0..self.modules.min(4)).fold(0, |a, i| a | (0x80 >> i));
        let w = ((self.proc_srn as u16) << 12) | ((self.asrn as u16) << 8) | mods | ((self.chip_size as u16 & 3) << 2);
        !w
    }

    /// CFlags←A': write the flags of the last-referenced entry from `A[8:11]` (inverted).
    pub fn cflags(&mut self, a: u16) {
        if self.mcr & MCR_DISCF != 0 {
            return;
        }
        let f = !a;
        let e = &mut self.rows[self.last_row].col[self.last_col];
        e.dirty = f & 0x80 != 0;
        e.vacant = f & 0x40 != 0;
        e.wp = f & 0x20 != 0;
        if f & 0x10 == 0 {
            e.being_loaded_until = 0;
        }
    }
}

// `now` is updated by the processor every cycle.
impl Memory {
    pub fn set_now(&mut self, now: u64) {
        self.now = now;
        if self.pending_map.is_some() {
            self.tick(now);
        }
    }
}
