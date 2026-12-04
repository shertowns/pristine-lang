use super::*;
use std::collections::HashSet;
use std::fmt::Write;

#[derive(Clone)]
pub(super) struct Constant {
    pub name: Name,
    pub public: bool,
    pub ty: Type,
    pub value: Expr,
}

impl Constant {
    pub fn validate_literal(expr: &Expr) -> Result<()> {
        match &expr.kind {
            ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Number(_) | ExprKind::Int(_) => {
                Ok(())
            }
            ExprKind::Neg(inner)
                if matches!(inner.kind, ExprKind::Number(_) | ExprKind::Int(_)) =>
            {
                Ok(())
            }
            ExprKind::Construct(_, None, fields, None) => {
                for (_, value) in fields {
                    Self::validate_literal(value)?;
                }
                Ok(())
            }
            _ => Err(error(
                "E0201",
                expr.span,
                "expected a scalar literal or a complete record literal in const",
            )),
        }
    }

    /// Check the final typed tree and collect the record shapes exposed by its value.
    pub fn collect_types(expr: &Expr, records: &mut HashSet<usize>) -> Result<()> {
        match (expr.ty, &expr.kind) {
            (Some(Type::Nominal(id)), ExprKind::Construct(_, None, fields, None)) => {
                records.insert(id);
                for (_, value) in fields {
                    Self::collect_types(value, records)?;
                }
                Ok(())
            }
            (
                Some(Type::Int | Type::I32 | Type::U32 | Type::Number | Type::String | Type::Bool),
                _,
            ) => Ok(()),
            _ => Err(error("E0201", expr.span, "unsupported constant type")),
        }
    }

    pub fn emit_export(&self, out: &mut String) {
        fn literal(expr: &Expr) -> String {
            match &expr.kind {
                ExprKind::String(s) => strings::luau_literal(s),
                ExprKind::Number(n) => format!("{n:e}"),
                ExprKind::Int(n) => n.to_string(),
                ExprKind::Bool(b) => b.to_string(),
                ExprKind::Neg(v) => format!("(-{})", literal(v)),
                ExprKind::Construct(_, None, fields, None) => {
                    let fields = fields
                        .iter()
                        .map(|(field, value)| {
                            format!(
                                "[{}] = {}",
                                strings::luau_literal(&field.as_ref().unwrap().text),
                                literal(value)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("table.freeze({{{fields}}})")
                }
                _ => unreachable!("checked constant literal"),
            }
        }
        writeln!(
            out,
            "    [{}] = {},",
            strings::luau_literal(&self.name.text),
            literal(&self.value)
        )
        .unwrap();
    }
}
