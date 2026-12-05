use super::{numeric, Type, Value};

pub(super) const FAILED: &str = "R0004";

#[derive(Debug, Copy, Clone)]
pub(super) enum Primitive {
    Refine(super::Bounds),
    CheckedMul,
    Pow,
    Log10,
    Ln,
    Exp,
    Sqrt,
    Asin,
    Acos,
    Tan,
    Deg,
    Lerp,
    ParseNumber,
    FormatFixed,
    NumberText,
    DivFloor,
    Mod,
    Floor,
    Round,
    Trunc,
}

impl Primitive {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "checked_mul" => Self::CheckedMul,
            "pow" => Self::Pow,
            "log10" => Self::Log10,
            "ln" => Self::Ln,
            "exp" => Self::Exp,
            "sqrt" => Self::Sqrt,
            "asin" => Self::Asin,
            "acos" => Self::Acos,
            "tan" => Self::Tan,
            "deg" => Self::Deg,
            "lerp" => Self::Lerp,
            "parse_number" => Self::ParseNumber,
            "format_fixed" => Self::FormatFixed,
            "number_text" => Self::NumberText,
            "div_floor" => Self::DivFloor,
            "mod" => Self::Mod,
            "floor" => Self::Floor,
            "round" => Self::Round,
            "trunc" => Self::Trunc,
            _ => return None,
        })
    }

    pub fn params(self) -> &'static [Type] {
        match self {
            Self::DivFloor | Self::Mod => &[Type::Int, Type::Int],
            Self::CheckedMul | Self::Pow => &[Type::Number, Type::Number],
            Self::Lerp => &[Type::Number, Type::Number, Type::Number],
            Self::FormatFixed => &[Type::Number, Type::Int],
            Self::ParseNumber => &[Type::String],
            _ => &[Type::Number],
        }
    }

    pub fn luau(self) -> &'static str {
        match self {
            Self::Refine(_) => "refine",
            Self::CheckedMul => "number_mul",
            Self::Pow => "pow",
            Self::Log10 => "log10",
            Self::Ln => "ln",
            Self::Exp => "exp",
            Self::Sqrt => "sqrt",
            Self::Asin => "asin",
            Self::Acos => "acos",
            Self::Tan => "tan",
            Self::Deg => "deg",
            Self::Lerp => "lerp",
            Self::ParseNumber => "parse_number",
            Self::FormatFixed => "format_fixed",
            Self::NumberText => "number_text",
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
            Self::CheckedMul
            | Self::Pow
            | Self::Log10
            | Self::Ln
            | Self::Exp
            | Self::Sqrt
            | Self::Asin
            | Self::Acos
            | Self::Tan
            | Self::Deg
            | Self::Lerp
            | Self::ParseNumber => Type::Number,
            Self::FormatFixed | Self::NumberText => Type::String,
            _ => Type::Int,
        }
    }

    pub fn apply(self, args: &[Value]) -> Option<Value> {
        match (self, args) {
            (Self::Refine(bounds), [Value::Number(x)]) => {
                bounds.contains(*x).then_some(Value::Number(*x))
            }
            (Self::CheckedMul, [Value::Number(x), Value::Number(y)]) => {
                numeric::number_mul(*x, *y).map(Value::Number)
            }
            (Self::Pow, [Value::Number(x), Value::Number(y)]) => {
                numeric::finite(x.powf(*y)).map(Value::Number)
            }
            (Self::Log10, [Value::Number(x)]) => numeric::finite(x.log10()).map(Value::Number),
            (Self::Ln, [Value::Number(x)]) => numeric::finite(x.ln()).map(Value::Number),
            (Self::Exp, [Value::Number(x)]) => numeric::finite(x.exp()).map(Value::Number),
            (Self::Sqrt, [Value::Number(x)]) => numeric::finite(x.sqrt()).map(Value::Number),
            (Self::Asin, [Value::Number(x)]) => numeric::finite(x.asin()).map(Value::Number),
            (Self::Acos, [Value::Number(x)]) => numeric::finite(x.acos()).map(Value::Number),
            (Self::Tan, [Value::Number(x)]) => numeric::finite(x.tan()).map(Value::Number),
            (Self::Deg, [Value::Number(x)]) => numeric::finite(x.to_degrees()).map(Value::Number),
            (Self::Lerp, [Value::Number(a), Value::Number(b), Value::Number(t)]) => {
                numeric::finite(*a + (*b - *a) * *t).map(Value::Number)
            }
            (Self::ParseNumber, [Value::String(text)]) => text
                .parse::<f64>()
                .ok()
                .and_then(numeric::finite)
                .map(Value::Number),
            (Self::FormatFixed, [Value::Number(x), Value::Int(digits)]) => (0..=17)
                .contains(digits)
                .then(|| Value::String(format!("{:.*}", *digits as usize, x))),
            (Self::NumberText, [Value::Number(x)]) => Some(Value::String(format!("{x:.16e}"))),
            (Self::DivFloor, [Value::Int(a), Value::Int(b)]) => {
                numeric::div_floor(*a, *b).map(Value::Int)
            }
            (Self::Mod, [Value::Int(a), Value::Int(b)]) => numeric::modulo(*a, *b).map(Value::Int),
            (Self::Floor, [Value::Number(x)]) => numeric::floor(*x).map(Value::Int),
            (Self::Round, [Value::Number(x)]) => numeric::round(*x).map(Value::Int),
            (Self::Trunc, [Value::Number(x)]) => numeric::trunc(*x).map(Value::Int),
            _ => unreachable!("checked primitive signature"),
        }
    }
}
