//! A small discrete-event scheduler.
//!
//! Events are plain data (`E`, usually a machine-specific enum) rather than
//! closures: when one comes due the machine pops it and dispatches it with full
//! mutable access to itself, which sidesteps any shared-ownership plumbing.
//!
//! Time is kept in nanoseconds of emulated time.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// Handle for a scheduled event; used to cancel it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct EventId(u64);

impl EventId {
    pub const NONE: EventId = EventId(0);
}

struct Entry<E> {
    due: u64,
    id: u64,
    ev: E,
}

impl<E> PartialEq for Entry<E> {
    fn eq(&self, o: &Self) -> bool {
        self.due == o.due && self.id == o.id
    }
}
impl<E> Eq for Entry<E> {}
impl<E> PartialOrd for Entry<E> {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl<E> Ord for Entry<E> {
    // BinaryHeap is a max-heap: invert so the earliest (then oldest) is on top.
    fn cmp(&self, o: &Self) -> Ordering {
        o.due.cmp(&self.due).then(o.id.cmp(&self.id))
    }
}

pub struct Scheduler<E> {
    now: u64,
    next_id: u64,
    heap: BinaryHeap<Entry<E>>,
    /// Cached due time of the earliest event (u64::MAX when empty).
    next_due: u64,
}

impl<E> Default for Scheduler<E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<E> Scheduler<E> {
    pub fn new() -> Self {
        Scheduler { now: 0, next_id: 1, heap: BinaryHeap::new(), next_due: u64::MAX }
    }

    #[inline]
    pub fn now(&self) -> u64 {
        self.now
    }

    /// Schedule `ev` to fire `delay_ns` from now.
    pub fn schedule(&mut self, delay_ns: u64, ev: E) -> EventId {
        let id = self.next_id;
        self.next_id += 1;
        let due = self.now.saturating_add(delay_ns);
        self.heap.push(Entry { due, id, ev });
        if due < self.next_due {
            self.next_due = due;
        }
        EventId(id)
    }

    /// Cancel a previously scheduled event.  Cancelling an event that already
    /// fired or was cancelled (or `EventId::NONE`) is harmless.
    pub fn cancel(&mut self, id: EventId) {
        self.heap.retain(|e| e.id != id.0);
        self.next_due = self.heap.peek().map_or(u64::MAX, |e| e.due);
    }

    /// Advance time by `ns`.
    #[inline]
    pub fn advance(&mut self, ns: u64) {
        self.now += ns;
    }

    /// True if an event may be due now.
    #[inline]
    pub fn due(&self) -> bool {
        self.now >= self.next_due
    }

    #[inline]
    pub fn due_within(&self, ns: u64) -> bool {
        self.now.saturating_add(ns) >= self.next_due
    }

    /// Pop the next due event, if any, along with its lateness (skew) in ns.
    pub fn pop_due(&mut self) -> Option<(E, u64)> {
        let e = if self.due() { self.heap.pop() } else { None };
        self.next_due = self.heap.peek().map_or(u64::MAX, |e| e.due);
        e.map(|e| (e.ev, self.now - e.due))
    }

    /// Number of pending events.
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Remove every pending event.
    pub fn clear(&mut self) {
        self.heap.clear();
        self.next_due = u64::MAX;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_and_cancel() {
        let mut s: Scheduler<u32> = Scheduler::new();
        s.schedule(30, 3);
        let b = s.schedule(10, 1);
        s.schedule(20, 2);
        s.schedule(10, 11);
        s.cancel(b);
        s.advance(25);
        assert_eq!(s.pop_due().map(|x| x.0), Some(11));
        assert_eq!(s.pop_due().map(|x| x.0), Some(2));
        assert_eq!(s.pop_due(), None);
        s.advance(10);
        assert_eq!(s.pop_due(), Some((3, 5)));
        assert!(s.is_empty());
    }

    /// The 8010 Ethernet cancels one handle again and again; each repeat
    /// used to stay behind as a cancellation nothing would ever match.
    #[test]
    fn cancelling_twice_or_after_firing_leaves_nothing_behind() {
        let mut s: Scheduler<u32> = Scheduler::new();
        let a = s.schedule(10, 1);
        s.cancel(a);
        s.cancel(a);
        s.cancel(EventId::NONE);
        assert!(s.is_empty() && !s.due_within(u64::MAX - 1));
        let b = s.schedule(5, 2);
        assert_eq!(s.len(), 1);
        s.advance(5);
        assert_eq!(s.pop_due(), Some((2, 0)));
        s.cancel(b);
        s.schedule(1, 3);
        assert_eq!(s.len(), 1);
        s.advance(1);
        assert_eq!(s.pop_due(), Some((3, 0)));
        assert_eq!(s.pop_due(), None);
    }
}
