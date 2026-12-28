use super::*;

/// A modular proof assumes these clauses only after this callee returns and
/// its release wrapper finishes. The source path distinguishes same-named exports.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct ReturnAssumption {
    pub callee: String,
    pub file: std::path::PathBuf,
    pub checks: Vec<Span>,
}

/// Result for one source declaration. Model values follow parameter order.
pub struct Report {
    pub function: String,
    pub model: Vec<(String, Value)>,
    pub status: &'static str,
    /// Machine-readable explanation for inconclusive or refuted outcomes.
    pub reason: Option<(&'static str, String)>,
    /// True only when the CLI can address this exact declaration by its source name.
    pub cli_entry: bool,
    pub diagnostic: Diagnostic,
    pub normal_return_assumptions: Vec<ReturnAssumption>,
    /// Runtime enforcement is separate from the outcome of symbolic verification.
    pub checks_preconditions: bool,
    pub checks_return_for_verified_callers: bool,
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
        Value::Aggregate(value) => {
            let fields = value
                .fields()
                .iter()
                .map(|(name, field)| (name.clone(), model_json(field)))
                .collect::<serde_json::Map<_, _>>();
            // A variant's payload can itself contain a field named "tag".
            match value.tag() {
                Some(tag) if fields.is_empty() => serde_json::json!({ "tag": tag }),
                Some(tag) => serde_json::json!({ "tag": tag, "fields": fields }),
                None => fields.into(),
            }
        }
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
    // A proof of one concrete instance cannot discharge a generic contract,
    // including the case where no caller requested a concrete instance.
    let outcome = if f.specialize {
        Outcome::Unknown("generic functions require instantiation".into())
    } else {
        cache::declared(cache, module, f)
    };
    let reason = match &outcome {
        Outcome::Proved => None,
        Outcome::Refuted { reason, .. } => Some(("counterexample", reason.clone())),
        Outcome::Unknown(why) => Some(("unknown", why.clone())),
        Outcome::Unsupported(why) => Some(("unsupported", why.clone())),
        Outcome::ToolError(why) => Some(("tool_error", why.clone())),
        Outcome::InvalidConfiguration(why) => Some(("invalid_configuration", (*why).into())),
        Outcome::Timeout => Some(("timeout", "solver timeout".into())),
    };
    let (status, code, span, mut message) = match outcome {
        Outcome::Proved => (
            "proved",
            "V0000",
            f.name.span,
            if f.requires.is_empty() {
                "proved for all typed inputs"
            } else if !f.checked_entry {
                "proved under the declared preconditions. Callers must validate them at runtime"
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
        Outcome::InvalidConfiguration(reason) => (
            "unknown",
            "V0002",
            f.name.span,
            format!("unknown: {reason}"),
        ),
        Outcome::Unknown(reason) | Outcome::Unsupported(reason) | Outcome::ToolError(reason) => (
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
            let assumption = ReturnAssumption {
                callee: name.to_owned(),
                file: source
                    .resolve(callee.name.span)
                    .map_or_else(|| source.path.clone(), |(file, _)| file.path.clone()),
                checks: callee
                    .ensures
                    .iter()
                    .map(|clause| {
                        source
                            .resolve(clause.span)
                            .map_or(clause.span, |(_, local)| local)
                    })
                    .collect(),
            };
            // Separate concrete instances can enforce the same source clause.
            if !normal_return_assumptions.contains(&assumption) {
                normal_return_assumptions.push(assumption);
            }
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
        function: name.into(),
        model,
        status,
        reason,
        cli_entry: f.name.text == name && (!module.project || f.public),
        diagnostic,
        normal_return_assumptions,
        checks_preconditions: f.checked_entry && !f.requires.is_empty(),
        checks_return_for_verified_callers: f.checked_return && !f.ensures.is_empty(),
    }
}

impl Module {
    pub fn verify_contracts(&self) -> Vec<Report> {
        let cache = std::cell::OnceCell::new();
        self.source_functions()
            .filter(|f| !f.requires.is_empty() || !f.ensures.is_empty())
            .map(|f| {
                report(
                    self,
                    f,
                    cache.get_or_init(|| cache::Cache::open(self)).as_ref(),
                )
            })
            .collect()
    }

    pub(crate) fn verify_packages(&mut self) -> std::result::Result<(), Box<Report>> {
        // Resolve all concrete calls before either mode of verification. Symbols
        // are unique across the graph. Only a call from a checked package into an
        // unchecked dependency can promote the latter's return boundary.
        let relied = self
            .source_functions()
            .filter(|f| f.checked_entry && f.inout.contains(&true))
            .flat_map(accounts::body_calls)
            .collect::<std::collections::HashSet<_>>();
        for dependency in &mut self.functions {
            if relied.contains(&dependency.name.text)
                && accounts::boundary(dependency)
                && !dependency.checked_entry
            {
                dependency.checked_return = true;
            }
        }
        // Reports are per source declaration. This flag describes retained
        // wrappers, independently of the template's own proof outcome.
        for (range, template) in &mut self.templates {
            template.checked_return = self.functions[range.clone()]
                .iter()
                .any(|f| f.checked_return);
        }
        // Check every source body in dependency order, including those without
        // clauses and templates with zero or several requested instances.
        let cache = std::cell::OnceCell::new();
        let mut assumptions = std::collections::BTreeMap::new();
        for f in self.source_functions().filter(|f| f.checked_entry) {
            let r = report(
                self,
                f,
                cache.get_or_init(|| cache::Cache::open(self)).as_ref(),
            );
            if r.status != "proved" {
                return Err(Box::new(r));
            }
            assumptions.insert(f.name.text.clone(), r.normal_return_assumptions);
        }
        self.proof_assumptions = assumptions;
        Ok(())
    }
}
