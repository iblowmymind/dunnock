//! Dandelion main memory and memory controller (MAR/MD, MStatus, MCtl).
//!
//! Memory is word-addressed (20-bit real addresses).  ECC is modelled only to
//! the extent diagnostics need: MCtl can force check bits to be written
//! inverted, which makes subsequent reads of those words report an error.

pub struct Memory {
    pub words: Vec<u16>,
    /// Per-word check-bit perturbation (non-zero => uncorrectable on read).
    ecc: Vec<u8>,
    mctl_invert: u8,
    pub mar: u32,
    md: u16,
    md_valid: bool,
    pub mstatus: u16,
}

impl Memory {
    /// `kwords` of memory (Xerox's boards go to 768 KW; the XSIS 1108's MCC-P2 to 1792 KW, with a 21st real-address bit).
    pub fn new(kwords: usize) -> Memory {
        let n = kwords * 1024;
        Memory { words: vec![0; n], ecc: vec![0; n], mctl_invert: 0, mar: 0, md: 0, md_valid: true, mstatus: 0 }
    }

    pub fn reset(&mut self) {
        self.mstatus = 0;
        self.mar = 0;
        self.md = 0;
        self.md_valid = true;
        self.words.iter_mut().for_each(|w| *w = 0);
        self.ecc.iter_mut().for_each(|w| *w = 0);
    }

    #[inline]
    pub fn read(&self, addr: u32) -> Option<u16> {
        let a = addr as usize;
        if a < self.words.len() && self.ecc[a] == 0 {
            Some(self.words[a])
        } else {
            None
        }
    }

    #[inline]
    pub fn peek(&self, addr: u32) -> u16 {
        self.words.get(addr as usize).copied().unwrap_or(0)
    }

    pub fn set_mctl(&mut self, v: u16) {
        self.mctl_invert = ((v & 0xff) >> 2) as u8;
        if v & 0x800 != 0 {
            let task = (v & 0x700) >> 8;
            self.mstatus &= !(0x80u16 >> task);
        }
    }

    #[inline]
    pub fn load_mar(&mut self, addr: u32) {
        self.mar = addr;
        let a = addr as usize;
        if a < self.words.len() {
            self.md = self.words[a];
            self.md_valid = self.ecc[a] == 0;
        } else {
            self.md = 0;
            self.md_valid = false;
        }
    }

    #[inline]
    pub fn load_mdr(&mut self, v: u16) {
        let a = self.mar as usize;
        if a < self.words.len() {
            self.words[a] = v;
            self.ecc[a] = self.mctl_invert;
        }
    }

    #[inline]
    pub fn read_md(&mut self, task: usize) -> (u16, bool) {
        if !self.md_valid {
            self.mstatus |= 0x80 >> task;
            self.mstatus |= 0x100;
        } else {
            self.mstatus &= 0xfcff;
        }
        (self.md, self.md_valid)
    }
}
