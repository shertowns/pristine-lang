//! Binary64 refinement intervals using inclusive representable endpoints.
use super::{error, Result, Span, Type};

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

    pub(crate) fn is_number(self) -> bool {
        matches!(self, Self::Number | Self::Refined(_))
    }
}
