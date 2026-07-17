//! Exact integer minor-unit money primitives for P-01..P-21 and C-01..C-10.
//!
//! This pure kernel crate performs no I/O and has no access to clocks, randomness, or the
//! environment. Amounts are signed integers in a currency's minor unit. Arithmetic and rounding
//! report overflow instead of wrapping, saturating, or approximating.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(clippy::float_arithmetic)]

use core::cmp::Ordering;
use core::fmt;
use core::str::FromStr;

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A validated ISO-style three-letter uppercase currency code.
///
/// The type deliberately validates only the stable wire shape. A policy package decides which
/// codes it supports and what each code's minor-unit exponent means.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct CurrencyCode(String);

impl CurrencyCode {
    /// Validates and constructs a currency code.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::InvalidCurrency`] unless `value` contains exactly three uppercase
    /// ASCII letters.
    pub fn new(value: impl Into<String>) -> Result<Self, MoneyError> {
        let value = value.into();
        if value.len() == 3 && value.bytes().all(|byte| byte.is_ascii_uppercase()) {
            Ok(Self(value))
        } else {
            Err(MoneyError::InvalidCurrency { value })
        }
    }

    /// Returns the validated three-letter code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for CurrencyCode {
    type Err = MoneyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

/// A signed amount in the smallest unit declared for a currency.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Money {
    amount_minor: i64,
    currency: CurrencyCode,
}

impl Money {
    /// Constructs an amount from integer minor units and a validated currency.
    #[must_use]
    pub const fn new(amount_minor: i64, currency: CurrencyCode) -> Self {
        Self {
            amount_minor,
            currency,
        }
    }

    /// Returns the signed integer minor-unit amount.
    #[must_use]
    pub const fn amount_minor(&self) -> i64 {
        self.amount_minor
    }

    /// Returns the amount's currency.
    #[must_use]
    pub const fn currency(&self) -> &CurrencyCode {
        &self.currency
    }

    /// Compares two amounts of the same currency.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::CurrencyMismatch`] when the currencies differ.
    pub fn checked_cmp(&self, other: &Self) -> Result<Ordering, MoneyError> {
        self.ensure_same_currency(other)?;
        Ok(self.amount_minor.cmp(&other.amount_minor))
    }

    /// Adds two amounts of the same currency.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::CurrencyMismatch`] for different currencies and
    /// [`MoneyError::Overflow`] when the exact sum is outside the `i64` minor-unit range.
    pub fn checked_add(&self, other: &Self) -> Result<Self, MoneyError> {
        self.ensure_same_currency(other)?;
        self.amount_minor
            .checked_add(other.amount_minor)
            .map(|amount| Self::new(amount, self.currency.clone()))
            .ok_or(MoneyError::Overflow {
                operation: ArithmeticOperation::Add,
            })
    }

    /// Subtracts an amount of the same currency.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::CurrencyMismatch`] for different currencies and
    /// [`MoneyError::Overflow`] when the exact difference is outside the `i64` minor-unit range.
    pub fn checked_sub(&self, other: &Self) -> Result<Self, MoneyError> {
        self.ensure_same_currency(other)?;
        self.amount_minor
            .checked_sub(other.amount_minor)
            .map(|amount| Self::new(amount, self.currency.clone()))
            .ok_or(MoneyError::Overflow {
                operation: ArithmeticOperation::Subtract,
            })
    }

    /// Multiplies an amount by an integer quantity.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::Overflow`] when the exact product is outside the `i64` minor-unit
    /// range.
    pub fn checked_mul(&self, multiplier: i64) -> Result<Self, MoneyError> {
        self.amount_minor
            .checked_mul(multiplier)
            .map(|amount| Self::new(amount, self.currency.clone()))
            .ok_or(MoneyError::Overflow {
                operation: ArithmeticOperation::Multiply,
            })
    }

    /// Negates an amount.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::Overflow`] when negating `i64::MIN`.
    pub fn checked_neg(&self) -> Result<Self, MoneyError> {
        self.amount_minor
            .checked_neg()
            .map(|amount| Self::new(amount, self.currency.clone()))
            .ok_or(MoneyError::Overflow {
                operation: ArithmeticOperation::Negate,
            })
    }

    /// Returns the absolute value of an amount.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::Overflow`] for `i64::MIN`.
    pub fn checked_abs(&self) -> Result<Self, MoneyError> {
        self.amount_minor
            .checked_abs()
            .map(|amount| Self::new(amount, self.currency.clone()))
            .ok_or(MoneyError::Overflow {
                operation: ArithmeticOperation::AbsoluteValue,
            })
    }

