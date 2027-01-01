mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

fn cli(file: impl AsRef<Path>, options: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg("test")
        .arg(file.as_ref())
        .arg("--json=v1")
        .args(options)
        .env("PRISTINE_LUNE", support::lune_bin());
    cmd
}

fn report(cmd: &mut Command, outcome: &str) -> Value {
    let run = cmd.output().unwrap();
    let data: Value = serde_json::from_slice(&run.stdout).unwrap_or_else(|e| {
        panic!(
            "{cmd:?}: {e}: stdout={:?}, stderr={:?}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        )
    });
    assert_eq!(data["schema_version"], 1);
    assert_eq!(data["command"], "test");
    assert_eq!(data["outcome"], outcome, "{data}");
    assert_eq!(run.status.success(), outcome == "ok", "{data}");
    data
}

fn replay(data: &Value) -> Command {
    let args = data["result"]["replay"]["argv"].as_array().unwrap();
    assert_eq!(args[0], "pristine");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.args(args[1..].iter().map(|arg| arg.as_str().unwrap()))
        .env("PRISTINE_LUNE", support::lune_bin());
    cmd
}

fn properties(options: &[&str]) {
    let mut cmd = cli("tests/fixtures/properties/seeded.pr", options);
    let data = report(cmd.args(["--seed", "42"]), "failed");
    let result = &data["result"];
    assert_eq!(result["seed"], "42");
    assert_eq!(result["selected"], 1);
    assert_eq!(result["completed"], 1);
    assert_eq!(result["failed"], 1);
    assert_eq!(
        result["tests"][0]["inputs"]["n"],
        json!({"type": "int", "value": 2646645908401725_i64})
    );
    assert_eq!(data["diagnostics"][0]["code"], "R0002", "{data}");
    assert_eq!(data["diagnostics"][0]["file"], "seeded.pr", "{data}");
    assert_eq!(data["diagnostics"][0]["span"]["start"], 50, "{data}");
    assert_eq!(data["diagnostics"][0]["facts"]["test_index"], 0);
    assert_eq!(result["tests"][0]["diagnostic_index"], 0);
    if result["backend"] != "reference" {
        assert_eq!(data["diagnostics"][0]["precision"], "approximate");
        assert_eq!(data["diagnostics"][0]["frames"][0]["span"]["line"], 2);
    }
    assert_eq!(report(&mut replay(&data), "failed"), data);

    let data = report(
        &mut cli("tests/fixtures/properties/fail.pr", options),
        "failed",
    );
    let inputs = &data["result"]["tests"][0]["inputs"];
    assert_eq!(inputs["item"]["type"], "Item", "{data}");
    assert_eq!(
        inputs["item"]["value"]["weight"],
        json!({"type":"number", "value":1.0000000000000002})
    );
    assert_eq!(
        inputs["item"]["value"]["label"],
        json!({"type":"string", "value":""})
    );
    assert_eq!(inputs["flag"], json!({"type":"bool", "value":true}));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("quote ' space 雪.pr");
    fs::write(
        &file,
        r#"
        property "雪 ' \n\t ]=] \\" (x: i32, y: u32) { assert false }
        property "no arguments" () { assert false }
    "#,
    )
    .unwrap();
    let data = report(
        cli(file, options).args(["--seed", "18446744073709551615"]),
        "failed",
    );
    let result = &data["result"];
    assert_eq!(result["seed"], u64::MAX.to_string());
    assert_eq!(
        result["tests"][0]["inputs"],
        json!({
            "x":{"type":"i32","value":0},"y":{"type":"u32","value":0}
        })
    );
    assert_eq!(result["tests"][1]["inputs"], json!({}));
    assert_eq!(report(&mut replay(&data), "failed"), data);
}

fn package(dir: &Path) {
    fs::create_dir_all(dir.join("app/src")).unwrap();
    fs::create_dir_all(dir.join("lib/src")).unwrap();
    fs::write(
        dir.join("lib/pristine.toml"),
        "[crate]\nname='utils'\nversion='1.0.0'\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/src/lib.pr"),
        r#"test "same" { assert false } test "dependency" { assert true }"#,
    )
    .unwrap();
    fs::write(dir.join("app/pristine.toml"), "[crate]\nname='game'\nversion='1.0.0'\nrelease=true\n[dependencies]\nhelper={path='../lib'}\n").unwrap();
    fs::write(dir.join("app/src/lib.pr"), "mod child;").unwrap();
    fs::write(
        dir.join("app/src/child.pr"),
        "test \"same\" { assert true }\ntest \"雪\" { assert false }",
    )
    .unwrap();
}

