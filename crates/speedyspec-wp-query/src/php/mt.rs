//! PHP 8.5's Mersenne Twister (ext/random/engine_mt19937.c, `MT_RAND_MT19937` mode) and the two built-ins that draw
//! from it here: `shuffle()` (ext/standard/array.c `php_array_data_shuffle()`) and `mt_rand( $min, $max )`, both
//! through ext/random's `php_random_range()` (a 32-bit draw, a power-of-two range masked, any other range rejecting
//! the draws above the largest multiple of it).
//!
//! `mt_srand( $seed )` seeds the state `shuffle()` reads, so a Rust world that seeds it as PHP does shuffles in PHP's
//! order.

/// The state length.
const N: usize = 624;
/// The period parameter.
const M: usize = 397;

/// `twist()`: the reference MT19937's step.
fn twist(m: u32, u: u32, v: u32) -> u32 {
    let mixed = (u & 0x8000_0000) | (v & 0x7fff_ffff);
    m ^ (mixed >> 1) ^ (0u32.wrapping_sub(v & 1) & 0x9908_b0df)
}

/// PHP's MT19937 state, as `mt_srand()` leaves it.
#[derive(Clone)]
pub struct Mt19937 {
    state: [u32; N],
    count: usize,
}

impl Mt19937 {
    /// `mt_srand( $seed )`: the state from the seed's low 32 bits, reloaded.
    pub fn new(seed: i64) -> Self {
        let mut state = [0u32; N];
        state[0] = seed as u32;
        for i in 1..N {
            let prev = state[i - 1];
            state[i] = 1_812_433_253u32
                .wrapping_mul(prev ^ (prev >> 30))
                .wrapping_add(i as u32);
        }
        let mut mt = Mt19937 { state, count: N };
        mt.reload();
        mt
    }

    /// `mt19937_reload()`.
    fn reload(&mut self) {
        let s = &mut self.state;
        for i in 0..N - M {
            s[i] = twist(s[i + M], s[i], s[i + 1]);
        }
        for i in N - M..N - 1 {
            s[i] = twist(s[i + M - N], s[i], s[i + 1]);
        }
        s[N - 1] = twist(s[M - 1], s[N - 1], s[0]);
        self.count = 0;
    }

    /// The engine's next 32-bit output, tempered.
    pub fn next_u32(&mut self) -> u32 {
        if self.count >= N {
            self.reload();
        }
        let mut s1 = self.state[self.count];
        self.count += 1;
        s1 ^= s1 >> 11;
        s1 ^= (s1 << 7) & 0x9d2c_5680;
        s1 ^= (s1 << 15) & 0xefc6_0000;
        s1 ^ (s1 >> 18)
    }

    /// `php_random_range32( $umax )`: a value in `0..=umax`, the biased draws rejected.
    fn range32(&mut self, umax: u32) -> u32 {
        let result = self.next_u32();
        if umax == u32::MAX {
            return result;
        }
        let umax = umax + 1;
        if umax & (umax - 1) == 0 {
            return result & (umax - 1);
        }
        let limit = u32::MAX - (u32::MAX % umax) - 1;
        let mut result = result;
        while result > limit {
            result = self.next_u32();
        }
        result % umax
    }

    /// `php_random_range64( $umax )`: two draws, low word first.
    fn range64(&mut self, umax: u64) -> u64 {
        let draw = |mt: &mut Self| u64::from(mt.next_u32()) | (u64::from(mt.next_u32()) << 32);
        let result = draw(self);
        if umax == u64::MAX {
            return result;
        }
        let umax = umax + 1;
        if umax & (umax - 1) == 0 {
            return result & (umax - 1);
        }
        let limit = u64::MAX - (u64::MAX % umax) - 1;
        let mut result = result;
        while result > limit {
            result = draw(self);
        }
        result % umax
    }

    /// `php_random_range( $min, $max )`, as `mt_rand( $min, $max )` and `shuffle()` draw (`min <= max`).
    pub fn range(&mut self, min: i64, max: i64) -> i64 {
        let umax = (max as u64).wrapping_sub(min as u64);
        if umax > u64::from(u32::MAX) {
            return (self.range64(umax).wrapping_add(min as u64)) as i64;
        }
        (u64::from(self.range32(umax as u32)).wrapping_add(min as u64)) as i64
    }

    /// `mt_rand()`: the next output shifted right by one.
    pub fn mt_rand(&mut self) -> i64 {
        i64::from(self.next_u32() >> 1)
    }

    /// `shuffle( $values )` (`php_array_data_shuffle()`): from the last position down, each swapped with a position
    /// drawn in `0..=it`.
    pub fn shuffle<T>(&mut self, values: &mut [T]) {
        let mut left = values.len();
        if left <= 1 {
            return;
        }
        loop {
            left -= 1;
            if left == 0 {
                break;
            }
            let at = self.range(0, left as i64) as usize;
            if at != left {
                values.swap(left, at);
            }
        }
    }
}
