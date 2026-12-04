use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[path = "support/luau_analyze.rs"]
mod luau_analyze;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/contracts/binary64")
        .join(format!("{name}.pr"))
}

fn cli(command: &str, path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

fn verify(path: &Path, ok: bool) -> Value {
    let output = cli("verify", path, &["--json"]);
    assert_eq!(output.status.success(), ok, "{output:?}");
    serde_json::from_slice(if ok { &output.stdout } else { &output.stderr }).unwrap()
}

#[test]
fn public_verifier_and_verified_package() {
    let project = tempfile::tempdir().unwrap();
    fs::create_dir(project.path().join("src")).unwrap();
    fs::write(
        project.path().join("pristine.toml"),
        "[crate]\nname='fp'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    let src = project.path().join("src/lib.pr");
    for (name, status, model) in [
        ("good", "proved", Value::Null),
        (
            "full_armor",
            "refuted",
            json!({"hp":10.0, "armor":1.0, "dmg":5.0}),
        ),
        ("subnormal", "refuted", json!({"x":f64::from_bits(1)})),
        ("overflow", "refuted", json!({"x":f64::MAX})),
        ("spurious", "unknown", Value::Null),
    ] {
        fs::copy(fixture(name), &src).unwrap();
        let proved = status == "proved";
        let reports = verify(&src.canonicalize().unwrap(), proved);
        assert_eq!(reports, verify(project.path(), proved));
        assert_eq!(
            reports.as_array().unwrap().len(),
            if proved { 7 } else { 1 }
        );
        for report in reports.as_array().unwrap() {
            assert_eq!(report["status"], status);
            assert_eq!(report["model"], model);
        }
        let checked = cli("check", project.path(), &["--json"]);
        assert_eq!(checked.status.success(), proved, "{checked:?}");
        if name == "spurious" {
            assert!(reports[0]["message"]
                .as_str()
                .unwrap()
                .contains("two model refinements"));
        }
        if name == "overflow" {
            assert!(reports[0]["message"].as_str().unwrap().contains("R0001"));
        }
    }
}

#[test]
#[ignore = "requires pinned Lune and luau-analyze"]
fn optimized_luau_matches_reference_on_witnesses() {
    let output = cli("emit", &fixture("good"), &[]);
    assert!(output.status.success(), "{output:?}");
    luau_analyze::check("binary64", std::str::from_utf8(&output.stdout).unwrap());
    for (name, args, expected) in [
        ("subnormal", &["scaled", "5e-324"][..], "0"),
        ("full_armor", &["damage", "10", "1", "5"], "0"),
        ("spurious", &["sine_zero"], "0"),
        ("good", &["halfway"], "9007199254740992"),
        ("good", &["zero_equal"], "true"),
        ("good", &["armor_or_zero", "2"], "0"),
        ("overflow", &["double", "1.7976931348623157e308"], "R0001"),
    ] {
        for backend in ["reference", "lune"] {
            let mut run = args.to_vec();
            run.extend(["--backend", backend]);
            if backend == "lune" {
                run.extend(["--optimize", "2"]);
            }
            let output = cli("run", &fixture(name), &run);
            assert_eq!(output.status.success(), expected != "R0001", "{output:?}");
            if output.status.success() {
                assert_eq!(
                    std::str::from_utf8(&output.stdout).unwrap().trim(),
                    expected
                );
            } else {
                assert!(
                    String::from_utf8_lossy(&output.stderr).contains(expected),
                    "{output:?}"
                );
            }
        }
    }
}
