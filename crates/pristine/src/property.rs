//! Both runners consume the same generated domains and rows of indices. Only
//! execution of the property and its candidate shrinks happens on the backend.
use super::*;
use std::collections::HashMap;
use std::fmt::Write;

pub const DEFAULT_PROPERTY_SEED: u64 = 1;

pub(super) fn validate(
    ty: Type,
    name: &Name,
    declarations: &HashMap<usize, Declaration>,
    applied: &[Applied],
) -> Result<()> {
    fn unsupported(
        ty: Type,
        declarations: &HashMap<usize, Declaration>,
        applied: &[Applied],
        ancestors: &mut Vec<usize>,
    ) -> Option<String> {
        match ty {
            Type::Unit
            | Type::Bool
            | Type::String
            | Type::Number
            | Type::Refined(_)
            | Type::Int
            | Type::I32
            | Type::U32 => None,
            Type::Nominal(id) => {
                let decl = &declarations[&id];
                if let Shape::Record(fields) = &decl.shape {
                    if !decl.resource && !ancestors.contains(&id) {
                        ancestors.push(id);
                        let reason = fields.iter().find_map(|(n, t)| {
                            unsupported(*t, declarations, applied, ancestors)
                                .map(|why| format!("{}.{} contains {why}", decl.name.text, n.text))
                        });
                        ancestors.pop();
                        return reason;
                    }
                }
                Some(decl.name.text.clone())
            }
            Type::Applied(id) => Some(format!("{:?}", applied[id])),
            _ => Some(format!("{ty:?}")),
        }
    }
    if let Some(reason) = unsupported(ty, declarations, applied, &mut Vec::new()) {
        return Err(error(
            "E0250",
            name.span,
            format!("no property generator for '{}': {reason}", name.text),
        ));
    }
    Ok(())
}

// SplitMix64. All overflow is explicitly modulo 2^64.
pub(crate) struct Random(pub(crate) u64);
impl Random {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let x = self.0;
        let x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        let x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
        x ^ (x >> 31)
    }
}

// Order-preserving binary64 encoding, including both signed zeros.
const SIGN: u64 = 1 << 63;
fn key(x: f64) -> u64 {
    let b = x.to_bits();
    if b & SIGN == 0 {
        b ^ SIGN
    } else {
        !b
    }
}
fn float(k: u64) -> f64 {
    f64::from_bits(if k & SIGN == 0 { !k } else { k ^ SIGN })
}
fn domain(ty: Type, rng: &mut Random) -> Vec<Value> {
    match ty {
        Type::Unit => vec![Value::Unit],
        Type::Bool => vec![Value::Bool(false), Value::Bool(true)],
        Type::String => {
            let mut s = vec![String::new(), "a".into(), "雪".into(), "\0".into()];
            for _ in 0..12 {
                let len = 1 + rng.next() % 16;
                s.push(
                    (0..len)
                        .map(|_| (b'a' + (rng.next() % 26) as u8) as char)
                        .collect(),
                );
            }
            s.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
            s.dedup();
            s.into_iter().map(Value::String).collect()
        }
        Type::Int | Type::I32 | Type::U32 => {
            let (lo, hi) = match ty {
                Type::I32 => (i32::MIN as i64, i32::MAX as i64),
                Type::U32 => (0, u32::MAX as i64),
                _ => (-MAX_INT, MAX_INT),
            };
            let mut v = vec![lo, lo + 1, hi - 1, hi];
            v.extend((-8..=8).filter(|n| lo <= *n && *n <= hi));
            for _ in 0..16 {
                v.push(lo + (rng.next() % (hi - lo + 1) as u64) as i64);
            }
            v.sort_by_key(|x| (x.unsigned_abs(), *x));
            v.dedup();
            v.into_iter()
                .map(|x| match ty {
                    Type::I32 => Value::I32(x as i32),
                    Type::U32 => Value::U32(x as u32),
                    _ => Value::Int(x),
                })
                .collect()
        }
        Type::Number | Type::Refined(_) => {
            let (lo, hi) = if let Type::Refined(b) = ty {
                (b.lower(), b.upper())
            } else {
                (-f64::MAX, f64::MAX)
            };
            let mut v = vec![
                lo,
                hi,
                lo.next_up(),
                hi.next_down(),
                -1.,
                1.,
                0.,
                -0.,
                f64::from_bits(1),
                -f64::from_bits(1),
            ];
            let start = key(if lo == 0. { -0. } else { lo });
            let end = key(if hi == 0. { 0. } else { hi });
            for _ in 0..16 {
                v.push(float(start + rng.next() % (end - start + 1)));
            }
            v.retain(|x| lo <= *x && *x <= hi);
            v.sort_by(|a, b| a.abs().total_cmp(&b.abs()).then(a.total_cmp(b)));
            v.dedup_by_key(|x| x.to_bits());
            v.into_iter().map(Value::Number).collect()
        }
        _ => unreachable!("checked property parameter"),
    }
}

