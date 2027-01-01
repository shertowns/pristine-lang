//! Versioned test reports. All runners use the same test selection, property
//! domains and source snapshot. The legacy --json and text formats stay intact.
use crate::{unescape_luau_field, v1, Backend};
use pristine::{
    schedule::{Schedule, Trace},
    EmitOptions, EmitTarget, Module, SourceMap, TestCase, TestPlan,
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) struct Options<'a> {
    pub indices: Option<&'a [usize]>,
    pub schedule: Option<Schedule<'a>>,
    pub seed: u64,
    pub filter: Option<&'a str>,
    pub root_only: bool,
    pub fail_empty: bool,
    pub replay_fingerprint: Option<&'a str>,
    pub backend: Backend,
    pub emit: EmitOptions,
}

pub(super) struct Report {
    pub outcome: &'static str,
    pub diagnostics: Vec<Value>,
    pub result: Value,
}

impl<'a> Options<'a> {
    fn plan(&self) -> TestPlan<'a> {
        TestPlan {
            filter: self.filter,
            root_only: self.root_only,
            indices: self.indices,
            schedule: self.schedule,
        }
    }

    pub(super) fn settings(&self) -> Value {
        let profile = if !self.backend.emitted() {
            "reference"
        } else if self.emit.release {
            "release"
        } else {
            "dev"
        };
        let mut settings = json!({
            "backend": self.backend.name(),
            "profile": profile,
            "optimize": self.backend.emitted().then_some(self.emit.optimize).flatten(),
            "seed": self.seed.to_string(),
            "filter": self.filter,
            "root_only": self.root_only,
            "fail_empty": self.fail_empty,
        });
        if let Some(indices) = self.indices {
            settings["test_indices"] = json!(indices);
        }
        match self.schedule {
            Some(Schedule::Seed(seed)) => settings["schedule_seed"] = json!(seed.to_string()),
            Some(Schedule::Prefix(turns)) => settings["schedule_prefix"] = json!(turns),
            None => (),
        }
        settings
    }

    fn argv(&self, path: &Path, fingerprint: &str) -> Vec<String> {
        let mut args = vec![
            "pristine".into(),
            "test".into(),
            path.to_string_lossy().into_owned(),
            "--json=v1".into(),
            "--backend".into(),
            self.backend.name().into(),
            "--seed".into(),
            self.seed.to_string(),
        ];
        if self.backend.emitted() {
            if self.emit.release {
                args.push("--release".into());
            }
            if let Some(level) = self.emit.optimize {
                args.extend(["--optimize".into(), level.to_string()]);
            }
        }
        if let Some(needle) = self.filter {
            args.extend(["--filter".into(), needle.into()]);
        }
        if self.root_only {
            args.push("--root-only".into());
        }
        if self.fail_empty {
            args.push("--fail-empty".into());
        }
        if let Some(indices) = self.indices {
            args.extend(["--test-indices".into(), encode_indices(indices)]);
        }
        match self.schedule {
            Some(Schedule::Seed(seed)) => args.extend(["--schedule-seed".into(), seed.to_string()]),
            Some(Schedule::Prefix(choices)) => {
                args.extend(["--schedule".into(), encode_indices(choices)])
            }
            None => (),
        }
        args.extend(["--replay-fingerprint".into(), fingerprint.into()]);
        args
    }
}

