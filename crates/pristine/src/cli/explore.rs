//! Stateful model checks and witness replay share one command path, whether
//! invoked as a breadth-first search or through the fuzzer.
use crate::{
    identity, test_v1, unescape_luau_field,
    v1::{self, Envelope},
    Backend,
};
use pristine::{
    explore::{Limits, Mode, Report, Verdict, MAX_ACTIONS, MAX_DEPTH},
    project::inspect_input,
    EmitOptions, EmitTarget, Module,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Default)]
struct Options {
    path: PathBuf,
    name: Option<String>,
    list: bool,
    seed: Option<u64>,
    runs: Option<usize>,
    limits: Limits,
    trace: Option<Vec<usize>>,
    fingerprint: Option<String>,
    exhaustive: bool,
    confirm: Option<Backend>,
    release: bool,
    optimize: Option<u8>,
}

fn parse_trace(text: &str) -> Result<Vec<usize>, String> {
    if text == "[]" {
        return Ok(Vec::new());
    }
    text.split(',')
        .enumerate()
        .map(|(i, part)| {
            if i >= MAX_DEPTH {
                return Err(format!("at most {MAX_DEPTH} choices per trace"));
            }
            part.parse::<usize>()
                .ok()
                .filter(|n| *n < MAX_ACTIONS && part == n.to_string())
                .ok_or_else(|| format!("expected zero-based action ordinal at step {i}"))
        })
        .collect()
}

impl Options {
    fn parse(args: impl Iterator<Item = String>, fuzz: bool) -> Result<Self, String> {
        let mut it = args.peekable();
        let path = it
            .next()
            .filter(|a| !a.starts_with('-') && !a.is_empty())
            .ok_or("missing input path")?
            .into();
        let mut opts = Self {
            path,
            ..Self::default()
        };
        if !fuzz {
            opts.name = it.next_if(|s| !s.starts_with("--"))
        }
        let mut seen = HashSet::new();
        while let Some(arg) = it.next() {
            if !seen.insert(arg.clone()) {
                return Err(format!("duplicate argument {arg}"));
            }
            let mut value = || {
                it.next()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| format!("{arg} requires a value"))
            };
            let count = |v: String| {
                v.parse::<usize>()
                    .map_err(|_| format!("{arg} requires a nonnegative integer"))
            };
            match arg.as_str() {
                "--model" if opts.name.is_none() => opts.name = Some(value()?),
                "--list" if !fuzz => opts.list = true,
                "--runs" => opts.runs = Some(count(value()?)?),
                "--seed" => {
                    opts.seed = Some(
                        value()?
                            .parse()
                            .map_err(|_| "--seed requires an unsigned 64-bit integer")?,
                    )
                }
                "--trace" if !fuzz => opts.trace = Some(parse_trace(&value()?)?),
                "--max-depth" => opts.limits.max_depth = count(value()?)?,
                "--max-states" => opts.limits.max_states = count(value()?)?,
                "--max-transitions" => opts.limits.max_transitions = count(value()?)?,
                "--require-exhaustive" if !fuzz => opts.exhaustive = true,
                "--confirm-r-engine" | "--confirm-lune" => {
                    if opts.confirm.is_some() {
                        return Err("select only one confirmation backend".into());
                    }
                    opts.confirm = Some(Backend::parse(arg.trim_start_matches("--confirm-"))?);
                }
                "--release" => opts.release = true,
                "--optimize" => {
                    opts.optimize = Some(
                        value()?
                            .parse()
                            .ok()
                            .filter(|v| *v <= 2)
                            .ok_or("--optimize requires 0, 1 or 2")?,
                    )
                }
                "--replay-fingerprint" if !fuzz => opts.fingerprint = Some(value()?),
                _ => return Err(format!("unexpected model argument {arg:?}")),
            }
        }
        if opts.list && (opts.name.is_some() || seen.len() != 1) {
            return Err("--list takes only a file or project".into());
        }
        if fuzz {
            opts.runs.get_or_insert(100);
        }
        if opts.runs.is_none() && opts.seed.is_some() {
            return Err("--seed needs --runs for sampling".into());
        }
        if opts.confirm.is_none() && (opts.release || opts.optimize.is_some()) {
            return Err("Luau settings require --confirm-r-engine or --confirm-lune".into());
        }
        if opts.trace.is_none() && opts.fingerprint.is_some() {
            return Err("--replay-fingerprint requires --trace".into());
        }
        if opts.trace.is_some()
            && (opts.runs.is_some() || seen.iter().any(|a| a.starts_with("--max-")))
        {
            return Err("a replay trace cannot be combined with search settings".into());
        }
        if opts.exhaustive && (opts.runs.is_some() || opts.trace.is_some()) {
            return Err("--require-exhaustive requires breadth-first search".into());
        }
        Ok(opts)
    }

    fn mode(&self) -> Mode<'_> {
        if let Some(trace) = &self.trace {
            Mode::Trace(trace)
        } else if let Some(runs) = self.runs {
            Mode::Sample {
                runs,
                seed: self.seed.unwrap_or(1),
            }
        } else {
            Mode::BreadthFirst
        }
    }

    fn replay(&self, name: &str, trace: &[usize], fingerprint: String) -> Value {
        let indices = if trace.is_empty() {
            "[]".into()
        } else {
            trace
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut argv: Vec<String> = vec![
            "pristine".into(),
            "explore".into(),
            self.path.to_string_lossy().into_owned(),
            "--model".into(),
            name.to_owned(),
            "--trace".into(),
            indices,
            "--replay-fingerprint".into(),
            fingerprint.clone(),
        ];
        if let Some(backend) = self.confirm {
            argv.push(format!("--confirm-{}", backend.name()))
        }
        if self.release {
            argv.push("--release".into())
        }
        if let Some(level) = self.optimize {
            argv.extend(["--optimize".into(), level.to_string()])
        }
        argv.push("--json=v1".into());
        json!({"supported":true,"fingerprint":fingerprint,"argv":argv})
    }
}

