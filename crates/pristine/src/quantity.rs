//! Binary64 intervals use inclusive representable endpoints. A dimension's
//! coordinates are exponents of studs, seconds, radians, pixels, and scale.
use super::{error, Result, Span, Type};

pub const UNITS: [&str; 5] = ["studs", "s", "rad", "px", "scale"];
pub type Dimension = [i8; 5];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    lower: u64,
    upper: u64,
}

impl std::fmt::Debug for Bounds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}..={}", self.lower(), self.upper())
    }
}

impl Bounds {
    pub(crate) fn new(lower: f64, upper: f64, span: Span) -> Result<Self> {
        if !lower.is_finite() || !upper.is_finite() || lower > upper {
            return Err(error(
                "E0101",
                span,
                "empty or non-finite refinement interval",
            ));
        }
        let bits = |x: f64| if x == 0.0 { 0 } else { x.to_bits() };
        Ok(Self {
            lower: bits(lower),
            upper: bits(upper),
        })
    }

    pub fn lower(self) -> f64 {
        f64::from_bits(self.lower)
    }
    pub fn upper(self) -> f64 {
        f64::from_bits(self.upper)
    }
    pub fn contains(self, value: f64) -> bool {
        self.lower() <= value && value <= self.upper()
    }
}

impl Type {
    pub(crate) fn unrefined(self) -> Self {
        match self {
            Self::Refined(_) => Self::Number,
            other => other,
        }
    }

    pub(crate) fn dimension(self) -> Option<Dimension> {
        match self {
            Self::Number | Self::Refined(_) => Some([0; 5]),
            Self::Measured(dimension) => Some(dimension),
            _ => None,
        }
    }

    pub(crate) fn from_dimension(dimension: Dimension) -> Self {
        if dimension == [0; 5] {
            Self::Number
        } else {
            Self::Measured(dimension)
        }
    }
}

pub(crate) fn combine(
    mut left: Dimension,
    right: Dimension,
    divide: bool,
    span: Span,
) -> Result<Dimension> {
    for (a, b) in left.iter_mut().zip(right) {
        *a = if divide {
            a.checked_sub(b)
        } else {
            a.checked_add(b)
        }
        .ok_or_else(|| error("E0201", span, "unit exponent outside supported range"))?;
    }
    Ok(left)
}
