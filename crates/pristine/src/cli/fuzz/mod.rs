//! Reproducible, bounded correctness campaigns. With a path, exercise pure
//! source properties using the same generators and shrinkers as pristine test.
//! With no path, compare generated programs against the reference evaluator.
mod corpus;
mod differential;

use crate::{
    identity, test_v1,
    v1::{self, Envelope},
    Backend,
};
use pristine::{project::inspect_input, EmitOptions, Module};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;

// Inspect flag positions only. A missing value belongs to the property
// or compiler parser and must not silently switch to a model campaign.
pub(super) fn model_requested(args: &[String]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => return true,
            "--seed"
            | "--runs"
            | "--case"
            | "--filter"
            | "--backend"
            | "--optimize"
            | "--replay-fingerprint"
            | "--max-depth"
            | "--max-states"
            | "--max-transitions" => {
                args.next();
            }
            _ => (),
        }
    }
    false
}

struct Options {
    path: Option<PathBuf>,
    seed: u64,
    runs: u64,
    case: Option<usize>,
    filter: Option<String>,
    backend: String,
    release: bool,
    optimize: Option<u8>,
    fingerprint: Option<String>,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut args = args.peekable();
        let path = args
            .next_if(|s| !s.starts_with('-') && !s.is_empty())
            .map(PathBuf::from);
        let mut seed = if path.is_some() {
            pristine::DEFAULT_PROPERTY_SEED
        } else {
            20261204
        };
        let mut runs = if path.is_some() { 10u64 } else { 1 };
        let mut case = None;
        let mut filter = None;
        let mut backend = None;
        let mut release = false;
        let mut optimize = None;
        let mut fingerprint = None;
        let mut seen = HashSet::new();
        while let Some(arg) = args.next() {
            if !seen.insert(arg.clone()) {
                return Err(format!("duplicate argument {arg}"));
            }
            let mut value = || {
                args.next()
                    .filter(|v| !v.starts_with("--") && !v.is_empty())
                    .ok_or_else(|| format!("{arg} requires a value"))
            };
            match arg.as_str() {
                "--seed" => {
                    seed = value()?
                        .parse()
                        .map_err(|_| "--seed requires an unsigned 64-bit integer")?
                }
                "--runs" => {
                    runs = value()?
                        .parse()
                        .map_err(|_| "--runs requires a positive integer")?
                }
                "--case" if path.is_none() => {
                    case = Some(
                        value()?
                            .parse()
                            .map_err(|_| "--case requires a zero-based program index")?,
                    )
                }
                "--filter" if path.is_some() => filter = Some(value()?),
                "--backend" if path.is_some() => backend = Some(value()?),
                "--release" if path.is_some() => release = true,
                "--optimize" if path.is_some() => {
                    optimize = Some(
                        value()?
                            .parse()
                            .ok()
                            .filter(|n| *n <= 2)
                            .ok_or("--optimize requires 0, 1 or 2")?,
                    )
                }
                "--replay-fingerprint" if path.is_some() => fingerprint = Some(value()?),
                _ => return Err(format!("unexpected fuzz argument {arg:?}")),
            }
        }
        if runs == 0 || seed.checked_add(runs - 1).is_none() {
            return Err("expected positive --runs with all seeds in the u64 range".into());
        }
        let backend =
            backend.unwrap_or_else(|| if release { "r-engine" } else { "reference" }.into());
        match backend.as_str() {
            "reference" if release || optimize.is_some() => {
                return Err("--release and --optimize require an emitted backend".into())
            }
            "reference" | "r-engine" | "lune" | "both" => (),
            _ => return Err("--backend requires reference, r-engine, lune or both".into()),
        }
        Ok(Self {
            path,
            seed,
            runs,
            case,
            filter,
            backend,
            release,
            optimize,
            fingerprint,
        })
    }

    fn replay(
        &self,
        seed: u64,
        runs: u64,
        case: Option<usize>,
        fingerprint: Option<&str>,
    ) -> Value {
        let mut argv = vec!["pristine".to_string(), "fuzz".into()];
        if let Some(path) = &self.path {
            argv.extend([
                path.to_string_lossy().into_owned(),
                "--backend".into(),
                self.backend.clone(),
            ]);
            if self.release {
                argv.push("--release".into());
            }
            if let Some(level) = self.optimize {
                argv.extend(["--optimize".into(), level.to_string()]);
            }
            if let Some(filter) = &self.filter {
                argv.extend(["--filter".into(), filter.clone()]);
            }
        }
        argv.extend([
            "--seed".into(),
            seed.to_string(),
            "--runs".into(),
            runs.to_string(),
        ]);
        if let Some(index) = case {
            argv.extend(["--case".into(), index.to_string()]);
        }
        if let Some(hash) = fingerprint {
            argv.extend(["--replay-fingerprint".into(), hash.into()]);
        }
        argv.push("--json=v1".into());
        json!({"supported":true,"argv":argv})
    }
}

