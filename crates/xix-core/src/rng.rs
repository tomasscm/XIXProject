//! Deterministic random numbers.
//!
//! Every random draw comes from a generator seeded by (scenario seed, stream,
//! day, entity). A stream names the purpose ("consumption", "demography"), so
//! two systems never share draws. Because each entity gets its own generator
//! for the day, results do not depend on the order entities are processed in,
//! or on how many threads process them.

use rand::SeedableRng;
use rand_pcg::Pcg32;

use crate::calendar::Date;
use crate::ids::EntityId;

/// The generator type used everywhere: small (16 bytes), fast, good quality.
pub type SimRng = Pcg32;

/// A named source of randomness, e.g. `Stream::named("consumption")`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stream(u64);

impl Stream {
    /// A `const fn` runs at compile time when used in a `const`, so
    /// `const S: Stream = Stream::named("x");` costs nothing at run time.
    pub const fn named(name: &str) -> Self {
        Stream(fnv1a(name.as_bytes()))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RngStreams {
    seed: u64,
}

impl RngStreams {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The generator for one entity, on one day, for one purpose.
    pub fn rng(&self, stream: Stream, date: Date, entity: EntityId) -> SimRng {
        let mut key = mix64(self.seed ^ stream.0);
        key = mix64(key ^ date.day_number() as u64);
        key = mix64(key ^ entity.0);
        SimRng::seed_from_u64(key)
    }
}

/// SplitMix64 finaliser: scrambles a 64-bit value so that nearby inputs give
/// unrelated outputs. Used to derive seeds and staggered bins.
pub fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// FNV-1a string hash, written as a `const fn` (loops are allowed in const
/// functions, iterators are not yet, hence the `while`).
const fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(0x0100_0000_01B3);
        i += 1;
    }
    hash
}

#[cfg(test)]
mod tests {
    use rand::RngExt;

    use super::*;

    const A: Stream = Stream::named("a");
    const B: Stream = Stream::named("b");

    fn draws(streams: RngStreams, s: Stream, day: Date, e: u64) -> Vec<u32> {
        let mut rng = streams.rng(s, day, EntityId(e));
        (0..5).map(|_| rng.random()).collect()
    }

    #[test]
    fn same_inputs_same_draws() {
        let day = Date::parse("1850-06-01").unwrap();
        let s = RngStreams::new(1850);
        assert_eq!(draws(s, A, day, 7), draws(s, A, day, 7));
    }

    #[test]
    fn any_change_gives_different_draws() {
        let day = Date::parse("1850-06-01").unwrap();
        let s = RngStreams::new(1850);
        let base = draws(s, A, day, 7);
        assert_ne!(base, draws(s, B, day, 7), "stream");
        assert_ne!(base, draws(s, A, day.next(), 7), "day");
        assert_ne!(base, draws(s, A, day, 8), "entity");
        assert_ne!(base, draws(RngStreams::new(1851), A, day, 7), "seed");
    }

    #[test]
    fn const_stream_names_differ() {
        assert_ne!(A, B);
        assert_eq!(A, Stream::named("a"));
    }
}
