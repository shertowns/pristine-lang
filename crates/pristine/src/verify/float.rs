//! Scalar binary64 terms. Inputs are bitvectors, so model extraction preserves
//! even the sign of a zero. Source comparisons use IEEE equality; SMT identity
//! is used only for bindings and model blocking.
use super::*;

pub(super) const SORT: &str = "(_ FloatingPoint 11 53)";

pub(super) fn literal(n: f64) -> String {
    format!("((_ to_fp 11 53) #x{:016x})", n.to_bits())
}

pub(super) fn in_bounds(term: &str, lo: f64, hi: f64) -> String {
    format!(
        "(and (fp.leq {} {term}) (fp.leq {term} {}))",
        literal(lo),
        literal(hi)
    )
}

fn finite(term: &str) -> String {
    format!("(and (not (fp.isNaN {term})) (not (fp.isInfinite {term})))")
}

pub(super) fn parameter(enc: &mut Encoding, bits: &str, ty: Type) -> String {
    let name = format!("f{bits}");
    writeln!(enc.script, "(declare-const {bits} (_ BitVec 64))\n(define-fun {name} () {SORT} ((_ to_fp 11 53) {bits}))\n(assert {})", finite(&name)).unwrap();
    if let Type::Refined(bounds) = ty {
        writeln!(
            enc.script,
            "(assert {})",
            in_bounds(&name, bounds.lower(), bounds.upper())
        )
        .unwrap();
    }
    if enc.interval_products {
        enc.intervals.insert(
            name.clone(),
            match ty {
                Type::Refined(b) => (b.lower(), b.upper()),
                _ => (-f64::MAX, f64::MAX),
            },
        );
    }
    name
}

fn refinement(
    enc: &mut Encoding,
    init: &Expr,
    env: &Locals,
    path: &str,
) -> Check<(String, String)> {
    let ExprKind::Primitive(failure::Primitive::Refine(bounds), args) = &init.kind else {
        return Err(unknown("expected a direct refinement constructor"));
    };
    let value = enc.expr(&args[0], env, path)?;
    let inside = enc.bind(
        Type::Bool,
        in_bounds(&value, bounds.lower(), bounds.upper()),
    )?;
    Ok((value, inside))
}

pub(super) fn expression(
    enc: &mut Encoding,
    e: &Expr,
    env: &Locals,
    path: &str,
) -> Check<Option<String>> {
    let ty = e.ty.unwrap();
    let term = match &e.kind {
        ExprKind::ConstructionBound(bounds, _, arg) => {
            let v = enc.expr(arg, env, path)?;
            enc.require(path, &in_bounds(&v, bounds.lower(), bounds.upper()));
            v
        }
        ExprKind::Number(n) => literal(*n),
        ExprKind::Int(n) if ty.is_number() => literal(*n as f64),
        ExprKind::Neg(x) if ty.is_number() => {
            let value = enc.expr(x, env, path)?;
            let neg = format!("(fp.neg {value})");
            if let Some(integer) = enc.exact_integers.get(&value) {
                enc.exact_integers
                    .insert(neg.clone(), format!("(- {integer})"));
            }
            neg
        }
        ExprKind::Default(init, fallback) => {
            let (value, inside) = refinement(enc, init, env, path)?;
            let outside = enc.guard(path, &format!("(not {inside})"))?;
            let other = enc.expr(fallback, env, &outside)?;
            enc.bind(ty, format!("(ite {inside} {value} {other})"))?
        }
        ExprKind::IfLet(binding, init, yes, no) => {
            let (value, inside) = refinement(enc, init, env, path)?;
            let yes_path = enc.guard(path, &inside)?;
            let no_path = enc.guard(path, &format!("(not {inside})"))?;
            let mut scope = env.clone();
            scope.insert(binding.text.clone(), value);
            let a = enc.block(yes, scope, &yes_path, Some(ty), false)?;
            let b = enc.block(no, env.clone(), &no_path, Some(ty), false)?;
            enc.bind(ty, format!("(ite {inside} {a} {b})"))?
        }
        ExprKind::NumericUnary(numeric::Unary::ToNumber, x) => {
            // Every legal Pristine int is exactly representable. Encode the
            // argument first so its original path and overflow checks survive.
            // Leave the cast inline so a comparison can avoid it altogether.
            let integer = enc.expr(x, env, path)?;
            let cast = format!("((_ to_fp 11 53) RNE (to_real {integer}))");
            enc.exact_integers.insert(cast.clone(), integer);
            cast
        }
        ExprKind::NumericUnary(numeric::Unary::Sin, x) => {
            let input = enc.expr(x, env, path)?;
            if enc.sin_terms.is_empty() {
                writeln!(enc.script, "(declare-fun sine ({SORT}) {SORT})").unwrap();
            }
            let value = enc.bind(Type::Number, format!("(sine {input})"))?;
            writeln!(enc.script, "(assert {})", in_bounds(&value, -1.0, 1.0)).unwrap();
            enc.sin_terms.push(value.clone());
            value
        }
        ExprKind::Bin(op, a, b) if a.ty.unwrap().is_number() || matches!(op, Op::Div) => {
            let operand = |enc: &mut Encoding, x: &Expr, p: &str| -> Check<String> {
                let term = enc.expr(x, env, p)?;
                Ok(if x.ty == Some(Type::Int) {
                    format!("((_ to_fp 11 53) RNE (to_real {term}))")
                } else {
                    term
                })
            };
            let x = operand(enc, a, path)?;
            let mid = enc.active_path(path)?;
            let y = operand(enc, b, &mid)?;
            // IEEE comparisons identify the two zeros. Restrict this rewrite
            // to comparisons, since even two integral operands may round in
            // an arithmetic operation or produce a signed zero.
            if matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge) {
                if let (Some(a), Some(b)) = (enc.exact_integers.get(&x), enc.exact_integers.get(&y))
                {
                    let op = smt_binop(*op).unwrap();
                    return enc.bind(Type::Bool, format!("({op} {a} {b})")).map(Some);
                }
            }
            let symbol = match op {
                Op::Eq | Op::Ne => "fp.eq",
                Op::Lt => "fp.lt",
                Op::Le => "fp.leq",
                Op::Gt => "fp.gt",
                Op::Ge => "fp.geq",
                Op::Add => "fp.add RNE",
                Op::Sub => "fp.sub RNE",
                Op::Mul => "fp.mul RNE",
                Op::Div => "fp.div RNE",
                _ => return Err(unsupported("binary64 operation")),
            };
            let term = format!("({symbol} {x} {y})");
            let term = if matches!(op, Op::Ne) {
                format!("(not {term})")
            } else {
                term
            };
            if enc.interval_products {
                if let Some(value) = super::aggregate::interval_operation(enc, *op, &x, &y, &term)?
                {
                    return Ok(Some(value));
                }
            }
            let bound = enc.bind(ty, term)?;
            if ty.is_number() {
                let post = enc.active_path(path)?;
                enc.require(&post, &finite(&bound));
            }
            bound
        }
        _ => return Ok(None),
    };
    let constant = match e.kind {
        ExprKind::Number(n) => Some(n),
        ExprKind::Int(n) if ty.is_number() => Some(n as f64),
        _ => None,
    };
    if let Some(n) = constant {
        if n.abs() <= MAX_INT as f64 && n.fract() == 0.0 {
            enc.exact_integers.insert(term.clone(), smt_int(n as i64));
        }
        if enc.interval_products {
            enc.intervals.insert(term.clone(), (n, n));
        }
    }
    Ok(Some(term))
}

