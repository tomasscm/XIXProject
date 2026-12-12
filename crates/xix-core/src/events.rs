//! A date-keyed queue for one-off and irregular happenings: elections,
//! legislative sessions, bank runs, battles.

use std::collections::BTreeMap;

use crate::calendar::Date;

/// Events are kept in a `BTreeMap` keyed by (date, sequence number). A B-tree
/// keeps its keys sorted, so the earliest event is always first, and events on
/// the same day come out in the order they were scheduled. That fixed order
/// matters for determinism.
#[derive(Debug, Clone)]
pub struct EventQueue<E> {
    queue: BTreeMap<(Date, u64), E>,
    next_seq: u64,
}

// A manual `Default` impl: `#[derive(Default)]` would demand `E: Default`,
// which events do not need.
impl<E> Default for EventQueue<E> {
    fn default() -> Self {
        Self {
            queue: BTreeMap::new(),
            next_seq: 0,
        }
    }
}

impl<E> EventQueue<E> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn schedule(&mut self, date: Date, event: E) {
        self.queue.insert((date, self.next_seq), event);
        self.next_seq += 1;
    }

    /// Removes and returns the earliest event due on or before `today`.
    pub fn pop_due(&mut self, today: Date) -> Option<(Date, E)> {
        let (&(date, _), _) = self.queue.first_key_value()?;
        if date > today {
            return None;
        }
        self.queue
            .pop_first()
            .map(|((date, _), event)| (date, event))
    }

    /// The date of the next event, if any.
    pub fn next_date(&self) -> Option<Date> {
        self.queue.keys().next().map(|&(date, _)| date)
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Upcoming events in order, for display.
    pub fn iter(&self) -> impl Iterator<Item = (Date, &E)> {
        self.queue.iter().map(|(&(date, _), e)| (date, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earliest_first_then_fifo() {
        let d = Date::parse("1850-06-01").unwrap();
        let mut q = EventQueue::new();
        q.schedule(d.add_days(2), "late");
        q.schedule(d, "first");
        q.schedule(d, "second");
        assert_eq!(q.next_date(), Some(d));
        assert_eq!(q.pop_due(d), Some((d, "first")));
        assert_eq!(q.pop_due(d), Some((d, "second")));
        assert_eq!(q.pop_due(d), None, "not due yet");
        assert_eq!(q.pop_due(d.add_days(5)), Some((d.add_days(2), "late")));
        assert!(q.is_empty());
    }
}