fn compiler(o: &Options, report: &mut Envelope) {
    report.result = json!({
        "mode":"compiler", "backend":"r-engine", "seed":o.seed.to_string(), "runs":o.runs, "case":o.case,
        "completed":0, "programs":0, "comparisons":0, "profiles":["dev","release"],"optimize":[0,1,2],
        "replay":o.replay(o.seed,o.runs,o.case,None),
    });
    let mut programs = 0;
    let mut comparisons = 0;
    for offset in 0..o.runs {
        let seed = o.seed + offset;
        match differential::check(seed, o.case) {
            Ok(counts) => {
                programs += counts.programs;
                comparisons += counts.programs * counts.inputs * 6;
                report.result["completed"] = (offset + 1).into();
                report.result["programs"] = programs.into();
                report.result["comparisons"] = comparisons.into();
            }
            Err(failure) => {
                let case = failure.facts["case"]
                    .as_u64()
                    .map(|n| n as usize)
                    .or(o.case);
                report.result["stopped_seed"] = seed.to_string().into();
                report.result["replay"] = if failure.outcome == "invalid_input" {
                    json!({"supported":false,"argv":null})
                } else {
                    o.replay(seed, 1, case, None)
                };
                report.error(
                    failure.outcome,
                    failure.code,
                    &failure.message,
                    failure.facts,
                );
                break;
            }
        }
    }
}

fn properties(o: &Options, m: &Module, report: &mut Envelope) {
    let path = o.path.as_deref().unwrap();
    let filter = o.filter.as_deref();
    let backends: &[Backend] = match o.backend.as_str() {
        "both" => &[Backend::Reference, Backend::REngine],
        "r-engine" => &[Backend::REngine],
        "lune" => &[Backend::Lune],
        _ => &[Backend::Reference],
    };
    let mut emit = if o.release {
        EmitOptions::release()
    } else {
        m.default_emit_options(None)
    };
    emit.optimize = o.optimize.or(emit.optimize);
    let count = m.test_cases(filter, true).len();
    let settings = json!({
        "mode":"properties", "filter":filter, "backend":o.backend,
        "profile": if o.backend == "reference" { "reference" } else if emit.release { "release" } else { "dev" },
        "optimize": backends.iter().any(|b| b.emitted()).then_some(emit.optimize).flatten(),
    });
    report.result = settings.clone();
    report.result["seed"] = o.seed.to_string().into();
    report.result["runs"] = o.runs.into();
    report.result["properties"] = count.into();
    report.result["completed"] = 0.into();
    report.result["trials_per_backend"] = 0.into();
    let mut inputs = settings;
    if backends.contains(&Backend::REngine) {
        match identity::test_tools(Backend::REngine) {
            Ok(tools) => inputs["tools"] = tools,
            Err((tool, message)) => {
                report.result["replay"] = json!({"supported":false,"argv":null});
                report.error("tool_error", "E0000", &message, json!({"tool":tool}));
                return;
            }
        }
    }
    let fingerprint = |seed: u64, runs: u64| {
        m.test_fingerprint(
            json!([inputs, seed.to_string(), runs])
                .to_string()
                .as_bytes(),
        )
    };
    let hash = fingerprint(o.seed, o.runs);
    report.result["fingerprint"] = hash.clone().into();
    if o.fingerprint
        .as_ref()
        .is_some_and(|expected| *expected != hash)
    {
        report.result["replay"] = json!({"supported":false,"argv":null});
        report.error(
            "invalid_input",
            "E0001",
            "stale fuzz replay",
            json!({"issue":"stale_replay","expected":o.fingerprint,"actual":hash}),
        );
        return;
    }
    if count == 0 {
        report.error(
            "failed",
            "E0001",
            "no root properties selected",
            json!({"issue":"empty_selection"}),
        );
        return;
    }
    report.result["replay"] = o.replay(o.seed, o.runs, None, Some(&hash));
    let mut trials = 0;
    for offset in 0..o.runs {
        let seed = o.seed + offset;
        for &backend in backends {
            let suite = test_v1::run(
                m,
                path,
                test_v1::Options {
                    indices: None,
                    schedule: None,
                    seed,
                    filter,
                    root_only: true,
                    fail_empty: true,
                    replay_fingerprint: None,
                    backend,
                    emit,
                },
            );
            if suite.outcome != "ok" {
                report.outcome = suite.outcome;
                report.diagnostics = suite.diagnostics;
                report.result["stopped_seed"] = seed.to_string().into();
                report.result["stopped_backend"] = suite.result["backend"].clone();
                report.result["tests"] = suite.result["tests"].clone();
                report.result["replay"] = o.replay(seed, 1, None, Some(&fingerprint(seed, 1)));
                return;
            }
        }
        trials += m.property_trials(seed, filter, true);
        report.result["completed"] = (offset + 1).into();
        report.result["trials_per_backend"] = trials.into();
    }
}

