//! Flatten immutable records and tuples into scalar paths. Each conditional
//! return has its own environment, so enum variants need no dummy payloads.
use super::*;

pub(super) fn applies(module: &Module, f: &Function) -> bool {
    let aggregate = |ty| {
        matches!(ty, Type::Nominal(_))
            || matches!(
                Applied::of(ty, &module.applied),
                Some(Applied::Tuple(_) | Applied::Option(_))
            )
    };
    aggregate(f.result) || f.params.iter().any(|(_, t)| aggregate(*t))
}

type FieldsMap = Vec<(String, String)>;

enum Input<'a> {
    Scalar,
    Record(&'a Declaration, Vec<(String, Input<'a>)>),
    UnitEnum(&'a Declaration),
    Option(Type, Box<Input<'a>>),
}

impl Input<'_> {
    fn value(&self, m: &Module, leaves: &mut impl Iterator<Item = Value>) -> Value {
        match self {
            Input::Record(decl, fields) => {
                let fields: Vec<_> = fields
                    .iter()
                    .map(|(k, input)| (k.clone(), input.value(m, leaves)))
                    .collect();
                m.model_record(decl, fields)
            }
            Input::UnitEnum(decl) => {
                let Value::Int(tag) = leaves.next().expect("one model value per enum tag") else {
                    unreachable!("expected integer enum tag")
                };
                let Shape::Enum(vs) = &decl.shape else {
                    unreachable!()
                };
                m.model_nominal(decl, Some(vs[tag as usize].0.text.clone()), vec![])
            }
            Input::Option(opt_ty, inner) => {
                let Value::Bool(is_some) = leaves.next().expect("one model value per option tag")
                else {
                    unreachable!("expected bool option tag")
                };
                let payload = inner.value(m, leaves);
                m.option_value(*opt_ty, is_some.then_some(payload))
            }
            Input::Scalar => leaves.next().expect("one model value per scalar input"),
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
        if decl.resource {
            return Err(unknown("expected a plain record or enum"));
        }
        match &decl.shape {
            Shape::Record(fields) => {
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
                return Ok(Input::Record(decl, children));
            }
            Shape::Enum(vs) if !vs.is_empty() && vs.iter().all(|(_, fs)| fs.is_empty()) => {
                let p = format!("p{}", types.len());
                writeln!(enc.script, "(declare-const {p} Int)").unwrap();
                writeln!(enc.script, "(assert (and (<= 0 {p}) (< {p} {})))", vs.len()).unwrap();
                env.insert(name, p);
                types.push(Type::Int);
                return Ok(Input::UnitEnum(decl));
            }
            _ => return Err(unknown("expected a record or unit enum input")),
        }
    }
    if let Some(Applied::Option(inner_ty)) = Applied::of(ty, &m.applied) {
        let p_some = format!("p{}", types.len());
        writeln!(enc.script, "(declare-const {p_some} Bool)").unwrap();
        env.insert(format!("{name}.$some"), p_some);
        types.push(Type::Bool);
        let inner = input(
            m,
            enc,
            env,
            types,
            format!("{name}.$val"),
            inner_ty,
            depth + 1,
        )?;
        return Ok(Input::Option(ty, Box::new(inner)));
    }
    let p = format!("p{}", types.len());
    let term = if ty.is_number() {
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
    Ok(Input::Scalar)
}

fn dummy_components(m: &Module, enc: &Encoding, ty: Type) -> Check<FieldsMap> {
    if enc.sort(ty).is_ok() {
        return Ok(vec![(String::new(), enc.dummy_value(ty)?)]);
    }
    if let Type::Nominal(id) = ty {
        let decl = &m.declarations[id];
        if decl.resource {
            return Err(unknown("expected a plain record or enum"));
        }
        match &decl.shape {
            Shape::Record(fields) => {
                let mut out = Vec::new();
                for (field, fty) in fields {
                    for (suffix, v) in dummy_components(m, enc, *fty)? {
                        out.push((format!(".{}{suffix}", field.text), v));
                    }
                }
                return Ok(out);
            }
            Shape::Enum(vs) if !vs.is_empty() && vs.iter().all(|(_, fs)| fs.is_empty()) => {
                return Ok(vec![(String::new(), "0".into())]);
            }
            _ => return Err(unknown("unsupported aggregate dummy")),
        }
    }
    match Applied::of(ty, &m.applied) {
        Some(Applied::Tuple(items)) => {
            let mut out = Vec::new();
            for (i, item_ty) in items.iter().enumerate() {
                for (suffix, v) in dummy_components(m, enc, *item_ty)? {
                    out.push((format!(".{i}{suffix}"), v));
                }
            }
            Ok(out)
        }
        Some(Applied::Option(inner)) => {
            let mut out = vec![(".$some".into(), "false".into())];
            for (suffix, v) in dummy_components(m, enc, inner)? {
                out.push((format!(".$val{suffix}"), v));
            }
            Ok(out)
        }
        _ => Err(unknown("unsupported aggregate dummy")),
    }
}

fn components(
    m: &Module,
    enc: &mut Encoding,
    e: &Expr,
    env: &Locals,
    path: &str,
) -> Check<FieldsMap> {
    enc.nodes += 1;
    if enc.nodes > 4096 {
        return Err(unknown("aggregate expression budget exceeded"));
    }
    if let ExprKind::Match(scrut, arms) = &e.kind {
        return match_components(m, enc, scrut, arms, e.ty.unwrap(), env, path);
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
                append(i.to_string(), components(m, enc, item, env, path)?);
            }
        }
        ExprKind::Construct(Type::Nominal(id), Some(tag), args, None) if args.is_empty() => {
            let Shape::Enum(vs) = &m.declarations[*id].shape else {
                return Err(unknown("expected enum constructor"));
            };
            let j = vs
                .iter()
                .position(|(v, _)| v.text == tag.text)
                .ok_or_else(|| unknown("unknown enum variant"))?;
            return Ok(vec![(String::new(), j.to_string())]);
        }
        ExprKind::Variant(n, args) => {
            let Some(Applied::Option(inner_ty)) = Applied::of(e.ty.unwrap(), &m.applied) else {
                return Err(unknown("unsupported variant expression"));
            };
            if n.text == "None" {
                append("$val".into(), dummy_components(m, enc, inner_ty)?);
                fields.push((".$some".into(), "false".into()));
            } else if n.text == "Some" {
                append("$val".into(), components(m, enc, &args[0], env, path)?);
                fields.push((".$some".into(), "true".into()));
            } else {
                return Err(unknown("unsupported variant expression"));
            }
        }
        ExprKind::Construct(_, _, args, base) => {
            for (i, (field, v)) in args.iter().enumerate() {
                let key = field
                    .as_ref()
                    .map_or_else(|| i.to_string(), |n| n.text.clone());
                append(key, components(m, enc, v, env, path)?);
            }
            if let Some(base) = base {
                let original = components(m, enc, base, env, path)?;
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
            let is_composite = matches!(
                e.ty,
                Some(Type::Nominal(id)) if matches!(m.declarations[id].shape, Shape::Record(_))
            ) || matches!(
                e.ty.and_then(|t| Applied::of(t, &m.applied)),
                Some(Applied::Option(_))
            );
            if is_composite {
                let prefix = format!("{key}.");
                fields.extend(
                    env.iter()
                        .filter(|(k, _)| k.starts_with(&prefix))
                        .map(|(k, v)| (k[key.len()..].to_string(), v.clone())),
                );
            } else if let Some(v) = env.get(&key) {
                fields.push((String::new(), v.clone()));
            } else {
                let prefix = format!("{key}.");
                fields.extend(
                    env.iter()
                        .filter(|(k, _)| k.starts_with(&prefix))
                        .map(|(k, v)| (k[key.len()..].to_string(), v.clone())),
                );
            }
        }
        _ => return Err(unknown("unsupported aggregate expression")),
    }
    enc.nodes += fields.len();
    if enc.nodes > 4096 {
        return Err(unknown("aggregate projection budget exceeded"));
    }
    Ok(fields)
}

enum Scrutinee {
    UnitEnum(usize, String),
    Option(String, FieldsMap),
}

fn eval_scrutinee(
    m: &Module,
    enc: &mut Encoding,
    scrut: &Expr,
    env: &Locals,
    path: &str,
) -> Check<Scrutinee> {
    let ty = scrut.ty.ok_or_else(|| unknown("expected checked scrutinee"))?;
    if let Type::Nominal(id) = ty {
        if let Shape::Enum(vs) = &m.declarations[id].shape {
            if !vs.is_empty() && vs.iter().all(|(_, fs)| fs.is_empty()) {
                let comps = components(m, enc, scrut, env, path)?;
                let tag = comps
                    .into_iter()
                    .find(|(k, _)| k.is_empty())
                    .map(|(_, v)| v)
                    .ok_or_else(|| unknown("missing unit enum tag"))?;
                return Ok(Scrutinee::UnitEnum(id, tag));
            }
        }
    }
    if matches!(Applied::of(ty, &m.applied), Some(Applied::Option(_))) {
        let comps = components(m, enc, scrut, env, path)?;
        let mut some = None;
        let mut payload = Vec::new();
        for (k, v) in comps {
            if k == ".$some" {
                some = Some(v);
            } else if let Some(rest) = k.strip_prefix(".$val") {
                payload.push((rest.to_owned(), v));
            }
        }
        let some = some.ok_or_else(|| unknown("missing option tag"))?;
        return Ok(Scrutinee::Option(some, payload));
    }
    Err(unknown("unsupported match scrutinee"))
}

fn arm_condition_and_env(
    m: &Module,
    scrut: &Scrutinee,
    arm: &Arm,
    base_env: &Locals,
) -> Check<(Option<String>, Locals)> {
    let mut arm_env = base_env.clone();
    if arm.variant.text == "_" {
        return Ok((None, arm_env));
    }
    match scrut {
        Scrutinee::UnitEnum(id, tag) => {
            let Shape::Enum(vs) = &m.declarations[*id].shape else {
                unreachable!()
            };
            let j = vs
                .iter()
                .position(|(v, _)| v.text == arm.variant.text)
                .ok_or_else(|| unknown("unknown enum arm"))?;
            Ok((Some(format!("(= {tag} {j})")), arm_env))
        }
        Scrutinee::Option(some, payload) => match arm.variant.text.as_str() {
            "Some" => {
                if let Some(binding) = arm.bindings.first() {
                    if binding.text != "_" {
                        clear_binding(&mut arm_env, &binding.text);
                        for (suffix, v) in payload {
                            arm_env.insert(format!("{}{suffix}", binding.text), v.clone());
                        }
                    }
                }
                Ok((Some(some.clone()), arm_env))
            }
            "None" => Ok((Some(format!("(not {some})")), arm_env)),
            _ => Err(unknown("unsupported option arm")),
        },
    }
}

fn match_components(
    m: &Module,
    enc: &mut Encoding,
    scrut: &Expr,
    arms: &[Arm],
    res_ty: Type,
    env: &Locals,
    path: &str,
) -> Check<FieldsMap> {
    if enc.sort(res_ty).is_err() {
        return Err(unknown("non-scalar nested match expression"));
    }
    let sv = eval_scrutinee(m, enc, scrut, env, path)?;
    let mut remaining = path.to_owned();
    let mut cases: Vec<(Option<String>, String)> = Vec::new();
    for arm in arms {
        if !arm.body.statements.is_empty() {
            return Err(unknown("statements inside nested match arm"));
        }
        let val_e = arm
            .body
            .value
            .as_ref()
            .ok_or_else(|| unknown("missing nested match arm value"))?;
        let (cond, arm_env) = arm_condition_and_env(m, &sv, arm, env)?;
        let arm_path = match &cond {
            Some(c) => {
                let p = enc.guard(&remaining, c)?;
                remaining = enc.guard(&remaining, &format!("(not {c})"))?;
                p
            }
            None => remaining.clone(),
        };
        let arm_val = enc.expr(val_e, &arm_env, &arm_path)?;
        cases.push((cond, arm_val));
        if arm.variant.text == "_" {
            break;
        }
    }
    let Some((_, last_val)) = cases.pop() else {
        return Err(unknown("empty match"));
    };
    let mut acc = last_val;
    for (cond, val) in cases.into_iter().rev() {
        if let Some(c) = cond {
            acc = enc.bind(res_ty, format!("(ite {c} {val} {acc})"))?;
        }
    }
    Ok(vec![(String::new(), acc)])
}

fn returns(
    m: &Module,
    enc: &mut Encoding,
    block: &Block,
    env: Locals,
    path: &str,
    posts: &[Predicate],
) -> Check<()> {
    returns_slice(m, enc, &block.statements, block.value.as_deref(), env, path, posts)
}

fn clear_binding(env: &mut Locals, name: &str) {
    let prefix = format!("{name}.");
    env.retain(|k, _| k != name && !k.starts_with(&prefix));
}

fn finish_return(
    m: &Module,
    enc: &mut Encoding,
    val: &Expr,
    mut env: Locals,
    path: &str,
    posts: &[Predicate],
) -> Check<()> {
    let comps = components(m, enc, val, &env, path)?;
    clear_binding(&mut env, "result");
    for (suffix, value) in comps {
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

fn returns_slice(
    m: &Module,
    enc: &mut Encoding,
    stmts: &[Statement],
    tail: Option<&Expr>,
    mut env: Locals,
    path: &str,
    posts: &[Predicate],
) -> Check<()> {
    for (idx, s) in stmts.iter().enumerate() {
        match s {
            Statement::Let(n, ty, v) | Statement::Var(n, ty, v)
                if matches!(v.kind, ExprKind::Match(..)) =>
            {
                let ExprKind::Match(scrut, arms) = &v.kind else {
                    unreachable!()
                };
                let sv = eval_scrutinee(m, enc, scrut, &env, path)?;
                let rest = &stmts[idx + 1..];
                let mut remaining = path.to_owned();
                for arm in arms {
                    let (cond, arm_env) = arm_condition_and_env(m, &sv, arm, &env)?;
                    let arm_path = match &cond {
                        Some(c) => {
                            let p = enc.guard(&remaining, c)?;
                            remaining = enc.guard(&remaining, &format!("(not {c})"))?;
                            p
                        }
                        None => remaining.clone(),
                    };
                    let mut arm_stmts = arm.body.statements.clone();
                    if let Some(arm_val) = &arm.body.value {
                        if matches!(arm_val.kind, ExprKind::Return(_)) {
                            arm_stmts.push(Statement::Discard(arm_val.as_ref().clone()));
                        } else if matches!(s, Statement::Var(..)) {
                            arm_stmts.push(Statement::Var(n.clone(), *ty, arm_val.as_ref().clone()));
                        } else {
                            arm_stmts.push(Statement::Let(n.clone(), *ty, arm_val.as_ref().clone()));
                        }
                    }
                    arm_stmts.extend_from_slice(rest);
                    returns_slice(m, enc, &arm_stmts, tail, arm_env, &arm_path, posts)?;
                    if arm.variant.text == "_" {
                        break;
                    }
                }
                return Ok(());
            }
            Statement::Let(n, ty, v) | Statement::Var(n, ty, v)
                if matches!(v.kind, ExprKind::If(..)) =>
            {
                let ExprKind::If(cond, yes, no) = &v.kind else {
                    unreachable!()
                };
                let c = enc.expr(cond, &env, path)?;
                let p_yes = enc.guard(path, &c)?;
                let p_no = enc.guard(path, &format!("(not {c})"))?;
                let rest = &stmts[idx + 1..];
                let is_var = matches!(s, Statement::Var(..));
                let build_branch = |blk: &Block| {
                    let mut out = blk.statements.clone();
                    if let Some(val) = &blk.value {
                        if matches!(val.kind, ExprKind::Return(_)) {
                            out.push(Statement::Discard(val.as_ref().clone()));
                        } else if is_var {
                            out.push(Statement::Var(n.clone(), *ty, val.as_ref().clone()));
                        } else {
                            out.push(Statement::Let(n.clone(), *ty, val.as_ref().clone()));
                        }
                    }
                    out.extend_from_slice(rest);
                    out
                };
                let yes_stmts = build_branch(yes);
                let no_stmts = build_branch(no);
                returns_slice(m, enc, &yes_stmts, tail, env.clone(), &p_yes, posts)?;
                return returns_slice(m, enc, &no_stmts, tail, env, &p_no, posts);
            }
            Statement::Let(n, _, v) | Statement::Var(n, _, v) => {
                let comps = components(m, enc, v, &env, path)?;
                clear_binding(&mut env, &n.text);
                for (suffix, val) in comps {
                    env.insert(format!("{}{suffix}", n.text), val);
                }
            }
            Statement::Assign(place, v) => {
                let mut key = place.root.text.clone();
                for f in &place.fields {
                    write!(key, ".{}", f.text).unwrap();
                }
                let comps = components(m, enc, v, &env, path)?;
                clear_binding(&mut env, &key);
                for (suffix, val) in comps {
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
                if let Some(v) = &yes.value {
                    yes_stmts.push(Statement::Discard(v.as_ref().clone()));
                }
                yes_stmts.extend_from_slice(rest);
                let mut no_stmts = no.statements.clone();
                if let Some(v) = &no.value {
                    no_stmts.push(Statement::Discard(v.as_ref().clone()));
                }
                no_stmts.extend_from_slice(rest);
                returns_slice(m, enc, &yes_stmts, tail, env.clone(), &p_yes, posts)?;
                return returns_slice(m, enc, &no_stmts, tail, env, &p_no, posts);
            }
            Statement::ForRange(n, start, end, body) => {
                let (Some(lo), Some(hi)) = (const_int(start), const_int(end)) else {
                    return Err(unknown("for range loop requires constant integer bounds"));
                };
                if hi.saturating_sub(lo) > 32 || has_break_or_continue(body) {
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
                    if let Some(v) = &body.value {
                        unrolled.push(Statement::Discard(v.as_ref().clone()));
                    }
                }
                unrolled.extend_from_slice(&stmts[idx + 1..]);
                return returns_slice(m, enc, &unrolled, tail, env, path, posts);
            }
            Statement::WhileBounded(cond, bound, body) => {
                let Some(limit) = const_int(bound) else {
                    return Err(unknown("bounded while loop requires constant integer bound"));
                };
                if limit > 8 || has_break_or_continue(body) {
                    return Err(unknown("bounded while loop exceeds aggregate unroll budget or uses break/continue"));
                }
                let rest = &stmts[idx + 1..];
                let mut step_block = Block {
                    statements: Vec::new(),
                    value: None,
                    span: body.span,
                };
                for _ in 0..limit.max(0) {
                    let mut yes_stmts = body.statements.clone();
                    if let Some(v) = &body.value {
                        yes_stmts.push(Statement::Discard(v.as_ref().clone()));
                    }
                    yes_stmts.extend(step_block.statements);
                    step_block = Block {
                        statements: vec![Statement::If(
                            None,
                            cond.clone(),
                            Block {
                                statements: yes_stmts,
                                value: None,
                                span: body.span,
                            },
                            Block {
                                statements: Vec::new(),
                                value: None,
                                span: body.span,
                            },
                        )],
                        value: None,
                        span: body.span,
                    };
                }
                step_block.statements.extend_from_slice(rest);
                return returns_slice(m, enc, &step_block.statements, tail, env, path, posts);
            }
            Statement::Discard(e) => match &e.kind {
                ExprKind::Unit => {}
                ExprKind::Return(Some(val)) => {
                    return finish_return(m, enc, val, env, path, posts);
                }
                ExprKind::If(cond, yes, no) => {
                    let c = enc.expr(cond, &env, path)?;
                    let p_yes = enc.guard(path, &c)?;
                    let p_no = enc.guard(path, &format!("(not {c})"))?;
                    let rest = &stmts[idx + 1..];
                    let mut yes_stmts = yes.statements.clone();
                    if let Some(v) = &yes.value {
                        yes_stmts.push(Statement::Discard(v.as_ref().clone()));
                    }
                    yes_stmts.extend_from_slice(rest);
                    let mut no_stmts = no.statements.clone();
                    if let Some(v) = &no.value {
                        no_stmts.push(Statement::Discard(v.as_ref().clone()));
                    }
                    no_stmts.extend_from_slice(rest);
                    returns_slice(m, enc, &yes_stmts, tail, env.clone(), &p_yes, posts)?;
                    return returns_slice(m, enc, &no_stmts, tail, env, &p_no, posts);
                }
                ExprKind::Match(scrut, arms) => {
                    let sv = eval_scrutinee(m, enc, scrut, &env, path)?;
                    let rest = &stmts[idx + 1..];
                    let mut remaining = path.to_owned();
                    for arm in arms {
                        let (cond, arm_env) = arm_condition_and_env(m, &sv, arm, &env)?;
                        let arm_path = match &cond {
                            Some(c) => {
                                let p = enc.guard(&remaining, c)?;
                                remaining = enc.guard(&remaining, &format!("(not {c})"))?;
                                p
                            }
                            None => remaining.clone(),
                        };
                        let mut arm_stmts = arm.body.statements.clone();
                        if let Some(v) = &arm.body.value {
                            arm_stmts.push(Statement::Discard(v.as_ref().clone()));
                        }
                        arm_stmts.extend_from_slice(rest);
                        returns_slice(m, enc, &arm_stmts, tail, arm_env, &arm_path, posts)?;
                        if arm.variant.text == "_" {
                            break;
                        }
                    }
                    return Ok(());
                }
                _ => return Err(unknown("unsupported aggregate statement")),
            },
            _ => return Err(unknown("unsupported aggregate statement")),
        }
    }
    let e = tail.ok_or_else(|| unknown("expected aggregate return value"))?;
    match &e.kind {
        ExprKind::Return(Some(val)) => return finish_return(m, enc, val, env, path, posts),
        ExprKind::If(c, a, b) => {
            let c = enc.expr(c, &env, path)?;
            let yes = enc.guard(path, &c)?;
            let no = enc.guard(path, &format!("(not {c})"))?;
            returns(m, enc, a, env.clone(), &yes, posts)?;
            return returns(m, enc, b, env, &no, posts);
        }
        ExprKind::Match(scrut, arms) => {
            let sv = eval_scrutinee(m, enc, scrut, &env, path)?;
            let mut remaining = path.to_owned();
            for arm in arms {
                let (cond, arm_env) = arm_condition_and_env(m, &sv, arm, &env)?;
                let arm_path = match &cond {
                    Some(c) => {
                        let p = enc.guard(&remaining, c)?;
                        remaining = enc.guard(&remaining, &format!("(not {c})"))?;
                        p
                    }
                    None => remaining.clone(),
                };
                returns(m, enc, &arm.body, arm_env, &arm_path, posts)?;
                if arm.variant.text == "_" {
                    break;
                }
            }
            return Ok(());
        }
        ExprKind::Block(b) => return returns(m, enc, b, env, path, posts),
        _ => {}
    }
    finish_return(m, enc, e, env, path, posts)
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
    if !f.effects.invocation.is_empty() {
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
    returns(m, &mut enc, &f.body, env, &path, posts)?;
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
