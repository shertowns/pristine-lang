//! Versioned public contract snapshots. Source coordinates are metadata.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

mod diff;
mod endpoints;
pub use endpoints::Endpoint;
mod types;
pub use diff::compare;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub file: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clause {
    pub text: String,
    pub evidence: String,
    pub source: Source,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Assumption {
    pub callee: String,
    pub source: Source,
    pub checks: Vec<Clause>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Elision {
    pub operation: String,
    pub expression: String,
    pub source: Source,
    pub input_range: [i64; 2],
    pub result_range: [i64; 2],
    pub premises: Vec<Clause>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Export {
    #[serde(default)]
    pub clause_helpers: BTreeMap<String, Clause>,
    pub resolved_types: serde_json::Value,
    pub release_elisions: Vec<Elision>,
    pub signature: String,
    pub invocation: Vec<String>,
    pub context: String,
    pub authority: Vec<String>,
    pub source: Source,
    pub requires: Vec<Clause>,
    pub ensures: Vec<Clause>,
    pub normal_return_assumptions: Vec<Assumption>,
    // Only types admitted by the version-comparison solver.
    pub scalar_parameters: Option<Vec<(String, String)>>,
    pub scalar_result: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NativePromise {
    pub resolved_types: serde_json::Value,
    pub signature: String,
    pub evidence: String,
    pub source: Source,
    pub reviewed_code_sha256: String,
    pub reviewed_modules: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Summary {
    pub format: String,
    pub functions: BTreeMap<String, Export>,
    #[serde(default)]
    pub endpoints: BTreeMap<String, Endpoint>,
    pub trusted_native: BTreeMap<String, NativePromise>,
}

const FORMAT: &str = "pristine-public-guarantees-v1";

fn canonical(module: &Module, src: &SourceFile, span: Span) -> String {
    let shifts = module.right_shifts.get(&src.path).map(Vec::as_slice).unwrap_or_default();
    let words = parse::contract_tokens(&src.text[span.start..span.end], span.start, shifts)
        .expect("checked source fragment");
    let mut out = String::new();
    let mut previous: &str = "";
    for word in words {
        let call_paren =
            word == "(" && previous.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        if !out.is_empty()
            && !call_paren
            && !matches!(word, ")" | "]" | "," | ":" | "." | "::")
            && !matches!(previous, "(" | "[" | "." | "::")
        {
            out.push(' ');
        }
        out.push_str(word);
        previous = word;
    }
    out
}

fn location(file: &str, span: Span) -> Source {
    Source {
        file: file.into(),
        start: span.start,
        end: span.end,
    }
}

fn clause(module: &Module, src: &SourceFile, file: &str, span: Span, evidence: &str) -> Clause {
    Clause {
        text: canonical(module, src, span),
        evidence: evidence.into(),
        source: location(file, span),
    }
}

fn helper_definitions(
    m: &Module,
    f: &Function,
    files: &BTreeMap<PathBuf, String>,
) -> BTreeMap<String, Clause> {
    let mut clause_helpers = BTreeMap::new();
    let mut work: Vec<_> = f
        .references
        .iter()
        .filter(|(site, _)| {
            f.requires
                .iter()
                .chain(&f.ensures)
                .any(|e| e.span.start <= site.start && site.end <= e.span.end)
        })
        .map(|(_, name)| name)
        .collect();
    while let Some(symbol) = work.pop() {
        let helper = m.functions.iter().find(|f| f.name.text == *symbol).unwrap();
        let src = helper.source.as_ref().unwrap();
        let file = &files[&src.path];
        let key = format!(
            "{file}::{}",
            &src.text[helper.name.span.start..helper.name.span.end]
        );
        if clause_helpers.contains_key(&key) {
            continue;
        }
        let span = Span {
            start: helper.name.span.start,
            end: helper.body.span.end.max(helper.signature_end),
        };
        clause_helpers.insert(
            key,
            clause(m, src, file, span, "source definition used by clause"),
        );
        work.extend(helper.references.iter().map(|(_, name)| name));
    }
    clause_helpers
}

fn scalar(ty: Type) -> Option<String> {
    match ty {
        Type::Int => Some("int".into()),
        Type::Bool => Some("bool".into()),
        _ => None,
    }
}

// Name package sources by their import route, even for cached git checkouts.
pub(crate) fn source_names(
    graph: &packages::Resolution,
    dir: &Path,
    prefix: String,
    names: &mut BTreeMap<PathBuf, String>,
    order: &mut Vec<PathBuf>,
) {
    if names.contains_key(&dir.join("src/lib.pr")) {
        return;
    }
    names.insert(dir.join("src/lib.pr"), format!("{prefix}src/lib.pr"));
    for (alias, path) in &graph.packages[dir].dependencies {
        source_names(graph, path, format!("{prefix}{alias}/"), names, order);
    }
    order.push(dir.join("src/lib.pr"));
}

pub fn generate(path: &Path) -> std::result::Result<Summary, project::InputError> {
    let mut files = BTreeMap::new();
    let mut order = Vec::new();
    let mut nominal_files = BTreeMap::new();
    let (module, sites) = if path.is_dir() {
        let graph = packages::resolve(path, false).map_err(project::InputError::Load)?;
        source_names(&graph, &graph.root, String::new(), &mut files, &mut order);
        let (module, ranges) = project::compile_graph(&graph)?;
        for (dir, range) in &ranges {
            for id in range.clone() {
                nominal_files.insert(id, files[&dir.join("src/lib.pr")].clone());
            }
        }
        let part = placement::Part::for_root_report(
            &graph.packages[&graph.root],
            ranges.into_values().collect(),
        );
        let (_, _, sites, _) = module
            .emit_reported(EmitTarget::Module, None, Some(&part), true, false)
            .map_err(project::InputError::Source)?;
        (module, sites)
    } else {
        files.insert(
            path.into(),
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
        );
        order.push(path.into());
        let module = project::compile_input(path)?;
        for id in 0..module.declarations.len() {
            nominal_files.insert(id, "src".into());
        }
        let (_, sites) = module
            .emit_with_check_report(EmitTarget::Module, None)
            .map_err(project::InputError::Source)?;
        (module, sites)
    };
    let sources: BTreeMap<_, _> = module
        .functions
        .iter()
        .filter_map(|f| f.source.as_ref())
        .map(|s| (s.path.clone(), s.clone()))
        .collect();
    let type_sources = types::TypeSources {
        nominal_files,
        packages: order
            .iter()
            .map(|p| (files[p].clone(), sources.get(p).cloned()))
            .collect(),
    };
    let mut summary = Summary {
        format: FORMAT.into(),
        endpoints: module.serves.iter().zip(module.verify_serves())
            .map(|(binding, report)| (binding.endpoint.text.clone(), report.endpoint.unwrap()))
            .collect(),
        functions: BTreeMap::new(),
        trusted_native: BTreeMap::new(),
    };
    for f in module.functions.iter().filter(|f| f.public || f.native) {
        let src = f.source.as_ref().unwrap();
        let file = &files[&src.path];
        let name = &src.text[f.name.span.start..f.name.span.end];
        let header = Span { start: f.name.span.start, end: f.signature_end };
        let signature = format!(
            "{}fn {}",
            if f.native_client {
                "native client "
            } else if f.native_wait {
                "native wait "
            } else if f.native {
                "native "
            } else {
                ""
            },
            canonical(&module, src, header)
        );
        if f.native {
            summary.trusted_native.insert(
                format!("{file}::{name}"),
                NativePromise {
                    resolved_types: type_sources.signature(&module, f),
                    signature,
                    evidence: if let Some(lib) = &module.native_modules[&src.path].host_library {
                        format!("trusted native-review.json with host-supplied {} ({:?} realm, capability {})",
                            lib.name, lib.realm, lib.capability)
                    } else if f.native_client {
                        "reviewed compiler client binding".into()
                    } else {
                        "trusted native-review.json".into()
                    },
                    reviewed_modules: module.native_modules[&src.path].modules.clone(),
                    reviewed_code_sha256: format!(
                        "{:x}",
                        Sha256::digest(&module.native_modules[&src.path].code)
                    ),
                    source: location(file, f.name.span),
                },
            );
            continue;
        }
        let proof = module.proof_assumptions.get(&f.name.text);
        let mut assumptions = Vec::new();
        for assumption in proof.into_iter().flatten() {
            let callee = module
                .functions
                .iter()
                .find(|g| {
                    g.source.as_ref().is_some_and(|s| {
                        s.path == assumption.file
                            && s.text[g.name.span.start..g.name.span.end] == assumption.callee
                    })
                })
                .unwrap();
            let dep = callee.source.as_ref().unwrap();
            assumptions.push(Assumption {
                callee: assumption.callee.clone(),
                source: location(&files[&dep.path], callee.name.span),
                checks: assumption
                    .checks
                    .iter()
                    .map(|&s| {
                        clause(
                            &module,
                            dep,
                            &files[&dep.path],
                            s,
                            "release postcheck on direct verified call",
                        )
                    })
                    .collect(),
            });
        }
        assumptions.sort_by_key(|a| {
            (
                a.callee.clone(),
                a.checks.first().map(|c| c.source.file.clone()),
            )
        });
        let post = if proof.is_some() {
            "verified proof"
        } else {
            "advisory declaration"
        };
        summary.functions.insert(
            name.into(),
            Export {
                clause_helpers: helper_definitions(&module, f, &files),
                resolved_types: type_sources.signature(&module, f),
                release_elisions: sites
                    .iter()
                    .filter(|s| s.function == f.name.text && s.file.as_ref() == Some(&src.path))
                    .filter_map(|s| {
                        let p = s.proof.as_ref()?;
                        Some(Elision {
                            operation: s.operation.into(),
                            expression: canonical(&module, src, s.span),
                            source: location(file, s.span),
                            input_range: p.input_range,
                            result_range: p.result_range,
                            premises: p
                                .premises
                                .iter()
                                .map(|prem| clause(&module, src, file, prem.span, prem.kind))
                                .collect(),
                        })
                    })
                    .collect(),
                signature,
                source: location(file, f.name.span),
                invocation: f
                    .effects
                    .invocation
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                context: f.effects.context.name().into(),
                authority: f
                    .effects
                    .authority
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                requires: f
                    .requires
                    .iter()
                    .map(|e| {
                        clause(
                            &module,
                            src,
                            file,
                            e.span,
                            if f.checked_entry {
                                "release entry check"
                            } else {
                                "advisory declaration"
                            },
                        )
                    })
                    .collect(),
                ensures: f
                    .ensures
                    .iter()
                    .map(|e| clause(&module, src, file, e.span, post))
                    .collect(),
                normal_return_assumptions: assumptions,
                scalar_parameters: (!f.generic && !f.inout.contains(&true))
                    .then(|| {
                        f.params
                            .iter()
                            .map(|(n, t)| Some((n.text.clone(), scalar(*t)?)))
                            .collect()
                    })
                    .flatten(),
                scalar_result: scalar(f.result),
            },
        );
    }
    Ok(summary)
}

impl Summary {
    pub fn from_json(bytes: &[u8]) -> std::result::Result<Self, String> {
        let summary: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if summary.format != FORMAT {
            return Err(format!(
                "unknown contract snapshot format {}",
                summary.format
            ));
        }
        Ok(summary)
    }

    pub fn readable(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for f in self.functions.values() {
            writeln!(
                out,
                "{}  [{} bytes {}..{}]",
                f.signature, f.source.file, f.source.start, f.source.end
            )
            .unwrap();
            writeln!(
                out,
                "  invocation {:?}, context {}, authority {:?}",
                f.invocation, f.context, f.authority
            )
            .unwrap();
            for (kind, clauses) in [
                ("requires", &f.requires),
                ("ensures on normal return", &f.ensures),
            ] {
                for c in clauses {
                    writeln!(
                        out,
                        "  {kind} {}  [{} at {} bytes {}..{}]",
                        c.text, c.evidence, c.source.file, c.source.start, c.source.end
                    )
                    .unwrap();
                }
            }
            for site in &f.release_elisions {
                writeln!(
                    out,
                    "  elided {} check on {} at {} bytes {}..{}",
                    site.operation,
                    site.expression,
                    site.source.file,
                    site.source.start,
                    site.source.end
                )
                .unwrap();
                for c in &site.premises {
                    writeln!(
                        out,
                        "    {} {} [{} bytes {}..{}]",
                        c.evidence, c.text, c.source.file, c.source.start, c.source.end
                    )
                    .unwrap();
                }
            }
            for a in &f.normal_return_assumptions {
                writeln!(
                    out,
                    "  proof assumes {} returns normally and passes:",
                    a.callee
                )
                .unwrap();
                for c in &a.checks {
                    writeln!(
                        out,
                        "    {}  [{} at {} bytes {}..{}]",
                        c.text, c.evidence, c.source.file, c.source.start, c.source.end
                    )
                    .unwrap();
                }
            }
        }
        for (name, endpoint) in &self.endpoints { out.push_str(&endpoint.readable(name)); }
        for (key, n) in &self.trusted_native {
            writeln!(
                out,
                "{key} {}  [{}; code {}]",
                n.signature, n.evidence, n.reviewed_code_sha256
            )
            .unwrap();
        }
        out
    }
}
