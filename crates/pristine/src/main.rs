#[path = "cli/affected.rs"]
mod affected;
#[path = "cli/backend.rs"]
mod backend;
#[path = "cli/explore.rs"]
mod explore;
#[path = "cli/fuzz/mod.rs"]
mod fuzz;
#[path = "cli/identity.rs"]
mod identity;
#[path = "cli/lint.rs"]
mod lint;
#[path = "cli/r_engine.rs"]
mod r_engine;
#[path = "cli/test_campaign.rs"]
mod test_campaign;
#[path = "cli/test_v1.rs"]
mod test_v1;
#[path = "cli/v1.rs"]
mod v1;

use backend::Backend;
use pristine::project::{compile_input, InputError};
use pristine::{Diagnostic, EmitTarget};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const HELP: &str = "pristine --version
pristine init DIR [--realm shared|server|client|dual]
pristine resolve PROJECT [--offline]
pristine std [PACKAGE]
pristine bindings generate [CLASS] [--latest|--dump FILE]
pristine bindings generate --reviewed
pristine bindings luau [CLASS] [--plugin] [--latest|--dump FILE]
pristine bindings inspect CLASS MEMBER call|read|write|connect|install [--latest|--dump FILE]
pristine bindings props [CLASS] [--json] [--latest|--dump FILE]
pristine bindings enums [FAMILY] [--json] [--latest|--dump FILE]
pristine bindings stats [--latest|--dump FILE]
pristine check FILE_OR_PROJECT [--json|--json=v1]
pristine check PROJECT [--client CLIENT_PROJECT] --rojo FILE.project.json [--json=v1]
pristine build PROJECT [--client CLIENT_PROJECT] --rojo FILE.project.json -o PLACE.rbxlx [--json=v1] [--dev-blocked-wait-ms N] [--release] [--no-native] [--no-mangle] [--optimize 0|1|2]
pristine emit-tree PROJECT [--client CLIENT_PROJECT] --rojo FILE.project.json [--dev-blocked-wait-ms N] [--release] [--no-native] [--no-mangle] [--optimize 0|1|2]
pristine verify FILE_OR_PROJECT [--json|--json=v1]
pristine check-report FILE_OR_PROJECT [--json]
pristine lint FILE_OR_PROJECT [--include-tests] [--metrics-only] [--max-cc N] [--max-loc N] [--max-file-loc N] [--max-nesting N] [--max-params N] [--json=v1]
pristine explore FILE_OR_PROJECT [MODEL] [--max-depth N] [--max-states N] [--max-transitions N] [--require-exhaustive] [--runs N --seed U64] [--trace INDICES --replay-fingerprint SHA256] [--confirm-r-engine|--confirm-lune] [--release] [--optimize 0|1|2] [--json=v1]
pristine explore FILE_OR_PROJECT --list [--json=v1]
pristine fuzz FILE_OR_PROJECT --model NAME [--runs N] [--seed U64] [--max-depth N] [--max-states N] [--max-transitions N] [--confirm-r-engine|--confirm-lune] [--release] [--optimize 0|1|2] [--json=v1]
pristine fuzz [--seed U64] [--runs N] [--case INDEX] [--json=v1]
pristine fuzz FILE_OR_PROJECT [--seed U64] [--runs N] [--filter SUBSTR] [--backend reference|r-engine|lune|both] [--release] [--optimize 0|1|2] [--replay-fingerprint SHA256] [--json=v1]
pristine emit FILE_OR_PROJECT [--copy-report] [--sourcemap MAP.json] [-o OUTPUT] [--release] [--no-native] [--no-mangle] [--optimize 0|1|2]
pristine run FILE_OR_PROJECT FUNCTION [ARG ...] [--backend reference|r-engine|lune] [--release] [--optimize 0|1|2]
pristine test FILE_OR_PROJECT [--seed U64] [--filter SUBSTR] [--json|--json=v1] [--backend reference|r-engine|lune] [--release] [--optimize 0|1|2]

pristine test FILE_OR_PROJECT [--root-only] [--filter SUBSTR] [--fail-empty] [--affected | --test-indices I,J] [--schedule-seed U64 [--schedule-runs N] | --schedule INDICES] [--json=v1]

