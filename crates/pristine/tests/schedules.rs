mod support;
use pristine::{
    schedule::{Schedule, MAX_CHOICES},
    EmitOptions, EmitTarget, TestPlan,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

const FILE: &str = "tests/fixtures/tasks/ordering.pr";
const SOURCE: &str = include_str!("fixtures/tasks/ordering.pr");

fn cli(path: impl AsRef<Path>, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pristine"));
    c.arg("test")
        .arg(path.as_ref())
        .arg("--json=v1")
        .args(args)
        .env("PRISTINE_LUNE", support::lune_bin());
    c
}
fn report(cmd: &mut Command, expected: &str) -> Value {
    let output = cmd.output().unwrap();
    let r: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"));
    assert_eq!(r["outcome"], expected, "{cmd:?} {r}");
    assert_eq!(output.status.success(), expected == "ok", "{cmd:?} {r}");
    r
}
fn replay(argv: &Value) -> Command {
    let args = argv.as_array().unwrap();
    assert_eq!(args[0], "pristine");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.args(args.iter().skip(1).map(|arg| arg.as_str().unwrap()))
        .env("PRISTINE_LUNE", support::lune_bin());
    cmd
}

#[test]
fn both_backends_reproduce_and_reduce_the_same_interleaving() {
    for settings in [&[][..], &["--backend", "lune"], &["--release"]] {
        let ordinary = report(&mut cli(FILE, settings), "ok");
        assert_eq!(ordinary["result"]["passed"], 5);
        assert!(ordinary["result"]["tests"][0].get("schedule").is_none());
        let r = report(
            cli(FILE, settings).args(["--schedule-seed", "1", "--schedule-runs", "8"]),
            "failed",
        );
        let s = &r["result"];
        assert_eq!(s["passed"], 4);
        assert_eq!(s["failed"], 1);
        assert_eq!(s["campaign"]["attempted"], 1);
        assert_eq!(s["tests"][2]["schedule"]["widths"], json!([3, 2, 2, 3, 2]));
        assert_eq!(s["reduction"]["original"], json!([0, 0, 1, 0, 1]));
        assert_eq!(s["reduction"]["prefix"], json!([0, 0, 1]));
        assert_eq!(s["reduction"]["limited"], false);
        assert_eq!(
            r["diagnostics"][0]["span"]["start"],
            SOURCE.find("balance.get() == 60").unwrap()
        );
        let compact = report(&mut replay(&s["replay"]["argv"]), "failed");
        assert_eq!(compact["result"]["fingerprint"], s["replay"]["fingerprint"]);
        assert_eq!(compact["result"]["test_indices"], json!([2]));
        assert_eq!(compact["result"]["selected"], 1);
        assert_eq!(
            compact["result"]["tests"][0]["schedule"]["choices"],
            json!([0, 0, 1, 0, 0])
        );
        assert_eq!(
            compact["diagnostics"][0]["span"],
            r["diagnostics"][0]["span"]
        );
        let full = report(
            &mut replay(&s["reduction"]["seed_replay"]["argv"]),
            "failed",
        );
        assert_eq!(full["result"]["tests"], s["tests"]);
        assert_eq!(full["result"]["fingerprint"], s["fingerprint"]);
        let fifo = report(
            cli(FILE, settings).args(["--schedule", "[]", "--test-indices", "2"]),
            "ok",
        );
        assert_eq!(
            fifo["result"]["tests"][0]["schedule"]["choices"],
            json!([0, 0, 0, 0, 0])
        );
    }
}

#[test]
fn noncontiguous_selection_keeps_graph_indices_and_full_seed_precision() {
    let mut first = None;
    for settings in [&[][..], &["--backend", "lune"], &["--release"]] {
        let r = report(
            cli(FILE, settings).args([
                "--test-indices",
                "0,1,3,4",
                "--schedule-seed",
                "18446744073709551600",
                "--schedule-runs",
                "16",
            ]),
            "ok",
        );
        let result = &r["result"];
        assert_eq!(result["selected"], 4);
        assert_eq!(result["completed"], 4);
        assert_eq!(result["campaign"]["passed"], 16);
        assert_eq!(result["schedule_seed"], u64::MAX.to_string());
        assert_eq!(result["tests"][2]["index"], 3);
        assert_eq!(result["tests"][3]["schedule"]["choices"], json!([]));
        assert_eq!(
            result["tests"][0]["schedule"]["widths"],
            json!([3, 2, 2, 3, 2, 2, 3, 2])
        );
        assert_eq!(result["tests"][1]["schedule"]["widths"], json!([3, 2, 2]));
        assert_eq!(
            &result["tests"],
            first.get_or_insert_with(|| result["tests"].clone())
        );
        let repeated = report(&mut replay(&result["replay"]["argv"]), "ok");
        assert_eq!(repeated["result"]["tests"], result["tests"]);
    }
    let out = support::cli(
        "test",
        Path::new(FILE),
        &[
            "--schedule-seed",
            "4",
            "--test-indices",
            "0,1,3",
            "--schedule-runs",
            "3",
        ],
    );
    assert!(support::assert_ok(out).contains("Schedules 3/3"));
    let out = support::cli("test", Path::new(FILE), &["--schedule-seed", "1"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--schedule '0,0,1'"));
}

#[test]
fn invalid_prefixes_indices_and_changed_inputs_never_pass() {
    for invalid in [
        &["--schedule", "0"][..],
        &["--schedule", "01"],
        &["--schedule", "-1"],
        &["--schedule", "1,"],
        &["--schedule", "4097"],
        &["--schedule", "0", "--schedule-seed", "1"],
        &["--schedule-runs", "2"],
        &["--schedule-seed", "1", "--schedule-runs", "0"],
        &["--schedule-seed", "1", "--schedule-runs", "1001"],
        &[
            "--schedule-seed",
            "18446744073709551615",
            "--schedule-runs",
            "2",
        ],
        &["--schedule-seed", "1", "--schedule-seed", "2"],
        &["--test-indices", "1,0"],
        &["--test-indices", "1,1"],
        &["--test-indices", "5"],
        &["--test-indices", "2", "--filter", "channel"],
    ] {
        report(&mut cli(FILE, invalid), "invalid_input");
    }
    for settings in [&[][..], &["--release"]] {
        for (i, prefix, issue) in [
            ("2", "0,2", "unavailable_turn"),
            ("4", "0", "unused_turns"),
            ("2", "0,0,0,0,0,0", "unused_turns"),
        ] {
            let r = report(
                cli(FILE, settings).args(["--test-indices", i, "--schedule", prefix]),
                "invalid_input",
            );
            assert_eq!(r["diagnostics"][0]["facts"]["issue"], issue);
            assert_eq!(r["result"]["passed"], 0);
            assert_eq!(r["result"]["tests"][0]["status"], "invalid");
            assert!(r["result"]["replay"]["argv"].is_null());
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("game.pr");
    fs::write(&file, SOURCE).unwrap();
    let r = report(
        &mut cli(&file, &["--test-indices", "0", "--schedule", "0,0"]),
        "ok",
    );
    let argv = &r["result"]["replay"]["argv"];
    for (from, to) in [
        ("--schedule", "1,0"),
        ("--test-indices", "1"),
        ("--seed", "9"),
        ("--backend", "lune"),
    ] {
        let mut changed = argv.clone();
        let pos = changed
            .as_array()
            .unwrap()
            .iter()
            .position(|v| v == from)
            .unwrap();
        changed[pos + 1] = json!(to);
        let err = report(&mut replay(&changed), "invalid_input");
        assert_eq!(err["diagnostics"][0]["facts"]["issue"], "stale_replay");
        assert_eq!(err["result"]["completed"], 0);
    }
    fs::write(&file, format!("// edited\n{SOURCE}")).unwrap();
    assert_eq!(
        report(&mut replay(argv), "invalid_input")["diagnostics"][0]["facts"]["issue"],
        "stale_replay"
    );
}

#[test]
fn a_reduction_must_not_substitute_an_earlier_assertion() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("competing.pr");
    let source = r#"
test "two payouts" {
    let first=atom(0)
    let a=TaskScope.new()
    spawn(a){ first.set(1) }
    spawn(a){ first.set(2) }
    spawn(a){ assert true }
    join(a)
    assert first.get()==2
    let second=atom(0)
    let b=TaskScope.new()
    spawn(b){ second.set(3) }
    spawn(b){ second.set(4) }
    join(b)
    assert second.get()==4
}
"#;
    fs::write(&file, source).unwrap();
    for settings in [&[][..], &["--release"]] {
        let first = report(cli(&file, settings).args(["--schedule", "1"]), "failed");
        assert_eq!(
            first["diagnostics"][0]["span"]["start"],
            source.find("first.get()").unwrap()
        );
        let sample = report(
            cli(&file, settings).args(["--schedule-seed", "1"]),
            "failed",
        );
        assert_eq!(sample["result"]["reduction"]["prefix"], json!([0, 0, 1]));
        let replayed = report(&mut replay(&sample["result"]["replay"]["argv"]), "failed");
        assert_eq!(
            replayed["diagnostics"][0]["span"]["start"],
            source.find("second.get()").unwrap()
        );
    }
}

#[test]
fn cap_and_unfinished_runs_report_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("many.pr");
    fs::write(
        &file,
        r#"test "many" {
        for i in range(0,4097) { let v=race { i } { i } assert v==i }
    }"#,
    )
    .unwrap();
    for settings in [&[][..], &["--release"]] {
        let r = report(
            cli(&file, settings).args(["--schedule-seed", "1", "--schedule-runs", "4"]),
            "incomplete",
        );
        assert_eq!(r["diagnostics"][0]["code"], "R0007");
        assert_eq!(
            r["result"]["tests"][0]["schedule"]["choices"]
                .as_array()
                .unwrap()
                .len(),
            MAX_CHOICES
        );
        assert_eq!(
            r["result"]["tests"][0]["schedule"]["issue"],
            "schedule_limit"
        );
        assert_eq!(r["result"]["campaign"]["completed"], 0);
        assert_eq!(r["result"]["campaign"]["attempted"], 1);
    }
    fs::write(
        &file,
        r#"test "blocked" {
        let (tx,rx)=channel<int>()
        let head=rx.receive()
        let rest=rx.finish()
    }"#,
    )
    .unwrap();
    for settings in [&[][..], &["--release"]] {
        let r = report(
            cli(&file, settings).args(["--schedule-seed", "1"]),
            "incomplete",
        );
        assert_eq!(r["diagnostics"][0]["code"], "R0007");
        assert_eq!(r["result"]["passed"], 0);
        assert!(r["result"].get("reduction").is_none());
    }
}

#[test]
fn the_schedule_is_reset_per_case_and_excluded_from_game_modules() {
    let m = pristine::compile(SOURCE).unwrap();
    let plan = TestPlan {
        indices: Some(&[0, 2, 4]),
        schedule: Some(Schedule::Seed(1)),
        ..Default::default()
    };
    let run = m.run_test_plan(1, plan);
    assert_eq!(run.iter().map(|t| t.index).collect::<Vec<_>>(), [0, 2, 4]);
    assert!(run[0].error.is_none() && run[1].error.is_some() && run[2].error.is_none());
    assert_eq!(run[1].schedule.as_ref().unwrap().choices, [0, 0, 1, 0, 1]);
    m.run_tests().unwrap();
    for target in [EmitTarget::Module, EmitTarget::Tests] {
        let code = m.emit(target, None).unwrap();
        assert!(!code.contains("__pr_schedule"));
    }
    for release in [false, true] {
        let mut profile = if release {
            EmitOptions::release()
        } else {
            EmitOptions::default()
        };
        for level in 0..=2 {
            profile.optimize = Some(level);
            let script = m
                .emit_with_options(EmitTarget::PlannedTests { seed: 1, plan }, profile)
                .unwrap();
            assert!(script.contains("__pr_schedule"));
            assert!(!script.contains("all three channel messages"));
            support::luau_analyze::check_clean("scheduled", &script);
            let r = report(
                cli(
                    FILE,
                    &[
                        "--schedule-seed",
                        "1",
                        "--test-indices",
                        "0,2,4",
                        "--optimize",
                        &level.to_string(),
                    ],
                )
                .args(if release {
                    vec!["--release"]
                } else {
                    vec!["--backend", "lune"]
                }),
                "failed",
            );
            assert_eq!(r["result"]["tests"][1]["schedule"], json!(run[1].schedule));
            assert_eq!(r["result"]["reduction"]["prefix"], json!([0, 0, 1]));
        }
    }
}

#[test]
fn every_attempt_starts_with_a_clean_host_and_suite_dependencies_prevent_isolation() {
    let manifest =
        "[crate]\nname='app'\nversion='1.0.0'\nrealm='server'\ncapabilities=['datastore','yields']";
    let dir = support::temp_project(
        manifest,
        r#"
test "deposit" {
    assert Engine.datastoreGet("wallets","User_1")==Ok(None)
    assert Engine.datastoreSet("wallets","User_1","10")==Ok(())
}
test "observes a preceding unprovided case" {
    let x=race { 1 } { 2 }
    assert x==1
    assert Engine.datastoreGet("wallets","User_1")==Ok(None)
}
"#,
    );
    for settings in [&[][..], &["--release"]] {
        let r = report(
            cli(dir.path(), settings).args([
                "--filter",
                "deposit",
                "--schedule-seed",
                "7",
                "--schedule-runs",
                "4",
            ]),
            "ok",
        );
        assert_eq!(r["result"]["campaign"]["passed"], 4);
        let all = report(
            cli(dir.path(), settings).args(["--schedule-seed", "1"]),
            "failed",
        );
        assert_eq!(all["result"]["reduction"]["status"], "requires_suite");
        assert_eq!(all["result"]["failed"], 1);
        let repeated = report(&mut replay(&all["result"]["replay"]["argv"]), "failed");
        assert_eq!(all["result"]["tests"], repeated["result"]["tests"]);
    }
}

#[test]
fn malformed_or_out_of_order_decisions_cannot_be_accepted() {
    let schedule = Schedule::Prefix(&[1, 0]);
    for text in [
        "1/0",
        "3/1",
        "3/1,3/0",
        "3/1,2/1",
        "3/2,2/0",
        "2/1,",
        "2/1,2",
        "2/1,2/0/0",
        "3/1,2/0,4098/0",
        "3/1,2/0,02/0",
        "3/1,2/0,2/+0",
    ] {
        assert!(schedule.from_lune(text).is_none(), "{text}");
    }
    let trace = schedule.from_lune("3/1,2/0,2/0").unwrap();
    assert_eq!(trace.choices, [1, 0, 0]);
    assert!(trace.issue.is_none());
    assert_eq!(
        schedule.from_lune("3/1!").unwrap().issue,
        Some("schedule_limit")
    );
}

#[cfg(unix)]
#[test]
fn scheduled_output_requires_the_extra_field_and_valid_seed_choice() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("lune");
    for extra in ["", "\t2/1", "\t1/0", "\t3/0", "\t2/0\textra", "\t2/0,2/1"] {
        let fields = format!("__PRISTINE_TEST_V1__\t4\tno choice here\tpassed\t\t-\t{extra}");
        fs::write(&fake,format!("#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{fields}' '__PRISTINE_RUN_COMPLETE__'\n")).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        let data = report(
            cli(
                FILE,
                &[
                    "--test-indices",
                    "4",
                    "--schedule",
                    "[]",
                    "--backend",
                    "lune",
                    "--release",
                ],
            )
            .env("PRISTINE_LUNE", &fake),
            "incomplete",
        );
        assert_eq!(
            data["diagnostics"][0]["facts"]["issue"],
            "unexpected_result"
        );
        assert_eq!(data["result"]["completed"], 0);
    }
}

