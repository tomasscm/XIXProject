//! Money as an exact integer count of mills (1/1000 of a dollar, a real US
//! unit of account in the 19th century).
//!
//! Behaviour is computed in `f64`, but every amount is rounded to whole mills
//! before it touches the ledger. Integer sums are exact, so the accounting
//! identities hold to the last mill instead of "nearly".

use std::fmt;
use std::iter::Sum;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Money(i64);

impl Money {
    pub const ZERO: Money = Money(0);
    pub const MILLS_PER_DOLLAR: i64 = 1000;

    pub const fn from_mills(mills: i64) -> Self {
        Money(mills)
    }

    /// Rounds to the nearest mill (halves away from zero).
    pub fn from_dollars(dollars: f64) -> Self {
        Money((dollars * Self::MILLS_PER_DOLLAR as f64).round() as i64)
    }

    pub const fn mills(self) -> i64 {
        self.0
    }

    pub fn dollars(self) -> f64 {
        self.0 as f64 / Self::MILLS_PER_DOLLAR as f64
    }

    pub fn is_negative(self) -> bool {
        self.0 < 0
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// `self × factor`, rounded to the nearest mill.
    pub fn scale(self, factor: f64) -> Self {
        Money((self.0 as f64 * factor).round() as i64)
    }
}

// Operator overloading: implementing these std traits lets us write
// `a + b`, `a - b`, `-a`, `total += x` and `iter.sum()` with `Money`.
impl Add for Money {
    type Output = Money;
    fn add(self, rhs: Money) -> Money {
        Money(self.0 + rhs.0)
    }
}
impl Sub for Money {
    type Output = Money;
    fn sub(self, rhs: Money) -> Money {
        Money(self.0 - rhs.0)
    }
}
impl Neg for Money {
    type Output = Money;
    fn neg(self) -> Money {
        Money(-self.0)
    }
}
impl AddAssign for Money {
    fn add_assign(&mut self, rhs: Money) {
        self.0 += rhs.0;
    }
}
impl SubAssign for Money {
    fn sub_assign(&mut self, rhs: Money) {
        self.0 -= rhs.0;
    }
}
impl Sum for Money {
    fn sum<I: Iterator<Item = Money>>(iter: I) -> Money {
        Money(iter.map(|m| m.0).sum())
    }
}

impl fmt::Display for Money {
    /// `$1,234.56` (cents shown; mills kept internally).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let cents = (self.0.unsigned_abs() + 5) / 10;
        let (whole, frac) = (cents / 100, cents % 100);
        write!(f, "{sign}${}.{frac:02}", group_thousands(whole))
    }
}

fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_and_arithmetic() {
        assert_eq!(Money::from_dollars(1.2345).mills(), 1235);
        assert_eq!(Money::from_dollars(-0.0005).mills(), -1);
        let a = Money::from_dollars(2.5);
        let b = Money::from_dollars(0.75);
        assert_eq!((a + b).dollars(), 3.25);
        assert_eq!((a - b).dollars(), 1.75);
        assert_eq!(a.scale(0.1), Money::from_mills(250));
        let total: Money = [a, b, -b].into_iter().sum();
        assert_eq!(total, a);
    }

    #[test]
    fn display() {
        assert_eq!(
            Money::from_dollars(1234567.891).to_string(),
            "$1,234,567.89"
        );
        assert_eq!(Money::from_dollars(-0.5).to_string(), "-$0.50");
        assert_eq!(Money::ZERO.to_string(), "$0.00");
    }
}
