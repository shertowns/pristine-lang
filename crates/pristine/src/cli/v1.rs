//! Machine-readable CLI protocol. Keep legacy rendering out of this path so
//! no runner output or human-formatted error can become a second response.
use pristine::placement::LinkError;
use pristine::project::InputError;
use pristine::{verify, Diagnostic, Module};
use serde::Serialize;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub(super) fn shell_command(argv: &[Value]) -> String {
    let args = argv
        .iter()
        .filter_map(Value::as_str)
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./=".contains(c))
            {
                arg.to_owned()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>();
    args.join(" ")
}

#[derive(Serialize)]
pub(super) struct Envelope {
    schema_version: u8,
    compiler_version: &'static str,
    command: String,
    pub(super) inputs: Value,
    pub outcome: &'static str,
    pub diagnostics: Vec<Value>,
    pub result: Value,
}

impl Envelope {
    pub(super) fn new(command: &str) -> Self {
        Self {
            schema_version: 1,
            compiler_version: env!("CARGO_PKG_VERSION"),
            command: command.into(),
            inputs: json!({}),
            outcome: "ok",
            diagnostics: vec![],
            result: json!({}),
        }
    }
}

pub(super) fn invoke(args: Vec<OsString>) -> ExitCode {
    let mut response = Envelope::new(args.first().and_then(|v| v.to_str()).unwrap_or_default());
    if let Err(message) = response.dispatch(args) {
        response.error(
            "invalid_input",
            "E0001",
            message
                .split_once('\n')
                .map_or(&message, |(first, _)| first),
            json!({"kind":"arguments"}),
        );
    }
    match serde_json::to_string(&response) {
        Ok(json) => {
            if writeln!(std::io::stdout().lock(), "{json}").is_err() {
                return ExitCode::FAILURE;
            }
        }
        Err(_) => unreachable!("v1 responses only contain JSON values and strings"),
    }
    if response.outcome == "ok" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn absolute(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| {
        // The build output, or even the input, might not exist yet.
        if let (Some(parent), Some(file)) = (path.parent(), path.file_name()) {
            if let Ok(dir) = parent.canonicalize() {
                return dir.join(file);
            }
        }
        std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
    })
}

pub(super) fn relative(input: &Path, file: &Path) -> String {
    let root = absolute(input);
    let base = if input.is_dir() {
        &root
    } else {
        root.parent().unwrap_or(&root)
    };
    let target = absolute(file);
    let common = base
        .components()
        .zip(target.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut components = vec!["..".to_string(); base.components().count() - common];
    components.extend(
        target
            .components()
            .skip(common)
            .map(|p| p.as_os_str().to_string_lossy().into_owned()),
    );
    if components.is_empty() {
        ".".into()
    } else {
        components.join("/")
    }
}

pub(super) fn source_path(input: &Path, file: &Path) -> String {
    // Filesystem sources in a project graph are absolute. An embedded source
    // has a virtual path that must never be resolved against the process cwd.
    if input.is_dir() {
        if let Ok(route) = file.strip_prefix("std") {
            return format!(
                "std:{}",
                route
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/")
            );
        }
    }
    let path = relative(input, file);
    if path.starts_with("std:") {
        format!("./{path}")
    } else {
        path
    }
}

pub(super) fn diagnostic(input: &Path, d: &Diagnostic) -> Value {
    let file = d.source.as_ref().map(|file| source_path(input, &file.path));
    let span = d.source.as_ref().and_then(|file| {
        let text = &file.text;
        if d.span.end == 0 || text.get(d.span.start..d.span.end).is_none() {
            return None;
        }
        let before = &text[..d.span.start];
        Some(json!({
            "start":d.span.start, "end":d.span.end,
            "line":before.bytes().filter(|b| *b==b'\n').count()+1,
            "column":before.rsplit('\n').next().unwrap().chars().count()+1,
        }))
    });
    let facts = d
        .facts
        .as_deref()
        .and_then(|facts| serde_json::to_value(facts).ok())
        .unwrap_or_else(|| json!({}));
    let mut row = json!({
        "code":d.code, "message":d.message, "file":file, "span":span,
        "precision":if span.is_some() {"exact"} else {"unavailable"},
        "facts":facts,
    });
    if !d.attached.is_empty() {
        row["attached"] = d
            .attached
            .iter()
            .map(|cause| diagnostic(input, cause))
            .collect();
    }
    row
}

fn witness_argv(module: &Module, path: &Path, report: &verify::Report) -> Option<Vec<String>> {
    if !report.cli_entry {
        return None;
    }
    let args: Vec<_> = report
        .model
        .iter()
        .map(|(_, value)| match value {
            pristine::Value::String(text) => serde_json::to_string(text).ok(),
            pristine::Value::Number(_)
            | pristine::Value::Int(_)
            | pristine::Value::Bool(_)
            | pristine::Value::Unit => Some(value.to_string()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    // Check round-tripping against the same CLI parser used by run. A JSON
    // model is not necessarily a supported source-language argument.
    let values = module.parse_args(&report.function, &args).ok()?;
    if !values.iter().eq(report.model.iter().map(|(_, v)| v)) {
        return None;
    }
    let mut argv = vec![
        "pristine".into(),
        "run".into(),
        path.to_string_lossy().into_owned(),
        report.function.clone(),
    ];
    argv.extend(args);
    Some(argv)
}

impl Envelope {
    fn dispatch(&mut self, args: Vec<OsString>) -> Result<(), String> {
        if !matches!(
            self.command.as_str(),
            "check" | "verify" | "build" | "test" | "lint" | "fuzz" | "explore"
        ) {
            return Err(
                "expected check, verify, build, test, lint, fuzz or explore before --json=v1"
                    .into(),
            );
        }
        if args.iter().filter(|arg| *arg == "--json=v1").count() != 1
            || args.iter().any(|arg| arg == "--json")
        {
            return Err("supply --json=v1 exactly once and omit --json".into());
        }
        let args = args
            .into_iter()
            .filter(|arg| arg != "--json=v1")
            .map(|s| s.into_string().map_err(|_| "arguments must be UTF-8"))
            .collect::<Result<Vec<_>, _>>()?;
        if self.command == "fuzz" {
            return super::execute(args.into_iter(), Some(self));
        }
        let path = Path::new(
            args.get(1)
                .filter(|s| !s.starts_with('-') && !s.is_empty())
                .ok_or("missing input path")?,
        );
        self.inputs["path"] = relative(path, path).into();
        super::execute(args.into_iter(), Some(self))
    }

    pub(super) fn error(&mut self, outcome: &'static str, code: &str, message: &str, facts: Value) {
        self.outcome = outcome;
        self.diagnostics.push(json!({"code":code,"message":message,"file":null,"span":null,"precision":"unavailable","facts":facts}));
    }

    pub(super) fn input_error(&mut self, path: &Path, error: InputError) {
        match error {
            InputError::Source(d) => {
                self.outcome = "failed";
                self.diagnostics.extend(
                    std::iter::once(&d)
                        .chain(&d.peers)
                        .map(|d| diagnostic(path, d)),
                );
            }
            InputError::Verification(report) => self.proofs(path, path, None, vec![*report]),
            InputError::Load(message) => {
                self.error("invalid_input", "E0000", &message, json!({"kind":"load"}))
            }
        }
    }

    pub(super) fn linked(
        &mut self,
        path: &Path,
        client: Option<&Path>,
        rojo: &Path,
        output: Option<&Path>,
        linked: Result<Vec<(pristine::packages::Realm, pristine::EmitOptions)>, LinkError>,
    ) {
        self.inputs["rojo"] = relative(path, rojo).into();
        if let Some(client) = client {
            self.inputs["client"] = relative(path, client).into();
        }
        self.result["linked"] = linked.is_ok().into();
        match linked {
            Ok(realms) => {
                self.result["profiles"] = realms
                    .iter()
                    .map(|(realm, opts)| {
                        json!({
                            "realm":format!("{realm:?}").to_lowercase(), "release":opts.release,
                            "native":opts.native,"mangle":opts.mangle,"optimize":opts.optimize,
                        })
                    })
                    .collect();
                if let Some(output) = output {
                    self.result["output"] = relative(path, output).into();
                }
            }
            // Diagnostic locations share the server root, but a solver rerun
            // must compile the project whose verification actually failed.
            Err(LinkError::ClientInput(InputError::Verification(r))) => {
                self.proofs(path, client.unwrap_or(path), None, vec![*r])
            }
            Err(LinkError::Input(e) | LinkError::ClientInput(e)) => self.input_error(path, e),
            Err(LinkError::Rojo(message)) => self.error(
                "tool_error",
                "E0000",
                &message,
                json!({"kind":"tool","tool":"rojo"}),
            ),
            Err(LinkError::Link(message)) => {
                self.error("failed", "E0000", &message, json!({"kind":"link"}))
            }
        }
    }

    pub(super) fn proofs(
        &mut self,
        base: &Path,
        path: &Path,
        module: Option<&Module>,
        reports: Vec<verify::Report>,
    ) {
        if reports.is_empty() {
            self.error(
                "failed",
                "V0004",
                "no declared contracts to verify",
                json!({"kind":"no_contracts"}),
            );
        }
        let mut proofs = Vec::new();
        for r in reports {
            let mut d = diagnostic(base, &r.diagnostic);
            if let Some(Value::String(message)) = d.get_mut("message") {
                for a in &r.normal_return_assumptions {
                    *message = message.replace(
                        a.file.to_string_lossy().as_ref(),
                        &source_path(base, &a.file),
                    );
                }
            }
            if r.status != "proved" {
                self.diagnostics.push(d.clone());
                self.outcome = match (self.outcome, r.reason.as_ref().map(|(kind, _)| *kind)) {
                    ("tool_error", _) | (_, Some("tool_error")) => "tool_error",
                    ("invalid_input", _) | (_, Some("invalid_configuration")) => "invalid_input",
                    ("failed", _) | (_, Some("counterexample")) => "failed",
                    _ => "inconclusive",
                };
            }
            let assumptions: Vec<_> = r
                .normal_return_assumptions
                .iter()
                .map(|a| {
                    json!({
                        "callee":a.callee,"file":source_path(base,&a.file),"checks":a.checks
                    })
                })
                .collect();
            let mut proof = json!({
                "function":r.function,"status":r.status, "diagnostic":d,
                "reason":r.reason.as_ref().map(|(kind,detail)|json!({"kind":kind,"detail":detail})),
                "runtime_checks":{"preconditions":r.checks_preconditions,"postconditions_for_verified_callers":r.checks_return_for_verified_callers},
                "normal_return_assumptions":assumptions,
                "rerun":{"kind":"solver","argv":["pristine","verify",path.to_string_lossy(),"--json=v1"]},
            });
            if r.status == "refuted" {
                proof["model"] = Value::Object(
                    r.model
                        .iter()
                        .map(|(n, v)| (n.clone(), verify::model_json(v)))
                        .collect(),
                );
                let argv = module.and_then(|m| witness_argv(m, path, &r));
                proof["replay"] =
                    json!({"kind":"run_inputs", "supported":argv.is_some(),"argv":argv});
            }
            proofs.push(proof);
        }
        self.result["proofs"] = proofs.into();
    }
}
