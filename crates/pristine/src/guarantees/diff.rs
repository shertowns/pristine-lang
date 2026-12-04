use super::*;
use crate::verify::compatibility::{self, Verdict};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct Change {
    pub name: String,
    pub aspect: &'static str,
    pub before: Value,
    pub after: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed_clauses: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added_clauses: Vec<String>,
}

#[derive(Serialize)]
pub struct Diff {
    pub changes: Vec<Change>,
    pub compatibility: BTreeMap<String, Verdict>,
}

fn texts(clauses: &[Clause]) -> Vec<&str> {
    clauses.iter().map(|c| c.text.as_str()).collect()
}

fn assumptions(f: &Export) -> Value {
    f.normal_return_assumptions
        .iter()
        .map(|a| {
            json!({
                "callee":a.callee,"file":a.source.file,"checks":a.checks.iter().map(|c|json!({
                    "file":c.source.file,"text":c.text,"evidence":c.evidence
                })).collect::<Vec<_>>()
            })
        })
        .collect()
}

impl Diff {
    fn change(&mut self, name: &str, aspect: &'static str, before: Value, after: Value) {
        if before != after {
            self.changes.push(Change {
                name: name.into(),
                aspect,
                before,
                after,
                removed_clauses: Vec::new(),
                added_clauses: Vec::new(),
            });
        }
    }

    fn clauses(&mut self, name: &str, label: &'static str, old: &[Clause], new: &[Clause]) {
        let before = texts(old);
        let after = texts(new);
        if before == after {
            return;
        }
        fn excess(from: &[&str], other: &[&str]) -> Vec<String> {
            let mut counts = BTreeMap::new();
            for text in other {
                *counts.entry(*text).or_insert(0usize) += 1;
            }
            from.iter()
                .filter_map(|text| {
                    let count = counts.entry(*text).or_default();
                    if *count == 0 {
                        Some((*text).to_owned())
                    } else {
                        *count -= 1;
                        None
                    }
                })
                .collect()
        }
        self.changes.push(Change {
            name: name.into(),
            aspect: label,
            before: json!(before),
            after: json!(after),
            removed_clauses: excess(&before, &after),
            added_clauses: excess(&after, &before),
        });
    }

    pub fn readable(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for c in &self.changes {
            if !c.removed_clauses.is_empty() || !c.added_clauses.is_empty() {
                for text in &c.removed_clauses {
                    writeln!(out, "{} removed {} {}", c.name, c.aspect, text).unwrap();
                }
                for text in &c.added_clauses {
                    writeln!(out, "{} added {} {}", c.name, c.aspect, text).unwrap();
                }
                continue;
            }
            writeln!(
                out,
                "{} {}\n  - {}\n  + {}",
                c.name, c.aspect, c.before, c.after
            )
            .unwrap();
        }
        for (name, v) in &self.compatibility {
            writeln!(out, "{name}: {} — {}", v.status, v.reason).unwrap();
            if !v.witness.is_empty() {
                writeln!(out, "  witness {}", json!(v.witness)).unwrap();
            }
        }
        if self.changes.is_empty() {
            out.push_str("No public contract or evidence changes.\n");
        }
        out
    }
}

