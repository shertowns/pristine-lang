use super::*;

/// A modular proof assumes these clauses only after this callee returns and
/// its release wrapper finishes. The source path distinguishes same-named exports.
#[derive(Debug, serde::Serialize)]
pub struct ReturnAssumption {
    pub callee: String,
    pub file: std::path::PathBuf,
    pub checks: Vec<Span>,
}

/// Result for one source declaration. Model values follow parameter order.
pub struct Report {
    pub endpoint: Option<guarantees::Endpoint>,
    pub function: String,
    pub model: Vec<(String, Value)>,
    pub status: &'static str,
    pub diagnostic: Diagnostic,
    pub normal_return_assumptions: Vec<ReturnAssumption>,
}

/// Machine-readable entry values from a reproduced counterexample.
pub fn model_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Unit => serde_json::Value::Null,
        Value::String(s) => s.clone().into(),
        Value::Bool(b) => (*b).into(),
        Value::Int(i) => (*i).into(),
        Value::Number(x) => (*x).into(),
        Value::Aggregate(tuple) if tuple.is_tuple() => {
            tuple.fields().iter().map(|(_, v)| model_json(v)).collect()
        }
        Value::Aggregate(record) => record
            .fields()
            .iter()
            .map(|(name, field)| (name.clone(), model_json(field)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Map(map) => map
            .entries
            .iter()
            .map(|(key, value)| {
                let parts: Vec<_> = key
                    .iter()
                    .map(|component| match component {
                        maps::Component::Text(s) => serde_json::json!(s),
                        maps::Component::Integer(n) => serde_json::json!(n),
                        _ => unreachable!("unsupported solver key"),
                    })
                    .collect();
                let key = if parts.len() == 1 {
                    parts[0].clone()
                } else {
                    parts.into()
                };
                serde_json::json!({"key": key, "value": model_json(value)})
            })
            .collect(),
        Value::Set(set) => set.members().iter().map(model_json).collect(),
        _ => unreachable!("unsupported solver model value"),
    }
}

fn report(module: &Module, f: &Function, cache: Option<&cache::Cache>) -> Report {
    let name = f.source.as_ref().map_or(f.name.text.as_str(), |s| {
        &s.text[f.name.span.start..f.name.span.end]
    });
    let mut attached = Vec::new();
    let mut model = Vec::new();
    let mut normal_return_assumptions = Vec::new();
    let (status, code, span, mut message) = match cache::declared(cache, module, f) {
        Outcome::Proved => (
            "proved",
            "V0000",
            f.name.span,
            if f.requires.is_empty() {
                "proved for all typed inputs"
            } else {
                "proved for typed inputs satisfying the declared preconditions"
            }
            .to_owned(),
        ),
        Outcome::Refuted {
            args,
            span,
            reason,
            also_false,
            ..
        } => {
            attached = also_false
                .into_iter()
                .map(|s| error("V0001", s, "postcondition false").at(&f.source))
                .collect();
            model = f
                .params
                .iter()
                .zip(args)
                .map(|((p, _), v)| (p.text.clone(), v))
                .collect();
            let inputs = model
                .iter()
                .map(|(p, v)| format!("{p}={v}"))
                .collect::<Vec<_>>()
                .join(", ");
            (
                "refuted",
                "V0001",
                span,
                format!("refuted by {name}({inputs}): {reason}"),
            )
        }
        Outcome::Unknown(reason) => (
            "unknown",
            "V0002",
            f.name.span,
            format!("unknown: {reason}"),
        ),
        Outcome::Timeout => ("timeout", "V0003", f.name.span, "solver timeout".into()),
    };
    if status == "proved" && f.checked_entry && f.inout.contains(&true) {
        let calls = accounts::body_calls(f).collect::<std::collections::HashSet<_>>();
        for callee in module
            .functions
            .iter()
            .filter(|g| g.checked_return && calls.contains(&g.name.text))
        {
            let source = callee
                .source
                .as_ref()
                .expect("checked dependency has a source file");
            let name = &source.text[callee.name.span.start..callee.name.span.end];
            normal_return_assumptions.push(ReturnAssumption {
                callee: name.to_owned(),
                file: source.path.clone(),
                checks: callee.ensures.iter().map(|clause| clause.span).collect(),
            });
        }
        for assumption in &normal_return_assumptions {
            let checks = assumption
                .checks
                .iter()
                .map(|s| format!("{}..{}", s.start, s.end))
                .collect::<Vec<_>>()
                .join(", ");
            write!(message, ", conditional on '{}' returning normally and passing its release postconditions at {} bytes {}",
                assumption.callee, assumption.file.display(), checks).unwrap();
        }
    }
    let mut diagnostic = error(code, span, format!("{name}: {message}")).at(&f.source);
    diagnostic.attached = attached;
    Report {
        endpoint: None,
        function: name.into(),
        model,
        status,
        diagnostic,
        normal_return_assumptions,
    }
}