Use pristine COMMAND --help or pristine COMMAND -h for one command.
PRISTINE_API_DUMP=latest or a dump file selects a Roblox API for this invocation.
test --json=v1 also accepts --replay-fingerprint SHA256.
fuzz checks generated programs across backends or runs a project's root properties.
run and test use r-engine for native Roblox code or --release and reference otherwise.
Emitted code honors the root manifest's release flag. Select a runner with
PRISTINE_R_ENGINE or PRISTINE_LUNE. Otherwise Pristine checks tools/.bin
in this checkout, then PATH.";

fn command_help(command: &str) -> Option<String> {
    let mut lines: Vec<_> = HELP
        .lines()
        .filter(|line| {
            line.strip_prefix("pristine ")
                .and_then(|usage| usage.split_once(' '))
                .is_some_and(|(name, _)| name == command)
        })
        .collect();
    if lines.is_empty() {
        return None;
    }
    if matches!(command, "run" | "test") {
        lines.push("Native Roblox code and --release use r-engine by default. Other calls use reference. Set PRISTINE_R_ENGINE to choose the executable.");
    }
    match command {
        "init" => lines.push("Create a shared package by default. Use --realm dual for a server, client, shared package and Rojo project."),
        "resolve" => lines.push("Resolve dependencies and write pristine.lock. Use --offline to check an existing lock without fetching packages."),
        "std" => lines.push("List bundled packages or print a package's source and tests."),
        "bindings" => lines.push("Use the compiler snapshot by default. --latest fetches the Studio Full API dump with Python 3.9+. --dump loads a local dump directly in Rust. --plugin includes Studio plugin access."),
        "verify" => lines.push("Use PRISTINE_Z3 to select the solver executable or install z3 on PATH. Set verify = true in the package manifest to require proofs and enforce entry preconditions."),
        "test" => lines.push("FIFO is the default. --schedule takes zero-based ready task choices for one test. --schedule-seed samples reproducible orders on every backend."),
        "lint" => lines.push("Defaults per routine are 10 CC, 60 LOC, nesting 4 and 6 parameters. The file limit is 500 LOC. L0006 flags writes through possibly stale Roblox handles after suspension. --metrics-only skips all lint diagnostics."),
        "explore" => lines.push("Breadth-first by default. --runs samples seeded traces. --trace takes comma-separated zero-based choices or []. --confirm-r-engine or --confirm-lune checks the resulting witness in Luau."),
        "fuzz" => lines.push("With no path, compare generated programs against r-engine at six Luau settings. With a path, run root properties on consecutive seeds or sample traces with --model. --backend both runs each seed on reference and r-engine."),
        _ => {}
    }
    Some(lines.join("\n"))
}

// Validate paths before project loading can update a lock or create a cache.
fn path_argument(arg: Option<String>, missing: &str) -> Result<PathBuf, String> {
    let path = arg.filter(|path| !path.is_empty()).ok_or(missing)?;
    if path.starts_with('-') {
        return Err(format!(
            "expected a path, got {path:?}. Use ./ before a name starting with '-'"
        ));
    }
    Ok(PathBuf::from(path))
}

// A reader such as head may finish before a package listing or report does.
fn write_text(text: std::fmt::Arguments<'_>) -> Result<(), String> {
    match std::io::stdout().lock().write_fmt(text) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        result => result.map_err(|e| e.to_string()),
    }
}

fn diagnostic_location<'a>(input: &'a Path, d: &'a Diagnostic) -> (&'a Path, usize, usize) {
    let (path, src) = d
        .source
        .as_ref()
        .map_or((input, ""), |s| (s.path.as_path(), s.text.as_str()));
    let before = &src[..d.span.start];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap().chars().count() + 1;
    (path, line, col)
}

fn diagnostic_json(input: &Path, d: &Diagnostic) -> serde_json::Value {
    let (path, line, col) = diagnostic_location(input, d);
    let mut result = serde_json::json!({
        "code": d.code, "message": d.message, "file": path.to_string_lossy(),
        "span": {"start": d.span.start, "end": d.span.end, "line": line, "column": col}
    });
    if !d.attached.is_empty() {
        result["attached"] = d
            .attached
            .iter()
            .map(|cause| diagnostic_json(input, cause))
            .collect();
    }
    result
}

