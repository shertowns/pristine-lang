use std::path::Path;
use std::process::{Command, Output};

fn cli(command: &str, args: &[&str]) -> Output {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/debit.pr");
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(source)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn reference_commands_and_bad_options() {
    assert!(cli("check", &[]).status.success());
    let out = cli("run", &["debit", "11", "10"]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"1\n");
    let out = cli("test", &[]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"2 tests passed\n");
    for options in [
        &["--optimize", "3"][..],
        &["--optimize", "-1"],
        &["--optimize"],
        &["--optimize", "1", "--optimize", "0"],
    ] {
        assert!(!cli("emit", options).status.success());
    }
    assert!(!cli("test", &["--backend", "bogus"]).status.success());
    assert!(!cli("run", &["debit", "false", "10"]).status.success());
}

#[test]
#[ignore = "requires pinned Lune"]
fn lune_cli_runs_calls_and_inline_tests() {
    let run = cli("run", &["debit", "0", "1", "--backend", "lune"]);
    assert!(run.status.success(), "{:?}", run.stderr);
    assert_eq!(run.stdout, b"-1\n");
    let test = cli("test", &["--backend", "lune", "--optimize", "2"]);
    assert!(test.status.success(), "{:?}", test.stderr);
    assert_eq!(test.stdout, b"2 tests passed\n");
}

fn failing_label(backend: &str) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("label.pr");
    std::fs::write(&file, "test \"left\0right\" { assert false }").unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("test")
        .arg(&file)
        .args(["--backend", backend])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success() && stderr.contains("R0002"),
        "{backend}: {run:?}"
    );
}

#[test]
fn test_label_keeps_reference_failure() {
    failing_label("reference");
}

#[test]
#[ignore = "requires pinned Lune"]
fn test_label_keeps_lune_failure() {
    failing_label("lune");
}

#[test]
fn resolver_creates_replayable_lock() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("pristine.toml"),
        "[crate]\nname = 'demo'\nversion = '0.1.0'\n",
    )
    .unwrap();
    for options in [vec![], vec!["--offline"]] {
        let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("resolve")
            .arg(dir.path())
            .args(options)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(dir.path().join("pristine.lock").is_file());
    }
}

#[test]
fn check_json_reports_utf8_byte_span() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.pr");
    let source = "// é\nfn f()->int { false }";
    std::fs::write(&path, source).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("check")
        .arg(&path)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!run.status.success());
    let json: serde_json::Value = serde_json::from_slice(&run.stderr).unwrap();
    assert_eq!(json["code"], "E0201");
    assert_eq!(json["span"]["start"], source.find("false").unwrap());
    assert_eq!(json["span"]["end"], source.find("false").unwrap() + 5);
    assert_eq!(json["span"]["line"], 2);
}

fn check_string_cli(options: &[&str]) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/strings.pr");
    let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("run")
        .arg(source)
        .args(["echo", r#""雪\"\\\n\07" "#])
        .args(options)
        .output()
        .unwrap();
    assert!(run.status.success(), "{:?}", run.stderr);
    assert_eq!(run.stdout, "雪\"\\\n\x007\n".as_bytes());
}

#[test]
fn string_cli_reference_output() {
    check_string_cli(&[]);
}

#[test]
#[ignore = "requires pinned Lune"]
fn string_cli_lune_output() {
    for level in ["0", "1", "2"] {
        check_string_cli(&["--backend", "lune", "--optimize", level]);
    }
}