// Some runtime codes represent several independent faults. Model traces
// retain the cause even with release optimizations enabled. An assert is
// compared by mapped source location below.
fn cause_matches(code: &str, id: &str, detail: &str) -> bool {
    if code == "R0011" {
        return detail == id;
    }
    // A runtime error may have a Luau file/line prefix. Never accept a
    // missing or different cause, including for newly added runtime faults.
    let Some((_, cause)) = detail.split_once(&format!("{code}: ")) else {
        return false;
    };
    match (code, id) {
        ("R0001", "nonfinite spatial result") => cause == "nonfinite spatial component",
        ("R0002", "assertion failed")
        | ("R0003", "precondition false")
        | ("R0006", "postcondition false") => cause
            .strip_prefix(id)
            .is_some_and(|suffix| suffix.starts_with(" at ")),
        _ => cause == id,
    }
}

fn confirm(
    m: &Module,
    o: &Options,
    name: &str,
    r: &Report,
    backend: Backend,
    emit: EmitOptions,
    output: &mut Envelope,
) {
    let Some(trace) = &r.trace else {
        output.result["confirmation"] = json!({"status":"no_trace","backend":backend.name()});
        return;
    };
    let target = EmitTarget::ModelTrace {
        model: name,
        choices: &trace.choices,
    };
    let (script, map) = match backend.emit(m, target, emit) {
        Ok(pair) => pair,
        Err(d) => {
            output.outcome = "failed";
            output.diagnostics.push(v1::diagnostic(&o.path, &d));
            return;
        }
    };
    let (result, complete) = match backend.run(m, &script, emit.optimize) {
        Ok(pair) => pair,
        Err(e) => {
            output.error("tool_error", "E0000", &e, json!({"tool":backend.name()}));
            return;
        }
    };
    let text = String::from_utf8_lossy(&result.stdout);
    let mut frames = text
        .lines()
        .filter_map(|s| s.strip_prefix("__PRISTINE_MODEL_V1__\t"));
    let fields = frames
        .next()
        .unwrap_or("")
        .splitn(4, '\t')
        .collect::<Vec<_>>();
    if !complete || !result.status.success() || frames.next().is_some() || fields.len() != 4 {
        output.result["confirmation"] = json!({"status":"incomplete","backend":backend.name()});
        let message = String::from_utf8_lossy(&result.stderr);
        output.error(
            "incomplete",
            "R0007",
            &format!("{} did not finish one model replay", backend.label()),
            json!({"tool":backend.name(),"stderr":message}),
        );
        return;
    }
    let phase = fields[0];
    let position = fields[1].parse::<usize>().ok();
    let code = fields[2];
    let detail = unescape_luau_field(fields[3]);
    // Several clauses in one function can produce identical codes and
    // causes. Match both the originating source file and the exact clause.
    let site_matches = if let Some(f) = r.failure.as_ref().filter(|f| {
        matches!(
            (code, f.id.as_str()),
            ("R0002", "assertion failed")
                | ("R0003", "precondition false")
                | ("R0006", "postcondition false")
        )
    }) {
        let d = &f.diagnostic;
        map.frames(&detail)
            .filter_map(|(_, entry)| m.test_frame(entry))
            .next()
            .is_some_and(|(path, start)| {
                d.source.as_ref().is_some_and(|s| s.path == path)
                    && start == d.span.start
                    && detail.ends_with(&format!(" at byte {start}"))
            })
    } else {
        true
    };
    let matched = site_matches
        && position == Some(trace.choices.len())
        && if let Some(f) = &r.failure {
            f.phase == phase && f.code == code && cause_matches(code, &f.id, &detail)
        } else {
            phase == "complete" && code == "ok"
        };
    let mut check = json!({"backend":backend.name(),"status":if matched {"confirmed"} else {"diverged"},
        "phase":phase,"code":code,"depth":position,"profile":if emit.release{"release"}else{"dev"},"optimize":emit.optimize});
    if code == "R0011" {
        check["id"] = detail.into()
    } else if code != "ok" {
        check["diagnostic"] = test_v1::luau_diagnostic(m, &o.path, &map, code, &detail)
    }
    output.result["confirmation"] = check;
    if !matched {
        output.error(
            "failed",
            "R0007",
            "emitted Luau diverged from the model trace",
            json!({"issue":"replay_diverged"}),
        )
    }
}

