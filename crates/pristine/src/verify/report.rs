use super::*;

/// Result for one source declaration. Model values follow parameter order.
pub struct Report {
    pub function: String,
    pub model: Vec<(String, Value)>,
    pub status: &'static str,
    pub diagnostic: Diagnostic,
}

fn report(module: &Module, f: &Function) -> Report {
    let name = f.source.as_ref().map_or(f.name.text.as_str(), |s| {
        &s.text[f.name.span.start..f.name.span.end]
    });
    let mut model = Vec::new();
    let (status, code, span, message) = match declared(module, f) {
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
            args, span, reason, ..
        } => {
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
    Report {
        function: name.into(),
        model,
        status,
        diagnostic: error(code, span, format!("{name}: {message}")).at(&f.source),
    }
}

impl Module {
    pub fn verify_contracts(&self) -> Vec<Report> {
        self.functions
            .iter()
            .filter(|f| !f.requires.is_empty() || !f.ensures.is_empty())
            .map(|f| report(self, f))
            .collect()
    }

    pub(crate) fn verify_package(&mut self) -> std::result::Result<(), Box<Report>> {
        // Even a function without clauses must be total on typed inputs.
        for f in &self.functions {
            let r = report(self, f);
            if r.status != "proved" {
                return Err(Box::new(r));
            }
        }
        for f in &mut self.functions {
            f.checked_entry = true;
        }
        Ok(())
    }
}
