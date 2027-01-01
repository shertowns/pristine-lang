mod support;

use serde_json::{json, Value};
use std::fs;
use std::process::Command;

fn fuzz(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg("fuzz").args(args).arg("--json=v1");
    cmd
}

fn report(cmd: &mut Command, outcome: &str) -> Value {
    let output = cmd.output().unwrap();
    let data: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"));
    assert_eq!(data["outcome"], outcome, "{data}");
    assert_eq!(data["command"], "fuzz");
    assert_eq!(data["schema_version"], 1);
    assert_eq!(output.status.success(), outcome == "ok");
    data
}

fn replay(data: &Value) -> Command {
    let replay = &data["result"]["replay"];
    assert_eq!(replay["supported"], true);
    let args = replay["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.args(args.skip(1));
    cmd
}

#[test]
fn property_mode_selects_only_root_properties_and_counts_both_backends() {
    let manifest = "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\ndep={path='dep'}\n";
    let project = support::temp_project(
        manifest,
        r#"
        test "ordinary" { assert false }
        property "repeatable" (flag: bool) { assert flag || !flag }
        property "other" (n: int) { assert false }
    "#,
    );
    support::write_package(
        &project.path().join("dep"),
        "[crate]\nname='other'\nversion='1.0.0'\n",
        r#"property "repeatable" (n:int) { assert false }"#,
    );
    let args = &[
        ".",
        "--filter",
        "repeatable",
        "--seed",
        "18446744073709551614",
        "--runs",
        "2",
        "--backend",
        "both",
        "--release",
        "--optimize",
        "1",
    ];
    let result = report(fuzz(args).current_dir(project.path()), "ok");
    let r = &result["result"];
    assert_eq!(r["completed"], 2);
    assert_eq!(r["properties"], 1);
    assert_eq!(r["trials_per_backend"], 68);
    assert_eq!(r["profile"], "release");
    assert_eq!(r["optimize"], 1);
    assert_eq!(
        report(replay(&result).current_dir(project.path()), "ok"),
        result
    );
    let empty = report(
        fuzz(&[".", "--filter", "ordinary"]).current_dir(project.path()),
        "failed",
    );
    assert_eq!(empty["diagnostics"][0]["facts"]["issue"], "empty_selection");
    fs::write(project.path().join("dep/src/lib.pr"), "").unwrap();
    let stale = report(replay(&result).current_dir(project.path()), "invalid_input");
    assert_eq!(stale["result"]["completed"], 0);
    assert_eq!(stale["diagnostics"][0]["facts"]["issue"], "stale_replay");
    assert_eq!(stale["result"]["replay"]["supported"], false);
}

#[test]
fn minimized_counterexamples_replay_just_the_stopped_seed() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("sample inputs.pr");
    // This interior value appears in seed 42, after seed 41 has passed.
    fs::write(
        &path,
        r#"property "sampled interior" (n:int) {
        assert n != 2646645908401725
    }"#,
    )
    .unwrap();
    for backend in ["reference", "lune", "r-engine"] {
        let data = report(
            &mut fuzz(&[
                path.to_str().unwrap(),
                "--backend",
                backend,
                "--seed",
                "41",
                "--runs",
                "3",
            ]),
            "failed",
        );
        let r = &data["result"];
        assert_eq!(r["completed"], 1);
        assert_eq!(r["stopped_seed"], "42");
        assert_eq!(r["stopped_backend"], backend);
        assert_eq!(
            r["tests"][0]["inputs"]["n"],
            json!({"type":"int","value":2646645908401725_i64})
        );
        assert_eq!(data["diagnostics"][0]["code"], "R0002");
        let again = report(&mut replay(&data), "failed");
        assert_eq!(again["result"]["runs"], 1);
        assert_eq!(again["result"]["seed"], "42");
        assert_eq!(again["result"]["tests"], r["tests"]);
    }
}

