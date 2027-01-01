use serde::Deserialize;
use std::env;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::time::{Duration, Instant};

const DONE: &str = "__PRISTINE_RUN_COMPLETE__";

pub(super) fn runner() -> PathBuf {
    crate::tool_runner("r-engine", "PRISTINE_R_ENGINE")
}

fn harness(script: &str, optimize: Option<u8>) -> String {
    // Keep directives at the start and the first statement on its original line.
    let offset = script
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("--!"))
        .map(str::len)
        .sum();
    let (directives, body) = script.split_at(offset);
    let mut source = String::new();
    if let Some(level) = optimize {
        if !directives.lines().any(|s| s.starts_with("--!optimize ")) {
            source.push_str(&format!("--!optimize {level}\n"));
        }
    }
    source.push_str(directives);
    source.push_str("return function(...) local function __pr_run(...) ");
    source.push_str(body);
    source.push_str(&format!(
        "\nend\n__pr_run(...)\nprint('{DONE}')\nprint('@done')\nend\n"
    ));
    source
}

pub(super) fn run(
    script: &str,
    optimize: Option<u8>,
    context: &str,
) -> Result<(Output, bool), String> {
    let (mode, physics, identity) = match context {
        "client" | "server" => ("play", "on", "2"),
        "edit" => ("edit", "off", "5"),
        _ => return Err(format!("invalid r-engine run context {context:?}")),
    };
    let job = serde_json::json!({
        "id": "pristine",
        "maxThreads": 1,
        "harness": harness(script, optimize),
        "args": [
            "--harness", "Pristine.luau", "--offline", "--unemulated", "error",
            "--run-context", context, "--mode", mode, "--physics", physics,
            "--identity", identity, "--seconds", "30",
            "--max-wall-seconds", "120", "--max-output-bytes", "16777216"
        ],
    });
    let exe = runner();
    let output = invoke(&exe, &job).map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
    decode(output)
}

// One streaming job limits both the number of workers and the physics thread
// budget. Its process, VM and cache go away at the end of the invocation.
fn invoke(exe: &Path, job: &serde_json::Value) -> io::Result<Output> {
    let cwd = tempfile::tempdir()?;
    let dir = cwd.path();
    let mut input = tempfile::tempfile_in(dir)?;
    serde_json::to_writer(&mut input, job)?;
    input.write_all(b"\n")?;
    input.rewind()?;
    let stdout = tempfile::tempfile_in(dir)?;
    let stderr = tempfile::tempfile_in(dir)?;
    let mut cmd = Command::new(if exe.components().count() > 1 {
        std::path::absolute(exe)?
    } else {
        exe.to_owned()
    });
    cmd.current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .env("TEMP", dir)
        .env("TMP", dir)
        .env("R_INTERFACE_STATE_DIR", dir)
        .env("R_INTERFACE_CACHE_DIR", dir)
        .env("RAYON_NUM_THREADS", "1")
        .env("TZ", "UTC")
        .args(["run", "--batch-stream", "--workers", "1", "--threads", "1"])
        .stdin(input)
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?);
    for name in ["PATH", "SystemRoot"] {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < Duration::from_secs(125) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "r-engine timed out",
                ));
            }
        }
    };
    Ok(Output {
        status,
        stdout: read_output(stdout)?,
        stderr: read_output(stderr)?,
    })
}

fn read_output(mut file: File) -> io::Result<Vec<u8>> {
    // The engine's byte cap only covers script output before JSON escaping.
    const MAX_REPORT: u64 = 128 * 1024 * 1024;
    if file.metadata()?.len() > MAX_REPORT {
        return Err(io::Error::other("r-engine report is too large"));
    }
    file.rewind()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    Ok(data)
}

