//! Minimal non-negative big integer used for exact decimal conversion.

const BASE: u64 = 1_000_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BigUint {
    limbs: Vec<u32>,
}

impl BigUint {
    pub(crate) fn from_u64(mut value: u64) -> Self {
        let mut limbs = Vec::with_capacity(3);
        loop {
            limbs.push((value % BASE) as u32);
            value /= BASE;
            if value == 0 {
                break;
            }
        }
        Self { limbs }
    }

    pub(crate) fn mul_small(&mut self, multiplier: u32) {
        let factor = u64::from(multiplier);
        let mut carry = 0u64;
        for limb in &mut self.limbs {
            let product = u64::from(*limb) * factor + carry;
            *limb = (product % BASE) as u32;
            carry = product / BASE;
        }
        if carry != 0 {
            self.limbs.push(carry as u32);
        }
    }

    pub(crate) fn mul_power(&mut self, factor: u32, exponent: u32) {
        for _ in 0..exponent {
            self.mul_small(factor);
        }
    }

    pub(crate) fn to_decimal_digits(&self) -> Vec<u8> {
        let mut digits = Vec::with_capacity(self.limbs.len() * 9);
        for (index, limb) in self.limbs.iter().rev().enumerate() {
            let mut value = *limb;
            let mut buffer = [b'0'; 9];
            let mut position = 9;
            while value > 0 {
                position -= 1;
                buffer[position] = b'0' + (value % 10) as u8;
                value /= 10;
            }
            let start = if index == 0 { position } else { 0 };
            digits.extend_from_slice(&buffer[start..]);
        }
        if digits.is_empty() {
            digits.push(b'0');
        }
        digits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_and_multiplies_arbitrary_precision_values() {
        let mut value = BigUint::from_u64(123_456_789_012_345_678);
        assert_eq!(value.to_decimal_digits(), b"123456789012345678".to_vec());
        value.mul_small(5);
        assert_eq!(value.to_decimal_digits(), b"617283945061728390".to_vec());
        let mut power = BigUint::from_u64(1);
        for _ in 0..25 {
            power.mul_small(5);
        }
        assert_eq!(power.to_decimal_digits(), b"298023223876953125".to_vec());
    }
}