fn diagnostic_snippet(d: &Diagnostic, line: usize, col: usize) -> Option<String> {
    let src = d.source.as_ref()?.text.as_str();
    let text = src.lines().nth(line.saturating_sub(1))?;
    let line_num = line.to_string();
    let pad = " ".repeat(line_num.len());
    let prefix_chars = col.saturating_sub(1);
    let caret_pad: String = text
        .chars()
        .take(prefix_chars)
        .map(|c| if c == '\t' { '\t' } else { ' ' })
        .collect();
    let end = d.span.end.min(src.len());
    let start = d.span.start.min(end);
    let span_chars = src[start..end]
        .split('\n')
        .next()
        .map(|s| s.chars().count())
        .unwrap_or(1)
        .max(1);
    let carets = "^".repeat(span_chars);
    Some(format!(
        "  {line_num} | {text}\n  {pad} | {caret_pad}{carets}"
    ))
}

fn format_single_diagnostic(input: &Path, d: &Diagnostic) -> String {
    let (path, line, col) = diagnostic_location(input, d);
    let mut message = format!(
        "{}:{line}:{col}: {}: {} (bytes {}..{})",
        path.display(),
        d.code,
        d.message,
        d.span.start,
        d.span.end
    );
    if let Some(snippet) = diagnostic_snippet(d, line, col) {
        message.push('\n');
        message.push_str(&snippet);
    }
    if d.code == "V0001" {
        for other in &d.attached {
            message.push('\n');
            message.push_str(&format_single_diagnostic(input, other));
        }
    }
    message
}

