//! Exact bounded decimal comparator arithmetic extracted from `validation_plans.rs`.

use super::{bad, Axis, Result, StoredPlan, MAX_DECIMAL_EXPONENT, MAX_NUMBER_LENGTH};
use serde_json::Value;
use std::cmp::Ordering;

pub(super) struct Comparator {
    reference: Decimal,
    threshold: Magnitude,
    pub(super) known_pass_passed: bool,
    pub(super) planted_fail_rejected: bool,
}

impl Comparator {
    pub(super) fn new(plan: &StoredPlan) -> Result<Self> {
        let atol = parse_decimal(&plan.protocol.atol, "atol")?;
        let rtol = parse_decimal(&plan.protocol.rtol, "rtol")?;
        if atol.negative || rtol.negative {
            return Err(bad("atol and rtol must be nonnegative"));
        }
        let reference = parse_decimal(&plan.values.reference, "reference")?;
        let known_pass = parse_decimal(&plan.values.known_pass, "known_pass")?;
        let planted_fail = parse_decimal(&plan.values.planted_fail, "planted_fail")?;
        let threshold = atol
            .magnitude
            .add(&rtol.magnitude.multiply(&reference.magnitude));
        let mut comparison = Self {
            reference,
            threshold,
            known_pass_passed: false,
            planted_fail_rejected: false,
        };
        comparison.known_pass_passed = comparison.matches(&known_pass);
        comparison.planted_fail_rejected = !comparison.matches(&planted_fail);
        Ok(comparison)
    }

    pub(super) fn matches(&self, value: &Decimal) -> bool {
        self.reference
            .absolute_difference(value)
            .compare(&self.threshold)
            != Ordering::Greater
    }
}

pub(super) fn parse_decimal(text: &str, field: &str) -> Result<Decimal> {
    Decimal::parse(text).ok_or_else(|| bad(format!(
        "{field} must be a finite real decimal with at most {MAX_NUMBER_LENGTH} characters and exponent magnitude at most {MAX_DECIMAL_EXPONENT}"
    )))
}

pub(super) fn sample_level(sample: &Value, axis: Axis) -> Option<Magnitude> {
    let level = &sample["level"];
    if axis == Axis::Precision {
        let digits = level.as_u64()?;
        return (1..=256)
            .contains(&digits)
            .then(|| Decimal::parse(&digits.to_string()).unwrap().magnitude);
    }
    let level = Decimal::parse(level.as_str()?)?;
    let maximum = Decimal::parse("1e9").unwrap();
    (!level.negative
        && !level.magnitude.digits.is_empty()
        && level.magnitude.compare(&maximum.magnitude) != Ordering::Greater)
        .then_some(level.magnitude)
}

pub(super) struct Decimal {
    negative: bool,
    magnitude: Magnitude,
}

pub(super) struct Magnitude {
    digits: Vec<u8>,
    exponent: i32,
}

impl Decimal {
    pub(super) fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_NUMBER_LENGTH {
            return None;
        }
        let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
        let (significand, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((significand, exponent)) => (significand, exponent.parse::<i32>().ok()?),
            None => (unsigned, 0),
        };
        if !(-MAX_DECIMAL_EXPONENT..=MAX_DECIMAL_EXPONENT).contains(&exponent) {
            return None;
        }
        let (whole, fractional) = significand.split_once('.').unwrap_or((significand, ""));
        if (whole.is_empty() && fractional.is_empty())
            || !whole
                .bytes()
                .chain(fractional.bytes())
                .all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let digits = whole
            .bytes()
            .chain(fractional.bytes())
            .rev()
            .map(|byte| byte - b'0')
            .collect();
        let magnitude = Magnitude::new(digits, exponent - fractional.len() as i32);
        Some(Self {
            negative: text.starts_with('-') && !magnitude.digits.is_empty(),
            magnitude,
        })
    }

    pub(super) fn negative_flag(&self) -> bool {
        self.negative
    }

    pub(super) fn magnitude(&self) -> &Magnitude {
        &self.magnitude
    }

    pub(super) fn absolute_difference(&self, other: &Self) -> Magnitude {
        if self.negative != other.negative {
            self.magnitude.add(&other.magnitude)
        } else if self.magnitude.compare(&other.magnitude) == Ordering::Less {
            other.magnitude.subtract(&self.magnitude)
        } else {
            self.magnitude.subtract(&other.magnitude)
        }
    }
}

