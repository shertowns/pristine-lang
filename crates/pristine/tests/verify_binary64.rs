mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use support::{cli, luau_analyze};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/contracts/binary64")
        .join(format!("{name}.pr"))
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

#[test]
fn exact_integer_conversions_preserve_limits_refutations_and_overflow_obligations() {
    let source = r#"
        fn ordered(x:int, y:int) -> number
            ensures (result < to_number(y)) == (x < y)
            ensures (result >= to_number(y)) == (x >= y)
            ensures (result != to_number(y)) == (x != y)
            ensures (result == -0.0) == (x == 0)
            ensures result >= -9007199254740991.0 && result <= 9007199254740991.0
        { to_number(x) }
        fn wrong(n:int) -> number
            requires n >= 0 && n <= 100
            ensures result < 100.0
        { to_number(n) }
        fn overflow(n:int) -> number
            requires n == 9007199254740991
            ensures result > 0.0
        { to_number(n + 1) }
        fn contradiction(n:int) -> number
            requires to_number(n) > 9007199254740991.0
            ensures result == 0.0
        { to_number(n) }
    "#;
    let reports = pristine::compile(source).unwrap().verify_contracts();
    assert_eq!(reports.len(), 4);
    assert_eq!(
        reports[0].status, "proved",
        "{}",
        reports[0].diagnostic.message
    );
    assert_eq!(reports[1].status, "refuted");
    assert_eq!(reports[1].model[0].1, pristine::Value::Int(100));
    assert_eq!(reports[2].status, "refuted");
    assert!(reports[2].diagnostic.message.contains("R0001"));
    assert_eq!(reports[3].status, "unknown");
    assert!(reports[3]
        .diagnostic
        .message
        .contains("unsatisfiable preconditions"));
}