fn diagnostic(input: &Path, d: Diagnostic, json: bool) -> String {
    std::iter::once(&d)
        .chain(&d.peers)
        .map(|item| {
            if json {
                diagnostic_json(input, item).to_string()
            } else {
                format_single_diagnostic(input, item)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn verification_json(path: &Path, report: pristine::verify::Report) -> serde_json::Value {
    let mut row = diagnostic_json(path, &report.diagnostic);
    if report.status == "proved" {
        row["runtime_checks"] = serde_json::json!({
            "preconditions": report.checks_preconditions,
            "postconditions_for_verified_callers": report.checks_return_for_verified_callers,
        });
    }
    if !report.normal_return_assumptions.is_empty() {
        row["normal_return_assumptions"] = serde_json::json!(report.normal_return_assumptions);
    }
    row["function"] = report.function.into();
    row["status"] = report.status.into();
    if report.status == "refuted" {
        row["model"] = serde_json::Value::Object(
            report
                .model
                .into_iter()
                .map(|(name, value)| (name, pristine::verify::model_json(&value)))
                .collect(),
        );
    }
    row
}

fn lune_runner() -> PathBuf {
    tool_runner("lune", "PRISTINE_LUNE")
}

fn tool_runner(base: &str, variable: &str) -> PathBuf {
    let name = format!("{base}{}", env::consts::EXE_SUFFIX);
    env::var_os(variable)
        .map(PathBuf::from)
        .or_else(|| {
            // A binary moved out of target/<profile> must use its installation's tools.
            let exe = env::current_exe().ok()?;
            let target = exe.parent()?.parent()?;
            if target.file_name()? != "target" {
                return None;
            }
            let workspace = target.parent()?;
            let runner = workspace.join("tools/.bin").join(&name);
            (workspace.join("crates/pristine/Cargo.toml").is_file() && runner.is_file())
                .then_some(runner)
        })
        .unwrap_or_else(|| name.into())
}

fn run_lune_output(
    script: &str,
    optimize: Option<u8>,
) -> std::result::Result<(std::process::Output, bool), String> {
    let runner = lune_runner();
    let mut child = Command::new(&runner)
        .args(["run", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", runner.display()))?;
    let mut input = child.stdin.take().unwrap();
    // Lune's bytecode compiler accepts an explicit level. Keep the source
    // literal intact, even if a test name contains a Luau string delimiter.
    let result = if let Some(level) = optimize {
        let mut equals = String::new();
        while script.contains(&format!("]{equals}]")) {
            equals.push('=');
        }
        writeln!(input, "local luau = require('@lune/luau')\nluau.load(luau.compile([{equals}[{script}]{equals}], {{optimizationLevel = {level}}}))()")
    } else {
        input.write_all(script.as_bytes())
    };
    // Lune can exit successfully with the main coroutine still suspended.
    // Only the CLI adds this marker, after the call or the entire test suite.
    const DONE: &str = "__PRISTINE_RUN_COMPLETE__";
    let result = result.and_then(|_| writeln!(input, "\nprint('{DONE}')"));
    drop(input);
    let mut output = child.wait_with_output().map_err(|e| e.to_string())?;
    result.map_err(|e| format!("cannot write Lune script: {e}"))?;
    let complete = [b"\n".as_slice(), b"\r\n"].into_iter().any(|ending| {
        let Some(prefix) = output
            .stdout
            .strip_suffix(ending)
            .and_then(|bytes| bytes.strip_suffix(DONE.as_bytes()))
        else {
            return false;
        };
        if !prefix.is_empty() && !prefix.ends_with(b"\n") {
            return false;
        }
        output.stdout.truncate(prefix.len());
        true
    });
    Ok((output, complete))
}

fn unescape_luau_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn run_emitted(
    backend: Backend,
    module: &pristine::Module,
    script: &str,
    optimize: Option<u8>,
    sourcemap: &pristine::SourceMap,
) -> std::result::Result<(), String> {
    let (output, complete) = backend.run(module, script, optimize)?;
    if !output.stdout.is_empty() {
        let _ = std::io::stdout().write_all(&output.stdout);
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mapped = sourcemap.annotate_stack(&stderr);
        if !mapped.is_empty() {
            let _ = std::io::stderr().write_all(mapped.as_bytes());
        }
        return Err(format!("{} exited with {}", backend.label(), output.status));
    }
    if !output.stderr.is_empty() {
        let _ = std::io::stderr().write_all(&output.stderr);
    }
    if !complete {
        return Err(format!(
            "R0007: {} exited before the function completed",
            backend.label()
        ));
    }
    Ok(())
}
fn execute(
    mut args: impl Iterator<Item = String>,
    v1: Option<&mut v1::Envelope>,
) -> std::result::Result<(), String> {
    let command = args.next().ok_or(HELP)?;
    if command == "--version" || command == "-V" {
        println!("pristine {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if command == "--help" || command == "-h" {
        println!("{HELP}");
        return Ok(());
    }
    if matches!(
        command.as_str(),
        "build"
            | "emit"
            | "emit-tree"
            | "check"
            | "verify"
            | "check-report"
            | "run"
            | "test"
            | "lint"
            | "fuzz"
            | "explore"
    ) {
        pristine::bindings::configure_from_env()?;
    }
    if command == "lint" {
        return lint::run(args, v1);
    }
    if command == "explore" {
        return explore::run(args, false, v1);
    }
    if command == "fuzz" {
        let args: Vec<_> = args.collect();
        if fuzz::model_requested(&args) {
            return explore::run(args.into_iter(), true, v1);
        }
        return fuzz::run(args.into_iter(), v1);
    }
    if command == "std" {
        if let Some(name) = args.next() {
            if args.next().is_some() {
                return Err("usage: pristine std [PACKAGE]".into());
            }
            write_text(format_args!(
                "{}",
                pristine::packages::standard_package(&name)?.source
            ))?;
        } else {
            for package in pristine::packages::STANDARD_LIBRARY {
                write_text(format_args!("{}\n", package.name))?;
            }
        }
        return Ok(());
    }
    if command == "bindings" {
        return pristine::bindings::cli(args.collect());
    }
    if command == "init" {
        let dir = path_argument(args.next(), HELP)?;
        let mut template = pristine::init::Template::Shared;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--realm" => {
                    let kind = args
                        .next()
                        .ok_or("--realm requires shared|server|client|dual")?;
                    template = pristine::init::Template::parse(&kind)?;
                }
                _ => return Err(format!("unexpected argument {arg:?}\n{HELP}")),
            }
        }
        let created = pristine::init::scaffold(&dir, template)?;
        for path in created {
            println!("created {path}");
        }
        return Ok(());
    }
    if command == "resolve" {
        let project = path_argument(args.next(), HELP)?;
        let offline = match args.next().as_deref() {
            None => false,
            Some("--offline") if args.next().is_none() => true,
            _ => return Err(HELP.into()),
        };
        let graph = pristine::packages::resolve(&project, offline)?;
        println!("resolved {} packages", graph.packages.len());
        return Ok(());
    }
    if !matches!(
        command.as_str(),
        "run" | "check" | "check-report" | "verify" | "emit" | "test" | "build" | "emit-tree"
    ) {
        return Err(format!("unknown command {command:?}\n{HELP}"));
    }
    let path = path_argument(args.next(), HELP)?;
    let mut json = false;
    let mut seed = None;
    let mut filter = None;
    let mut root_only = false;
    let mut fail_empty = false;
    let mut campaign = test_campaign::Arguments::default();
    let mut replay_fingerprint = None;
    let mut backend = None;
    let mut optimize = None;
    let mut release = false;
    let mut no_native = false;
    let mut no_mangle = false;
    let mut copy_report = false;
    let mut sourcemap_out = None;
    let mut output = None;
    let mut rojo = None;
    let mut client_root = None;
    let mut dev_blocked_wait_ms = None;
    let mut positionals = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json"
                if matches!(
                    command.as_str(),
                    "check" | "verify" | "check-report" | "test"
                ) && !json =>
            {
                json = true
            }
            "--root-only" if command == "test" && !root_only => root_only = true,
            "--fail-empty" if command == "test" && !fail_empty => fail_empty = true,
            "--affected" if command == "test" && !campaign.affected => campaign.affected = true,
            "--schedule" | "--schedule-seed" | "--schedule-runs" | "--test-indices"
                if command == "test" =>
            {
                campaign.set(&arg, args.next())?;
            }
            "--replay-fingerprint"
                if v1.is_some() && command == "test" && replay_fingerprint.is_none() =>
            {
                replay_fingerprint = Some(
                    args.next()
                        .ok_or("--replay-fingerprint requires a fingerprint")?,
                );
            }
            "--seed" if command == "test" && seed.is_none() => {
                seed = Some(
                    args.next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .ok_or("--seed requires an unsigned 64-bit integer")?,
                );
            }
            "--filter" if command == "test" && filter.is_none() => {
                filter = Some(args.next().ok_or("--filter requires a substring")?);
            }
            "--backend" if matches!(command.as_str(), "run" | "test") && backend.is_none() => {
                let b = args.next().ok_or("missing backend")?;
                backend = Some(Backend::parse(&b)?);
            }
            "--optimize" if command != "check" && optimize.is_none() => {
                optimize = Some(match args.next().as_deref() {
                    Some("0") => 0,
                    Some("1") => 1,
                    Some("2") => 2,
                    _ => return Err("optimization level must be 0, 1 or 2".into()),
                })
            }
            "--dev-blocked-wait-ms"
                if matches!(command.as_str(), "build" | "emit-tree")
                    && dev_blocked_wait_ms.is_none() =>
            {
                dev_blocked_wait_ms =
                    Some(args.next().and_then(|n| n.parse().ok()).ok_or(
                        "--dev-blocked-wait-ms requires a positive integer in milliseconds",
                    )?);
            }
            "--release"
                if matches!(
                    command.as_str(),
                    "emit" | "build" | "emit-tree" | "test" | "run"
                ) && !release =>
            {
                release = true;
            }
            "--no-native"
                if matches!(command.as_str(), "emit" | "build" | "emit-tree") && !no_native =>
            {
                no_native = true;
            }
            "--no-mangle"
                if matches!(command.as_str(), "emit" | "build" | "emit-tree") && !no_mangle =>
            {
                no_mangle = true;
            }
            "--copy-report" if command == "emit" => copy_report = true,
            "--sourcemap" if command == "emit" && sourcemap_out.is_none() => {
                sourcemap_out = Some(path_argument(
                    args.next(),
                    "--sourcemap requires an output file",
                )?);
            }
            "--client"
                if matches!(command.as_str(), "check" | "build" | "emit-tree")
                    && client_root.is_none() =>
            {
                client_root = Some(path_argument(
                    args.next(),
                    "--client requires a client project",
                )?);
            }
            "--rojo"
                if matches!(command.as_str(), "check" | "build" | "emit-tree")
                    && rojo.is_none() =>
            {
                rojo = Some(path_argument(args.next(), "missing Rojo project")?);
            }
            "-o" | "--output"
                if matches!(command.as_str(), "emit" | "build") && output.is_none() =>
            {
                output = Some(path_argument(args.next(), "missing output file")?)
            }
            _ if command == "run" && !arg.starts_with("--") => positionals.push(arg),
            _ => return Err(format!("unexpected argument {arg:?}\n{HELP}")),
        }
    }
    campaign.validate(replay_fingerprint.is_some())?;
    if json && (campaign.active() || root_only || fail_empty) {
        return Err(
            "advanced test selection and scheduling require --json=v1 for JSON output".into(),
        );
    }
    if release && backend == Some(Backend::Reference) {
        return Err("--release requires an emitted backend (r-engine or lune)".into());
    }
    let options = |module: &pristine::Module| {
        let mut options = if release {
            pristine::EmitOptions::release()
        } else {
            module.default_emit_options(None)
        };
        options.optimize = optimize.or(options.optimize);
        options.native &= !no_native;
        options.mangle &= !no_mangle;
        options
    };
    let diag = |d| diagnostic(&path, d, json);
    let input_error = |e| match e {
        InputError::Source(d) => diag(d),
        InputError::Verification(r) if json && command == "verify" => {
            serde_json::Value::Array(vec![verification_json(&path, *r)]).to_string()
        }
        InputError::Verification(r) => diag(r.diagnostic),
        InputError::Load(message) if json => serde_json::json!({
            "code": "E0000",
            "message": message,
            "file": path.to_string_lossy(),
        })
        .to_string(),
        InputError::Load(message) => message,
    };
    if matches!(command.as_str(), "build" | "emit-tree") || rojo.is_some() || client_root.is_some()
    {
        use pristine::placement::LinkOutput;
        let tree = rojo.ok_or("place linking requires --rojo FILE.project.json")?;
        let destination = match command.as_str() {
            "emit-tree" => LinkOutput::SourceTree,
            "build" => LinkOutput::Place(output.as_deref().ok_or("build requires -o PLACE.rbxlx")?),
            _ => LinkOutput::Check,
        };
        if let Some(report) = v1 {
            report.linked(
                &path,
                client_root.as_deref(),
                &tree,
                output.as_deref(),
                pristine::placement::link_realms_report(
                    &path,
                    client_root.as_deref(),
                    &tree,
                    destination,
                    dev_blocked_wait_ms,
                    options,
                ),
            );
            return Ok(());
        }
        return pristine::placement::link_realms_with_profiles(
            &path,
            client_root.as_deref(),
            &tree,
            destination,
            dev_blocked_wait_ms,
            options,
        )
        .map_err(input_error);
    }
    let compiled = compile_input(&path);
    let backend = backend.unwrap_or_else(|| {
        if matches!(command.as_str(), "run" | "test")
            && (release || compiled.as_ref().is_ok_and(|m| m.uses_native_roblox()))
        {
            Backend::REngine
        } else {
            Backend::Reference
        }
    });
    if optimize.is_some() && command != "emit" && !backend.emitted() {
        return Err("--optimize requires emitted Luau (use --backend r-engine or lune)".into());
    }
    let tests = |m: &pristine::Module| {
        campaign.run(
            m,
            &path,
            test_v1::Options {
                seed: seed.unwrap_or(pristine::DEFAULT_PROPERTY_SEED),
                filter: filter.as_deref(),
                root_only,
                fail_empty,
                replay_fingerprint: replay_fingerprint.as_deref(),
                indices: None,
                schedule: None,
                backend,
                emit: options(m),
            },
        )
    };
    if let Some(report) = v1 {
        match compiled {
            Err(why) => report.input_error(&path, why),
            Ok(m) => match command.as_str() {
                "check" => report.result = serde_json::json!({"checked":true}),
                "verify" => report.proofs(&path, &path, Some(&m), m.verify_contracts()),
                "test" => {
                    let tests = tests(&m);
                    report.outcome = tests.outcome;
                    report.diagnostics = tests.diagnostics;
                    report.result = tests.result;
                }
                _ => unreachable!("v1 command checked before dispatch"),
            },
        }
        return Ok(());
    }
    let m = compiled.map_err(input_error)?;
    if command == "test" && (campaign.active() || root_only || fail_empty) {
        return test_campaign::render(tests(&m));
    }
    let emit_options = options(&m);
    match command.as_str() {
        "verify" => {
            let reports = m.verify_contracts();
            if reports.is_empty() {
                return Err(diag(Diagnostic {
                    code: "V0004",
                    attached: Vec::new(),
                    peers: Vec::new(),
                    facts: None,
                    source: None,
                    span: pristine::Span { start: 0, end: 0 },
                    message: "no declared contracts to verify".into(),
                }));
            }
            let success = reports.iter().all(|r| r.status == "proved");
            let output = if json {
                serde_json::Value::Array(
                    reports
                        .into_iter()
                        .map(|r| verification_json(&path, r))
                        .collect(),
                )
                .to_string()
            } else {
                reports
                    .into_iter()
                    .map(|r| diag(r.diagnostic))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            if !success {
                return Err(output);
            }
            println!("{output}");
        }
        "check-report" => {
            let (_, sites) = m
                .emit_with_check_report(EmitTarget::Module, None)
                .map_err(diag)?;
            if json {
                println!("{}", serde_json::to_string(&sites).unwrap());
            } else {
                for site in sites {
                    let file = site.file.as_deref().unwrap_or(&path);
                    let prefix = if site.operation == "postcondition"
                        || site.operation.starts_with("number_")
                    {
                        ""
                    } else {
                        "int "
                    };
                    print!(
                        "{} bytes {}..{} {}: {prefix}{} {}",
                        file.display(),
                        site.span.start,
                        site.span.end,
                        site.function,
                        site.operation,
                        site.status
                    );
                    if let Some(proof) = site.proof {
                        print!(
                            " ({} in {:?}, result in {:?}",
                            proof.input, proof.input_range, proof.result_range
                        );
                        for p in proof.premises {
                            print!(", {} at bytes {}..{}", p.kind, p.span.start, p.span.end);
                        }
                        print!(")");
                    }
                    if let Some(proof) = site.float_proof {
                        print!(
                            " (left {:?}, right {:?}, result {:?})",
                            proof.left_range, proof.right_range, proof.result_range
                        );
                    }
                    println!();
                }
            }
        }
        "emit" => {
            let (code, copies) = if let Some(map_path) = sourcemap_out {
                let copies = if copy_report {
                    m.emit_with_copy_report_options(EmitTarget::Module, emit_options)
                        .map_err(diag)?
                        .1
                } else {
                    Vec::new()
                };
                let (code, map) = m
                    .emit_with_sourcemap_options(EmitTarget::Module, emit_options)
                    .map_err(diag)?;
                let encoded = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
                fs::write(&map_path, encoded)
                    .map_err(|e| format!("{}: {e}", map_path.display()))?;
                (code, copies)
            } else {
                m.emit_with_copy_report_options(EmitTarget::Module, emit_options)
                    .map_err(diag)?
            };
            if copy_report {
                for site in copies {
                    eprintln!("{site}");
                }
            }
            if let Some(p) = output {
                fs::write(&p, code).map_err(|e| format!("{}: {e}", p.display()))?;
            } else {
                print!("{code}");
            }
        }
        "test" => {
            let seed = seed.unwrap_or(pristine::DEFAULT_PROPERTY_SEED);
            let replay_cmd = || {
                let input = path.to_string_lossy().replace('\'', "'\\''");
                let level = optimize
                    .map(|n| format!(" --optimize {n}"))
                    .unwrap_or_default();
                let flt = filter
                    .as_deref()
                    .map(|f| format!(" --filter '{}'", f.replace('\'', "'\\''")))
                    .unwrap_or_default();
                let profile = if backend.emitted() && emit_options.release {
                    " --release"
                } else {
                    ""
                };
                format!("Replay: pristine test '{input}' --backend {} --seed {seed}{profile}{level}{flt}", backend.name())
            };
            let mut rows: Vec<(String, bool, Option<String>, Option<serde_json::Value>)> =
                Vec::new();
            let mut runner_error = None;
            if backend.emitted() {
                let (script, map) = backend
                    .emit(
                        &m,
                        EmitTarget::FilteredTests(seed, filter.as_deref()),
                        emit_options,
                    )
                    .map_err(diag)?;
                let (output, complete) = backend.run(&m, &script, emit_options.optimize)?;
                let stdout = String::from_utf8_lossy(&output.stdout);
                for line in stdout.lines() {
                    if let Some(rest) = line.strip_prefix("__PRISTINE_TEST_PASS__\t") {
                        rows.push((unescape_luau_field(rest), true, None, None));
                    } else if let Some(rest) = line.strip_prefix("__PRISTINE_TEST_FAIL__\t") {
                        let (name_raw, err_raw) = rest.split_once('\t').unwrap_or((rest, ""));
                        let name = unescape_luau_field(name_raw);
                        let err = map.annotate_stack(&unescape_luau_field(err_raw));
                        let err_json = serde_json::json!({ "message": err });
                        rows.push((name, false, Some(err), Some(err_json)));
                    } else if !json {
                        println!("{line}");
                    }
                }
                let expected: Vec<_> = m
                    .test_names()
                    .filter(|name| filter.as_ref().is_none_or(|f| name.contains(f)))
                    .collect();
                let accounted = rows
                    .iter()
                    .map(|r| r.0.as_str())
                    .eq(expected.iter().copied());
                if !output.status.success() || !complete || !accounted {
                    let stderr = map.annotate_stack(&String::from_utf8_lossy(&output.stderr));
                    let msg = if output.status.success() {
                        if !stderr.is_empty() && !json {
                            let _ = std::io::stderr().write_all(stderr.as_bytes());
                        }
                        let missing = expected
                            .get(rows.len())
                            .map(|name| format!(", next expected test {name:?}"))
                            .unwrap_or_default();
                        format!("R0007: incomplete {} test run (received {} of {} expected results{missing})",
                            backend.label(), rows.len(), expected.len())
                    } else if stderr.is_empty() {
                        format!("{} exited with {}", backend.label(), output.status)
                    } else {
                        stderr
                    };
                    runner_error = Some((msg, expected.len()));
                }
            } else {
                for outcome in m.run_tests_filtered(seed, filter.as_deref()) {
                    match outcome.error {
                        None => rows.push((outcome.name, true, None, None)),
                        Some(d) => {
                            let err_json = diagnostic_json(&path, &d);
                            let err_text = format_single_diagnostic(&path, &d);
                            rows.push((outcome.name, false, Some(err_text), Some(err_json)));
                        }
                    }
                }
            }
            let passed = rows.iter().filter(|r| r.1).count();
            let failed = rows.len() - passed + usize::from(runner_error.is_some());
            if json {
                let mut report = serde_json::json!({
                    "passed": passed,
                    "failed": failed,
                    "seed": seed,
                    "backend": backend.name(),
                    "tests": rows.iter().map(|(name, ok, _, err_json)| {
                        let mut obj = serde_json::json!({
                            "name": name,
                            "status": if *ok { "passed" } else { "failed" },
                        });
                        if let Some(err) = err_json {
                            obj["error"] = err.clone();
                        }
                        obj
                    }).collect::<Vec<_>>(),
                });
                if let Some((message, expected)) = runner_error {
                    report["error"] = message.into();
                    report["expected"] = expected.into();
                    report["received"] = rows.len().into();
                }
                let encoded = serde_json::to_string(&report).map_err(|e| e.to_string())?;
                if failed > 0 {
                    return Err(encoded);
                }
                println!("{encoded}");
            } else if failed > 0 {
                let mut report = Vec::new();
                for (name, ok, err, _) in &rows {
                    if !ok {
                        if let Some(msg) = err {
                            report.push(format!("FAIL {name}\n{msg}"));
                        } else {
                            report.push(format!("FAIL {name}"));
                        }
                    }
                }
                if let Some((message, _)) = runner_error {
                    report.push(message);
                }
                report.push(format!("{passed} passed, {failed} failed"));
                report.push(replay_cmd());
                return Err(report.join("\n"));
            } else {
                println!("{passed} tests passed");
            }
        }
        "run" => {
            let (name, rest) = positionals
                .split_first()
                .ok_or("run requires a function name")?;
            let values = m.parse_args(name, rest).map_err(diag)?;
            if backend.emitted() {
                let (script, map) = backend
                    .emit(&m, EmitTarget::Call(name, &values), emit_options)
                    .map_err(diag)?;
                run_emitted(backend, &m, &script, emit_options.optimize, &map)?;
            } else {
                println!("{}", m.run(name, &values).map_err(diag)?);
            }
        }
        _ => {}
    }
    Ok(())
}
fn main() -> ExitCode {
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    let command = args
        .first()
        .and_then(|arg| arg.to_str())
        .unwrap_or_default();
    if args.len() == 2 && (args[1] == "--help" || args[1] == "-h") {
        if let Some(help) = command_help(command) {
            println!("{help}");
            return ExitCode::SUCCESS;
        }
    }
    // These commands have no unversioned legacy output.
    if matches!(command, "lint" | "fuzz" | "explore") {
        for arg in &mut args {
            if arg == "--json" {
                *arg = "--json=v1".into();
            }
        }
    }
    if args.iter().any(|arg| arg == "--json=v1") {
        return v1::invoke(args);
    }
    match execute(env::args().skip(1), None) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
