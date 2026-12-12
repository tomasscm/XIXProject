//! Stable entity ids.
//!
//! Every agent (household particle, producer, bank, government, rest of world)
//! gets a unique `EntityId` from one counter. Ids are never reused, so they
//! can key random streams, staggered bins and ledger accounts for life.

use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntityId(pub u64);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Hands out ids in order: 0, 1, 2, … The same sequence of calls always gives
/// the same ids, which keeps runs reproducible.
#[derive(Debug, Clone, Default)]
pub struct IdGen {
    next: u64,
}

impl IdGen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn next_id(&mut self) -> EntityId {
        let id = EntityId(self.next);
        self.next += 1;
        id
    }

    /// How many ids have been handed out.
    pub fn issued(&self) -> u64 {
        self.next
    }
}