#[test]
fn lowering_a_choice_can_make_the_same_schedule_failure_happen_sooner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sooner.pr");
    let source = r#"fn fail_here(cond: bool) { assert cond }
fn pick2() -> int uses reads, writes, yields {
    let first = atom(0); let s = TaskScope.new()
    spawn(s) { if first.get() == 0 { first.set(1) } }
    spawn(s) { if first.get() == 0 { first.set(2) } }
    join(s); first.get()
}
fn pick3() -> int uses reads, writes, yields {
    let first = atom(0); let s = TaskScope.new()
    spawn(s) { if first.get() == 0 { first.set(1) } }
    spawn(s) { if first.get() == 0 { first.set(2) } }
    spawn(s) { if first.get() == 0 { first.set(3) } }
    join(s); first.get()
}
fn pick4() -> int uses reads, writes, yields {
    let first = atom(0); let s = TaskScope.new()
    spawn(s) { if first.get() == 0 { first.set(1) } }
    spawn(s) { if first.get() == 0 { first.set(2) } }
    spawn(s) { if first.get() == 0 { first.set(3) } }
    spawn(s) { if first.get() == 0 { first.set(4) } }
    join(s); first.get()
}
"#;
    // In the first branch the old suffix is no longer needed. In the
    // second it contains a choice of 3 that no longer fits the new pair.
    for (branch, seed, original, issue) in [
        (
            "if a == 2 { fail_here(false) }
          else if a == 3 { if pick3() == 3 { fail_here(false) } }",
            "44",
            json!([1, 2, 1, 2, 0]),
            "unused_turns",
        ),
        (
            "if a == 2 { let _ = pick2(); fail_here(false) }
          else if a == 3 { if pick4() == 4 { fail_here(false) } }",
            "3",
            json!([1, 2, 1, 3, 1, 1]),
            "unavailable_turn",
        ),
    ] {
        let test = format!(
            r#"{source}
test "lower triggers same failure sooner" {{
    if pick2() == 2 {{ let a = pick3(); {branch} }}
}}"#
        );
        fs::write(&path, test).unwrap();
        for settings in [&[][..], &["--backend", "lune"], &["--release"]] {
            let r = report(
                cli(&path, settings).args(["--schedule-seed", seed]),
                "failed",
            );
            let s = &r["result"];
            assert_eq!(s["reduction"]["original"], original);
            assert_eq!(s["reduction"]["prefix"], json!([1, 1]));
            assert_eq!(s["reduction"]["limited"], false);
            let compact = report(&mut replay(&s["replay"]["argv"]), "failed");
            assert_eq!(compact["result"]["fingerprint"], s["replay"]["fingerprint"]);
            assert_eq!(
                compact["diagnostics"][0]["span"],
                r["diagnostics"][0]["span"]
            );
            let strict = report(
                cli(&path, settings).args(["--schedule", "1,1,0,2"]),
                "invalid_input",
            );
            assert_eq!(strict["diagnostics"][0]["facts"]["issue"], issue);
        }
    }
}

