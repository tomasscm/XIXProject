//! Weighted particles: a few representative agents, each standing for
//! `weight` identical real ones.
//!
//! A cell might hold 3 household particles of weight 1,200, 800 and 50
//! instead of 2,050 individual households. Particles split when one becomes
//! too coarse and merge when there are too many, which keeps the agent count
//! bounded while preserving totals.
//!
//! The particle set only knows about weights and per-unit state. Money lives
//! in the ledger, so every merge or split here must be mirrored there; the
//! methods return records the caller hands to the ledger.

use std::collections::{BTreeMap, HashMap};

use crate::ids::EntityId;

/// What a particle's per-unit state must provide to merge.
///
/// `Clone` is a *supertrait*: any `ParticleState` must also be `Clone`.
pub trait ParticleState: Clone {
    /// Discrete key: only particles with equal keys may merge (for example
    /// the same cell and class). An *associated type*: each implementation
    /// picks its own key type.
    type Key: Ord + Clone;

    fn merge_key(&self) -> Self::Key;

    /// Combines `other` into `self`, where the two stand for `w_self` and
    /// `w_other` real units. Per-unit quantities become weighted averages.
    fn absorb(&mut self, w_self: f64, other: &Self, w_other: f64);
}

#[derive(Debug, Clone)]
pub struct Particle<T> {
    pub id: EntityId,
    /// How many real units this particle represents. May be fractional.
    pub weight: f64,
    pub state: T,
}

/// The ledger needs to know: `absorbed`'s accounts move into `kept`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MergeRecord {
    pub kept: EntityId,
    pub absorbed: EntityId,
}

/// The ledger needs to know: `fraction` of `parent`'s accounts move to `child`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitRecord {
    pub parent: EntityId,
    pub child: EntityId,
    pub fraction: f64,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ParticleError {
    #[error("no particle {0}")]
    Unknown(EntityId),
    #[error("particle {0} already exists")]
    Duplicate(EntityId),
    #[error("particles {0} and {1} have different merge keys")]
    KeyMismatch(EntityId, EntityId),
    #[error("cannot merge particle {0} with itself")]
    SelfMerge(EntityId),
    #[error("split fraction {0} must be strictly between 0 and 1")]
    BadFraction(f64),
    #[error("weight {0} must be positive and finite")]
    BadWeight(f64),
}

/// Particles in a `Vec` for fast iteration, plus a map from id to position
/// for lookups. The map is only ever *looked up*, never iterated: a
/// `HashMap`'s iteration order is random, and random order would break
/// determinism.
#[derive(Debug, Clone)]
pub struct ParticleSet<T> {
    items: Vec<Particle<T>>,
    index: HashMap<EntityId, usize>,
}

