//! Directional implication over contracts, independent of either implementation.
use super::*;
use crate::guarantees::{Clause, Export};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct Verdict {
    pub status: &'static str,
    pub reason: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub witness: BTreeMap<String, serde_json::Value>,
}

impl Verdict {
    pub(crate) fn new(status: &'static str, reason: impl Into<String>) -> Self {
        Self {
            status,
            reason: reason.into(),
            witness: BTreeMap::new(),
        }
    }
}

fn variable(s: &str) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// Recheck serialized source in the ordinary frontend. No saved SMT commands
// or backend-specific type IDs are accepted.
fn predicate(params: &[(String, String)], c: &Clause) -> Check<Module> {
    if params.len() > 65
        || c.text.len() > 8192
        || !c
            .text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" _()!<>=&|+-*".contains(&b))
    {
        return Err(unknown("outside linear int/bool contract fragment"));
    }
    let tokens =
        parse::contract_tokens(&c.text, 0, &[]).map_err(|_| unknown("invalid predicate tokens"))?;
    if tokens.len() > 128 {
        return Err(unknown("predicate token budget exceeded"));
    }
    let params = params
        .iter()
        .map(|(n, t)| {
            if !variable(n) || !matches!(t.as_str(), "int" | "bool") {
                return Err(unknown("unsupported parameter"));
            }
            Ok(format!("{n}: {t}"))
        })
        .collect::<Check<Vec<_>>>()?
        .join(", ");
    let module = compile(&format!("fn predicate({params}) -> bool {{ {} }}", c.text))
        .map_err(|_| unknown("predicate could not be rechecked in scalar fragment"))?;
    fn admitted(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Name(_) => true,
            ExprKind::Not(x) | ExprKind::Neg(x) => admitted(x),
            ExprKind::Bin(op, a, b) => {
                (!matches!(op, Op::Mul)
                    || matches!(a.kind, ExprKind::Int(_))
                    || matches!(b.kind, ExprKind::Int(_)))
                    && admitted(a)
                    && admitted(b)
            }
            _ => false,
        }
    }
    let body = &module.functions[0].body;
    if !body.statements.is_empty() || !body.value.as_deref().is_some_and(admitted) {
        return Err(unknown("outside linear int/bool contract fragment"));
    }
    Ok(module)
}

struct Predicates(Vec<Module>);
impl Predicates {
    fn new(params: &[(String, String)], clauses: &[Clause]) -> Check<Self> {
        if clauses.len() > 64 {
            return Err(unknown("clause budget exceeded"));
        }
        Ok(Self(
            clauses
                .iter()
                .map(|c| predicate(params, c))
                .collect::<Check<_>>()?,
        ))
    }

    fn encode(&self, enc: &mut Encoding, args: &[String]) -> Check<String> {
        let mut path = "true".to_owned();
        for module in &self.0 {
            let start = enc.failures.len();
            let term = enc.function(&module.functions[0], args, &path)?;
            let failures = enc.failures.split_off(start);
            path = enc.guard(
                &path,
                &format!("(and {term} (not (or false {})))", failures.join(" ")),
            )?;
        }
        Ok(path)
    }

    fn holds(&self, args: &[Value]) -> bool {
        self.0
            .iter()
            .all(|m| matches!(m.invoke(&m.functions[0], args), Ok(Value::Bool(true))))
    }
}

fn check(old: &Export, new: &Export) -> Check<Verdict> {
    let params = old
        .scalar_parameters
        .as_deref()
        .ok_or_else(|| unknown("unsupported parameter types"))?;
    if params.len() > 64
        || old.scalar_parameters != new.scalar_parameters
        || old.scalar_result != new.scalar_result
    {
        return Err(unknown("scalar signature differs or exceeds budget"));
    }
    let mut enc = Encoding::default();
    let mut types = Vec::new();
    let mut symbols = Vec::new();
    let mut names = Vec::new();
    fn declare(
        enc: &mut Encoding,
        types: &mut Vec<Type>,
        symbols: &mut Vec<String>,
        names: &mut Vec<String>,
        name: &str,
        t: &str,
    ) -> Check<()> {
        let ty = match t {
            "int" => Type::Int,
            "bool" => Type::Bool,
            _ => return Err(unknown("unsupported scalar")),
        };
        let sym = format!("p{}", types.len());
        writeln!(enc.script, "(declare-const {sym} {})", sort(ty)?).unwrap();
        if ty == Type::Int {
            writeln!(enc.script, "(assert {})", range(&sym)).unwrap();
        }
        symbols.push(sym);
        types.push(ty);
        names.push(name.into());
        Ok(())
    }
    for (name, t) in params {
        declare(&mut enc, &mut types, &mut symbols, &mut names, name, t)?;
    }
    let old_pre = Predicates::new(params, &old.requires)?;
    let new_pre = Predicates::new(params, &new.requires)?;
    let admitted = old_pre.encode(&mut enc, &symbols)?;
    let now = new_pre.encode(&mut enc, &symbols)?;
    fn witness(
        enc: &Encoding,
        q: String,
        types: &[Type],
        names: &[String],
        reason: &str,
        replay: impl FnOnce(&[Value]) -> bool,
    ) -> Check<Option<Verdict>> {
        if !solver::sat(&enc.script, &q)? {
            return Ok(None);
        }
        let model = solver::model(&enc.script, &q, types)?;
        if !replay(&model) {
            return Err(unknown("implication counterexample did not replay"));
        }
        let mut verdict = Verdict::new("incompatible", reason);
        verdict.witness = names
            .iter()
            .cloned()
            .zip(model.into_iter().map(|v| match v {
                Value::Int(n) => n.into(),
                Value::Bool(b) => b.into(),
                _ => unreachable!(),
            }))
            .collect();
        Ok(Some(verdict))
    }
    if let Some(v) = witness(
        &enc,
        format!("(and {admitted} (not {now}))"),
        &types,
        &names,
        "an input admitted by the old preconditions fails the new preconditions",
        |m| old_pre.holds(m) && !new_pre.holds(m),
    )? {
        return Ok(v);
    }
    if !solver::sat(&enc.script, &admitted)? {
        return Err(unknown("old preconditions have no admitted input"));
    }
    if !old.ensures.is_empty() {
        let t = old
            .scalar_result
            .as_ref()
            .ok_or_else(|| unknown("unsupported result type"))?;
        let mut full = params.to_vec();
        full.push(("result".into(), t.clone()));
        declare(&mut enc, &mut types, &mut symbols, &mut names, "result", t)?;
        let new_post = Predicates::new(&full, &new.ensures)?;
        let old_post = Predicates::new(&full, &old.ensures)?;
        let provided = new_post.encode(&mut enc, &symbols)?;
        let required = old_post.encode(&mut enc, &symbols)?;
        if let Some(v) = witness(
            &enc,
            format!("(and {admitted} {provided} (not {required}))"),
            &types,
            &names,
            "a normal return allowed by the new contract violates the old guarantee",
            |m| old_pre.holds(&m[..params.len()]) && new_post.holds(m) && !old_post.holds(m),
        )? {
            return Ok(v);
        }
    }
    Ok(Verdict::new("compatible","old entry implies new entry, and new normal-return obligations imply old obligations on old inputs"))
}

pub(crate) fn compare(old: &Export, new: &Export) -> Verdict {
    match check(old, new) {
        Ok(v) => v,
        Err(Outcome::Timeout) => Verdict::new("unestablished", "solver timeout"),
        Err(Outcome::Unknown(reason)) => Verdict::new("unestablished", reason),
        Err(_) => unreachable!(),
    }
}