#[test]
fn a_batch_limit_stops_recording_even_after_an_unavailable_choice() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.pr");
    fs::write(
        &path,
        r#"test "unavail then wide" {
    let x = race { 1 } { 2 }
    assert x == 1
    let s = TaskScope.new()
    for i in range(0, 4098) { spawn(s) { assert i >= 0 } }
    join(s)
    let y = race { 1 } { 2 }
    assert y == 1
}"#,
    )
    .unwrap();
    for settings in [&[][..], &["--backend", "lune"], &["--release"]] {
        let r = report(
            cli(&path, settings).args(["--schedule", "5"]),
            "invalid_input",
        );
        assert_eq!(
            r["result"]["tests"][0]["schedule"],
            json!({"widths":[2],"choices":[0],"issue":"unavailable_turn"})
        );
    }
}

#[test]
fn a_missing_runner_preserves_the_suite_and_disables_unverifiable_replay() {
    let dir = tempfile::tempdir().unwrap();
    for (flag, value, n) in [("--schedule-seed", "1", 5), ("--test-indices", "1,3", 2)] {
        let r = report(
            cli(FILE, &["--backend", "lune", flag, value])
                .env("PRISTINE_LUNE", dir.path().join("missing")),
            "tool_error",
        );
        assert_eq!(r["diagnostics"][0]["facts"]["tool"], "lune");
        let s = &r["result"];
        assert_eq!(s["selected"], n);
        assert_eq!(s["root_selected"], n);
        assert_eq!(s["tests"].as_array().unwrap().len(), n);
        assert!(s["tests"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["status"] == "not_run"));
        for k in ["completed", "passed", "failed"] {
            assert_eq!(s[k], 0);
        }
        assert_eq!(s.get("fingerprint"), Some(&Value::Null));
        assert_eq!(s["replay"]["supported"], false);
        assert_eq!(s["replay"].get("argv"), Some(&Value::Null));
        if flag == "--schedule-seed" {
            assert_eq!(s["campaign"]["attempted"], 1);
            assert_eq!(s["campaign"]["completed"], 0);
        }
    }
}

