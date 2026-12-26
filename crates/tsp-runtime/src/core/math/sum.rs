//! Exact finite summation for ECMAScript `Math.sumPrecise`.

const ACCUMULATOR_LIMBS: usize = 68;

#[derive(Clone)]
struct Accumulator {
    limbs: [u32; ACCUMULATOR_LIMBS],
    negative: bool,
}

impl Accumulator {
    fn new() -> Self {
        Self {
            limbs: [0; ACCUMULATOR_LIMBS],
            negative: false,
        }
    }

    fn is_zero(&self) -> bool {
        self.limbs.iter().all(|&limb| limb == 0)
    }

    fn compare(&self, other: &[u32; ACCUMULATOR_LIMBS]) -> std::cmp::Ordering {
        for index in (0..ACCUMULATOR_LIMBS).rev() {
            match self.limbs[index].cmp(&other[index]) {
                std::cmp::Ordering::Equal => {}
                ordering => return ordering,
            }
        }
        std::cmp::Ordering::Equal
    }

    fn add_magnitude(&mut self, addend: &[u32; ACCUMULATOR_LIMBS]) {
        let mut carry = 0u64;
        for index in 0..ACCUMULATOR_LIMBS {
            let sum = u64::from(self.limbs[index]) + u64::from(addend[index]) + carry;
            self.limbs[index] = sum as u32;
            carry = sum >> 32;
        }
    }

    fn subtract_magnitude(&mut self, subtrahend: &[u32; ACCUMULATOR_LIMBS]) {
        let mut borrow = 0i64;
        for index in 0..ACCUMULATOR_LIMBS {
            let difference = i64::from(self.limbs[index]) - i64::from(subtrahend[index]) - borrow;
            if difference < 0 {
                self.limbs[index] = (difference + (1i64 << 32)) as u32;
                borrow = 1;
            } else {
                self.limbs[index] = difference as u32;
                borrow = 0;
            }
        }
    }

    fn add_finite(&mut self, value: f64) {
        if value == 0.0 {
            return;
        }
        let bits = value.to_bits();
        let negative = (bits >> 63) != 0;
        let exponent = ((bits >> 52) & 0x7FF) as u32;
        let fraction = bits & 0x000F_FFFF_FFFF_FFFF;
        let mantissa = if exponent == 0 {
            fraction
        } else {
            fraction | 0x0010_0000_0000_0000
        };
        let shift = if exponent == 0 { 0 } else { exponent - 1 };
        let word = (shift / 32) as usize;
        let offset = shift % 32;
        let (first, second, third) = if offset == 0 {
            (mantissa as u32, (mantissa >> 32) as u32, 0)
        } else {
            (
                (mantissa << offset) as u32,
                (mantissa >> (32 - offset)) as u32,
                (mantissa >> (64 - offset)) as u32,
            )
        };
        let mut addend = [0u32; ACCUMULATOR_LIMBS];
        addend[word] = first;
        addend[word + 1] = second;
        addend[word + 2] = third;
        if self.is_zero() {
            self.limbs = addend;
            self.negative = negative;
            return;
        }
        if self.negative == negative {
            self.add_magnitude(&addend);
            return;
        }
        match self.compare(&addend) {
            std::cmp::Ordering::Equal => {
                self.limbs = [0; ACCUMULATOR_LIMBS];
                self.negative = false;
            }
            std::cmp::Ordering::Greater => self.subtract_magnitude(&addend),
            std::cmp::Ordering::Less => {
                let previous = self.limbs;
                self.limbs = addend;
                self.subtract_magnitude(&previous);
                self.negative = negative;
            }
        }
    }

    fn bit_length(&self) -> usize {
        for (index, &limb) in self.limbs.iter().enumerate().rev() {
            if limb != 0 {
                return index * 32 + (32 - limb.leading_zeros() as usize);
            }
        }
        0
    }

    fn bit(&self, position: usize) -> bool {
        ((self.limbs[position / 32] >> (position % 32)) & 1) != 0
    }

    fn bits_from(&self, low: usize, count: usize) -> u64 {
        let mut result = 0u64;
        for offset in 0..count {
            if self.bit(low + offset) {
                result |= 1u64 << offset;
            }
        }
        result
    }

    fn any_bits_below(&self, limit: usize) -> bool {
        let full_limbs = (limit / 32).min(ACCUMULATOR_LIMBS);
        if self.limbs[..full_limbs].iter().any(|&limb| limb != 0) {
            return true;
        }
        let remaining = limit % 32;
        remaining != 0
            && full_limbs < ACCUMULATOR_LIMBS
            && (self.limbs[full_limbs] & ((1u32 << remaining) - 1)) != 0
    }

    fn to_f64(&self) -> f64 {
        let bit_length = self.bit_length();
        if bit_length == 0 {
            return 0.0;
        }
        let sign_bit = u64::from(self.negative) << 63;
        if bit_length <= 53 {
            let magnitude = self.bits_from(0, bit_length);
            return f64::from_bits(sign_bit | magnitude);
        }
        let shift = bit_length - 53;
        let mut significand = self.bits_from(shift, 53);
        let round = self.bit(shift - 1);
        let sticky = self.any_bits_below(shift - 1);
        if round && (sticky || significand & 1 == 1) {
            significand += 1;
        }
        let mut adjusted_shift = shift;
        if significand == 1u64 << 53 {
            significand >>= 1;
            adjusted_shift += 1;
        }
        let exponent = adjusted_shift as i32 - 1022;
        if exponent > 1023 {
            return f64::from_bits(sign_bit | 0x7FF0_0000_0000_0000);
        }
        let exponent_bits = ((exponent + 1023) as u64) << 52;
        let fraction = significand & ((1u64 << 52) - 1);
        f64::from_bits(sign_bit | exponent_bits | fraction)
    }
}

/// Exact (Shewchuk/superaccumulator-equivalent) finite summation with the
/// ECMAScript `Math.sumPrecise` infinity and signed-zero rules.
pub fn sum_precise(values: &[f64]) -> f64 {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        MinusZero,
        Finite,
        PlusInfinity,
        MinusInfinity,
        NaN,
    }
    let mut state = State::MinusZero;
    let mut accumulator = Accumulator::new();
    for &value in values {
        if state == State::NaN {
            break;
        }
        if value.is_nan() {
            state = State::NaN;
        } else if value == f64::INFINITY {
            state = if state == State::MinusInfinity {
                State::NaN
            } else {
                State::PlusInfinity
            };
        } else if value == f64::NEG_INFINITY {
            state = if state == State::PlusInfinity {
                State::NaN
            } else {
                State::MinusInfinity
            };
        } else {
            if state == State::MinusZero && !(value == 0.0 && value.is_sign_negative()) {
                state = State::Finite;
            }
            accumulator.add_finite(value);
        }
    }
    match state {
        State::NaN => f64::NAN,
        State::PlusInfinity => f64::INFINITY,
        State::MinusInfinity => f64::NEG_INFINITY,
        State::MinusZero => -0.0,
        State::Finite => {
            if accumulator.is_zero() {
                0.0
            } else {
                accumulator.to_f64()
            }
        }
    }
}