#[derive(Deserialize)]
struct Reply {
    id: String,
    code: u8,
    summary: Option<Summary>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Summary {
    status: String,
    errors: u64,
    output: Vec<Line>,
    failure: Option<String>,
    #[serde(default)]
    unemulated: Vec<Missing>,
}

#[derive(Deserialize)]
struct Missing {
    member: String,
    first: Option<String>,
}

#[derive(Deserialize)]
struct Line {
    kind: String,
    message: String,
    trace: Option<String>,
}

fn failed_status(code: u8) -> ExitStatus {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(i32::from(code.max(1)) << 8)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(u32::from(code.max(1)))
    }
}

fn line(buffer: &mut Vec<u8>, text: &str) {
    buffer.extend_from_slice(text.as_bytes());
    buffer.push(b'\n');
}

fn decode(mut output: Output) -> Result<(Output, bool), String> {
    // A successful stream exit only means that the queue was drained. The
    // individual job, asynchronous handlers and harness each report separately.
    let raw = std::mem::take(&mut output.stdout);
    if !output.status.success() {
        return Ok((output, false));
    }
    let reply: Reply = serde_json::from_slice(&raw).map_err(|e| {
        format!(
            "invalid r-engine reply: {e} {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    if reply.id != "pristine" {
        return Err("unexpected r-engine job id".into());
    }
    if let Some(error) = reply.error {
        return Err(format!("r-engine: {error}"));
    }
    let mut report = reply.summary.ok_or("missing r-engine summary")?;
    let mut complete = match report.status.as_str() {
        "ok" => true,
        "yielded" | "error" => false,
        other => return Err(format!("unexpected r-engine status {other:?}")),
    };
    // The pinned stream writes a timing line to stderr for every job. Strip
    // that line before appending any script diagnostics, keeping tool warnings.
    let progress = format!("r-engine: run {};", report.status);
    output.stderr = output
        .stderr
        .split_inclusive(|&byte| byte == b'\n')
        .filter(|s| !s.starts_with(progress.as_bytes()))
        .flatten()
        .copied()
        .collect();
    let mut failed = reply.code != 0 || report.status == "error" || report.errors > 0;
    if let Some(message) = report.failure {
        line(&mut output.stderr, &message);
        failed = true;
    }
    // Only the harness's last print can complete the job. Do not interpret a
    // similar line embedded in a multi-line print or an engine warning.
    if report
        .output
        .last()
        .is_some_and(|l| l.kind == "print" && l.message == "@done")
    {
        report.output.pop();
    }
    if report
        .output
        .last()
        .is_some_and(|l| l.kind == "print" && l.message == DONE)
    {
        report.output.pop();
    } else {
        complete = false;
    }
    let mut missing = false;
    for entry in report.output {
        match entry.kind.as_str() {
            "print" => line(&mut output.stdout, &entry.message),
            "info" | "warn" => line(&mut output.stderr, &entry.message),
            "missing" | "error" => {
                failed = true;
                missing |= entry.kind == "missing";
                line(&mut output.stderr, &entry.message);
                if let Some(trace) = entry.trace {
                    line(&mut output.stderr, &trace);
                }
            }
            other => return Err(format!("unexpected r-engine output kind {other:?}")),
        }
    }
    if !missing {
        for entry in report.unemulated {
            failed = true;
            let source = entry.first.as_deref().unwrap_or("r-engine");
            line(
                &mut output.stderr,
                &format!("{source}: {} is not emulated", entry.member),
            );
        }
    }
    if failed {
        output.status = failed_status(reply.code);
        if output.stderr.is_empty() {
            line(&mut output.stderr, "r-engine job failed");
        }
    }
    Ok((output, complete && !failed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn output(raw: &[u8]) -> Output {
        Output {
            status: ExitStatus::default(),
            stdout: raw.to_vec(),
            stderr: Vec::new(),
        }
    }

    fn result(summary: serde_json::Value) -> (Output, bool) {
        let reply = json!({"id":"pristine", "code":0, "summary":summary});
        decode(output(reply.to_string().as_bytes())).unwrap()
    }

    #[test]
    fn harness_preserves_directives_and_source_lines_after_early_returns() {
        let script = "--!native\n--!optimize 2\n--!strict\nlocal x = ...\nreturn x";
        let raw = harness(script, Some(2));
        assert!(raw.starts_with("--!native\n--!optimize 2\n--!strict\nreturn function("));
        assert_eq!(raw.lines().nth(4), Some("return x"));
        assert!(raw.contains("return x\nend\n__pr_run(...)\nprint("));
        assert!(harness("return\n", Some(0)).starts_with("--!optimize 0\n"));
    }

    #[test]
    fn only_script_prints_become_stdout() {
        let (out, complete) = result(json!({"status":"ok","errors":0,"output":[
            {"kind":"print","message":"a\tb\nc\t"},
            {"kind":"warn","message":"warning"},
            {"kind":"print","message":DONE},
            {"kind":"print","message":"@done"}
        ]}));
        assert!(complete && out.status.success());
        assert_eq!(out.stdout, b"a\tb\nc\t\n");
        assert_eq!(out.stderr, b"warning\n");
    }

    #[test]
    fn successful_job_is_quiet_without_hiding_diagnostics() {
        let reply = json!({"id":"pristine","code":0,"summary":{
            "status":"ok","errors":0,"output":[{"kind":"print","message":DONE}]
        }});
        let mut job = output(reply.to_string().as_bytes());
        job.stderr = b"r-engine: run ok; 1 frames; 3 output lines; 0 errors; 0.14s\n".to_vec();
        let (quiet, complete) = decode(job.clone()).unwrap();
        assert!(complete && quiet.stderr.is_empty());
        line(&mut job.stderr, "tool warning");
        assert_eq!(decode(job).unwrap().0.stderr, b"tool warning\n");
    }

    #[test]
    fn a_drained_stream_can_have_missing_or_failed_work() {
        let end = json!({"kind":"print","message":DONE});
        for summary in [
            json!({"status":"ok","errors":0,"output":[{"kind":"print","message":format!("x\n{DONE}")}]}),
            json!({"status":"yielded","errors":0,"output":[end]}),
            json!({"status":"ok","errors":0,"output":[{"kind":"warn","message":DONE}]}),
        ] {
            let (out, complete) = result(summary);
            assert!(out.status.success() && !complete);
        }
        for summary in [
            json!({"status":"error","errors":0,"output":[],"failure":"runtime error"}),
            json!({"status":"ok","errors":1,"output":[end,{"kind":"error","message":"fault"}]}),
            json!({"status":"ok","errors":0,"output":[{"kind":"missing","message":"feature"},end]}),
            json!({"status":"ok","errors":0,"output":[end],"unemulated":[{"member":"Move"}]}),
        ] {
            let (out, complete) = result(summary);
            assert!(!complete && !out.status.success() && !out.stderr.is_empty());
        }
    }

    #[test]
    fn reject_invalid_or_wrong_replies_and_keep_failure_status() {
        for raw in [
            "",
            "garbage",
            r#"{"id":"pristine","code":0}"#,
            r#"{"id":"other","code":0,"summary":{"status":"ok","errors":0,"output":[]}}"#,
            r#"{"id":"pristine","code":0,"summary":{"status":"ok","errors":0,"output":[]}}{}"#,
        ] {
            assert!(decode(output(raw.as_bytes())).is_err());
        }
        let reply = json!({"id":"pristine","code":126,"summary":{
            "status":"error","errors":1,
            "output":[{"kind":"error","message":"timeout","trace":"Pristine:42:"}]
        }});
        let (out, complete) = decode(output(reply.to_string().as_bytes())).unwrap();
        assert_eq!(out.status.code(), Some(126));
        assert!(!complete);
        assert_eq!(out.stderr, b"timeout\nPristine:42:\n");
        let mut failed = output(b"tool output");
        failed.status = failed_status(2);
        failed.stderr = b"bad option".to_vec();
        let (out, complete) = decode(failed).unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(!complete && out.stdout.is_empty());
        assert_eq!(out.stderr, b"bad option");
    }
}
