use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[path = "support/luau_analyze.rs"]
mod luau_analyze;

const MUTANT: &str = include_str!("fixtures/contracts/aggregate/mutant.pr");
const CONTROL: &str = include_str!("fixtures/contracts/aggregate/control.pr");

fn project(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/lib.pr"), source).unwrap();
    fs::write(
        dir.path().join("pristine.toml"),
        "[crate]\nname='fighting'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    dir
}

fn cli(command: &str, path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn full_armor_refutes_construction_and_zero_branch_proves() {
    let mutant = project(MUTANT);
    for cmd in ["check", "verify"] {
        let out = cli(cmd, mutant.path(), &["--json"]);
        assert!(!out.status.success());
        let json: Value = serde_json::from_slice(&out.stderr).unwrap();
        if cmd == "check" {
            assert_eq!(json["code"], "V0001");
            continue;
        }
        let report = &json[0];
        assert_eq!(report["status"], "refuted", "{report}");
        assert_eq!(report["model"]["f"]["armor"], 1.0);
        assert!(report["model"]["f"]["hp"].as_f64().unwrap() > 0.0);
        assert!(report["model"]["dmg"].as_f64().unwrap() > 0.0);
        let offsets = &report["span"];
        assert_eq!(
            &MUTANT[offsets["start"].as_u64().unwrap() as usize
                ..offsets["end"].as_u64().unwrap() as usize],
            "Hit.Damage(taken)"
        );
        assert!(report["message"]
            .as_str()
            .unwrap()
            .contains("R0002 constructor field amount"));
    }
    let control = project(CONTROL);
    let out = cli("verify", control.path(), &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json[0]["status"], "proved");
    let out = cli("test", control.path(), &["--backend", "reference"]);
    assert!(out.status.success(), "{out:?}");
}

#[test]
#[ignore = "requires pinned Lune and luau-analyze"]
fn checked_control_runs_in_optimized_strict_luau() {
    let control = project(CONTROL);
    let out = cli("emit", control.path(), &["--optimize", "2"]);
    assert!(out.status.success(), "{out:?}");
    let code = std::str::from_utf8(&out.stdout).unwrap();
    luau_analyze::check("fighting", code.strip_prefix("--!optimize 2\n").unwrap());
    let out = cli(
        "test",
        control.path(),
        &["--backend", "lune", "--optimize", "2"],
    );
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn inexact_interval_product_cannot_report_a_spurious_failure() {
    let p=project("record Boxed { n: number where 1 <= self && self <= 2 }\nfn same(b:Boxed)->number ensures result == b.n { b.n * 1.0 }");
    let out = cli("verify", p.path(), &["--json"]);
    assert!(out.status.success(), "{out:?}");
}

#[test]
#[ignore = "requires pinned Lune"]
fn constructor_failure_replays_in_both_backends() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("fighting.pr");
    fs::write(
        &src,
        format!(
            r#"{MUTANT}
test "witness" {{
    let result = apply(Fighter {{ hp: 10, armor: 1 }}, 5)
    assert result.0.hp == 10
}}
"#
        ),
    )
    .unwrap();
    for args in [
        vec!["--backend", "reference"],
        vec!["--backend", "lune", "--optimize", "2"],
    ] {
        let out = cli("test", &src, &args);
        assert!(!out.status.success());
        let diagnostic = String::from_utf8_lossy(&out.stderr);
        assert!(
            diagnostic.contains("R0002") && diagnostic.contains("constructor field amount"),
            "{out:?}"
        );
    }
}