fn campaign(o: &Options, m: &Module, out: &mut Envelope) -> Result<(), String> {
    let names = m.model_names().collect::<Vec<_>>();
    if o.list {
        out.result = json!({"models":names});
        return Ok(());
    }
    let name = match (&o.name, names.as_slice()) {
        (Some(n), _) => n.as_str(),
        (None, [n]) => n,
        (None, []) => return Err("no models in the root module".into()),
        _ => return Err("select a model by name (use --list to see the choices)".into()),
    };
    let mut emit = if o.release {
        EmitOptions::release()
    } else {
        m.default_emit_options(None)
    };
    emit.optimize = o.optimize.or(emit.optimize);
    let mode = match o.mode() {
        Mode::Sample { seed, runs } => {
            out.inputs["seed"] = seed.to_string().into();
            out.inputs["runs"] = runs.into();
            "sample"
        }
        Mode::Trace(indices) => {
            out.inputs["choices"] = json!(indices);
            "trace"
        }
        Mode::BreadthFirst => "breadth_first",
    };
    out.inputs["model"] = name.into();
    out.inputs["mode"] = mode.into();
    if o.trace.is_none() {
        out.inputs["limits"] = json!(o.limits)
    }
    out.inputs["require_exhaustive"] = o.exhaustive.into();
    out.inputs["confirm_lune"] = (o.confirm == Some(Backend::Lune)).into();
    out.inputs["confirm_r_engine"] = (o.confirm == Some(Backend::REngine)).into();
    let fingerprint = |indices: &[usize]| -> Result<String, (&'static str, String)> {
        let backend = o.confirm.unwrap_or(Backend::Reference);
        let runner = o.confirm.map(|b| (b.name(), emit.release, emit.optimize));
        let settings = json!([
            "model-trace-v1",
            identity::test_tools(backend)?,
            name,
            indices,
            runner
        ]);
        Ok(m.test_fingerprint(settings.to_string().as_bytes()))
    };
    if let Some(expected) = &o.fingerprint {
        match fingerprint(o.trace.as_deref().unwrap()) {
            Ok(actual) if expected == &actual => (),
            Ok(_) => {
                out.error(
                    "invalid_input",
                    "E0001",
                    "model replay fingerprint does not match",
                    json!({"issue":"stale_replay"}),
                );
                return Ok(());
            }
            Err((tool, e)) => {
                out.error("tool_error", "E0000", &e, json!({"tool":tool}));
                return Ok(());
            }
        }
    }
    let report = m.explore(name, o.mode(), o.limits)?;
    out.result = json!(report);
    out.result["model"] = name.into();
    out.result["mode"] = mode.into();
    match report.verdict {
        Verdict::Counterexample => {
            let failure = report.failure.as_deref().unwrap();
            out.outcome = "failed";
            out.diagnostics
                .push(v1::diagnostic(&o.path, &failure.diagnostic));
        }
        Verdict::BoundedPass if o.exhaustive => out.error(
            "incomplete",
            "R0007",
            "exhaustive search required",
            json!({"limit":report.reason}),
        ),
        Verdict::InvalidTrace => out.error(
            "invalid_input",
            "E0253",
            report.reason.as_deref().unwrap(),
            json!({"issue":"invalid_trace"}),
        ),
        Verdict::Incomplete => out.error(
            "incomplete",
            "R0007",
            report.reason.as_deref().unwrap(),
            json!({"issue":"model_incomplete"}),
        ),
        _ => (),
    }
    if let Some(trace) = &report.trace {
        let hash = match &o.fingerprint {
            Some(hash) => hash.clone(),
            None => match fingerprint(&trace.choices) {
                Ok(hash) => hash,
                Err((tool, e)) => {
                    out.error("tool_error", "E0000", &e, json!({"tool":tool}));
                    return Ok(());
                }
            },
        };
        out.result["replay"] = o.replay(name, &trace.choices, hash);
    }
    if let Some(backend) = o.confirm {
        confirm(m, o, name, &report, backend, emit, out)
    }
    Ok(())
}

