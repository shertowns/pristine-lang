//! Materialize finite inputs only after the unrestricted query found a
//! violation. Every reported refutation must also fail concrete execution.
use super::*;

const LIMITS: [usize; 3] = [1, 2, 4];

pub(super) fn counterexample(
    machine: &mut Machine,
    f: &Function,
    inputs: Vec<(Type, String)>,
    violation: &str,
) -> Check<Outcome> {
    let base = machine.enc.script.len();
    let symbols = machine.enc.symbols;
    for limit in LIMITS {
        machine.enc.script.truncate(base);
        machine.enc.symbols = symbols;
        let mut types = Vec::new();
        for (ty, term) in &inputs {
            witness_constraint(machine, *ty, term, &mut types, limit)?;
        }
        if !solver::sat(&machine.enc.script, violation)? {
            continue;
        }
        let mut values = solver::model(&machine.enc.script, violation, &types)?.into_iter();
        let args = f
            .params
            .iter()
            .map(|(_, ty)| witness_value(machine, *ty, &mut values, limit))
            .collect::<Check<Vec<_>>>()?;
        if values.next().is_some() {
            return Err(unknown("unused collection counterexample inputs"));
        }
        return Ok(replay_declared(machine.m, f, args));
    }
    Err(unknown(
        "counterexample exceeds replay collection support (4 entries per input)",
    ))
}

fn scalar(enc: &mut Encoding, types: &mut Vec<Type>, ty: Type) -> Check<String> {
    if types.len() >= 4096 {
        return Err(unknown("collection counterexample input budget exceeded"));
    }
    let p = format!("p{}", types.len());
    types.push(ty);
    enc.declare_scalar(&p, ty)
}

// Use exactly the same shape for direct parameters and collection keys.
fn key(machine: &mut Machine, ty: Type, types: &mut Vec<Type>) -> Check<String> {
    match ty {
        Type::String => Ok(format!(
            "(text {})",
            scalar(&mut machine.enc, types, Type::Int)?
        )),
        Type::Int => scalar(&mut machine.enc, types, ty),
        Type::Applied(i) => {
            let Applied::Tuple(parts) = &machine.m.applied[i] else {
                return Err(unsupported("replay key"));
            };
            let ctor = if parts[1] == Type::String {
                "textPair"
            } else {
                "pair"
            };
            let first = key(machine, parts[0], types)?;
            let second = key(machine, parts[1], types)?;
            Ok(format!("({ctor} {first} {second})"))
        }
        _ => Err(unsupported("replay key")),
    }
}

fn witness_constraint(
    machine: &mut Machine<'_>,
    ty: Type,
    v: &str,
    types: &mut Vec<Type>,
    limit: usize,
) -> Check<()> {
    let term = match ty {
        Type::Unit => "unit".into(),
        Type::Bool => scalar(&mut machine.enc, types, ty)?,
        _ if supported_key(machine.m, ty) => key(machine, ty, types)?,
        Type::Nominal(i) => {
            let Shape::Record(fs) = &machine.m.declarations[i].shape else {
                return Err(unsupported("replay record"));
            };
            for (j, (_, t)) in fs.iter().enumerate() {
                witness_constraint(machine, *t, &format!("(fieldN{i}_{j} {v})"), types, limit)?;
            }
            return Ok(());
        }
        Type::Applied(i) => match machine.m.applied[i] {
            Applied::Set(k) | Applied::Map(k, Type::Int) => {
                let set = matches!(machine.m.applied[i], Applied::Set(_));
                let default = if set { "false" } else { "absent" };
                let mut value = format!("((as const {}) {default})", machine.sort(ty)?);
                for _ in 0..limit {
                    let has = scalar(&mut machine.enc, types, Type::Bool)?;
                    let label = key(machine, k, types)?;
                    let cell = if set {
                        "true".into()
                    } else {
                        format!("(present {})", scalar(&mut machine.enc, types, Type::Int)?)
                    };
                    let added = format!("(store {value} {label} {cell})");
                    value = machine.bind(ty, ite(&has, &added, &value))?;
                }
                value
            }
            _ => return Err(unsupported("replay collection")),
        },
        _ => return Err(unsupported("replay parameter")),
    };
    writeln!(machine.enc.script, "(assert (= {v} {term}))").unwrap();
    Ok(())
}

fn representative(literals: &[String], id: i64) -> String {
    if let Some(text) = usize::try_from(id).ok().and_then(|i| literals.get(i)) {
        return text.clone();
    }
    let mut fresh = id.to_string();
    while literals.contains(&fresh) {
        fresh.insert(0, '#');
    }
    fresh
}

fn witness_value(
    machine: &Machine,
    t: Type,
    values: &mut impl Iterator<Item = Value>,
    limit: usize,
) -> Check<Value> {
    let m = machine.m;
    let missing = || unknown("invalid collection counterexample");
    match t {
        Type::Unit => Ok(Value::Unit),
        Type::Int | Type::Bool => values.next().ok_or_else(missing),
        Type::String => match values.next() {
            Some(Value::Int(id)) => Ok(Value::String(representative(&machine.literals, id))),
            _ => Err(missing()),
        },
        Type::Nominal(i) => {
            let d = &m.declarations[i];
            let Shape::Record(fs) = &d.shape else {
                return Err(missing());
            };
            let fields = fs
                .iter()
                .map(|(n, t)| Ok((n.text.clone(), witness_value(machine, *t, values, limit)?)))
                .collect::<Check<Vec<_>>>()?;
            Ok(m.model_record(d, fields))
        }
        Type::Applied(i) => match &m.applied[i] {
            Applied::Tuple(ts) => {
                let parts = ts
                    .iter()
                    .map(|ty| witness_value(machine, *ty, values, limit))
                    .collect::<Check<Vec<_>>>()?;
                Ok(m.tuple_value(t, parts))
            }
            Applied::Set(k) | Applied::Map(k, Type::Int) => {
                let set = matches!(m.applied[i], Applied::Set(_));
                // Supported keys have only scalar leaves and no nominal types.
                let paths = maps::KeyPaths::build(
                    *k,
                    &m.applied,
                    &HashMap::new(),
                    Span { start: 0, end: 0 },
                )
                .map_err(|_| missing())?;
                // Match SMT store semantics for repeated keys. Sets keep just
                // one instance and a later map store replaces the earlier cell.
                #[allow(clippy::mutable_key_type)]
                let mut entries = std::collections::BTreeMap::new();
                for _ in 0..limit {
                    let Some(Value::Bool(has)) = values.next() else {
                        return Err(missing());
                    };
                    let member = witness_value(machine, *k, values, limit)?;
                    let label = Module::key_components(&member, &paths);
                    let value = if set {
                        member
                    } else {
                        values.next().ok_or_else(missing)?
                    };
                    if has {
                        entries.insert(label, value);
                    }
                }
                if set {
                    return Ok(m.set_value(t, entries.into_values().collect()));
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
