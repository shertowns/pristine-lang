use crate::{diagnostic, v1, write_text, InputError};
use pristine::lint::{inspect, Location};
use serde::Serialize;
use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Serialize)]
struct Limits {
    cc: usize,
    loc: usize,
    file_loc: usize,
    nesting: usize,
    params: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            cc: 10,
            loc: 60,
            file_loc: 500,
            nesting: 4,
            params: 6,
        }
    }
}

pub(super) fn run(
    mut args: impl Iterator<Item = String>,
    report: Option<&mut v1::Envelope>,
) -> Result<(), String> {
    let path = PathBuf::from(
        args.next()
            .filter(|s| !s.starts_with('-') && !s.is_empty())
            .ok_or("lint requires a file or project")?,
    );
    let mut limits = Limits::default();
    let mut seen = HashSet::new();
    while let Some(arg) = args.next() {
        if !seen.insert(arg.clone()) {
            return Err(format!("duplicate argument {arg}"));
        }
        let limit = match arg.as_str() {
            "--max-cc" => &mut limits.cc,
            "--max-loc" => &mut limits.loc,
            "--max-file-loc" => &mut limits.file_loc,
            "--max-nesting" => &mut limits.nesting,
            "--max-params" => &mut limits.params,
            "--metrics-only" | "--include-tests" => continue,
            _ => return Err(format!("unexpected lint argument {arg:?}")),
        };
        *limit = args
            .next()
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("{arg} requires a nonnegative integer"))?;
    }
    let include_tests = seen.contains("--include-tests");
    let metrics_only = seen.contains("--metrics-only");
    if metrics_only && seen.iter().any(|arg| arg.starts_with("--max-")) {
        return Err("--metrics-only cannot be combined with limits".into());
    }
    let (files, stale) = match inspect(&path, include_tests, !metrics_only) {
        Ok(files) => files,
        Err(e) => {
            if let Some(report) = report {
                report.input_error(&path, e);
                return Ok(());
            }
            return Err(match e {
                InputError::Source(d) => diagnostic(&path, d, false),
                InputError::Verification(r) => diagnostic(&path, r.diagnostic, false),
                InputError::Load(msg) => msg,
            });
        }
    };
    let mut diagnostics = Vec::new();
    let mut loc = 0;
    let mut functions = 0;
    let mut max_cc = 0;
    for file in &files {
        loc += file.loc;
        functions += file.functions.len();
        if report.is_none() {
            write_text(format_args!(
                "{}  LOC {}  comment lines {}  blank lines {}\n",
                file.file, file.loc, file.comments, file.blank
            ))?;
        }
        let mut check =
            |code: &str, metric: &str, actual: usize, limit: usize, span: Option<&Location>| {
                if metrics_only || actual <= limit {
                    return;
                }
                let message = format!("{metric} is {actual}, limit is {limit}");
                if report.is_none() {
                    let position =
                        span.map_or_else(String::new, |s| format!(":{}:{}", s.line, s.column));
                    eprintln!("{}{position}: {code}: {message}", file.file);
                }
                diagnostics.push(json!({
                    "code":code, "message":message, "file":file.file, "span":span,
                    "precision": if span.is_some() {"exact"} else {"unavailable"},
                    "facts":{"kind":"limit", "metric":metric, "actual":actual, "limit":limit}
                }));
            };
        check("L0001", "file_loc", file.loc, limits.file_loc, None);
        for f in &file.functions {
            max_cc = max_cc.max(f.cc);
            if report.is_none() {
                let name = match f.kind {
                    "test" | "property" => format!("{:?}", f.name),
                    _ => f.name.clone(),
                };
                write_text(format_args!(
                    "  {:>4}  LOC {:>3}  CC {:>3}  nesting {}  params {}  {} {name}\n",
                    f.start_line, f.loc, f.cc, f.nesting, f.params, f.kind
                ))?;
            }
            for (code, name, actual, limit) in [
                ("L0002", "loc", f.loc, limits.loc),
                ("L0003", "cc", f.cc, limits.cc),
                ("L0004", "nesting", f.nesting, limits.nesting),
                ("L0005", "params", f.params, limits.params),
            ] {
                check(code, name, actual, limit, Some(&f.span));
            }
        }
    }
    for warning in stale {
        let message = format!(
            "'{}' may be stale after suspension on line {}. Check {} before using it in a write",
            warning.binding, warning.suspension.line, warning.guard
        );
        if report.is_none() {
            eprintln!(
                "{}:{}:{}: L0006: {message}",
                warning.file, warning.span.line, warning.span.column
            );
        }
        diagnostics.push(json!({
            "code":"L0006", "message":message, "file":warning.file, "span":warning.span,
            "precision":"exact", "facts":{"kind":"stale_handle", "binding":warning.binding,
                "suspension":warning.suspension, "guard":warning.guard}
        }));
    }
    let issues = diagnostics.len();
    if let Some(report) = report {
        report.result = json!({
            "summary":{"files":files.len(), "loc":loc, "functions":functions, "max_cc":max_cc, "issues":issues},
            "files":files, "include_tests":include_tests, "limits":(!metrics_only).then_some(limits),
        });
        report.diagnostics = diagnostics;
        if issues != 0 {
            report.outcome = "failed";
        }
    } else {
        write_text(format_args!(
            "Files {}, LOC {loc}, routines {functions}, max CC {max_cc}\n",
            files.len()
        ))?;
        if issues != 0 {
            return Err(format!("Lint findings: {issues}"));
        }
    }
    Ok(())
}