fn render(out: &Envelope) -> Result<(), String> {
    let r = &out.result;
    if let Some(names) = r["models"].as_array() {
        for name in names {
            crate::write_text(format_args!("{}\n", name.as_str().unwrap()))?
        }
        return Ok(());
    }
    if let Some(verdict) = r["verdict"].as_str() {
        let stats = &r["stats"];
        let reason = r["reason"]
            .as_str()
            .map_or_else(String::new, |s| format!(" ({s})"));
        crate::write_text(format_args!(
            "{} {verdict}{reason}, {} states, {} transitions, depth {}\n",
            r["model"], stats["states"], stats["transitions"], stats["depth"]
        ))?;
    }
    if let Some(actions) = r["trace"]["actions"].as_array() {
        for (i, action) in actions.iter().enumerate() {
            crate::write_text(format_args!(
                "  {}  [{}] {}\n",
                i + 1,
                r["trace"]["choices"][i],
                action.as_str().unwrap()
            ))?;
        }
        if let Some(state) = r["trace"]["state"].as_str() {
            crate::write_text(format_args!("State {state}\n"))?
        }
    }
    if let Some(status) = r["confirmation"]["status"].as_str() {
        let backend = if r["confirmation"]["backend"] == "lune" {
            "Lune"
        } else {
            "r-engine"
        };
        crate::write_text(format_args!("{backend} {status}\n"))?
    }
    if out.outcome == "ok" {
        return Ok(());
    }
    for d in &out.diagnostics {
        eprintln!(
            "{}: {}",
            d["code"].as_str().unwrap_or(""),
            d["message"].as_str().unwrap_or("")
        );
    }
    if let Some(args) = r["replay"]["argv"].as_array() {
        eprintln!("replay: {}", v1::shell_command(args));
    }
    Err(format!("model {}", out.outcome))
}

pub(super) fn run(
    args: impl Iterator<Item = String>,
    fuzz: bool,
    destination: Option<&mut Envelope>,
) -> Result<(), String> {
    let opts = Options::parse(args, fuzz)?;
    let mut text = Envelope::new(if fuzz { "fuzz" } else { "explore" });
    let human = destination.is_none();
    let out = destination.unwrap_or(&mut text);
    out.inputs["path"] = v1::relative(&opts.path, &opts.path).into();
    match inspect_input(&opts.path) {
        Ok(m) => campaign(&opts, &m, out)?,
        Err(e) => out.input_error(&opts.path, e),
    }
    if human {
        render(out)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::cause_matches;

    #[test]
    fn equal_codes_alone_do_not_confirm_a_counterexample() {
        assert!(!cause_matches(
            "R0001",
            "integer overflow",
            "R0001: array index out of bounds"
        ));
        assert!(!cause_matches(
            "R0001",
            "non-finite numeric result",
            "R0001"
        ));
        assert!(cause_matches(
            "R0001",
            "array index out of bounds",
            "script:2: R0001: array index out of bounds"
        ));
        for (code, id) in [
            ("R0001", "nonfinite spatial result"),
            ("R0001", "layout component exceeds native range"),
            ("R0001", "JSON nesting exceeds maximum depth"),
            ("R0003", "precondition false"),
            ("R0006", "postcondition false"),
            ("R0002", "assertion failed"),
        ] {
            assert!(!cause_matches(code, id, code));
            assert!(!cause_matches(code, id, &format!("{code}: another error")));
        }
        assert!(cause_matches(
            "R0003",
            "precondition false",
            "stdin:9: R0003: precondition false at byte 37"
        ));
        assert!(!cause_matches(
            "R0003",
            "precondition false",
            "stdin:9: R0003: postcondition false at byte 37"
        ));
        let field = "R0002: constructor field x outside refinement interval";
        assert!(!cause_matches("R0002", "assertion failed", field));
        assert!(!cause_matches(
            "R0002",
            "constructor field x outside refinement interval",
            "R0002"
        ));
        assert!(cause_matches(
            "R0002",
            "constructor field x outside refinement interval",
            field
        ));
    }
}