#[test]
fn ready_receives_and_headless_engine_timeouts_schedule_only_real_resumptions() {
    let dir = support::temp_project(
        "[crate]\nname='waiting'\nversion='1.0.0'\nrealm='server'\ncapabilities=['reads','writes','yields']",
        include_str!("fixtures/tasks/engine_turn.pr"),
    );
    let m = pristine::project::compile_input(dir.path()).ok().unwrap();
    let plan = TestPlan {
        schedule: Some(Schedule::Seed(44)),
        ..Default::default()
    };
    for profile in [EmitOptions::default(), EmitOptions::release()] {
        let script = m
            .emit_with_options(EmitTarget::PlannedTests { seed: 1, plan }, profile)
            .unwrap();
        support::luau_analyze::check_clean("engine_turn", &script);
    }
    for settings in [&[][..], &["--backend", "lune"], &["--release"]] {
        let r = report(
            cli(dir.path(), settings).args(["--schedule-seed", "44", "--schedule-runs", "8"]),
            "ok",
        );
        let rows = &r["result"]["tests"];
        assert_eq!(rows[0]["schedule"]["widths"], json!([2, 2]));
        assert_eq!(rows[1]["schedule"]["widths"], json!([2]));
        assert_eq!(rows[2]["schedule"]["widths"], json!([2]));
    }
}