fn encode_indices(indices: &[usize]) -> String {
    if indices.is_empty() {
        "[]".to_owned()
    } else {
        indices
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn diagnostic(code: &str, message: &str, facts: Value) -> Value {
    json!({
        "code": code, "message": message, "facts": facts,
        "file": null, "span": null, "precision": "unavailable",
    })
}

pub(super) fn luau_diagnostic(
    m: &Module,
    path: &Path,
    map: &SourceMap,
    code: &str,
    message: &str,
) -> Value {
    let mut error = diagnostic(code, message, json!({}));
    let mut frames = Vec::new();
    for (line, entry) in map.frames(message) {
        let Some((source, offset)) = m.test_frame(entry) else {
            continue;
        };
        let file = v1::source_path(path, &source);
        // The narrowest statement is a hint, not an exact expression span.
        let span = json!({
            "start": offset, "end": offset, "line": entry.pr_line, "column": entry.pr_col,
        });
        if frames.is_empty() {
            error["file"] = json!(file);
            error["span"] = span.clone();
            error["precision"] = "approximate".into();
        }
        frames.push(json!({
            "file": file, "span": span, "precision": "approximate",
            "symbol": entry.symbol, "luau_line": line,
        }));
    }
    error["frames"] = Value::Array(frames);
    error
}

struct Suite<'a> {
    path: &'a Path,
    expected: Vec<TestCase>,
    rows: Vec<Value>,
    diagnostics: Vec<Value>,
    completed: usize,
    failed: usize,
}

impl<'a> Suite<'a> {
    fn new(path: &'a Path, expected: Vec<TestCase>) -> Self {
        let rows = expected
            .iter()
            .map(|case| {
                json!({
                    "index": case.index, "package": case.package, "root": case.root,
                    "file": v1::source_path(path, &case.file), "name": case.name,
                    "kind": if case.property { "property" } else { "test" },
                    "status": "not_run",
                })
            })
            .collect();
        Self {
            path,
            expected,
            rows,
            diagnostics: Vec::new(),
            completed: 0,
            failed: 0,
        }
    }

    fn record(
        &mut self,
        pos: usize,
        error: Option<Value>,
        inputs: Option<Value>,
        schedule: Option<Trace>,
    ) {
        let row = &mut self.rows[pos];
        if let Some(trace) = schedule {
            row["schedule"] = json!(trace);
            if let Some(issue) = trace.issue {
                let limited = issue == "schedule_limit";
                let msg = match issue {
                    "unavailable_turn" => "schedule choice exceeds the available tasks",
                    "unused_turns" => "schedule has choices after the last runnable batch",
                    _ => "schedule exceeds the ready batch or decision limit",
                };
                row["status"] = if limited { "incomplete" } else { "invalid" }.into();
                row["diagnostic_index"] = self.diagnostics.len().into();
                self.diagnostics.push(diagnostic(
                    if limited { "R0007" } else { "E0254" },
                    msg,
                    json!({"issue":issue, "test_index":row["index"]}),
                ));
                return;
            }
        }
        if let Some(mut error) = error {
            error["facts"]["test_index"] = row["index"].clone();
            let blocked = error["code"] == "R0007";
            row["status"] = if blocked { "incomplete" } else { "failed" }.into();
            row["diagnostic_index"] = self.diagnostics.len().into();
            self.diagnostics.push(error);
            if let Some(inputs) = inputs {
                row["inputs"] = inputs;
            }
            if blocked {
                return;
            }
            self.failed += 1;
        } else {
            row["status"] = "passed".into();
        }
        self.completed += 1;
    }

    fn reference(
        &mut self,
        m: &Module,
        options: &Options<'_>,
    ) -> Result<(), (&'static str, Value)> {
        let results = m.run_test_plan(options.seed, options.plan());
        if !results
            .iter()
            .map(|r| r.index)
            .eq(self.expected.iter().map(|c| c.index))
        {
            return Err((
                "incomplete",
                diagnostic(
                    "R0007",
                    "unexpected reference test results",
                    json!({"issue":"unexpected_result", "expected": self.expected.len(), "received": results.len()}),
                ),
            ));
        }
        for (pos, outcome) in results.into_iter().enumerate() {
            let error = outcome.error.as_ref().map(|d| v1::diagnostic(self.path, d));
            self.record(pos, error, outcome.inputs, outcome.schedule);
        }
        Ok(())
    }

    // Only accept complete, ordered frames for the selected test identities.
    // The test index belongs to the entire graph and disambiguates equal names.
    fn consume(
        &mut self,
        m: &Module,
        options: &Options<'_>,
        map: &SourceMap,
        pos: usize,
        line: &str,
    ) -> Option<()> {
        let case = self.expected.get(pos)?;
        let mut parts = line.split('\t');
        let index = parts.next()?.parse::<usize>().ok()?;
        let name = unescape_luau_field(parts.next()?);
        let status = parts.next()?;
        let code = parts.next()?;
        let row = parts.next()?;
        let message = unescape_luau_field(parts.next()?);
        let schedule = match options.schedule {
            Some(schedule) => Some(schedule.from_lune(parts.next()?)?),
            None => None,
        };
        if index != case.index || name != case.name || parts.next().is_some() {
            return None;
        }
        let (error, inputs) = match status {
            "passed" if code.is_empty() && row == "-" && message.is_empty() => (None, None),
            "failed" => {
                let inputs = if case.property {
                    let indices = if row.is_empty() {
                        Vec::new()
                    } else {
                        row.split(',')
                            .map(|s| s.parse::<usize>().ok()?.checked_sub(1))
                            .collect::<Option<Vec<_>>>()?
                    };
                    Some(m.test_property_inputs(index, options.seed, &indices)?)
                } else if row == "-" {
                    None
                } else {
                    return None;
                };
                let code = if code.is_empty() { "R0000" } else { code };
                (
                    Some(luau_diagnostic(m, self.path, map, code, &message)),
                    inputs,
                )
            }
            _ => return None,
        };
        self.record(pos, error, inputs, schedule);
        Some(())
    }

    fn emitted(&mut self, m: &Module, options: &Options<'_>) -> Result<(), (&'static str, Value)> {
        let target = EmitTarget::PlannedTests {
            seed: options.seed,
            plan: options.plan(),
        };
        let backend = options.backend;
        let (script, map) = backend
            .emit(m, target, options.emit)
            .map_err(|d| ("failed", v1::diagnostic(self.path, &d)))?;
        let (output, complete) = backend
            .run(m, &script, options.emit.optimize)
            .map_err(|e| {
                (
                    "tool_error",
                    diagnostic("E0000", &e, json!({"tool":backend.name()})),
                )
            })?;
        let mut received = 0;
        let mut malformed = false;
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some(frame) = line.strip_prefix("__PRISTINE_TEST_V1__\t") {
                if self.consume(m, options, &map, received, frame).is_none() {
                    malformed = true;
                    break;
                }
                received += 1;
            } else {
                eprintln!("{line}");
            }
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let message = if stderr.is_empty() {
                format!("{} exited with {}", backend.label(), output.status)
            } else {
                stderr.into_owned()
            };
            let mut error = luau_diagnostic(m, self.path, &map, "E0000", &message);
            error["facts"] = json!({"tool":backend.name(), "exit_code":output.status.code()});
            return Err(("tool_error", error));
        }
        if !stderr.is_empty() {
            eprint!("{stderr}");
        }
        if malformed || !complete || received != self.expected.len() {
            let next = self.expected.get(received).map(|test| test.index);
            return Err((
                "incomplete",
                diagnostic(
                    "R0007",
                    &format!("incomplete {} test run", backend.label()),
                    json!({
                        "issue": if malformed { "unexpected_result" } else { "incomplete_run" },
                        "expected": self.expected.len(), "received": received, "next_test_index": next,
                    }),
                ),
            ));
        }
        Ok(())
    }
}