fn render(report: &Envelope) -> Result<(), String> {
    let r = &report.result;
    if r["mode"] == "compiler" {
        crate::write_text(format_args!(
            "Seeds {}/{} from {}, programs {}, comparisons {} across six Luau configurations\n",
            r["completed"],
            r["runs"],
            r["seed"].as_str().unwrap(),
            r["programs"],
            r["comparisons"]
        ))?;
    } else if r["mode"] == "properties" {
        crate::write_text(format_args!(
            "Seeds {}/{} from {}, properties {}, trials per backend {} ({})\n",
            r["completed"],
            r["runs"],
            r["seed"].as_str().unwrap(),
            r["properties"],
            r["trials_per_backend"],
            r["backend"].as_str().unwrap()
        ))?;
    }
    if report.outcome == "ok" {
        return Ok(());
    }
    for diagnostic in &report.diagnostics {
        let location = diagnostic["file"]
            .as_str()
            .map_or_else(String::new, |file| {
                format!("{}:{}: ", file, diagnostic["span"]["line"])
            });
        eprintln!(
            "{location}{}: {}",
            diagnostic["code"].as_str().unwrap_or(""),
            diagnostic["message"].as_str().unwrap_or("")
        );
        if let Some(source) = diagnostic["facts"]["source"].as_str() {
            eprintln!("{source}");
        }
    }
    if let Some(tests) = r["tests"].as_array() {
        for t in tests.iter().filter(|t| !t["inputs"].is_null()) {
            eprintln!("{} minimized inputs {}", t["name"], t["inputs"]);
        }
    }
    if let Some(argv) = r["replay"]["argv"].as_array() {
        eprintln!("replay: {}", v1::shell_command(argv));
    }
    Err(format!("fuzz {}", report.outcome))
}

pub(super) fn run(
    args: impl Iterator<Item = String>,
    destination: Option<&mut Envelope>,
) -> Result<(), String> {
    let options = Options::parse(args)?;
    let mut text = Envelope::new("fuzz");
    let human = destination.is_none();
    let report = destination.unwrap_or(&mut text);
    if let Some(path) = &options.path {
        report.inputs["path"] = v1::relative(path, path).into();
        match inspect_input(path) {
            Ok(m) => properties(&options, &m.into_property_suite(), report),
            Err(error) => report.input_error(path, error),
        }
    } else {
        compiler(&options, report);
    }
    if human {
        render(report)
    } else {
        Ok(())
    }
}