    fn ensure_same_currency(&self, other: &Self) -> Result<(), MoneyError> {
        if self.currency == other.currency {
            Ok(())
        } else {
            Err(MoneyError::CurrencyMismatch {
                left: self.currency.clone(),
                right: other.currency.clone(),
            })
        }
    }
}

/// Identifies a checked arithmetic operation in a stable, machine-readable error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArithmeticOperation {
    /// Addition.
    Add,
    /// Subtraction.
    Subtract,
    /// Multiplication by an integer.
    Multiply,
    /// Unary negation.
    Negate,
    /// Absolute value.
    AbsoluteValue,
    /// Rounding to an increment.
    Round,
}

impl fmt::Display for ArithmeticOperation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Add => "addition",
            Self::Subtract => "subtraction",
            Self::Multiply => "multiplication",
            Self::Negate => "negation",
            Self::AbsoluteValue => "absolute value",
            Self::Round => "rounding",
        };
        formatter.write_str(name)
    }
}

/// A typed failure from exact money construction, arithmetic, or rounding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MoneyError {
    /// A currency code was not exactly three uppercase ASCII letters.
    InvalidCurrency {
        /// The rejected input.
        value: String,
    },
    /// An operation combined amounts in different currencies.
    CurrencyMismatch {
        /// Currency of the left operand.
        left: CurrencyCode,
        /// Currency of the right operand.
        right: CurrencyCode,
    },
    /// A rounding increment was zero.
    ZeroRoundingIncrement,
    /// An exact result could not be represented as signed 64-bit minor units.
    Overflow {
        /// The operation which overflowed.
        operation: ArithmeticOperation,
    },
}

impl fmt::Display for MoneyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCurrency { value } => write!(
                formatter,
                "invalid currency code {value:?}: expected three uppercase ASCII letters"
            ),
            Self::CurrencyMismatch { left, right } => {
                write!(formatter, "currency mismatch: {left} and {right}")
            }
            Self::ZeroRoundingIncrement => {
                formatter.write_str("rounding increment must be positive")
            }
            Self::Overflow { operation } => write!(formatter, "money {operation} overflow"),
        }
    }
}

impl std::error::Error for MoneyError {}

/// A positive increment, in currency minor units, to which an amount can be rounded.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RoundingIncrement(u64);

impl RoundingIncrement {
    /// Constructs a positive rounding increment.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::ZeroRoundingIncrement`] when `minor_units` is zero.
    pub const fn new(minor_units: u64) -> Result<Self, MoneyError> {
        if minor_units == 0 {
            Err(MoneyError::ZeroRoundingIncrement)
        } else {
            Ok(Self(minor_units))
        }
    }

    /// Returns the positive increment in minor units.
    #[must_use]
    pub const fn minor_units(self) -> u64 {
        self.0
    }
}

/// The direction used when an amount lies between two rounding increments.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RoundingMode {
    /// Always choose the lower mathematical value.
    Floor,
    /// Always choose the higher mathematical value.
    Ceiling,
    /// Choose the value nearest zero.
    TowardZero,
    /// Choose the value furthest from zero.
    AwayFromZero,
    /// Choose the nearest value; an exact tie goes toward zero.
    HalfTowardZero,
    /// Choose the nearest value; an exact tie goes away from zero.
    HalfAwayFromZero,
    /// Choose the nearest value; an exact tie chooses the even increment multiple.
    HalfEven,
}

/// A rounding mode paired with its positive minor-unit increment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoundingRule {
    increment: RoundingIncrement,
    mode: RoundingMode,
}

impl RoundingRule {
    /// Constructs a rounding rule.
    #[must_use]
    pub const fn new(increment: RoundingIncrement, mode: RoundingMode) -> Self {
        Self { increment, mode }
    }

    /// Returns the rule's minor-unit increment.
    #[must_use]
    pub const fn increment(self) -> RoundingIncrement {
        self.increment
    }

    /// Returns the rule's rounding mode.
    #[must_use]
    pub const fn mode(self) -> RoundingMode {
        self.mode
    }

    /// Rounds an amount without changing its currency.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::Overflow`] if the exact rounded multiple is outside the signed
    /// 64-bit minor-unit range.
    pub fn round(&self, money: &Money) -> Result<Money, MoneyError> {
        round_minor(money.amount_minor, self.increment, self.mode)
            .map(|amount| Money::new(amount, money.currency.clone()))
    }
}

