mod support;

use serde_json::Value;
use std::fs;
use support::{cli, luau_analyze};

const MUTANT: &str = include_str!("fixtures/contracts/aggregate/mutant.pr");
const CONTROL: &str = include_str!("fixtures/contracts/aggregate/control.pr");

#[test]
fn extracting_a_scalar_helper_from_an_aggregate_proof_exposes_the_composition_limit() {
    let src = r#"
        record Wallet { coins: int }
        fn after_payment(coins: int, price: int) -> int
            requires 0 <= price && price <= coins
            ensures result == coins - price
        { coins - price }
        pub fn charge(w: Wallet, price: int) -> Wallet
            requires 0 <= price && price <= w.coins
            ensures result.coins == w.coins - price
        { Wallet { coins: after_payment(w.coins, price) } }
    "#;
    for (program, expected) in [
        (
            src.replace("after_payment(w.coins, price)", "w.coins - price"),
            ["proved", "proved"],
        ),
        (src.to_owned(), ["proved", "unknown"]),
        (
            src.replace("{ coins - price }", "{ coins + price }"),
            ["refuted", "unknown"],
        ),
    ] {
        let reports = pristine::compile(&program).unwrap().verify_contracts();
        for (index, function) in ["after_payment", "charge"].iter().enumerate() {
            let report = reports.iter().find(|r| r.function == *function).unwrap();
            assert_eq!(
                report.status, expected[index],
                "{}",
                report.diagnostic.message
            );
        }
    }
}

#[test]
fn counterexamples_keep_enum_and_option_tags() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("variants.pr");
    fs::write(
        &path,
        r#"
        enum Color { Red, Green }
        fn red(c: Color) -> int ensures result > 0 { match c { Color.Red => 0, _ => 1 } }
        fn green(c: Color) -> int ensures result > 0 { match c { Color.Red => 1, _ => 0 } }
        fn some(o: Option<int>) -> int ensures result > 0 { match o { Some(n) => 0, None => 1 } }
        fn none(o: Option<int>) -> int ensures result > 0 { match o { Some(n) => 1, None => 0 } }
    "#,
    )
    .unwrap();
    let out = cli("verify", &path, &["--json"]);
    assert!(!out.status.success());
    let models: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(models[0]["model"]["c"]["tag"], "Red");
    assert_eq!(models[1]["model"]["c"]["tag"], "Green");
    assert_eq!(models[2]["model"]["o"]["tag"], "Some");
    assert!(models[2]["model"]["o"]["fields"]["0"].is_i64());
    assert_eq!(models[3]["model"]["o"]["tag"], "None");
}

fn project(source: &str) -> tempfile::TempDir {
    support::temp_project(
        "[crate]\nname='fighting'\nversion='1.0.0'\nverify=true\n",
        source,
    )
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