pub(super) fn run(m: &Module, path: &Path, options: Options<'_>) -> Report {
    let mut result = options.settings();
    let mut selected = m.test_cases(options.filter, options.root_only);
    selected.retain(|case| options.plan().includes(case.index));
    let mut suite = Suite::new(path, selected);
    let tools = (options.indices.is_some()
        || options.schedule.is_some()
        || options.backend == Backend::REngine)
        .then(|| crate::identity::test_tools(options.backend))
        .transpose();
    let fingerprint = tools.as_ref().ok().map(|tools| {
        let mut settings = result.clone();
        if let Some(tools) = tools {
            settings["tools"] = tools.clone();
        }
        m.test_fingerprint(settings.to_string().as_bytes())
    });
    let status = if let Err((tool, message)) = tools {
        Err((
            "tool_error",
            diagnostic("E0000", &message, json!({"issue":"test_tool","tool":tool})),
        ))
    } else if options
        .replay_fingerprint
        .is_some_and(|expected| Some(expected) != fingerprint.as_deref())
    {
        Err((
            "invalid_input",
            diagnostic(
                "E0001",
                "stale test replay",
                json!({
                    "issue":"stale_replay", "expected":options.replay_fingerprint, "actual":fingerprint,
                }),
            ),
        ))
    } else if options.indices.is_some_and(|indices| {
        !indices
            .iter()
            .copied()
            .eq(suite.expected.iter().map(|t| t.index))
    }) {
        Err((
            "invalid_input",
            diagnostic(
                "E0254",
                "test indices must select existing tests within the requested filter",
                json!({"issue":"unavailable_test"}),
            ),
        ))
    } else if matches!(options.schedule, Some(Schedule::Prefix(_))) && suite.expected.len() != 1 {
        Err((
            "invalid_input",
            diagnostic(
                "E0254",
                "--schedule needs exactly one test, select it with --filter or --test-indices",
                json!({"issue":"schedule_selection"}),
            ),
        ))
    } else if (options.fail_empty || options.schedule.is_some()) && suite.expected.is_empty() {
        Err((
            "failed",
            diagnostic(
                "E0001",
                "no tests selected",
                json!({"issue":"empty_selection"}),
            ),
        ))
    } else if suite.expected.is_empty() && options.indices.is_some() {
        Ok(())
    } else if options.backend.emitted() {
        suite.emitted(m, &options)
    } else {
        suite.reference(m, &options)
    };
    let outcome = match status {
        Err((outcome, diagnostic)) => {
            suite.diagnostics.push(diagnostic);
            outcome
        }
        Ok(()) if suite.rows.iter().any(|row| row["status"] == "invalid") => "invalid_input",
        Ok(()) if suite.completed != suite.expected.len() => "incomplete",
        Ok(()) if suite.failed > 0 => "failed",
        Ok(()) => "ok",
    };
    result["selected"] = suite.expected.len().into();
    result["root_selected"] = suite
        .expected
        .iter()
        .filter(|case| case.root)
        .count()
        .into();
    result["completed"] = suite.completed.into();
    result["passed"] = (suite.completed - suite.failed).into();
    result["failed"] = suite.failed.into();
    result["tests"] = Value::Array(suite.rows);
    result["fingerprint"] = json!(fingerprint);
    let guard = fingerprint
        .as_deref()
        .filter(|_| outcome != "invalid_input");
    result["replay"] = json!({
        "kind": if options.schedule.is_some() {"scheduled_tests"}else{"seeded_tests"}, "supported": guard.is_some(),
        "argv": guard.map(|key| options.argv(path, key)),
    });
    Report {
        outcome,
        diagnostics: suite.diagnostics,
        result,
    }
}
