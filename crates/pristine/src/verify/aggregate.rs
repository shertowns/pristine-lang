//! Flatten immutable records and tuples into scalar paths. Each conditional
//! return has its own environment, so enum variants need no dummy payloads.
use super::*;

pub(super) fn applies(module: &Module, f: &Function) -> bool {
    let aggregate = |ty| {
        matches!(ty, Type::Nominal(_))
            || matches!(Applied::of(ty, &module.applied), Some(Applied::Tuple(_)))
    };
    aggregate(f.result) || f.params.iter().any(|(_, t)| aggregate(*t))
}

type FieldsMap = Vec<(String, String)>;

struct Input<'a> {
    decl: Option<&'a Declaration>,
    fields: Vec<(String, Input<'a>)>,
}

impl Input<'_> {
    fn value(&self, m: &Module, leaves: &mut impl Iterator<Item = Value>) -> Value {
        if let Some(decl) = self.decl {
            let fields: Vec<_> = self
                .fields
                .iter()
                .map(|(k, input)| (k.clone(), input.value(m, leaves)))
                .collect();
            m.model_record(decl, fields)
        } else {
            leaves.next().expect("one model value per scalar input")
        }
    }
}

fn input<'a>(
    m: &'a Module,
    enc: &mut Encoding,
    env: &mut Locals,
    types: &mut Vec<Type>,
    name: String,
    ty: Type,
    depth: usize,
) -> Check<Input<'a>> {
    enc.nodes += 1;
    if depth > 16 || enc.nodes > 4096 || types.len() >= 64 {
        return Err(unknown("aggregate input budget exceeded"));
    }
    if let Type::Nominal(id) = ty {
        let decl = &m.declarations[id];
        let Shape::Record(fields) = &decl.shape else {
            return Err(unknown("expected a record input"));
        };
        if decl.resource || decl.opaque {
            return Err(unknown("expected a plain record"));
        }
        let mut children = Vec::new();
        for (field, t) in fields {
            children.push((
                field.text.clone(),
                input(
                    m,
                    enc,
                    env,
                    types,
                    format!("{name}.{}", field.text),
                    *t,
                    depth + 1,
                )?,
            ));
        }
        return Ok(Input {
            decl: Some(decl),
            fields: children,
        });
    }
    let p = format!("p{}", types.len());
    let term = if ty.dimension().is_some() {
        float::parameter(enc, &p, ty)
    } else {
        writeln!(enc.script, "(declare-const {p} {})", sort(ty)?).unwrap();
        if ty == Type::Int {
            writeln!(enc.script, "(assert {})", range(&p)).unwrap();
        }
        p
    };
    env.insert(name, term);
    types.push(ty);
    Ok(Input {
        decl: None,
        fields: vec![],
    })
}

fn components(enc: &mut Encoding, e: &Expr, env: &Locals, path: &str) -> Check<FieldsMap> {
    enc.nodes += 1;
    if enc.nodes > 4096 {
        return Err(unknown("aggregate expression budget exceeded"));
    }
    if enc.sort(e.ty.unwrap()).is_ok() {
        return Ok(vec![(String::new(), enc.expr(e, env, path)?)]);
    }
    let mut fields = Vec::new();
    let mut append = |key: String, values: FieldsMap| {
        fields.extend(
            values
                .into_iter()
                .map(|(suffix, v)| (format!(".{key}{suffix}"), v)),
        );
    };
    match &e.kind {
        ExprKind::Tuple(items) => {
            for (i, item) in items.iter().enumerate() {
                append(i.to_string(), components(enc, item, env, path)?);
            }
        }
        ExprKind::Construct(_, _, args, base) => {
            for (i, (field, v)) in args.iter().enumerate() {
                let key = field
                    .as_ref()
                    .map_or_else(|| i.to_string(), |n| n.text.clone());
                append(key, components(enc, v, env, path)?);
            }
            if let Some(base) = base {
                let original = components(enc, base, env, path)?;
                for (suffix, v) in original {
                    if !args.iter().any(|(n, _)| {
                        suffix.split('.').nth(1) == n.as_ref().map(|n| n.text.as_str())
                    }) {
                        fields.push((suffix, v));
                    }
                }
            }
        }
        ExprKind::Name(_) | ExprKind::Field(..) => {
            let p =
                Place::from_expr(e).ok_or_else(|| unknown("unsupported aggregate projection"))?;
            let mut key = p.root.text;
            for n in p.fields {
                write!(key, ".{}", n.text).unwrap();
            }
            let prefix = format!("{key}.");
            fields.extend(
                env.iter()
                    .filter(|(k, _)| k.starts_with(&prefix))
                    .map(|(k, v)| (k[key.len()..].to_string(), v.clone())),
            );
        }
        _ => return Err(unknown("unsupported aggregate expression")),
    }
    enc.nodes += fields.len();
    if enc.nodes > 4096 {
        return Err(unknown("aggregate projection budget exceeded"));
    }
    Ok(fields)
}