fn selection(options: &[&str]) {
    let temp = tempfile::tempdir().unwrap();
    package(temp.path());
    let path = temp.path().join("app");
    let make = || cli(&path, options);
    let both = report(make().args(["--filter", "same"]), "failed");
    let result = &both["result"];
    assert_eq!(result["selected"], 2);
    assert_eq!(result["root_selected"], 1);
    assert_eq!(result["completed"], 2);
    assert_eq!(result["tests"][0]["package"], "utils");
    assert_eq!(result["tests"][0]["root"], false);
    assert_eq!(result["tests"][0]["status"], "failed");
    assert_eq!(result["tests"][1]["package"], "game");
    assert_eq!(result["tests"][1]["index"], 2);
    assert_eq!(result["tests"][1]["file"], "src/child.pr");
    assert_eq!(result["tests"][1]["status"], "passed");
    let root = report(
        make().args(["--filter", "same", "--root-only", "--fail-empty"]),
        "ok",
    );
    assert_eq!(root["result"]["selected"], 1);
    assert_eq!(root["result"]["tests"][0], result["tests"][1]);
    let dep = report(
        make().args(["--filter", "dependency", "--fail-empty"]),
        "ok",
    );
    assert_eq!(dep["result"]["root_selected"], 0);
    assert_eq!(dep["result"]["completed"], 1);
    let empty = report(
        make().args(["--root-only", "--filter", "dependency", "--fail-empty"]),
        "failed",
    );
    assert_eq!(empty["result"]["selected"], 0);
    assert_eq!(empty["diagnostics"][0]["facts"]["issue"], "empty_selection");
    let allowed = report(make().args(["--filter", "unmatched"]), "ok");
    assert_eq!(allowed["result"]["selected"], 0);
    let error = report(make().args(["--filter", "雪", "--root-only"]), "failed");
    assert_eq!(error["diagnostics"][0]["file"], "src/child.pr", "{error}");
    let child = fs::read_to_string(path.join("src/child.pr")).unwrap();
    assert_eq!(
        error["diagnostics"][0]["span"]["start"],
        child.find("false").unwrap(),
        "{error}"
    );
    if result["backend"] != "reference" {
        assert_eq!(result["profile"], "release");
    }
}

#[test]
fn reference_minimized_properties_and_selection() {
    properties(&[]);
    selection(&[]);
}

#[test]
#[ignore = "requires pinned Lune and luau-analyze"]
fn lune_minimized_properties_and_selection() {
    properties(&["--backend", "lune"]);
    properties(&["--backend", "lune", "--release", "--optimize", "0"]);
    properties(&["--backend", "lune", "--release"]);
    selection(&["--backend", "lune"]);
    for input in ["seeded", "fail", "pass"] {
        let path = format!("tests/fixtures/properties/{input}.pr");
        let m = pristine::project::compile_input(Path::new(&path))
            .unwrap_or_else(|_| panic!("compiling {input}"));
        let target = pristine::EmitTarget::ReportedTests {
            seed: 42,
            filter: None,
            root_only: false,
        };
        let code = m
            .emit_with_options(target, pristine::EmitOptions::release())
            .unwrap();
        support::luau_analyze::check(input, &code);
    }
}

#[test]
fn r_engine_minimized_properties_and_selection() {
    properties(&["--backend", "r-engine"]);
    properties(&["--release", "--optimize", "0"]);
    selection(&["--backend", "r-engine"]);
}

#[test]
fn replay_survives_relocation_and_rejects_source_or_configuration_drift() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    package(&first);
    let data = report(
        cli("app", &["--filter", "same", "--root-only", "--fail-empty"]).current_dir(&first),
        "ok",
    );
    fs::rename(&first, &second).unwrap();
    let execute = || {
        let mut cmd = replay(&data);
        cmd.current_dir(&second);
        cmd
    };
    assert_eq!(report(&mut execute(), "ok"), data);
    let stale = |cmd: &mut Command| {
        let error = report(cmd, "invalid_input");
        assert_eq!(error["diagnostics"][0]["facts"]["issue"], "stale_replay");
        assert_eq!(error["result"]["completed"], 0);
        assert!(error["result"]["replay"]["argv"].is_null());
    };
    for file in [
        "app/src/lib.pr",
        "app/src/child.pr",
        "lib/src/lib.pr",
        "app/pristine.toml",
    ] {
        let path = second.join(file);
        let source = fs::read_to_string(&path).unwrap();
        let change = if file.ends_with("toml") {
            source.replace("release=true", "release=false")
        } else {
            format!("{source}\n// changed")
        };
        fs::write(&path, change).unwrap();
        stale(&mut execute());
        fs::write(path, source).unwrap();
    }
    let fp = data["result"]["fingerprint"].as_str().unwrap();
    let replay_args = [
        "--filter",
        "same",
        "--root-only",
        "--fail-empty",
        "--replay-fingerprint",
        fp,
    ];
    stale(
        cli("app", &replay_args)
            .current_dir(&second)
            .args(["--seed", "2"]),
    );
    stale(
        cli("app", &replay_args)
            .current_dir(&second)
            .args(["--backend", "lune"])
            .env("PRISTINE_LUNE", temp.path().join("missing")),
    );
    stale(cli("app", &["--replay-fingerprint", fp]).current_dir(&second));
    // Keep every byte of the dependency unchanged, but redirect the alias
    // to a different project-relative package location.
    fs::rename(second.join("lib"), second.join("other")).unwrap();
    let manifest = second.join("app/pristine.toml");
    let source = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, source.replace("../lib", "../other")).unwrap();
    stale(&mut execute());
}