enum Input {
    Leaf(usize),
    Record(usize, String, Vec<(String, Input)>),
}
impl Input {
    fn build(m: &Module, ty: Type, pools: &mut Vec<Vec<Value>>, rng: &mut Random) -> Self {
        if let Type::Nominal(id) = ty {
            let d = &m.declarations[id];
            let Shape::Record(fields) = &d.shape else {
                unreachable!()
            };
            // Assign generator slots in declaration order. Render the resulting
            // record in the same canonical field order as the evaluator.
            let mut members = fields
                .iter()
                .map(|(n, t)| (n.text.clone(), Self::build(m, *t, pools, rng)))
                .collect::<Vec<_>>();
            members.sort_by(|a, b| a.0.cmp(&b.0));
            return Self::Record(id, d.name.text.clone(), members);
        }
        pools.push(domain(ty, rng));
        Self::Leaf(pools.len() - 1)
    }
    fn value(&self, m: &Module, pools: &[Vec<Value>], row: &[usize]) -> Value {
        match self {
            Self::Leaf(i) => pools[*i][row[*i]].clone(),
            Self::Record(id, _, fs) => m.model_record(
                &m.declarations[*id],
                fs.iter()
                    .map(|(n, v)| (n.clone(), v.value(m, pools, row)))
                    .collect(),
            ),
        }
    }
    fn luau(&self, display: bool) -> String {
        match self {
            Self::Leaf(i) => format!(
                "{}[{}][row[{}]]",
                if display { "labels" } else { "values" },
                i + 1,
                i + 1
            ),
            Self::Record(_, name, fs) if display => luau_named_list(
                &format!("{name} {{ "),
                fs.iter().map(|(n, v)| (n.as_str(), v)),
                " }",
            ),
            Self::Record(id, _, fs) => format!(
                "seal({id}, {{{}}})",
                fs.iter()
                    .map(|(n, v)| format!("f_{n} = {}", v.luau(false)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}
fn label(v: &Value) -> String {
    match v {
        Value::String(s) => format!("{s:?}"),
        Value::Number(x) if *x != 0. && (x.abs() < 1e-4 || x.abs() >= 1e16) => format!("{x:e}"),
        Value::Aggregate(a) => format!(
            "{} {{ {} }}",
            a.name(),
            a.fields()
                .iter()
                .map(|(n, v)| format!("{n} = {}", label(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => v.to_string(),
    }
}

// This mirrors validate() above. Keep numeric widths, unit and record names
// explicit, including in nested records. JSON numbers are exact for Pristine
// integers, and serde_json round-trips the finite binary64 generator domain.
fn typed(v: &Value) -> serde_json::Value {
    use serde_json::json;
    let (ty, value) = match v {
        Value::Unit => ("unit", serde_json::Value::Null),
        Value::Bool(v) => ("bool", json!(v)),
        Value::Int(v) => ("int", json!(v)),
        Value::I32(v) => ("i32", json!(v)),
        Value::U32(v) => ("u32", json!(v)),
        Value::Number(v) => ("number", json!(v)),
        Value::String(v) => ("string", json!(v)),
        Value::Aggregate(v) => (
            v.name(),
            v.fields()
                .iter()
                .map(|(name, value)| (name.clone(), typed(value)))
                .collect(),
        ),
        _ => unreachable!("checked property parameter"),
    };
    json!({ "type": ty, "value": value })
}

pub(super) struct Cases {
    inputs: Vec<Input>,
    pools: Vec<Vec<Value>>,
    rows: Vec<Vec<usize>>,
}
impl Cases {
    pub(super) fn trial_count(&self) -> usize {
        self.rows.len()
    }

    pub fn new(m: &Module, params: &[(Name, Type)], seed: u64) -> Self {
        let mut rng = Random(seed);
        let mut pools = Vec::new();
        let inputs = params
            .iter()
            .map(|(_, ty)| Input::build(m, *ty, &mut pools, &mut rng))
            .collect();
        let width = pools.iter().map(Vec::len).max().unwrap_or(1);
        // Descending sweep covers every leaf candidate before mixed rows.
        let mut rows: Vec<_> = (0..width)
            .map(|n| pools.iter().map(|p| p.len() - 1 - n % p.len()).collect())
            .collect();
        if !pools.is_empty() {
            for _ in 0..32 {
                rows.push(
                    pools
                        .iter()
                        .map(|p| (rng.next() % p.len() as u64) as usize)
                        .collect(),
                );
            }
        }
        Self {
            inputs,
            pools,
            rows,
        }
    }
    pub fn inputs_json(
        &self,
        m: &Module,
        params: &[(Name, Type)],
        row: &[usize],
    ) -> Option<serde_json::Value> {
        if self.pools.len() != row.len()
            || self.pools.iter().zip(row).any(|(pool, &i)| i >= pool.len())
        {
            return None;
        }
        Some(
            params
                .iter()
                .zip(&self.inputs)
                .map(|((name, _), input)| {
                    (name.text.clone(), typed(&input.value(m, &self.pools, row)))
                })
                .collect(),
        )
    }

    pub fn check(
        &self,
        m: &Module,
        t: &Test,
        seed: u64,
        witness: Option<&mut Option<serde_json::Value>>,
        mut run: impl FnMut(Vec<Value>) -> Result<()>,
    ) -> Result<()> {
        let values = |row: &[usize]| {
            self.inputs
                .iter()
                .map(|v| v.value(m, &self.pools, row))
                .collect::<Vec<_>>()
        };
        for row in &self.rows {
            let Err(mut failure) = run(values(row)) else {
                continue;
            };
            let mut row = row.clone();
            loop {
                let mut changed = false;
                for i in 0..row.len() {
                    let old = row[i];
                    for j in 0..old {
                        row[i] = j;
                        if run(values(&row)).is_err_and(|d| {
                            d.code == failure.code
                                && d.span == failure.span
                                && d.message == failure.message
                                && d.source.as_ref().map(|s| &s.path)
                                    == failure.source.as_ref().map(|s| &s.path)
                        }) {
                            changed = true;
                            break;
                        }
                        row[i] = old;
                    }
                }
                if !changed {
                    break;
                }
            }
            if let Some(inputs) = witness {
                *inputs = self.inputs_json(m, t.params.as_ref().unwrap(), &row);
                return Err(failure);
            }
            let args = t
                .params
                .as_ref()
                .unwrap()
                .iter()
                .zip(values(&row))
                .map(|((n, _), v)| format!("{} = {}", n.text, label(&v)))
                .collect::<Vec<_>>()
                .join(", ");
            let file = t.source.as_ref().map(|s| s.path.as_path());
            let heading = heading(t, seed, file_location(file, t.name.span.start));
            failure.message = format!("{}; {heading} ({args})", failure.message);
            return Err(failure);
        }
        Ok(())
    }
    pub fn emit_bindings(&self, params: &[(Name, Type)], out: &mut String) {
        for ((n, ty), v) in params.iter().zip(&self.inputs) {
            writeln!(out, "local v_{}: {} = {}", n.text, ty.luau(), v.luau(false)).unwrap();
        }
    }

    pub fn emit(
        &self,
        t: &Test,
        seed: u64,
        location: Option<String>,
        body: &str,
        out: &mut String,
        structured: bool,
    ) -> usize {
        let params = t.params.as_ref().unwrap();
        out.push_str("do\n");
        for (name, ty, display) in [("values", "any", false), ("labels", "string", true)] {
            if structured && display {
                continue;
            }
            writeln!(out, "local {name}: {{{{{ty}}}}} = {{").unwrap();
            for pool in &self.pools {
                let cells = pool
                    .iter()
                    .map(|v| {
                        if display {
                            strings::luau_literal(&label(v))
                        } else {
                            v.luau_literal(&[])
                        }
                    })
                    .collect::<Vec<_>>();
                writeln!(out, "    {{{}}},", cells.join(", ")).unwrap();
            }
            out.push_str("}\n");
        }
        out.push_str("local function trial(row: {number}): boolean\n");
        let body_start = out.len();
        out.push_str(body);
        out.push_str("return true\nend\nlocal rows: {{number}} = {\n");
        for row in &self.rows {
            writeln!(
                out,
                "    {{{}}},",
                row.iter()
                    .map(|n| (n + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .unwrap();
        }
        out.push_str("}\n");
        out.push_str(include_str!("property.luau"));
        if structured {
            // Report the selected pool entries directly. The human-readable
            // property heading can contain arbitrary strings and delimiters.
            out.push_str("        __pr_row = table.concat(row, ',')\n        error(failure, 0)\n    end\nend\nend\n");
            return body_start;
        }
        let location = location.unwrap_or_else(|| {
            let file = t.source.as_ref().and_then(|s| s.path.file_name());
            file_location(file.map(std::path::Path::new), t.name.span.start)
        });
        let msg = luau_named_list(
            &format!("{} (", heading(t, seed, location)),
            params
                .iter()
                .zip(&self.inputs)
                .map(|((n, _), v)| (n.text.as_str(), v)),
            "): ",
        );
        writeln!(
            out,
            "        error({msg} .. tostring(failure), 0)\n    end\nend\nend"
        )
        .unwrap();
        body_start
    }
}

fn luau_named_list<'a>(
    prefix: &str,
    items: impl IntoIterator<Item = (&'a str, &'a Input)>,
    suffix: &str,
) -> String {
    let mut parts = vec![strings::luau_literal(prefix)];
    for (i, (n, v)) in items.into_iter().enumerate() {
        parts.push(strings::luau_literal(&format!(
            "{}{n} = ",
            if i == 0 { "" } else { ", " }
        )));
        parts.push(v.luau(true));
    }
    parts.push(strings::luau_literal(suffix));
    parts.join(" .. ")
}

fn file_location(file: Option<&std::path::Path>, byte: usize) -> String {
    match file {
        Some(file) => format!("{} byte {byte}", file.display()),
        None => format!("byte {byte}"),
    }
}

fn heading(t: &Test, seed: u64, location: String) -> String {
    format!("property {:?} at {location} seed {seed}", t.name.text)
}
