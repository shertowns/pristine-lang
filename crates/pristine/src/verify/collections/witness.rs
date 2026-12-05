//! Ask for a finite collection model after Z3 has found a violating path.
use super::*;

pub(super) fn counterexample(
    machine: &mut Machine,
    f: &Function,
    inputs: Vec<(Type, String)>,
    violation: &str,
) -> Check<Outcome> {
    let m = machine.m;
    let mut types = Vec::new();
    for (ty, term) in inputs {
        witness_constraint(machine, ty, &term, &mut types)?;
    }
    if !solver::sat(&machine.enc.script, violation)? {
        return Err(unknown("counterexample exceeds replay collection support"));
    }
    let mut values = solver::model(&machine.enc.script, violation, &types)?.into_iter();
    let args = f
        .params
        .iter()
        .map(|(_, ty)| witness_value(m, *ty, &mut values))
        .collect::<Check<Vec<_>>>()?;
    Ok(replay(
        m,
        f,
        &f.requires.iter().map(Predicate::Clause).collect::<Vec<_>>(),
        &f.ensures.iter().map(Predicate::Clause).collect::<Vec<_>>(),
        args,
    ))
}

fn scalar(enc: &mut Encoding, types: &mut Vec<Type>, ty: Type) -> Check<String> {
    let p = format!("p{}", types.len());
    types.push(ty);
    writeln!(enc.script, "(declare-const {p} {})", sort(ty)?).unwrap();
    if ty == Type::Int {
        writeln!(enc.script, "(assert {})", range(&p)).unwrap();
    }
    Ok(p)
}
fn witness_constraint(
    machine: &mut Machine<'_>,
    ty: Type,
    v: &str,
    types: &mut Vec<Type>,
) -> Check<()> {
    let term = match ty {
        Type::Unit => "unit".into(),
        Type::String => format!("(text {})", scalar(&mut machine.enc, types, Type::Int)?),
        Type::Int | Type::Bool => scalar(&mut machine.enc, types, ty)?,
        Type::Nominal(i) => {
            let Shape::Record(fs) = &machine.m.declarations[i].shape else {
                return Err(unknown("unsupported replay record"));
            };
            for (j, (_, t)) in fs.iter().enumerate() {
                witness_constraint(machine, *t, &format!("(fieldN{i}_{j} {v})"), types)?;
            }
            return Ok(());
        }
        Type::Applied(i) => match machine.m.applied[i] {
            Applied::Set(k) | Applied::Map(k, Type::Int) => {
                let has = scalar(&mut machine.enc, types, Type::Bool)?;
                let a = scalar(&mut machine.enc, types, Type::Int)?;
                let key = if k == Type::Int {
                    a
                } else if matches!(Applied::of(k, &machine.m.applied), Some(Applied::Tuple(ts)) if ts[1] == Type::String)
                {
                    format!(
                        "(textPair {a} (text {}))",
                        scalar(&mut machine.enc, types, Type::Int)?
                    )
                } else {
                    format!("(pair {a} {})", scalar(&mut machine.enc, types, Type::Int)?)
                };
                let (default, cell) = if matches!(machine.m.applied[i], Applied::Set(_)) {
                    ("false", "true".to_owned())
                } else {
                    (
                        "absent",
                        format!("(present {})", scalar(&mut machine.enc, types, Type::Int)?),
                    )
                };
                let empty = format!("((as const {}) {default})", machine.sort(ty)?);
                ite(&has, &format!("(store {empty} {key} {cell})"), &empty)
            }
            _ => return Err(unknown("unsupported replay collection")),
        },
        _ => return Err(unknown("unsupported replay parameter")),
    };
    writeln!(machine.enc.script, "(assert (= {v} {term}))").unwrap();
    Ok(())
}
fn witness_value(m: &Module, t: Type, values: &mut impl Iterator<Item = Value>) -> Check<Value> {
    let missing = || unknown("invalid collection counterexample");
    match t {
        Type::Unit => Ok(Value::Unit),
        Type::Int | Type::Bool => values.next().ok_or_else(missing),
        Type::String => match values.next() {
            Some(Value::Int(id)) => Ok(Value::String(id.to_string())),
            _ => Err(missing()),
        },
        Type::Nominal(i) => {
            let d = &m.declarations[i];
            let Shape::Record(fs) = &d.shape else {
                return Err(missing());
            };
            let fields = fs
                .iter()
                .map(|(n, t)| Ok((n.text.clone(), witness_value(m, *t, values)?)))
                .collect::<Check<Vec<_>>>()?;
            Ok(m.model_record(d, fields))
        }
        Type::Applied(i) => match m.applied[i] {
            Applied::Set(k) | Applied::Map(k, Type::Int) => {
                let Some(Value::Bool(has)) = values.next() else {
                    return Err(missing());
                };
                let types = match Applied::of(k, &m.applied) {
                    Some(Applied::Tuple(ts)) => ts,
                    _ => vec![k],
                };
                let parts = types
                    .into_iter()
                    .map(|t| witness_value(m, t, values))
                    .collect::<Check<Vec<_>>>()?;
                if matches!(m.applied[i], Applied::Set(_)) {
                    let member = if k == Type::Int {
                        parts[0].clone()
                    } else {
                        m.tuple_value(k, parts)
                    };
                    return Ok(m.set_value(t, has.then_some(member).into_iter().collect()));
                }
                let key = parts
                    .into_iter()
                    .map(|v| match v {
                        Value::Int(n) => maps::Component::Integer(n),
                        Value::String(s) => maps::Component::Text(s),
                        _ => unreachable!("checked collection key"),
                    })
                    .collect();
                let value = values.next().ok_or_else(missing)?;
                #[allow(clippy::mutable_key_type)] // PlayerKey orders by immutable Arc pointer identity.
                let mut entries = std::collections::BTreeMap::new();
                if has {
                    entries.insert(key, value);
                }
                Ok(Value::Map(std::rc::Rc::new(maps::MapValue {
                    ty: t,
                    module: m.identity.clone(),
                    entries,
                })))
            }
            _ => Err(missing()),
        },
        _ => Err(missing()),
    }
}
