//! Evaluate each generated program once in the interpreter, then check exactly
//! the same inputs and result (or runtime code) at all six Luau settings.
use super::corpus;
use crate::r_engine;
use pristine::{compile, EmitOptions, EmitTarget, Module, Value};
use serde_json::{json, Value as Json};
use std::fmt::Write;

pub(super) struct Failure {
    pub outcome: &'static str,
    pub code: &'static str,
    pub message: String,
    pub facts: Json,
}

impl Failure {
    fn program(index: usize, source: &str, phase: &str, message: String) -> Self {
        Self {
            outcome: "failed",
            code: "F0001",
            message,
            facts: json!({"phase":phase, "case":index, "source":source}),
        }
    }

    fn runner(message: String) -> Self {
        Self {
            outcome: "tool_error",
            code: "E0000",
            message,
            facts: json!({"tool":"r-engine"}),
        }
    }
}

struct Program {
    index: usize,
    source: String,
    module: Module,
    checks: String,
    expected: Vec<Json>,
}

type Input = (i64, i64, bool);

fn prepare(index: usize, source: String, inputs: &[Input]) -> Result<Program, Failure> {
    let fail = |phase, message| Failure::program(index, &source, phase, message);
    let module =
        compile(&source).map_err(|e| fail("compile", format!("{}: {}", e.code, e.message)))?;
    let mut checks = String::new();
    let mut expected = Vec::new();
    for &(x, y, flag) in inputs {
        let args = [Value::Int(x), Value::Int(y), Value::Bool(flag)];
        let (ok, literal, label) = match module.run("probe", &args) {
            Ok(Value::String(s)) => (true, format!("{s:?}"), s),
            Ok(v @ (Value::Int(_) | Value::Bool(_))) => (true, v.to_string(), v.to_string()),
            Ok(v) => return Err(fail("reference", format!("unexpected probe result {v}"))),
            Err(e) if matches!(e.code, "R0001" | "R0002") => {
                (false, format!("'{}'", e.code), e.code.to_owned())
            }
            Err(e) => return Err(fail("reference", format!("{}: {}", e.code, e.message))),
        };
        expected.push(json!({"ok":ok,"value":label}));
        writeln!(
            checks,
            "if not check(m.probe, {x}, {y}, {flag}, {ok}, {literal}) then return end"
        )
        .unwrap();
    }
    Ok(Program {
        index,
        source,
        module,
        checks,
        expected,
    })
}

// Emit a bounded, single-line failure frame. Do not rely on the job status
// alone. A suspended chunk can exit successfully without running every check.
const CHECK: &str = r#"
local count = 0
local function check(probe, x, y, flag, expectedOk, expected)
    local ok, actual = pcall(probe, x, y, flag)
    if not ok then
        actual = string.match(tostring(actual), 'R%d+') or tostring(actual)
    end
    if ok ~= expectedOk or actual ~= expected then
        local observed = string.gsub(tostring(actual), '[\r\n]', ' ')
        print('mismatch\t' .. tostring(count) .. '\t' .. tostring(ok) .. '\t' .. observed)
        return false
    end
    count += 1
    return true
end
"#;

fn compare(programs: &[Program], inputs: &[Input], profile: EmitOptions) -> Result<(), Failure> {
    let level = profile.optimize.unwrap();
    let mut script = format!("--!optimize {level}\n{CHECK}");
    for p in programs {
        let err = |message| Failure::program(p.index, &p.source, "emit", message);
        let code = p
            .module
            .emit_with_options(EmitTarget::Module, profile)
            .map_err(|e| err(format!("{}: {}", e.code, e.message)))?;
        if !code
            .lines()
            .take(2)
            .any(|line| line == format!("--!optimize {level}"))
        {
            return Err(err(format!("missing Luau optimization level {level}")));
        }
        writeln!(
            script,
            "do\nlocal m = (function()\n{code}\nend)()\n{}end",
            p.checks
        )
        .unwrap();
    }
    script.push_str("print('checked\\t' .. tostring(count))\n");
    let (output, complete) =
        r_engine::run(&script, profile.optimize, "client").map_err(Failure::runner)?;
    if !output.status.success() {
        return Err(Failure::runner(format!(
            "r-engine exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let response = stdout.trim_end_matches(['\r', '\n']);
    let total = programs.len() * inputs.len();
    if complete && response == format!("checked\t{total}") {
        return Ok(());
    }
    if complete && !response.contains(['\r', '\n']) {
        let mut parts = response.splitn(4, '\t');
        if let (Some("mismatch"), Some(row), Some(ok @ ("true" | "false")), Some(actual)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            if let Some(row) = row.parse::<usize>().ok().filter(|n| *n < total) {
                let p = &programs[row / inputs.len()];
                let i = row % inputs.len();
                let (x, y, flag) = inputs[i];
                let expected = &p.expected[i];
                let mut failure = Failure::program(p.index, &p.source, "compare",
                    format!("probe({x}, {y}, {flag}) expected {expected}, r-engine returned ok={ok}, value={actual}"));
                failure.code = "F0002";
                failure.facts["arguments"] = json!([x, y, flag]);
                failure.facts["expected"] = expected.clone();
                failure.facts["actual"] = json!({"ok":ok=="true","value":actual});
                return Err(failure);
            }
        }
    }
    Err(Failure {
        outcome: "incomplete",
        code: "R0007",
        message: "incomplete differential batch".into(),
        facts: json!({"issue":"incomplete_run","expected":total,"response":response}),
    })
}

pub(super) struct Counts {
    pub programs: usize,
    pub inputs: usize,
}

pub(super) fn check(seed: u64, case: Option<usize>) -> Result<Counts, Failure> {
    let sources = corpus::programs(seed);
    if case.is_some_and(|i| i >= sources.len()) {
        return Err(Failure {
            outcome: "invalid_input",
            code: "E0001",
            message: format!("expected --case in 0..{}", sources.len()),
            facts: json!({"kind":"arguments"}),
        });
    }
    let inputs = corpus::inputs(seed);
    let programs = sources
        .into_iter()
        .enumerate()
        .filter(|(index, _)| case.is_none_or(|i| *index == i))
        .map(|(index, source)| prepare(index, source, &inputs))
        .collect::<Result<Vec<_>, _>>()?;
    for release in [false, true] {
        for level in 0..=2 {
            let mut profile = if release {
                EmitOptions::release()
            } else {
                EmitOptions::dev(None)
            };
            profile.optimize = Some(level);
            compare(&programs, &inputs, profile).map_err(|mut failure| {
                failure.facts["profile"] = json!(if release { "release" } else { "dev" });
                failure.facts["optimize"] = level.into();
                failure
            })?;
        }
    }
    Ok(Counts {
        programs: programs.len(),
        inputs: inputs.len(),
    })
}