impl Module {
    pub fn verify_contracts(&self) -> Vec<Report> {
        let cache = std::cell::OnceCell::new();
        let mut reports: Vec<_> = self
            .functions
            .iter()
            .filter(|f| {
                !f.name.text.starts_with(serve::TRANSITION_PREFIX)
                    && (!f.requires.is_empty() || !f.ensures.is_empty())
            })
            .map(|f| {
                report(
                    self,
                    f,
                    cache.get_or_init(|| cache::Cache::open(self)).as_ref(),
                )
            })
            .collect();
        reports.extend(self.verify_serves());
        reports
    }

    pub(crate) fn verify_serves(&self) -> Vec<Report> {
        let cache = std::cell::OnceCell::new();
        self.serves
            .iter()
            .map(|b| {
                let transition = b
                    .transition()
                    .and_then(|symbol| self.functions.iter().find(|f| f.name.text == symbol))
                    .filter(|f| !f.ensures.is_empty());
                let name = format!("serve {}", b.endpoint.text);
                let mut r = if let Some(f) = transition {
                    report(
                        self,
                        f,
                        cache.get_or_init(|| cache::Cache::open(self)).as_ref(),
                    )
                } else {
                    Report {
                        function: name.clone(),
                        status: "unestablished",
                        model: vec![],
                        normal_return_assumptions: vec![],
                        endpoint: None,
                        diagnostic: error(
                            "V0004",
                            b.endpoint.span,
                            "no declared endpoint transition contract",
                        )
                        .at(&self
                            .functions
                            .iter()
                            .find(|f| f.name.text == b.callback().text)
                            .unwrap()
                            .source),
                    }
                };
                let endpoint = guarantees::Endpoint::from_binding(self, b, transition, r.status);
                r.function = name;
                r.diagnostic.message = format!(
                    "{}\n{}",
                    r.diagnostic.message,
                    endpoint.readable(&b.endpoint.text)
                );
                r.endpoint = Some(endpoint);
                r
            })
            .collect()
    }

    pub(crate) fn verify_package(&mut self, offset: usize) -> std::result::Result<(), Box<Report>> {
        // Check every body, including functions without clauses. At an admitted
        // dependency call, the remaining obligations describe normal return.
        let relied = self.functions[offset..]
            .iter()
            .filter(|f| f.inout.contains(&true))
            .flat_map(accounts::body_calls)
            .collect::<std::collections::HashSet<_>>();
        for dependency in &mut self.functions[..offset] {
            if relied.contains(&dependency.name.text)
                && accounts::boundary(dependency)
                && !dependency.checked_entry
            {
                dependency.checked_return = true;
            }
        }
        for f in &mut self.functions[offset..] {
            // Endpoint eligibility is a proof premise. Ineligible requests still reach authorize.
            f.checked_entry = !f.name.text.starts_with(serve::TRANSITION_PREFIX);
        }
        let cache = cache::Cache::open(self);
        for f in &self.functions[offset..] {
            let r = report(self, f, cache.as_ref());
            if r.status != "proved" {
                return Err(Box::new(r));
            }
            self.proof_assumptions
                .insert(f.name.text.clone(), r.normal_return_assumptions);
        }

        Ok(())
    }
}