#[test]
fn compiler_case_replays_exactly_and_bad_options_do_not_run() {
    let a = report(
        &mut fuzz(&["--seed", "18446744073709551615", "--case", "0"]),
        "ok",
    );
    assert_eq!(a["result"]["backend"], "r-engine");
    assert_eq!(a["result"]["comparisons"], 18 * 6);
    assert_eq!(a["result"]["programs"], 1);
    assert_eq!(report(&mut replay(&a), "ok"), a);
    for args in [
        &["--runs", "0"][..],
        &["--seed", "-1"],
        &["--runs", "x"],
        &["--case", "216"],
        &["--seed", "18446744073709551615", "--runs", "2"],
        &["--case", "1", "--case", "3"],
        &["--release"],
        &["main.pr", "--case", "1"],
        &["main.pr", "--backend", "bad"],
        &["main.pr", "--optimize", "3"],
        &["main.pr", "--backend", "reference", "--release"],
    ] {
        report(&mut fuzz(args), "invalid_input");
    }
}

#[test]
fn missing_runner_fails_both_modes_without_false_success() {
    let source = "tests/fixtures/properties/seeded.pr";
    for (args, tool) in [
        (&["--case", "0"][..], "r-engine"),
        (&[source, "--backend", "lune", "--release"], "lune"),
        (&[source, "--release"], "r-engine"),
        (&[source, "--backend", "both"], "r-engine"),
    ] {
        let data = report(
            fuzz(args)
                .env("PRISTINE_LUNE", "/pristine-no-such-runner")
                .env("PRISTINE_R_ENGINE", "/pristine-no-such-runner"),
            "tool_error",
        );
        assert_eq!(data["result"]["completed"], 0);
        assert_eq!(data["diagnostics"][0]["facts"]["tool"], tool);
    }
}

#[cfg(unix)]
#[test]
fn differential_oracle_rejects_mutated_code_and_incomplete_batches() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let runner = dir.path().join("runner");
    let real = std::env::var_os("PRISTINE_R_ENGINE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| support::repo().join("tools/.bin/r-engine"));
    let real = if real.components().count() > 1 {
        std::path::absolute(real).unwrap()
    } else {
        real
    };
    let executable = real.to_string_lossy().replace('\'', "'\\''");
    // Mutate the emitted probe in the job sent to the real runner.
    fs::write(
        &runner,
        format!("#!/bin/sh\nsed 's/check(m.probe,/check(function() return 123 end,/g' | '{executable}' \"$@\"\n"),
    )
    .unwrap();
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
    let data = report(
        fuzz(&["--seed", "12", "--runs", "3", "--case", "0"]).env("PRISTINE_R_ENGINE", &runner),
        "failed",
    );
    let d = &data["diagnostics"][0];
    assert_eq!(d["code"], "F0002");
    assert_eq!(d["facts"]["case"], 0);
    assert_eq!(d["facts"]["profile"], "dev");
    assert_eq!(d["facts"]["optimize"], 0);
    assert_eq!(d["facts"]["expected"]["value"], "0");
    assert_eq!(d["facts"]["actual"]["value"], "123");
    assert_eq!(d["facts"]["arguments"], json!([0, 0, false]));
    assert!(d["facts"]["source"].as_str().unwrap().contains("x + y"));
    assert_eq!(report(&mut replay(&data), "ok")["result"]["programs"], 1);
    let done = "__PRISTINE_RUN_COMPLETE__";
    for transcript in [
        &[][..],
        &["checked\t18"],
        &["checked\t17", done],
        &["mismatch\t18\ttrue\t123", done],
    ] {
        let messages: Vec<_> = transcript
            .iter()
            .map(|line| json!({"kind":"print", "message":line}))
            .collect();
        let reply = json!({"id":"pristine", "code":0, "summary":{"status":"ok","errors":0,"output":messages}});
        fs::write(
            &runner,
            format!("#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{reply}'\n"),
        )
        .unwrap();
        let data = report(
            fuzz(&["--case", "0"]).env("PRISTINE_R_ENGINE", &runner),
            "incomplete",
        );
        assert_eq!(data["result"]["completed"], 0);
        assert_eq!(data["diagnostics"][0]["code"], "R0007");
    }
}