/// Selects one of a currency's declared rounding rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoundingContext {
    /// Cash settlement rounding.
    Cash,
    /// Loyalty, benefit, or other integer-points rounding.
    Points,
}

/// Explicit cash and points rounding rules for one currency.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurrencyRounding {
    currency: CurrencyCode,
    cash: RoundingRule,
    points: RoundingRule,
}

impl CurrencyRounding {
    /// Constructs explicit cash and points rounding rules for a currency.
    #[must_use]
    pub const fn new(currency: CurrencyCode, cash: RoundingRule, points: RoundingRule) -> Self {
        Self {
            currency,
            cash,
            points,
        }
    }

    /// Returns the currency governed by these rules.
    #[must_use]
    pub const fn currency(&self) -> &CurrencyCode {
        &self.currency
    }

    /// Returns the rule selected for a settlement context.
    #[must_use]
    pub const fn rule(&self, context: RoundingContext) -> RoundingRule {
        match context {
            RoundingContext::Cash => self.cash,
            RoundingContext::Points => self.points,
        }
    }

    /// Rounds an amount using the rule for `context`.
    ///
    /// # Errors
    ///
    /// Returns [`MoneyError::CurrencyMismatch`] when the amount has another currency, or
    /// [`MoneyError::Overflow`] when the rounded result is not representable.
    pub fn round(&self, money: &Money, context: RoundingContext) -> Result<Money, MoneyError> {
        if money.currency == self.currency {
            self.rule(context).round(money)
        } else {
            Err(MoneyError::CurrencyMismatch {
                left: self.currency.clone(),
                right: money.currency.clone(),
            })
        }
    }
}

fn round_minor(
    amount_minor: i64,
    increment: RoundingIncrement,
    mode: RoundingMode,
) -> Result<i64, MoneyError> {
    // These widened intermediates are exact for every i64 amount and u64 increment: their
    // greatest possible magnitude is less than 2^65, well inside the i128 range.
    let amount = i128::from(amount_minor);
    let step = i128::from(increment.minor_units());
    let lower_quotient = amount.div_euclid(step);
    let lower = lower_quotient * step;
    let remainder = amount.rem_euclid(step);

    if remainder == 0 {
        return Ok(amount_minor);
    }

    let upper = lower + step;
    let rounded = match mode {
        RoundingMode::Floor => lower,
        RoundingMode::Ceiling => upper,
        RoundingMode::TowardZero => {
            if amount.is_negative() {
                upper
            } else {
                lower
            }
        }
        RoundingMode::AwayFromZero => {
            if amount.is_negative() {
                lower
            } else {
                upper
            }
        }
        RoundingMode::HalfTowardZero => round_nearest(
            amount,
            lower,
            upper,
            lower_quotient,
            remainder,
            step,
            TieMode::TowardZero,
        ),
        RoundingMode::HalfAwayFromZero => round_nearest(
            amount,
            lower,
            upper,
            lower_quotient,
            remainder,
            step,
            TieMode::AwayFromZero,
        ),
        RoundingMode::HalfEven => round_nearest(
            amount,
            lower,
            upper,
            lower_quotient,
            remainder,
            step,
            TieMode::Even,
        ),
    };

    i64::try_from(rounded).map_err(|_| MoneyError::Overflow {
        operation: ArithmeticOperation::Round,
    })
}

#[derive(Clone, Copy)]
enum TieMode {
    TowardZero,
    AwayFromZero,
    Even,
}

