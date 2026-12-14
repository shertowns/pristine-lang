use super::*;

impl Checker {
    pub(super) fn operand_anchor(&self, a: &Expr, b: &Expr, locals: &Locals) -> Option<Type> {
        if literal_number(a).is_some() && literal_number(b).is_none() {
            self.anchor(b, locals).or_else(|| self.anchor(a, locals))
        } else {
            self.anchor(a, locals).or_else(|| self.anchor(b, locals))
        }
    }

    pub(super) fn word_operand(
        &mut self,
        e: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
    ) -> Result<Type> {
        let ty = self.expr(
            e,
            locals,
            hint.filter(|t| matches!(t, Type::I32 | Type::U32)),
        )?;
        match ty {
            Type::I32 | Type::U32 => Ok(ty),
            _ => Err(error("E0201", e.span, "expected i32 or u32 operand")),
        }
    }

    pub(super) fn binary(
        &mut self,
        op: Op,
        a: &mut Expr,
        b: &mut Expr,
        locals: &Locals,
        hint: Option<Type>,
        _span: Span,
    ) -> Result<Type> {
        if let Op::Word(op) = op {
            let shift = matches!(op, WordOp::Shl | WordOp::Shr);
            let word_hint = if shift {
                hint
            } else {
                self.operand_anchor(a, b, locals).or(hint)
            };
            let word = self.word_operand(a, locals, word_hint)?;
            let expected = if shift { Type::Int } else { word };
            matches_type(self.expr(b, locals, Some(expected))?, expected, b.span)?;
            return Ok(word);
        }
        let arithmetic = matches!(op, Op::Add | Op::Sub | Op::Mul);
        let anchor = self.operand_anchor(a, b, locals);
        let base_hint = |t: Type| t.unrefined();
        let operand_hint = anchor
            .or(if arithmetic { hint } else { None })
            .map(base_hint);
        let left = self.expr(a, locals, operand_hint)?;
        let right_scope;
        let right_locals = if matches!(op, Op::And | Op::Or) {
            right_scope = locals.guarded(a, matches!(op, Op::And));
            &right_scope
        } else {
            locals
        };
        let right = self.expr(b, right_locals, Some(base_hint(left)))?;
        let left = left.unrefined();
        let right = right.unrefined();
        let quotient = matches!(op, Op::Div);
        matches_type(right, left, b.span)?;
        let result = match op {
            Op::And | Op::Or => {
                matches_type(left, Type::Bool, a.span)?;
                Type::Bool
            }
            Op::Eq | Op::Ne => Type::Bool,
            Op::Lt | Op::Le | Op::Gt | Op::Ge if left == Type::Bytes => Type::Bool,
            _ if !left.is_number() && !matches!(left, Type::Int | Type::I32 | Type::U32) => {
                return Err(
                    error("E0201", a.span, "expected numeric operand").with_facts(
                        DiagnosticFacts::TypeMismatch {
                            expected: "numeric".into(),
                            actual: self.source_type(left),
                        },
                    ),
                )
            }
            Op::Div if left == Type::Int || left == Type::Number => Type::Number,
            Op::Div => return Err(error("E0201", a.span, "division requires int or number")),
            Op::Add | Op::Sub | Op::Mul => left,
            _ => Type::Bool,
        };
        if quotient && !locals.known_nonzero(b) {
            return Err(error(
                "E0207",
                b.span,
                "divisor requires a nonzero literal or a dominating comparison with zero",
            ));
        }
        Ok(result)
    }
}
