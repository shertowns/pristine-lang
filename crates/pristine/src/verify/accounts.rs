//! Mutation of flat scalar records. Current fields and immutable
//! entry bindings are separate SMT terms. Calls havoc every exclusively lent
//! field and constrain the normal-return path by release-enforced clauses.
use super::*;

struct Leaf {
    key: String,
    ty: Type,
}

fn leaves(module: &Module, name: &Name, ty: Type, inout: bool) -> Check<Vec<Leaf>> {
    if let Type::Nominal(id) = ty {
        let decl = &module.declarations[id];
        if !inout || decl.resource {
            return Err(unknown("expected a plain inout record"));
        }
        let Shape::Record(fields) = &decl.shape else {
            return Err(unknown("expected scalar record fields"));
        };
        fields
            .iter()
            .map(|(field, ty)| {
                sort(*ty)?;
                Ok(Leaf {
                    key: format!("{}.{}", name.text, field.text),
                    ty: *ty,
                })
            })
            .collect()
    } else {
        sort(ty)?;
        Ok(vec![Leaf {
            key: name.text.clone(),
            ty,
        }])
    }
}

fn capture(f: &Function, env: &mut Locals) -> Check<()> {
    for (index, place) in f.snapshots.iter().enumerate() {
        let value = env
            .get(&place.key())
            .ok_or_else(|| unknown("missing entry field"))?
            .clone();
        env.insert(format!("$old{index}"), value);
    }
    Ok(())
}

pub(super) fn boundary(f: &Function) -> bool {
    !f.ensures.is_empty()
        && f.inout.contains(&true)
        && f.type_params == 0
        && f.effects.invocation.is_empty()
        && matches!(f.result, Type::Int | Type::Bool | Type::Unit)
}

pub(super) fn body_calls(f: &Function) -> impl Iterator<Item = String> + '_ {
    // Keep this aligned with direct calls handled by expression(). Guarded
    // blocks deliberately reject loans, so introduce no return assumptions.
    f.body
        .statements
        .iter()
        .filter_map(|s| match s {
            Statement::Discard(e)
            | Statement::Let(_, _, e)
            | Statement::Var(_, _, e)
            | Statement::Assign(_, e) => Some(e),
            _ => None,
        })
        .chain(f.body.value.as_deref())
        .filter_map(|e| match &e.kind {
            ExprKind::Call(n, _) => Some(n.text.clone()),
            _ => None,
        })
}

fn fresh(enc: &mut Encoding, ty: Type) -> Check<String> {
    let name = format!("u{}", enc.symbols);
    enc.symbols += 1;
    enc.declare_scalar(&name, ty)
}

fn expression(
    module: &Module,
    enc: &mut Encoding,
    e: &Expr,
    env: &mut Locals,
    path: &mut String,
) -> Check<String> {
    let ExprKind::Call(n, args) = &e.kind else {
        return enc.expr(e, env, path);
    };
    let callee = module
        .functions
        .iter()
        .find(|f| f.name.text == n.text && f.checked_return && boundary(f))
        .ok_or_else(|| unsupported(format!("call '{}'", n.text)))?;
    let mut formal = Locals::new();
    let mut loans = Vec::new();
    for (((param, ty), inout), arg) in callee.params.iter().zip(&callee.inout).zip(args) {
        if *inout {
            let ExprKind::Inout(p) = &arg.kind else {
                return Err(unknown("expected exclusive place"));
            };
            if !p.fields.is_empty() {
                return Err(unknown("only whole parameter loans admitted"));
            }
            let actual = leaves(module, &p.root, *ty, true)?;
            for (a, b) in actual.into_iter().zip(leaves(module, param, *ty, true)?) {
                formal.insert(
                    b.key.clone(),
                    env.get(&a.key).ok_or_else(|| unsupported("loan"))?.clone(),
                );
                loans.push((b.key, a.key, b.ty));
            }
        } else {
            formal.insert(param.text.clone(), enc.expr(arg, env, path)?);
        }
    }
    for pre in &callee.requires {
        let term = enc.expr(pre, &formal, path)?;
        enc.require(path, &term);
    }
    capture(callee, &mut formal)?;
    for (param, actual, ty) in loans {
        let next = fresh(enc, ty)?;
        formal.insert(param, next.clone());
        env.insert(actual, next);
    }
    let result = if callee.result == Type::Unit {
        "true".into()
    } else {
        fresh(enc, callee.result)?
    };
    formal.insert("result".into(), result.clone());
    for clause in &callee.ensures {
        // Partial arithmetic in a release check prevents normal return too.
        let prior = enc.failures.len();
        let term = enc.expr(clause, &formal, path)?;
        for failure in enc.failures.split_off(prior) {
            *path = enc.guard(path, &format!("(not {failure})"))?;
        }
        *path = enc.guard(path, &term)?;
    }
    Ok(result)
}

