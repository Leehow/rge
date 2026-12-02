//! Deterministic engine-seeded PRNG for Luau scripts.
//!
//! Uses SplitMix64 seeding + Xoshiro256** state transitions with a fixed FNV-1a 64-bit
//! stream fork hash so outputs are bit-identical across platforms, OSes, and Rust versions.
use serde::{Deserialize, Serialize};

/// Deterministic PRNG owned by the script host and seeded from [`agf_core::Clock::seed`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRng {
    seed: u64,
    state: [u64; 4],
    draws: u64,
}

impl ScriptRng {
    /// Initialise from an engine seed via SplitMix64.
    pub fn from_seed(seed: u64) -> Self {
        let mut sm = seed;
        let state = std::array::from_fn(|_| splitmix64(&mut sm));
        Self {
            seed,
            state,
            draws: 0,
        }
    }

    /// Original engine seed.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Number of 64-bit draws consumed since creation or last reseed.
    pub fn draws(&self) -> u64 {
        self.draws
    }

    /// Reset the stream to a new seed.
    pub fn reseed(&mut self, seed: u64) {
        *self = Self::from_seed(seed);
    }

    /// Derive an independent deterministic child stream for a named module or subsystem.
    pub fn fork(&self, tag: &str) -> Self {
        let h = fnv1a64(self.seed, tag.as_bytes());
        Self::from_seed(h)
    }

    /// Next 64-bit unsigned integer (Xoshiro256**).
    pub fn next_u64(&mut self) -> u64 {
        self.draws = self.draws.wrapping_add(1);
        let result = self.state[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.state[1] << 17;

        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];

        self.state[2] ^= t;
        self.state[3] = self.state[3].rotate_left(45);
        result
    }

    /// Next 32-bit unsigned integer (upper 32 bits of Xoshiro256**).
    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// Uniform `f64` in `[0.0, 1.0)` using 53 bits of precision.
    pub fn next_f64(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / ((1u64 << 53) as f64);
        ((self.next_u64() >> 11) as f64) * SCALE
    }

    /// Uniform `f32` in `[0.0, 1.0)` using 24 bits of precision.
    pub fn next_f32(&mut self) -> f32 {
        const SCALE: f32 = 1.0 / ((1u32 << 24) as f32);
        ((self.next_u64() >> 40) as f32) * SCALE
    }

    /// Uniform `f64` in `[lo, hi)`. If `hi <= lo`, returns `lo`.
    /// Avoids `(hi - lo)` overflow for extreme opposite-sign finite ranges.
    pub fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        if !lo.is_finite() || !hi.is_finite() || hi <= lo {
            return lo;
        }
        let u = self.next_f64();
        let span = hi - lo;
        let val = if span.is_finite() {
            lo + span * u
        } else {
            // Convex combination avoids `(hi - lo)` overflowing to +Inf.
            lo * (1.0 - u) + hi * u
        };
        if !val.is_finite() || val >= hi {
            lo
        } else {
            val
        }
    }

    /// Uniform inclusive integer in `[lo, hi]`. If `hi <= lo`, returns `lo`.
    pub fn int_range(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo {
            return lo;
        }
        let span = (hi as i128 - lo as i128 + 1) as u128;
        if span >= (u64::MAX as u128) + 1 {
            return self.next_u64() as i64;
        }
        let span_u64 = span as u64;
        // Lemire rejection sampling to eliminate modulo bias.
        let zone = u64::MAX - (u64::MAX % span_u64);
        loop {
            let v = self.next_u64();
            if v < zone {
                return (lo as i128 + (v % span_u64) as i128) as i64;
            }
        }
    }
}

fn splitmix64(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn fnv1a64(seed: u64, bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_is_bit_identical_and_fork_diverges() {
        let mut a = ScriptRng::from_seed(42);
        let mut b = ScriptRng::from_seed(42);
        let seq_a: Vec<u64> = (0..16).map(|_| a.next_u64()).collect();
        let seq_b: Vec<u64> = (0..16).map(|_| b.next_u64()).collect();
        assert_eq!(seq_a, seq_b);

        let mut f1 = a.fork("dragon");
        let mut f2 = a.fork("weather");
        assert_ne!(f1.next_u64(), f2.next_u64());
        assert_eq!(
            ScriptRng::from_seed(42).fork("dragon").next_u64(),
            ScriptRng::from_seed(42).fork("dragon").next_u64()
        );
    }

    #[test]
    fn ranges_respect_bounds_including_extreme_f64() {
        let mut r = ScriptRng::from_seed(7);
        for _ in 0..256 {
            let f = r.next_f64();
            assert!((0.0..1.0).contains(&f));
            let k = r.int_range(-3, 5);
            assert!((-3..=5).contains(&k));
            let big = r.range_f64(-1e308, 1e308);
            assert!(big.is_finite() && (-1e308..1e308).contains(&big), "big={big}");
        }
    }
}