#[test]
fn in_memory_sources_have_distinct_test_fingerprints() {
    let digest = |text| {
        pristine::compile(text)
            .unwrap()
            .test_fingerprint(b"settings")
    };
    assert_ne!(
        digest(r#"test "t" { assert true }"#),
        digest(r#"test "t" { assert false }"#)
    );
}

#[test]
fn missing_runner_is_a_tool_error() {
    let temp = tempfile::tempdir().unwrap();
    let data = report(
        cli(
            "tests/fixtures/properties/pass.pr",
            &["--backend", "lune", "--release"],
        )
        .env("PRISTINE_LUNE", temp.path().join("missing")),
        "tool_error",
    );
    assert_eq!(data["diagnostics"][0]["facts"]["tool"], "lune");
    assert_eq!(data["result"]["selected"], 2);
    assert_eq!(data["result"]["completed"], 0);
}

#[cfg(unix)]
#[test]
fn reject_false_completion_and_corrupt_witness() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let runner = temp.path().join("fake-lune");
    let source = temp.path().join("test.pr");
    fs::write(
        &source,
        r#"test "same" { assert true } property "other" (n: int) { assert true }"#,
    )
    .unwrap();
    let first = "__PRISTINE_TEST_V1__\t0\tsame\tpassed\t\t-\t\n";
    let second = "__PRISTINE_TEST_V1__\t1\tother\tpassed\t\t-\t\n";
    let done = "__PRISTINE_RUN_COMPLETE__\n";
    for output in [
        format!("{first}{first}{done}"),
        format!("{second}{first}{done}"),
        format!("{first}{second}"),
        format!("{first}{done}"),
        format!("{first}{second}{second}{done}"),
        format!("{first}__PRISTINE_TEST_V1__\t1\tother\tfailed\tR0002\t99999999\tbad row\n{done}"),
    ] {
        fs::write(
            &runner,
            format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{output}'\n"),
        )
        .unwrap();
        fs::set_permissions(&runner, fs::Permissions::from_mode(0o700)).unwrap();
        let data = report(
            cli(&source, &["--backend", "lune", "--release"]).env("PRISTINE_LUNE", &runner),
            "incomplete",
        );
        assert_eq!(data["diagnostics"][0]["code"], "R0007");
    }
}

#[test]
#[ignore = "requires pinned Lune and r-engine"]
fn interrupted_suites_distinguish_partial_results() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("blocked.pr");
    fs::write(
        &source,
        r#"
        fn wait() -> Option<int> uses writes, yields {
            let (tx, rx) = channel<int>()
            let head = rx.receive()
            let rest = rx.finish()
            head
        }
        test "before" { assert true }
        test "blocked" { let x = wait() }
        test "after" { assert false }
    "#,
    )
    .unwrap();
    for options in [&[][..], &["--backend", "lune", "--release"], &["--release"]] {
        let data = report(&mut cli(&source, options), "incomplete");
        let result = &data["result"];
        assert_eq!(result["selected"], 3);
        assert_eq!(result["passed"], 1);
        assert_eq!(data["diagnostics"][0]["code"], "R0007", "{data}");
        if options.is_empty() {
            assert_eq!(result["completed"], 2);
            assert_eq!(result["tests"][1]["status"], "incomplete");
            assert_eq!(result["tests"][2]["status"], "failed");
        } else {
            assert_eq!(result["completed"], 1);
            assert_eq!(data["diagnostics"][0]["facts"]["next_test_index"], 1);
        }
    }
}