fn returns(
    enc: &mut Encoding,
    block: &Block,
    env: Locals,
    path: &str,
    posts: &[Predicate],
) -> Check<()> {
    returns_slice(enc, &block.statements, block.value.as_deref(), env, path, posts)
}

fn returns_slice(
    enc: &mut Encoding,
    stmts: &[Statement],
    tail: Option<&Expr>,
    mut env: Locals,
    path: &str,
    posts: &[Predicate],
) -> Check<()> {
    for (idx, s) in stmts.iter().enumerate() {
        match s {
            Statement::Let(n, _, v) | Statement::Var(n, _, v) => {
                for (suffix, v) in components(enc, v, &env, path)? {
                    env.insert(format!("{}{suffix}", n.text), v);
                }
            }
            Statement::Assign(place, v) => {
                let mut key = place.root.text.clone();
                for f in &place.fields {
                    write!(key, ".{}", f.text).unwrap();
                }
                for (suffix, val) in components(enc, v, &env, path)? {
                    env.insert(format!("{key}{suffix}"), val);
                }
            }
            Statement::Assert(e) => {
                let v = enc.expr(e, &env, path)?;
                enc.require(path, &v);
            }
            Statement::If(None, cond, yes, no) => {
                let c = enc.expr(cond, &env, path)?;
                let p_yes = enc.guard(path, &c)?;
                let p_no = enc.guard(path, &format!("(not {c})"))?;
                let rest = &stmts[idx + 1..];
                let mut yes_stmts = yes.statements.clone();
                yes_stmts.extend_from_slice(rest);
                let mut no_stmts = no.statements.clone();
                no_stmts.extend_from_slice(rest);
                returns_slice(enc, &yes_stmts, tail, env.clone(), &p_yes, posts)?;
                return returns_slice(enc, &no_stmts, tail, env, &p_no, posts);
            }
            Statement::ForRange(n, start, end, body) => {
                let (Some(lo), Some(hi)) = (const_int(start), const_int(end)) else {
                    return Err(unknown("for range loop requires constant integer bounds"));
                };
                if hi.saturating_sub(lo) > 32 || has_loop_exit(body) {
                    return Err(unknown("for range loop exceeds unroll budget or uses break/continue"));
                }
                let mut unrolled = Vec::new();
                for k in lo..hi {
                    let iter_lit = Expr {
                        kind: ExprKind::Int(k),
                        span: n.span,
                        ty: Some(Type::Int),
                    };
                    unrolled.push(Statement::Let(n.clone(), Some(Type::Int), iter_lit));
                    unrolled.extend_from_slice(&body.statements);
                }
                unrolled.extend_from_slice(&stmts[idx + 1..]);
                return returns_slice(enc, &unrolled, tail, env, path, posts);
            }
            Statement::Discard(e) if matches!(e.kind, ExprKind::Unit) => {}
            _ => return Err(unknown("unsupported aggregate statement")),
        }
    }
    let e = tail.ok_or_else(|| unknown("expected aggregate return value"))?;
    if let ExprKind::If(c, a, b) = &e.kind {
        let c = enc.expr(c, &env, path)?;
        let yes = enc.guard(path, &c)?;
        let no = enc.guard(path, &format!("(not {c})"))?;
        returns(enc, a, env.clone(), &yes, posts)?;
        return returns(enc, b, env, &no, posts);
    }
    for (suffix, value) in components(enc, e, &env, path)? {
        env.insert(format!("result{suffix}"), value);
    }
    for post in posts {
        let Predicate::Clause(e) = post else {
            return Err(unknown("expected aggregate source clause"));
        };
        let v = enc.expr(e, &env, path)?;
        enc.require(path, &v);
    }
    Ok(())
}

