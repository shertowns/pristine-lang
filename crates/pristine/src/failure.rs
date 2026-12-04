use super::{numeric, Type, Value};

pub(super) const FAILED: &str = "R0004";

#[derive(Debug, Copy, Clone)]
pub(super) enum Primitive {
    Refine(super::Bounds),
    DivFloor,
    Mod,
    Floor,
    Round,
    Trunc,
}

impl Primitive {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "div_floor" => Self::DivFloor,
            "mod" => Self::Mod,
            "floor" => Self::Floor,
            "round" => Self::Round,
            "trunc" => Self::Trunc,
            _ => return None,
        })
    }

    pub fn signature(self) -> (Type, usize) {
        match self {
            Self::DivFloor | Self::Mod => (Type::Int, 2),
            _ => (Type::Number, 1),
        }
    }

    pub fn luau(self) -> &'static str {
        match self {
            Self::Refine(_) => "refine",
            Self::DivFloor => "div_floor",
            Self::Mod => "modulo",
            Self::Floor => "floor",
            Self::Round => "round",
            Self::Trunc => "trunc",
        }
    }

    pub fn result(self) -> Type {
        match self {
            Self::Refine(bounds) => Type::Refined(bounds),
            _ => Type::Int,
        }
    }

    pub fn apply(self, args: &[Value]) -> Option<Value> {
        if let (Self::Refine(bounds), [Value::Number(x)]) = (self, args) {
            return bounds.contains(*x).then_some(Value::Number(*x));
        }
        match (self, args) {
            (Self::DivFloor, [Value::Int(a), Value::Int(b)]) => numeric::div_floor(*a, *b),
            (Self::Mod, [Value::Int(a), Value::Int(b)]) => numeric::modulo(*a, *b),
            (Self::Floor, [Value::Number(x)]) => numeric::floor(*x),
            (Self::Round, [Value::Number(x)]) => numeric::round(*x),
            (Self::Trunc, [Value::Number(x)]) => numeric::trunc(*x),
            _ => unreachable!("checked primitive signature"),
        }
        .map(Value::Int)
    }
}