impl<T> Default for ParticleSet<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl<T: ParticleState> ParticleSet<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn insert(&mut self, id: EntityId, weight: f64, state: T) -> Result<(), ParticleError> {
        if self.index.contains_key(&id) {
            return Err(ParticleError::Duplicate(id));
        }
        check_weight(weight)?;
        self.index.insert(id, self.items.len());
        self.items.push(Particle { id, weight, state });
        Ok(())
    }

    /// Removes a particle. O(1): the last particle moves into the gap
    /// (`swap_remove`), and its index entry is updated.
    pub fn remove(&mut self, id: EntityId) -> Result<Particle<T>, ParticleError> {
        let pos = self.index.remove(&id).ok_or(ParticleError::Unknown(id))?;
        let removed = self.items.swap_remove(pos);
        if let Some(moved) = self.items.get(pos) {
            self.index.insert(moved.id, pos);
        }
        Ok(removed)
    }

    pub fn get(&self, id: EntityId) -> Option<&Particle<T>> {
        self.index.get(&id).map(|&i| &self.items[i])
    }

    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut Particle<T>> {
        self.index.get(&id).map(|&i| &mut self.items[i])
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Particle<T>> {
        self.items.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Particle<T>> {
        self.items.iter_mut()
    }

    pub fn total_weight(&self) -> f64 {
        self.items.iter().map(|p| p.weight).sum()
    }

    /// Merges `absorbed` into `kept`: weights add, states average.
    pub fn merge(
        &mut self,
        kept: EntityId,
        absorbed: EntityId,
    ) -> Result<MergeRecord, ParticleError> {
        if kept == absorbed {
            return Err(ParticleError::SelfMerge(kept));
        }
        let other = self.get(absorbed).ok_or(ParticleError::Unknown(absorbed))?;
        let keeper = self.get(kept).ok_or(ParticleError::Unknown(kept))?;
        if keeper.state.merge_key() != other.state.merge_key() {
            return Err(ParticleError::KeyMismatch(kept, absorbed));
        }
        let other = self.remove(absorbed)?;
        let keeper = self.get_mut(kept).expect("checked above");
        keeper
            .state
            .absorb(keeper.weight, &other.state, other.weight);
        keeper.weight += other.weight;
        Ok(MergeRecord { kept, absorbed })
    }

    /// Splits off `fraction` of `parent`'s weight into a new particle `child`
    /// with the same per-unit state.
    pub fn split(
        &mut self,
        parent: EntityId,
        child: EntityId,
        fraction: f64,
    ) -> Result<SplitRecord, ParticleError> {
        if !(fraction > 0.0 && fraction < 1.0) {
            return Err(ParticleError::BadFraction(fraction));
        }
        if self.index.contains_key(&child) {
            return Err(ParticleError::Duplicate(child));
        }
        let p = self.get_mut(parent).ok_or(ParticleError::Unknown(parent))?;
        let child_weight = p.weight * fraction;
        p.weight -= child_weight;
        let state = p.state.clone();
        self.insert(child, child_weight, state)?;
        Ok(SplitRecord {
            parent,
            child,
            fraction,
        })
    }

    /// Plans merges so that no merge key has more than `max_per_key`
    /// particles. Within each key it repeatedly picks the closest pair under
    /// `distance` (a closure supplied by the caller, which can look at the
    /// ledger too). The heavier particle of a pair is kept.
    ///
    /// Distances are measured on the states before any merge is applied: a
    /// cheap approximation that keeps planning separate from doing.
    /// Deterministic: groups are visited in key order and ties go to the
    /// earlier pair.
    pub fn plan_merges<F>(&self, max_per_key: usize, distance: F) -> Vec<(EntityId, EntityId)>
    where
        F: Fn(&Particle<T>, &Particle<T>) -> f64,
    {
        let max_per_key = max_per_key.max(1);
        let mut groups: BTreeMap<T::Key, Vec<usize>> = BTreeMap::new();
        for (i, p) in self.items.iter().enumerate() {
            groups.entry(p.state.merge_key()).or_default().push(i);
        }
        let mut plan = Vec::new();
        for members in groups.values_mut() {
            while members.len() > max_per_key {
                let mut best: Option<(f64, usize, usize)> = None;
                for a in 0..members.len() {
                    for b in a + 1..members.len() {
                        let d = distance(&self.items[members[a]], &self.items[members[b]]);
                        if best.is_none_or(|(bd, _, _)| d < bd) {
                            best = Some((d, a, b));
                        }
                    }
                }
                let (_, a, b) = best.expect("a group over its limit has at least two members");
                let (pa, pb) = (&self.items[members[a]], &self.items[members[b]]);
                let (kept, absorbed, drop_at) = if heavier(pa, pb) {
                    (pa.id, pb.id, b)
                } else {
                    (pb.id, pa.id, a)
                };
                plan.push((kept, absorbed));
                members.remove(drop_at);
            }
        }
        plan
    }
}

/// Is `a` the one to keep? Heavier wins; equal weights go to the lower id.
fn heavier<T>(a: &Particle<T>, b: &Particle<T>) -> bool {
    a.weight > b.weight || (a.weight == b.weight && a.id < b.id)
}

fn check_weight(w: f64) -> Result<(), ParticleError> {
    if w.is_finite() && w > 0.0 {
        Ok(())
    } else {
        Err(ParticleError::BadWeight(w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Hh {
        cell: u32,
        literacy: f64,
    }

    impl ParticleState for Hh {
        type Key = u32;
        fn merge_key(&self) -> u32 {
            self.cell
        }
        fn absorb(&mut self, w_self: f64, other: &Self, w_other: f64) {
            self.literacy =
                (self.literacy * w_self + other.literacy * w_other) / (w_self + w_other);
        }
    }

    fn hh(cell: u32, literacy: f64) -> Hh {
        Hh { cell, literacy }
    }

    #[test]
    fn insert_remove_keeps_index_consistent() {
        let mut set = ParticleSet::new();
        for i in 0..5 {
            set.insert(EntityId(i), 1.0, hh(0, 0.0)).unwrap();
        }
        set.remove(EntityId(1)).unwrap();
        assert_eq!(set.len(), 4);
        for i in [0, 2, 3, 4] {
            assert_eq!(set.get(EntityId(i)).unwrap().id, EntityId(i));
        }
        assert!(set.get(EntityId(1)).is_none());
        assert_eq!(
            set.insert(EntityId(0), 1.0, hh(0, 0.0)),
            Err(ParticleError::Duplicate(EntityId(0)))
        );
    }

    #[test]
    fn merge_and_split_preserve_totals() {
        let mut set = ParticleSet::new();
        set.insert(EntityId(1), 300.0, hh(0, 0.2)).unwrap();
        set.insert(EntityId(2), 100.0, hh(0, 0.6)).unwrap();
        set.merge(EntityId(1), EntityId(2)).unwrap();
        let p = set.get(EntityId(1)).unwrap();
        assert_eq!(p.weight, 400.0);
        assert!((p.state.literacy - 0.3).abs() < 1e-12);

        set.split(EntityId(1), EntityId(3), 0.25).unwrap();
        assert_eq!(set.get(EntityId(1)).unwrap().weight, 300.0);
        assert_eq!(set.get(EntityId(3)).unwrap().weight, 100.0);
        assert_eq!(set.total_weight(), 400.0);
        assert!(set.split(EntityId(1), EntityId(4), 1.0).is_err());
    }

    #[test]
    fn merge_requires_same_key() {
        let mut set = ParticleSet::new();
        set.insert(EntityId(1), 1.0, hh(0, 0.0)).unwrap();
        set.insert(EntityId(2), 1.0, hh(1, 0.0)).unwrap();
        assert_eq!(
            set.merge(EntityId(1), EntityId(2)),
            Err(ParticleError::KeyMismatch(EntityId(1), EntityId(2)))
        );
    }

    #[test]
    fn plan_merges_picks_closest_and_respects_limit() {
        let mut set = ParticleSet::new();
        set.insert(EntityId(1), 10.0, hh(0, 0.10)).unwrap();
        set.insert(EntityId(2), 20.0, hh(0, 0.11)).unwrap();
        set.insert(EntityId(3), 30.0, hh(0, 0.90)).unwrap();
        set.insert(EntityId(4), 5.0, hh(1, 0.50)).unwrap();
        let dist = |a: &Particle<Hh>, b: &Particle<Hh>| (a.state.literacy - b.state.literacy).abs();
        let plan = set.plan_merges(2, dist);
        // Cell 0 has 3 particles; the closest pair is 1 and 2; 2 is heavier.
        assert_eq!(plan, vec![(EntityId(2), EntityId(1))]);
        for (kept, absorbed) in plan {
            set.merge(kept, absorbed).unwrap();
        }
        assert_eq!(set.len(), 3);
        assert!(set.plan_merges(2, dist).is_empty());
    }
}
