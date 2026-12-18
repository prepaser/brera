use serde::{Deserialize, Serialize};

pub const STATE_SIZE: usize = 624;
pub const SERIALIZED_STATE_SIZE: usize = STATE_SIZE + 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Sfmt19937 {
    state: Vec<u32>,
    index: usize,
}

impl Sfmt19937 {
    pub fn new(seed: i64) -> Self {
        let mut rng = Self {
            state: vec![0; STATE_SIZE],
            index: STATE_SIZE,
        };
        rng.seed(seed);
        rng
    }

    pub fn seed(&mut self, seed: i64) {
        self.state[0] = seed as u32;
        for index in 1..STATE_SIZE {
            let previous = self.state[index - 1];
            self.state[index] = 1_812_433_253_u32
                .wrapping_mul(previous ^ (previous >> 30))
                .wrapping_add(index as u32);
        }
        self.certify_period();
        self.index = STATE_SIZE;
    }

    pub fn next_int(&mut self, max: i64) -> Option<i64> {
        if max <= 0 {
            return None;
        }
        let high = u64::from(self.next_u32());
        let low = u64::from(self.next_u32());
        Some((((u128::from(high) << 32) | u128::from(low)) % max as u128) as i64)
    }

    pub fn state(&self) -> (&[u32], usize) {
        (&self.state, self.index)
    }

    pub fn serialized_state(&self) -> Vec<i64> {
        self.state
            .iter()
            .copied()
            .map(i64::from)
            .chain(std::iter::once(self.index as i64))
            .collect()
    }

    pub fn restore_serialized_state(&mut self, values: &[i64]) -> bool {
        if values.len() != SERIALIZED_STATE_SIZE
            || !(0..=STATE_SIZE as i64).contains(&values[STATE_SIZE])
        {
            return false;
        }
        self.state.clear();
        self.state
            .extend(values[..STATE_SIZE].iter().map(|value| *value as u32));
        self.index = values[STATE_SIZE] as usize;
        true
    }

    pub(crate) fn is_valid(&self) -> bool {
        self.state.len() == STATE_SIZE && self.index <= STATE_SIZE
    }

    fn certify_period(&mut self) {
        let parity = [0x0000_0001_u32, 0, 0, 0x13c9_e684];
        let mut inner = 0;
        for (value, mask) in self.state.iter().zip(parity).take(4) {
            inner ^= value & mask;
        }
        for shift in [16, 8, 4, 2, 1] {
            inner ^= inner >> shift;
        }
        if inner & 1 != 0 {
            return;
        }
        for (index, mask) in parity.into_iter().enumerate() {
            for bit in 0..32 {
                let value = 1_u32 << bit;
                if value & mask != 0 {
                    self.state[index] ^= value;
                    return;
                }
            }
        }
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= STATE_SIZE {
            self.generate();
            self.index = 0;
        }
        let value = self.state[self.index];
        self.index += 1;
        value
    }

    fn generate(&mut self) {
        let mut b = 122 * 4;
        let mut c = (156 - 2) * 4;
        let mut d = (156 - 1) * 4;
        for a in (0..STATE_SIZE).step_by(4) {
            self.state[a + 3] = self.state[a + 3]
                ^ (self.state[a + 3] << 8)
                ^ (self.state[a + 2] >> 24)
                ^ (self.state[c + 3] >> 8)
                ^ ((self.state[b + 3] >> 11) & 0xbfff_fff6)
                ^ (self.state[d + 3] << 18);
            self.state[a + 2] = self.state[a + 2]
                ^ (self.state[a + 2] << 8)
                ^ (self.state[a + 1] >> 24)
                ^ (self.state[c + 3] << 24)
                ^ (self.state[c + 2] >> 8)
                ^ ((self.state[b + 2] >> 11) & 0xbffa_ffff)
                ^ (self.state[d + 2] << 18);
            self.state[a + 1] = self.state[a + 1]
                ^ (self.state[a + 1] << 8)
                ^ (self.state[a] >> 24)
                ^ (self.state[c + 2] << 24)
                ^ (self.state[c + 1] >> 8)
                ^ ((self.state[b + 1] >> 11) & 0xddfe_cb7f)
                ^ (self.state[d + 1] << 18);
            self.state[a] = self.state[a]
                ^ (self.state[a] << 8)
                ^ (self.state[c + 1] << 24)
                ^ (self.state[c] >> 8)
                ^ ((self.state[b] >> 11) & 0xdfff_ffef)
                ^ (self.state[d] << 18);
            c = d;
            d = a;
            b += 4;
            if b >= STATE_SIZE {
                b = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SERIALIZED_STATE_SIZE, Sfmt19937};

    #[test]
    fn matches_legacy_seed_vector() {
        let mut rng = Sfmt19937::new(1);
        let values = (0..10)
            .map(|_| rng.next_int(1_000_000).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            values,
            [
                331407, 999025, 359370, 528941, 334540, 874216, 770075, 654458, 855014, 824648
            ]
        );
        assert_eq!(rng.state().1, 20);
    }

    #[test]
    fn serialized_state_restores_the_sequence() {
        let mut rng = Sfmt19937::new(123);
        for _ in 0..7 {
            rng.next_int(10_000);
        }
        let state = rng.serialized_state();
        let expected = rng.next_int(10_000);
        rng.seed(9);
        assert!(rng.restore_serialized_state(&state));
        assert_eq!(rng.next_int(10_000), expected);
    }

    #[test]
    fn malformed_serialized_state_is_rejected_without_mutation() {
        let mut rng = Sfmt19937::new(1);
        let before = rng.clone();
        assert!(!rng.restore_serialized_state(&[0; 3]));
        assert_eq!(rng, before);
        let mut state = vec![0; SERIALIZED_STATE_SIZE];
        state[SERIALIZED_STATE_SIZE - 1] = SERIALIZED_STATE_SIZE as i64;
        assert!(!rng.restore_serialized_state(&state));
        assert_eq!(rng, before);
    }
}
