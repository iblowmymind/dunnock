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
    cancelled: Vec<u64>,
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
        Scheduler { now: 0, next_id: 1, heap: BinaryHeap::new(), cancelled: Vec::new(), next_due: u64::MAX }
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
    /// fired (or `EventId::NONE`) is harmless.
    pub fn cancel(&mut self, id: EventId) {
        if id.0 != 0 && self.heap.iter().any(|e| e.id == id.0) {
            self.cancelled.push(id.0);
        }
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
        loop {
            match self.heap.peek() {
                Some(top) if top.due <= self.now => {}
                _ => {
                    self.next_due = self.heap.peek().map(|e| e.due).unwrap_or(u64::MAX);
                    return None;
                }
            }
            let e = self.heap.pop().unwrap();
            if !self.cancelled.is_empty() {
                if let Some(p) = self.cancelled.iter().position(|&c| c == e.id) {
                    self.cancelled.swap_remove(p);
                    continue;
                }
            }
            self.next_due = self.heap.peek().map(|e| e.due).unwrap_or(u64::MAX);
            return Some((e.ev, self.now - e.due));
        }
    }

    /// Number of pending (non-cancelled) events.
    pub fn len(&self) -> usize {
        self.heap.len() - self.cancelled.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Remove every pending event.
    pub fn clear(&mut self) {
        self.heap.clear();
        self.cancelled.clear();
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
}