fn round_nearest(
    amount: i128,
    lower: i128,
    upper: i128,
    lower_quotient: i128,
    remainder: i128,
    step: i128,
    tie_mode: TieMode,
) -> i128 {
    match (remainder * 2).cmp(&step) {
        Ordering::Less => lower,
        Ordering::Greater => upper,
        Ordering::Equal => match tie_mode {
            TieMode::TowardZero => {
                if amount.is_negative() {
                    upper
                } else {
                    lower
                }
            }
            TieMode::AwayFromZero => {
                if amount.is_negative() {
                    lower
                } else {
                    upper
                }
            }
            TieMode::Even => {
                if lower_quotient.rem_euclid(2) == 0 {
                    lower
                } else {
                    upper
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(value: &str) -> CurrencyCode {
        CurrencyCode::new(value).unwrap_or_else(|error| panic!("valid test currency: {error}"))
    }

    fn increment(value: u64) -> RoundingIncrement {
        RoundingIncrement::new(value)
            .unwrap_or_else(|error| panic!("positive test increment: {error}"))
    }

    fn money(amount: i64, currency: &str) -> Money {
        Money::new(amount, code(currency))
    }

    fn rounded(amount: i64, step: u64, mode: RoundingMode) -> Result<i64, MoneyError> {
        RoundingRule::new(increment(step), mode)
            .round(&money(amount, "EUR"))
            .map(|value| value.amount_minor())
    }

    #[test]
    fn currency_code_accepts_only_wire_canonical_form() {
        let eur = code("EUR");
        assert_eq!(eur.as_str(), "EUR");
        assert_eq!(eur.to_string(), "EUR");
        assert_eq!("EUR".parse::<CurrencyCode>(), Ok(eur));

        for invalid in ["", "EU", "EURO", "eur", "E1R", "\u{20ac}UR"] {
            assert!(matches!(
                CurrencyCode::new(invalid),
                Err(MoneyError::InvalidCurrency { .. })
            ));
        }
    }

    #[test]
    fn checked_arithmetic_preserves_currency() {
        let first = money(200, "EUR");
        let second = money(75, "EUR");

        assert_eq!(first.checked_add(&second), Ok(money(275, "EUR")));
        assert_eq!(first.checked_sub(&second), Ok(money(125, "EUR")));
        assert_eq!(first.checked_cmp(&second), Ok(Ordering::Greater));
        assert_eq!(second.checked_mul(3), Ok(money(225, "EUR")));
        assert_eq!(second.checked_neg(), Ok(money(-75, "EUR")));
        assert_eq!(money(-75, "EUR").checked_abs(), Ok(second));
    }

    #[test]
    fn currency_mixing_is_always_an_error() {
        let eur = money(1, "EUR");
        let usd = money(1, "USD");
        let expected = MoneyError::CurrencyMismatch {
            left: code("EUR"),
            right: code("USD"),
        };

        assert_eq!(eur.checked_add(&usd), Err(expected.clone()));
        assert_eq!(eur.checked_sub(&usd), Err(expected));
        assert!(matches!(
            eur.checked_cmp(&usd),
            Err(MoneyError::CurrencyMismatch { .. })
        ));
    }

    #[test]
    fn every_arithmetic_overflow_is_reported() {
        let max = money(i64::MAX, "EUR");
        let min = money(i64::MIN, "EUR");

        assert_eq!(
            max.checked_add(&money(1, "EUR")),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::Add
            })
        );
        assert_eq!(
            min.checked_sub(&money(1, "EUR")),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::Subtract
            })
        );
        assert_eq!(
            max.checked_mul(2),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::Multiply
            })
        );
        assert_eq!(
            min.checked_neg(),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::Negate
            })
        );
        assert_eq!(
            min.checked_abs(),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::AbsoluteValue
            })
        );
    }

    #[test]
    fn checked_sum_is_associative_when_the_exact_sum_is_representable() {
        for left in -24..=24 {
            for middle in -24..=24 {
                for right in -24..=24 {
                    let left = money(left, "EUR");
                    let middle = money(middle, "EUR");
                    let right = money(right, "EUR");
                    let grouped_left = left
                        .checked_add(&middle)
                        .and_then(|sum| sum.checked_add(&right));
                    let grouped_right = middle
                        .checked_add(&right)
                        .and_then(|sum| left.checked_add(&sum));
                    assert_eq!(grouped_left, grouped_right);
                }
            }
        }
    }

    #[test]
    fn directional_rounding_is_exact_for_both_signs() {
        let cases = [
            (RoundingMode::Floor, 12, 10),
            (RoundingMode::Floor, -12, -20),
            (RoundingMode::Ceiling, 12, 20),
            (RoundingMode::Ceiling, -12, -10),
            (RoundingMode::TowardZero, 12, 10),
            (RoundingMode::TowardZero, -12, -10),
            (RoundingMode::AwayFromZero, 12, 20),
            (RoundingMode::AwayFromZero, -12, -20),
        ];
        for (mode, amount, expected) in cases {
            assert_eq!(rounded(amount, 10, mode), Ok(expected));
        }
    }

    #[test]
    fn nearest_rounding_handles_below_above_and_every_tie_rule() {
        for mode in [
            RoundingMode::HalfTowardZero,
            RoundingMode::HalfAwayFromZero,
            RoundingMode::HalfEven,
        ] {
            assert_eq!(rounded(11, 10, mode), Ok(10));
            assert_eq!(rounded(19, 10, mode), Ok(20));
            assert_eq!(rounded(-11, 10, mode), Ok(-10));
            assert_eq!(rounded(-19, 10, mode), Ok(-20));
        }

        assert_eq!(rounded(15, 10, RoundingMode::HalfTowardZero), Ok(10));
        assert_eq!(rounded(-15, 10, RoundingMode::HalfTowardZero), Ok(-10));
        assert_eq!(rounded(15, 10, RoundingMode::HalfAwayFromZero), Ok(20));
        assert_eq!(rounded(-15, 10, RoundingMode::HalfAwayFromZero), Ok(-20));
        assert_eq!(rounded(15, 10, RoundingMode::HalfEven), Ok(20));
        assert_eq!(rounded(25, 10, RoundingMode::HalfEven), Ok(20));
        assert_eq!(rounded(-15, 10, RoundingMode::HalfEven), Ok(-20));
        assert_eq!(rounded(-25, 10, RoundingMode::HalfEven), Ok(-20));
    }

    #[test]
    fn exact_multiples_are_unchanged_for_every_mode() {
        for mode in [
            RoundingMode::Floor,
            RoundingMode::Ceiling,
            RoundingMode::TowardZero,
            RoundingMode::AwayFromZero,
            RoundingMode::HalfTowardZero,
            RoundingMode::HalfAwayFromZero,
            RoundingMode::HalfEven,
        ] {
            assert_eq!(rounded(-20, 10, mode), Ok(-20));
            assert_eq!(rounded(0, 10, mode), Ok(0));
            assert_eq!(rounded(20, 10, mode), Ok(20));
        }
    }

    #[test]
    fn rounding_is_idempotent_over_an_exhaustive_finite_domain() {
        for step in 1..=20 {
            for amount in -500..=500 {
                for mode in [
                    RoundingMode::Floor,
                    RoundingMode::Ceiling,
                    RoundingMode::TowardZero,
                    RoundingMode::AwayFromZero,
                    RoundingMode::HalfTowardZero,
                    RoundingMode::HalfAwayFromZero,
                    RoundingMode::HalfEven,
                ] {
                    let once = rounded(amount, step, mode)
                        .unwrap_or_else(|error| panic!("bounded rounding succeeds: {error}"));
                    assert_eq!(rounded(once, step, mode), Ok(once));
                }
            }
        }
    }

    #[test]
    fn rounding_reports_both_representable_boundary_overflows() {
        assert_eq!(
            rounded(i64::MAX, 2, RoundingMode::Ceiling),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::Round
            })
        );
        assert_eq!(
            rounded(i64::MIN, 3, RoundingMode::Floor),
            Err(MoneyError::Overflow {
                operation: ArithmeticOperation::Round
            })
        );
        assert_eq!(rounded(i64::MAX, 1, RoundingMode::Ceiling), Ok(i64::MAX));
        assert_eq!(rounded(i64::MIN, 1, RoundingMode::Floor), Ok(i64::MIN));
    }

    #[test]
    fn currency_rules_select_distinct_cash_and_points_increments() {
        let rules = CurrencyRounding::new(
            code("CHF"),
            RoundingRule::new(increment(5), RoundingMode::HalfEven),
            RoundingRule::new(increment(100), RoundingMode::Floor),
        );

        assert_eq!(rules.currency().as_str(), "CHF");
        assert_eq!(
            rules.rule(RoundingContext::Cash).increment().minor_units(),
            5
        );
        assert_eq!(
            rules.rule(RoundingContext::Cash).mode(),
            RoundingMode::HalfEven
        );
        assert_eq!(
            rules.round(&money(123, "CHF"), RoundingContext::Cash),
            Ok(money(125, "CHF"))
        );
        assert_eq!(
            rules.round(&money(123, "CHF"), RoundingContext::Points),
            Ok(money(100, "CHF"))
        );
        assert_eq!(
            rules.round(&money(123, "EUR"), RoundingContext::Cash),
            Err(MoneyError::CurrencyMismatch {
                left: code("CHF"),
                right: code("EUR")
            })
        );
    }

    #[test]
    fn zero_increment_and_errors_have_actionable_messages() {
        assert_eq!(
            RoundingIncrement::new(0),
            Err(MoneyError::ZeroRoundingIncrement)
        );
        assert_eq!(
            MoneyError::ZeroRoundingIncrement.to_string(),
            "rounding increment must be positive"
        );
        assert!(MoneyError::InvalidCurrency {
            value: "eur".into()
        }
        .to_string()
        .contains("uppercase ASCII"));
        assert_eq!(
            MoneyError::Overflow {
                operation: ArithmeticOperation::Add
            }
            .to_string(),
            "money addition overflow"
        );
    }
}
