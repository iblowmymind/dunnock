//! The processor's view of Dorado I/O devices: slow I/O (Input/Output on
//! the IOB, addressed by TIOA), fast I/O (munches moved by IOFetch←/
//! IOStore←), wakeup lines, SubTask and IOAtten (HM "Slow IO", "Fast IO").

pub trait Device: Send {
    /// Pd←Input from device register `tioa`; None if not this device.
    fn input(&mut self, _tioa: u8, _now: u64) -> Option<u16> {
        None
    }
    /// Output←B to device register `tioa`; false if not this device.
    fn output(&mut self, _tioa: u8, _v: u16, _now: u64) -> bool {
        false
    }
    /// Tasks whose wakeup lines this device is asserting (bit n = task n).
    fn wakeups(&self) -> u16 {
        0
    }
    /// SubTask for `task`, if this device owns that task.
    fn subtask(&self, _task: u8) -> Option<u8> {
        None
    }
    /// IOAtten for `task` (branch condition 6 is IOAtten').
    fn ioatten(&self, _task: u8) -> Option<bool> {
        None
    }
    /// The processor switched to `task` (Next = task).
    fn next(&mut self, _task: u8, _now: u64) {}
    /// `task` executed an instruction with BLOCK.
    fn block(&mut self, _task: u8, _now: u64) {}
    /// A munch delivered on the fast output bus for (task, subtask).
    fn iofetch(&mut self, _task: u8, _subtask: u8, _words: &[u16; 16], _fault: bool, _now: u64) -> bool {
        false
    }
    /// A munch requested on the fast input bus for (task, subtask).
    fn iostore(&mut self, _task: u8, _subtask: u8, _now: u64) -> Option<[u16; 16]> {
        None
    }
    /// Advance device time.
    fn tick(&mut self, _now: u64) {}
    /// The earliest cycle at which `tick` must be called again.
    fn next_event(&self) -> u64 {
        u64::MAX
    }
    /// I/O reset (manifold IOReset').
    fn reset(&mut self) {}
    /// Diagnostic multiplexer (DMux) muffler bit at `addr` (12-bit DMux
    /// address), read on `Pd[0]` by Pd←ALUFMEM; None if not this device.
    fn dmux(&self, _addr: u16, _now: u64) -> Option<bool> {
        None
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any;
}
