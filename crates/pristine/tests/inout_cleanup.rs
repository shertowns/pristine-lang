#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/inout_cleanup.pr");

#[test]
fn reference_cleanup() {
    let m = compile(SOURCE).unwrap();
    for retain in [false, true] {
        for forward in [false, true] {
            for cancel in [false, true] {
                let seen = m.run("counter", &[]).unwrap();
                let result = m.run(
                    "exercise",
                    &[
                        seen.clone(),
                        Value::Bool(retain),
                        Value::Bool(forward),
                        Value::Bool(cancel),
                    ],
                );
                if cancel {
                    assert_eq!(result.unwrap(), Value::Unit);
                } else {
                    let fault = result.unwrap_err();
                    assert_eq!(fault.span.start, SOURCE.find("70 == 71").unwrap());
                    assert!(fault.attached.is_empty());
                }
                assert_eq!(m.run("count", &[seen]).unwrap(), Value::Int(1));
            }
        }
    }
    assert_eq!(m.run("cleanup_order", &[]).unwrap(), Value::Int(123));
    assert_eq!(m.run("deadline_order", &[]).unwrap(), Value::Int(2));
    assert_eq!(m.run("zero_suspends", &[]).unwrap(), Value::Int(2));
    assert_eq!(
        m.run("pause", &[Value::Number(-0.1)]).unwrap_err().code,
        "R0002"
    );
    m.run("pause", &[Value::Number(0.1)]).unwrap();
}

#[test]
fn cleanup_and_sleep_effects() {
    for source in [
        "fn bad() { sleep(1) }",
        "fn bad() uses yields { sleep(false) }",
        "fn bad() uses yields { resource { deinit { sleep(0) } } }",
        "resource R { deinit {} } fn bad() { resource { deinit { let r = R.new(); dispose(r) } } }",
        "fn bad(a: atom<int>) { resource { deinit { a.set(1) } } }",
    ] {
        assert!(compile(source).is_err(), "{source}");
    }
}

#[test]
fn luau_cleanup() {
    let code = compile(SOURCE)
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    luau_analyze::check("inout-cleanup", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("compiled.luau"), code).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    let driver = include_str!("fixtures/inout_cleanup.luau")
        .replace("PANIC_BYTE", &SOURCE.find("70 == 71").unwrap().to_string());
    fs::write(dir.path().join("run.luau"), driver).unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let out = Command::new(lune)
        .args(["run", "run.luau"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cli_cancels_lune_timer_cleanly() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/inout_cleanup.pr");
    for level in ["0", "1", "2"] {
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("run")
            .arg(&source)
            .args(["immediate_winner", "--backend", "lune", "--optimize", level])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2");
        assert!(
            out.stderr.is_empty(),
            "O{level}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
