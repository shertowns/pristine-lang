//! Straight-line mutation of flat scalar records. Current fields and immutable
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
        if !inout || decl.resource || decl.opaque {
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
        let key = format!("{}.{}", place.root.text, place.fields[0].text);
        let value = env
            .get(&key)
            .ok_or_else(|| unknown("missing entry field"))?
            .clone();
        env.insert(format!("$old{index}"), value);
    }
    Ok(())
}

pub(super) fn boundary(f: &Function) -> bool {
    !f.ensures.is_empty()
        && f.inout.contains(&true)
        && !f.generic
        && !f.native_client
        && f.effects.invocation.is_empty()
        && matches!(f.result, Type::Int | Type::Bool | Type::Unit)
}

pub(super) fn body_calls(f: &Function) -> impl Iterator<Item = String> + '_ {
    f.body
        .statements
        .iter()
        .filter_map(|s| match s {
            Statement::Discard(e) | Statement::Let(_, _, e) | Statement::Assign(_, e) => Some(e),
            _ => None,
        })
        .chain(f.body.value.as_deref())
        .filter_map(|e| match &e.kind {
            ExprKind::Call(n, _) => Some(n.text.clone()),
            _ => None,
        })
}

fn declare(enc: &mut Encoding, symbol: &str, ty: Type) -> Check<String> {
    writeln!(enc.script, "(declare-const {symbol} {})", sort(ty)?).unwrap();
    if ty == Type::Int {
        writeln!(enc.script, "(assert {})", range(symbol)).unwrap();
    }
    Ok(symbol.to_owned())
}

fn fresh(enc: &mut Encoding, ty: Type) -> Check<String> {
    let name = format!("u{}", enc.symbols);
    enc.symbols += 1;
    declare(enc, &name, ty)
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
        .ok_or_else(|| unknown(format!("unsupported call '{}'", n.text)))?;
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
                    env.get(&a.key)
                        .ok_or_else(|| unknown("unsupported loan"))?
                        .clone(),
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

pub(super) fn prove(module: &Module, f: &Function) -> Check<Outcome> {
    if f.generic || f.native_client || !f.effects.invocation.is_empty() {
        return Err(unknown("unsupported inout function"));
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
            env.insert(
                leaf.key,
                declare(&mut enc, &format!("p{}", types.len()), leaf.ty)?,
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
        return Err(unknown("unsupported call without release evidence"));
    }
    for stmt in &f.body.statements {
        match stmt {
            Statement::Let(n, _, e) => {
                let value = expression(module, &mut enc, e, &mut env, &mut path)?;
                env.insert(n.text.clone(), value);
            }
            Statement::Assign(p, e) => {
                let key = match p.fields.as_slice() {
                    [] => p.root.text.clone(),
                    [field] => format!("{}.{}", p.root.text, field.text),
                    _ => return Err(unknown("unsupported nested write")),
                };
                if !env.contains_key(&key) {
                    return Err(unknown("unsupported assignment"));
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
            _ => return Err(unknown("unsupported mutating statement")),
        }
    }
    let result = match f.body.value.as_deref() {
        Some(e) => expression(module, &mut enc, e, &mut env, &mut path)?,
        None if f.result == Type::Unit => "true".into(),
        None => return Err(unknown("missing scalar result")),
    };
    env.insert("result".into(), result);
    for clause in &f.ensures {
        let term = enc.expr(clause, &env, &path)?;
        enc.require(&path, &term);
    }

    let violation = format!("(or false {})", enc.failures.join(" "));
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
        return Ok(replay(
            module,
            f,
            &f.requires.iter().map(Predicate::Clause).collect::<Vec<_>>(),
            &f.ensures.iter().map(Predicate::Clause).collect::<Vec<_>>(),
            args,
        ));
    }
    if !solver::sat(&enc.script, &path)? {
        return Err(unknown("unsatisfiable preconditions or return assumptions"));
    }
    Ok(Outcome::Proved)
}