// Neither arm can introduce a loan, assume a return contract or exit early.
// Only bindings already present at the join can escape the arm.
fn arm(
    enc: &mut Encoding,
    block: &Block,
    mut env: Locals,
    path: &str,
    result: Type,
) -> Check<(Locals, String)> {
    for stmt in &block.statements {
        match stmt {
            Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                let value = enc.expr(e, &env, path)?;
                env.insert(n.text.clone(), value);
            }
            Statement::Assign(p, e) if p.fields.len() <= 1 => {
                let key = p.key();
                if !env.contains_key(&key) {
                    return Err(unsupported("guarded assignment"));
                }
                let value = enc.expr(e, &env, path)?;
                env.insert(key, value);
            }
            Statement::Assert(e) => {
                let check = enc.expr(e, &env, path)?;
                enc.require(path, &check);
            }
            Statement::Discard(e) if matches!(e.kind, ExprKind::Unit) => {}
            _ => return Err(unsupported("statement in guarded record update")),
        }
    }
    let value = match block.value.as_deref() {
        None if result == Type::Unit => "true".into(),
        Some(e) if matches!(e.kind, ExprKind::Unit) => "true".into(),
        Some(e) => enc.expr(e, &env, path)?,
        None => return Err(unknown("missing guarded result")),
    };
    Ok((env, value))
}

fn guarded(
    enc: &mut Encoding,
    env: &mut Locals,
    path: &str,
    cond: &Expr,
    yes: &Block,
    no: &Block,
    result: Type,
) -> Check<String> {
    let c = enc.expr(cond, env, path)?;
    let p = enc.guard(path, &c)?;
    let q = enc.guard(path, &format!("(not {c})"))?;
    let (a, x) = arm(enc, yes, env.clone(), &p, result)?;
    let (b, y) = arm(enc, no, env.clone(), &q, result)?;
    enc.merge_env(env, &c, &a, &b)?;
    if result == Type::Unit {
        Ok("true".into())
    } else {
        enc.bind(result, format!("(ite {c} {x} {y})"))
    }
}

pub(super) fn prove(module: &Module, f: &Function) -> Check<Outcome> {
    if f.type_params > 0 || !f.effects.invocation.is_empty() {
        return Err(unsupported("inout function"));
    }
    if f.params.len() > 64 || f.requires.len() + f.ensures.len() > 64 {
        return Err(unknown("scalar signature or clause budget exceeded"));
    }
    if f.result != Type::Unit {
        sort(f.result)?;
    }
    let mut enc = Encoding::default();
    let mut env = Locals::new();
    let mut types = Vec::new();
    for ((name, ty), inout) in f.params.iter().zip(&f.inout) {
        for leaf in leaves(module, name, *ty, *inout)? {
            if types.len() >= 64 {
                return Err(unknown("scalar signature budget exceeded"));
            }
            enc.var_types.insert(leaf.key.clone(), leaf.ty);
            env.insert(
                leaf.key,
                enc.declare_scalar(&format!("p{}", types.len()), leaf.ty)?,
            );
            types.push(leaf.ty);
        }
    }
    capture(f, &mut env)?;
    let mut path = "true".to_owned();
    for pre in &f.requires {
        let term = enc.expr(pre, &env, &path)?;
        path = enc.guard(&path, &term)?;
    }
    if !f.checked_entry && body_calls(f).next().is_some() {
        return Err(unsupported("call without release evidence"));
    }
    for stmt in &f.body.statements {
        match stmt {
            Statement::Let(n, _, e) | Statement::Var(n, _, e) => {
                let value = expression(module, &mut enc, e, &mut env, &mut path)?;
                enc.var_types.insert(n.text.clone(), e.ty.unwrap());
                env.insert(n.text.clone(), value);
            }
            Statement::Assign(p, e) => {
                if p.fields.len() > 1 {
                    return Err(unsupported("nested write"));
                }
                let key = p.key();
                if !env.contains_key(&key) {
                    return Err(unsupported("assignment"));
                }
                let value = expression(module, &mut enc, e, &mut env, &mut path)?;
                env.insert(key, value);
            }
            Statement::Assert(e) => {
                let value = enc.expr(e, &env, &path)?;
                enc.require(&path, &value);
            }
            Statement::Discard(e) => {
                expression(module, &mut enc, e, &mut env, &mut path)?;
            }
            Statement::If(None, cond, yes, no) => {
                guarded(&mut enc, &mut env, &path, cond, yes, no, Type::Unit)?;
            }
            _ => return Err(unsupported("mutating statement")),
        }
    }
    let result = match f.body.value.as_deref() {
        Some(Expr {
            kind: ExprKind::If(cond, yes, no),
            ..
        }) => guarded(&mut enc, &mut env, &path, cond, yes, no, f.result)?,
        Some(e) => expression(module, &mut enc, e, &mut env, &mut path)?,
        None if f.result == Type::Unit => "true".into(),
        None => return Err(unknown("missing scalar result")),
    };
    env.insert("result".into(), result);
    for clause in &f.ensures {
        let term = enc.expr(clause, &env, &path)?;
        enc.require(&path, &term);
    }

    let violation = enc.violation();
    if solver::sat(&enc.script, &violation)? {
        let model = solver::model(&enc.script, &violation, &types)?;
        let mut values = model.into_iter();
        let mut args = Vec::new();
        for (_, ty) in &f.params {
            let value = if let Type::Nominal(id) = ty {
                let decl = &module.declarations[*id];
                let Shape::Record(fields) = &decl.shape else {
                    unreachable!()
                };
                module.model_record(
                    decl,
                    fields
                        .iter()
                        .map(|(n, _)| (n.text.clone(), values.next().unwrap()))
                        .collect(),
                )
            } else {
                values.next().unwrap()
            };
            args.push(value);
        }
        return Ok(replay_declared(module, f, args));
    }
    if !solver::sat(&enc.script, &path)? {
        return Err(unknown("unsatisfiable preconditions or return assumptions"));
    }
    Ok(Outcome::Proved)
}