// After a spurious replay, blocking is only a counterexample search heuristic.
// Even exhaustion by UNSAT in this restricted search cannot establish a proof.
pub(super) fn counterexample(
    enc: &mut Encoding,
    violation: &str,
    types: &[Type],
    replay: impl Fn(Vec<Value>) -> Outcome,
) -> Check<Option<Outcome>> {
    const REFINEMENTS: usize = 2;
    let mut model_types = types.to_vec();
    for term in &enc.sin_terms {
        let i = model_types.len();
        writeln!(
            enc.script,
            "(define-fun p{i} () (_ BitVec 64) (fp.to_ieee_bv {term}))"
        )
        .unwrap();
        model_types.push(Type::Number);
    }
    for attempt in 0..=REFINEMENTS {
        if !solver::sat(&enc.script, violation)? {
            return if attempt == 0 {
                Ok(None)
            } else {
                Err(unknown("abstract counterexample did not reproduce"))
            };
        }
        let model = solver::model(&enc.script, violation, &model_types)?;
        let outcome = replay(model[..types.len()].to_vec());
        if enc.sin_terms.is_empty() || !matches!(outcome, Outcome::Unknown(_)) {
            return Ok(Some(outcome));
        }
        if attempt < REFINEMENTS {
            let mut clause = String::from("(assert (not (and");
            for (i, value) in model.iter().enumerate() {
                let atom = match value {
                    Value::Number(x) => format!("#x{:016x}", x.to_bits()),
                    Value::Bool(x) => x.to_string(),
                    Value::Int(x) => smt_int(*x),
                    _ => return Err(unsupported("model value")),
                };
                write!(clause, " (= p{i} {atom})").unwrap();
            }
            writeln!(enc.script, "{clause})))").unwrap();
        }
    }
    Err(unknown(
        "sin counterexample did not reproduce after two model refinements",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison(postcondition: &str) -> String {
        let source =
            format!("fn convert(n: int) -> number ensures {postcondition} {{ to_number(n) }}");
        let module = compile(&source).unwrap();
        let f = &module.functions[0];
        let mut enc = Encoding {
            binary64: true,
            ..Default::default()
        };
        let n = enc.declare_scalar("p0", Type::Int).unwrap();
        let result = enc.function(f, std::slice::from_ref(&n), "true").unwrap();
        enc.expr(&f.ensures[0], &bindings(f, &[n, result]), "true")
            .unwrap();
        enc.script
    }

    #[test]
    fn exact_conversions_compare_without_mixing_smt_real_and_floating_point_theories() {
        let script = comparison("result >= -100.0 && result <= 100.0 && result == to_number(n)");
        assert!(!script.contains("to_real"), "{script}");
        assert!(script.contains("(<= p0 100)"), "{script}");
        // Fractional bounds and rounded arithmetic must still use binary64.
        for post in ["result < 0.5", "result + 1.0 > result", "result == 1.0e40"] {
            let script = comparison(post);
            assert!(
                script.contains("to_real") && script.contains("fp."),
                "{script}"
            );
        }
    }
}