impl Magnitude {
    fn new(mut digits: Vec<u8>, exponent: i32) -> Self {
        while digits.last() == Some(&0) {
            digits.pop();
        }
        Self {
            exponent: if digits.is_empty() { 0 } else { exponent },
            digits,
        }
    }

    fn high(&self) -> i32 {
        self.exponent + self.digits.len() as i32
    }

    fn digit(&self, position: i32) -> u8 {
        usize::try_from(position - self.exponent)
            .ok()
            .and_then(|index| self.digits.get(index))
            .copied()
            .unwrap_or(0)
    }

    pub(super) fn compare(&self, other: &Self) -> Ordering {
        let low = self.exponent.min(other.exponent);
        let high = self.high().max(other.high());
        (low..high)
            .rev()
            .map(|position| self.digit(position))
            .cmp((low..high).rev().map(|position| other.digit(position)))
    }

    pub(super) fn add(&self, other: &Self) -> Self {
        let low = self.exponent.min(other.exponent);
        let mut output = Vec::new();
        let mut carry = 0;
        for position in low..self.high().max(other.high()) {
            let sum = self.digit(position) + other.digit(position) + carry;
            output.push(sum % 10);
            carry = sum / 10;
        }
        output.push(carry);
        Self::new(output, low)
    }

    fn subtract(&self, other: &Self) -> Self {
        debug_assert_ne!(self.compare(other), Ordering::Less);
        let low = self.exponent.min(other.exponent);
        let mut output = Vec::new();
        let mut borrow = 0;
        for position in low..self.high().max(other.high()) {
            let difference = self.digit(position) as i16 - other.digit(position) as i16 - borrow;
            output.push(difference.rem_euclid(10) as u8);
            borrow = i16::from(difference < 0);
        }
        Self::new(output, low)
    }

    pub(super) fn multiply(&self, other: &Self) -> Self {
        if self.digits.is_empty() || other.digits.is_empty() {
            return Self::new(Vec::new(), 0);
        }
        let mut buckets = vec![0_u32; self.digits.len() + other.digits.len()];
        for (i, a) in self.digits.iter().enumerate() {
            for (j, b) in other.digits.iter().enumerate() {
                buckets[i + j] += u32::from(*a) * u32::from(*b);
            }
        }
        let mut carry = 0;
        let mut output = Vec::with_capacity(buckets.len());
        for bucket in buckets {
            let value = bucket + carry;
            output.push((value % 10) as u8);
            carry = value / 10;
        }
        Self::new(output, self.exponent + other.exponent)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Axis, PrivateValues, Protocol, StoredPlan};
    use super::*;

    fn protocol(atol: &str, rtol: &str) -> Protocol {
        Protocol {
            session_id: "s-example".into(),
            claim: "Refinement estimate".into(),
            candidate_method: "Grid integration".into(),
            reference_method: "Closed-form primitive".into(),
            axis: Axis::Resolution,
            atol: atol.into(),
            rtol: rtol.into(),
        }
    }

    #[test]
    fn relative_tolerance_uses_exact_signed_decimal_arithmetic() {
        let plan = StoredPlan {
            id: "plan-example".into(),
            project_id: "p-example".into(),
            protocol: protocol("0.25", "0.1"),
            values: PrivateValues {
                salt: String::new(),
                reference: "-2e1".into(),
                known_pass: "-17.75".into(),
                planted_fail: "-17.74999999999999999999999".into(),
            },
        };
        let comparator = Comparator::new(&plan).unwrap();
        assert!(comparator.known_pass_passed && comparator.planted_fail_rejected);
        assert!(comparator.matches(&Decimal::parse("-22.25").unwrap()));
        assert!(!comparator.matches(&Decimal::parse("20").unwrap()));
        assert!(!comparator.matches(&Decimal::parse("-22.25000000000000000001").unwrap()));
    }
}