pub fn compare(old: &Summary, new: &Summary) -> Diff {
    let mut diff = Diff {
        changes: vec![],
        compatibility: BTreeMap::new(),
    };
    for name in old
        .functions
        .keys()
        .chain(new.functions.keys())
        .collect::<BTreeSet<_>>()
    {
        let (Some(a), Some(b)) = (old.functions.get(name), new.functions.get(name)) else {
            let previous = old.functions.get(name);
            diff.change(
                name,
                "export",
                json!(previous.map(|f| &f.signature)),
                json!(new.functions.get(name).map(|f| &f.signature)),
            );
            diff.compatibility.insert(
                name.clone(),
                if previous.is_some() {
                    Verdict::new("incompatible", "public function removed")
                } else {
                    Verdict::new("added", "new public function")
                },
            );
            continue;
        };
        let start = diff.changes.len();
        let interface = |f: &Export| json!({"signature":f.signature,"resolved_types":f.resolved_types,"invocation":f.invocation,"context":f.context,"authority":f.authority,"scalar_parameters":f.scalar_parameters,"scalar_result":f.scalar_result});
        diff.change(name, "callable interface", interface(a), interface(b));
        let interface_changed = start != diff.changes.len();
        let helpers = |f: &Export| {
            f.clause_helpers.iter().map(|(name, c)| (name.clone(), c.text.clone())).collect::<BTreeMap<_, _>>()
        };
        let old_helpers = helpers(a);
        let new_helpers = helpers(b);
        let helpers_changed = old_helpers != new_helpers;
        diff.change(name, "contract helper definitions", json!(old_helpers), json!(new_helpers));
        let mut evidence_changed = false;
        for (label, evidence_label, old, new) in [
            (
                "requires",
                "precondition evidence",
                &a.requires,
                &b.requires,
            ),
            ("ensures", "normal-return evidence", &a.ensures, &b.ensures),
        ] {
            diff.clauses(name, label, old, new);
            let evidence = |cs: &[Clause]| {
                cs.iter()
                    .map(|c| c.evidence.clone())
                    .collect::<BTreeSet<_>>()
            };
            if !old.is_empty() && !new.is_empty() && evidence(old) != evidence(new) {
                evidence_changed = true;
                diff.change(
                    name,
                    evidence_label,
                    json!(evidence(old)),
                    json!(evidence(new)),
                );
            }
        }
        let assumptions_start = diff.changes.len();
        diff.change(name, "proof assumptions", assumptions(a), assumptions(b));
        let elisions = |f: &Export| {
            f.release_elisions.iter().map(|s|json!({
            "operation":s.operation,"expression":s.expression,"input_range":s.input_range,"result_range":s.result_range,
            "premises":s.premises.iter().map(|p|json!({"evidence":p.evidence,"text":p.text})).collect::<Vec<_>>()
        })).collect::<Value>()
        };
        diff.change(name, "release check elisions", elisions(a), elisions(b));
        evidence_changed |= assumptions_start != diff.changes.len();
        if start == diff.changes.len() {
            continue;
        }
        let constraint = "type_parameter_requires_dense_element";
        let mut verdict = if a.signature == b.signature
            && a.resolved_types["bound"].is_null()
            && a.resolved_types[constraint] == false
            && b.resolved_types[constraint] == true
        {
            Verdict::new("incompatible", "optional type arguments are no longer admitted")
        } else if interface_changed {
            Verdict::new("unestablished", "callable interface changed")
        } else if helpers_changed {
            Verdict::new("unestablished", "a function used in the public contract changed")
        } else {
            compatibility::compare(a, b)
        };
        if evidence_changed && verdict.status == "compatible" {
            verdict = Verdict::new(
                "unestablished",
                "declared clauses are compatible, but their evidence or proof assumptions changed",
            );
        }
        diff.compatibility.insert(name.clone(), verdict);
    }
    for key in old
        .endpoints
        .keys()
        .chain(new.endpoints.keys())
        .collect::<BTreeSet<_>>()
    {
        let name = format!("serve {key}");
        let evidence = |e: &Endpoint| {
            let callbacks = e
                .callbacks
                .iter()
                .map(|(role, c)| (role, &c.text))
                .collect::<BTreeMap<_, _>>();
            let helpers = e
                .clause_helpers
                .iter()
                .map(|(name, c)| (name, &c.text))
                .collect::<BTreeMap<_, _>>();
            json!({
                "backend": e.backend,
                "schema": e.schema.text,
                "schema_file": e.schema.source.file,
                "callbacks": callbacks,
                "callback_types": e.callback_types,
                "clause_helpers": helpers,
                "transition_status": e.transition_status,
                "sender_identity": e.sender_identity,
                "publication": e.publication
            })
        };
        let a = old.endpoints.get(key);
        let b = new.endpoints.get(key);
        let start = diff.changes.len();
        diff.change(
            &name,
            "endpoint evidence",
            json!(a.map(evidence)),
            json!(b.map(evidence)),
        );
        diff.clauses(
            &name,
            "requires",
            a.map_or(&[], |e| e.requires.as_slice()),
            b.map_or(&[], |e| e.requires.as_slice()),
        );
        diff.clauses(
            &name,
            "ensures",
            a.map_or(&[], |e| e.ensures.as_slice()),
            b.map_or(&[], |e| e.ensures.as_slice()),
        );
        if diff.changes.len() != start {
            diff.compatibility.insert(
                name,
                Verdict::new("unestablished", "endpoint contract or evidence changed"),
            );
        }
    }
    for key in old
        .trusted_native
        .keys()
        .chain(new.trusted_native.keys())
        .collect::<BTreeSet<_>>()
    {
        let native = |s: &Summary| {
            s.trusted_native.get(key).map(|n|json!({"signature":n.signature,"resolved_types":n.resolved_types,"reviewed_modules":n.reviewed_modules,"reviewed_code_sha256":n.reviewed_code_sha256,"evidence":n.evidence}))
        };
        let start = diff.changes.len();
        diff.change(
            key,
            "trusted native promise",
            json!(native(old)),
            json!(native(new)),
        );
        if start != diff.changes.len() {
            diff.compatibility.insert(
                key.clone(),
                Verdict::new("unestablished", "reviewed native evidence changed"),
            );
        }
    }
    diff
}
