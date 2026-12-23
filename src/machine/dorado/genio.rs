//! The IFU board's general I/O registers and event counters (Dorado
//! Hardware Manual, "Other IO and Event Counters").
//!
//! GenIn (EventCntA) is read with B_EventCntA' (FF 171) and GenOut
//! (EventCntB) with B_EventCntB' (FF 174); GenOut_B (FF 131) writes GenOut.
//! InsSetOrEvent_B (FF 130) with `B[0]` = 0 sets the counters up: `B[4]` and
//! `B[5]` enable counting A and B, `B[8:10]` and `B[12:14]` choose their events,
//! and `B[15]` counts in every task (1) or only the emulator and fault tasks
//! (0).  The counters are never reset; they wrap.
//!
//! Nothing is wired to the backpanel, so GenIn reads 0 as general input and
//! backpanel events never happen.  Of the processor events, every cycle,
//! held cycles and processor memory references are counted; the IFU and
//! cache events (good IFUJump, IFU reference, IFUJump not ready, miss) are
//! not modelled and count nothing.

/// What a counter counts (HM table under "Event Counters").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    EveryCycle,
    Hold,
    /// A processor memory reference (counter A) or a successful IFU
    /// reference (counter B).
    Reference,
    /// Good IFUJump (A) or IFUJump not ready (B): not modelled.
    IfuJump,
    /// Cache miss: not modelled.
    Miss,
    /// A backpanel signal: nothing is attached.
    Backpanel,
}

impl Event {
    fn from_code(code: u16) -> Event {
        match code & 7 {
            0 => Event::EveryCycle,
            1 => Event::Hold,
            2 => Event::Reference,
            3 => Event::IfuJump,
            4 => Event::Miss,
            _ => Event::Backpanel,
        }
    }
}

/// One cycle as the counters see it.
pub struct Cycle {
    /// The emulator (0) or fault (15) task ran it.
    pub system_task: bool,
    pub held: bool,
    pub processor_reference: bool,
}

#[derive(Debug, Default)]
pub struct GenIo {
    /// GenIn / EventCntA.
    pub a: u16,
    /// GenOut / EventCntB.
    pub b: u16,
    /// What each counter counts, when enabled.
    count_a: Option<Event>,
    count_b: Option<Event>,
    all_tasks: bool,
}

impl GenIo {
    /// InsSetOrEvent_B with `B[0]` = 0.
    pub fn set_events(&mut self, b: u16) {
        self.count_a = (b & 0x0800 != 0).then(|| Event::from_code(b >> 5));
        self.count_b = (b & 0x0400 != 0).then(|| Event::from_code(b >> 1));
        self.all_tasks = b & 1 != 0;
    }

    /// Count one cycle.
    pub fn count(&mut self, c: &Cycle) {
        if !(self.all_tasks || c.system_task) {
            return;
        }
        let happened = |e: Option<Event>, cpu_ref: bool| match e {
            Some(Event::EveryCycle) => true,
            Some(Event::Hold) => c.held,
            Some(Event::Reference) => cpu_ref && c.processor_reference,
            Some(Event::IfuJump | Event::Miss | Event::Backpanel) | None => false,
        };
        if happened(self.count_a, true) {
            self.a = self.a.wrapping_add(1);
        }
        // Counter B's reference event is the IFU's, not modelled.
        if happened(self.count_b, false) {
            self.b = self.b.wrapping_add(1);
        }
    }

    /// Whether either counter is counting (so the CPU can skip the work).
    pub fn counting(&self) -> bool {
        self.count_a.is_some() || self.count_b.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cycle(system_task: bool, held: bool, processor_reference: bool) -> Cycle {
        Cycle { system_task, held, processor_reference }
    }

    #[test]
    fn event_counters_count_what_insset_or_event_selects() {
        let mut g = GenIo::default();
        // A: every cycle; B: holds; emulator and fault tasks only.
        g.set_events(0x0800 | 0x0400 | (1 << 1));
        g.count(&cycle(true, false, false));
        g.count(&cycle(true, true, false));
        g.count(&cycle(false, true, false));
        assert_eq!((g.a, g.b), (2, 1));
        // All tasks, A counts processor references.
        g.set_events(0x0800 | (2 << 5) | 1);
        g.count(&cycle(false, false, true));
        g.count(&cycle(false, false, false));
        assert_eq!((g.a, g.b), (3, 1), "B stopped, A counted one reference");
        g.a = 0xFFFF;
        g.set_events(0x0800 | 1);
        g.count(&cycle(false, false, false));
        assert_eq!(g.a, 0, "counters wrap");
    }
}