pub(super) fn prove(
    m: &Module,
    f: &Function,
    pres: &[Predicate],
    posts: &[Predicate],
) -> Check<Outcome> {
    match search(m, f, pres, posts, true) {
        Ok(Outcome::Unknown(_)) => search(m, f, pres, posts, false),
        outcome => outcome,
    }
}

fn search(
    m: &Module,
    f: &Function,
    pres: &[Predicate],
    posts: &[Predicate],
    widen: bool,
) -> Check<Outcome> {
    if f.native_client || !f.effects.invocation.is_empty() {
        return Err(unknown("expected pure aggregate body"));
    }
    let mut enc = Encoding {
        binary64: true,
        interval_products: widen,
        ..Default::default()
    };
    let mut env = Locals::new();
    let mut types = Vec::new();
    let mut inputs = Vec::new();
    for (n, t) in &f.params {
        inputs.push(input(
            m,
            &mut enc,
            &mut env,
            &mut types,
            n.text.clone(),
            *t,
            0,
        )?);
    }
    let mut path = "true".to_string();
    enc.interval_products = false;
    for pre in pres {
        let Predicate::Clause(e) = pre else {
            return Err(unknown("expected aggregate source clause"));
        };
        let cond = enc.expr(e, &env, &path)?;
        path = enc.guard(&path, &cond)?;
    }
    if !enc.sin_terms.is_empty() {
        return Err(unknown("abstract aggregate precondition"));
    }
    enc.interval_products = widen;
    returns(&mut enc, &f.body, env, &path, posts)?;
    let violation = format!("(or false {})", enc.failures.join(" "));
    let reproduce = |values: Vec<Value>| {
        let mut leaves = values.into_iter();
        replay(
            m,
            f,
            pres,
            posts,
            inputs.iter().map(|i| i.value(m, &mut leaves)).collect(),
        )
    };
    // A zero operand makes a widened product exact up to the sign of zero.
    // These restricted queries can produce a replay, never a proof.
    if !enc.product_zero_paths.is_empty() {
        let exact_zeros = format!(
            "(and {violation} (or {}))",
            enc.product_zero_paths.join(" ")
        );
        if solver::sat(&enc.script, &exact_zeros)? {
            let model = solver::model(&enc.script, &exact_zeros, &types)?;
            let outcome = reproduce(model);
            if matches!(outcome, Outcome::Refuted { .. }) {
                return Ok(outcome);
            }
        }
    }
    if let Some(outcome) = float::counterexample(&mut enc, &violation, &types, reproduce)? {
        return Ok(outcome);
    }
    if !solver::sat(&enc.script, &path)? {
        return Err(unknown("unsatisfiable preconditions"));
    }
    Ok(Outcome::Proved)
}

// IEEE round-to-nearest is monotone. Finite rounded corner products enclose
// every rounded product in the input rectangle, including gradual underflow.
// Widen only multiplication. Keep subtraction exact and remember its range.
pub(super) fn interval_operation(
    enc: &mut Encoding,
    op: Op,
    x: &str,
    y: &str,
    exact: &str,
) -> Check<Option<String>> {
    let (Some(&(a, b)), Some(&(c, d))) = (enc.intervals.get(x), enc.intervals.get(y)) else {
        return Ok(None);
    };
    if !matches!(op, Op::Sub | Op::Mul) {
        return Ok(None);
    }
    let Some([lo, hi]) = numeric::finite_range(op, [a, b], [c, d]) else {
        return Ok(None);
    };
    let term = if matches!(op, Op::Mul) {
        let v = format!("t{}", enc.symbols);
        enc.symbols += 1;
        writeln!(enc.script, "(declare-const {v} {})", float::SORT).unwrap();
        let z = float::literal(0.0);
        enc.product_zero_paths
            .push(format!("(or (fp.eq {x} {z}) (fp.eq {y} {z}))"));
        writeln!(
            enc.script,
            "(assert (and (fp.leq {} {v}) (fp.leq {v} {})))",
            float::literal(lo),
            float::literal(hi)
        )
        .unwrap();
        writeln!(
            enc.script,
            "(assert (=> (or (fp.eq {x} {z}) (fp.eq {y} {z})) (fp.eq {v} {z})))"
        )
        .unwrap();
        v
    } else {
        enc.bind(Type::Number, exact.to_owned())?
    };
    enc.intervals.insert(term.clone(), (lo, hi));
    Ok(Some(term))
}
