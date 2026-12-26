mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use support::cli;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contracts/accounts")
}

#[test]
fn source_clauses_pin_each_failed_span_and_the_replayed_entry() {
    for (name, lines) in [
        ("control", vec![]),
        ("wrong_buyer", vec![4, 5]),
        ("double_charge", vec![4]),
        ("weakened", vec![]),
    ] {
        let path = fixtures().join(format!("{name}.pr"));
        let output = cli("verify", &path, &["--json"]);
        assert_eq!(output.status.success(), lines.is_empty(), "{output:?}");
        let bytes = if lines.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        };
        let reports: Value = serde_json::from_slice(bytes).unwrap();
        let report = &reports[0];
        if lines.is_empty() {
            assert_eq!(report["status"], "proved");
        } else {
            assert_eq!(report["status"], "refuted");
            assert_eq!(
                report["model"],
                json!({"buyer":{"coins":100},"bystander":{"coins":80},"price":10})
            );
            let clauses = std::iter::once(report)
                .chain(report["attached"].as_array().into_iter().flatten())
                .collect::<Vec<_>>();
            assert_eq!(clauses.len(), lines.len());
            for (clause, line) in clauses.into_iter().zip(lines) {
                assert_eq!(clause["code"], "V0001");
                assert_eq!(
                    clause["span"],
                    if line == 4 {
                        json!({"start":194,"end":233,"line":4,"column":13})
                    } else {
                        json!({"start":246,"end":285,"line":5,"column":13})
                    }
                );
            }
        }
        let output = cli("test", &path, &[]);
        assert!(output.status.success(), "{output:?}");
    }
}

fn boundary() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for package in ["caller", "dependency"] {
        let dest = dir.path().join(package);
        fs::create_dir_all(dest.join("src")).unwrap();
        for file in ["pristine.toml", "src/lib.pr"] {
            fs::copy(
                fixtures().join("boundary").join(package).join(file),
                dest.join(file),
            )
            .unwrap();
        }
    }
    dir
}

#[test]
fn verified_inout_dependency_does_not_inherit_the_conditional_summary() {
    let dir = boundary();
    let dep = dir.path().join("dependency");
    let caller = dir.path().join("caller");
    let manifest = dep.join("pristine.toml");
    let mut contents = fs::read_to_string(&manifest).unwrap();
    let cache = dir.path().join("proofs");
    let verify = |path: &Path| {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("verify")
            .arg(path)
            .arg("--json")
            .env("PRISTINE_PROOF_CACHE", &cache)
            .output()
            .unwrap()
    };
    let conditional = verify(&caller);
    assert!(conditional.status.success(), "{conditional:?}");
    let reports: Vec<Value> = serde_json::from_slice(&conditional.stdout).unwrap();
    let purchase = reports
        .iter()
        .find(|r| r["function"] == "purchase")
        .unwrap();
    assert_eq!(purchase["normal_return_assumptions"][0]["callee"], "debit");

    contents.push_str("\nverify = true\n");
    fs::write(manifest, contents).unwrap();
    let verified = verify(&dep);
    assert!(verified.status.success(), "{verified:?}");
    // The dependency can prove its own body, but the caller has no rule for
    // importing that proof. A prior conditional cache hit cannot bridge the gap.
    for _ in 0..2 {
        let out = verify(&caller);
        assert!(!out.status.success());
        let reports: Vec<Value> = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(reports[0]["function"], "purchase");
        assert_eq!(reports[0]["code"], "V0002");
        assert_eq!(reports[0]["status"], "unknown");
    }
}

fn verify_release(backend: &[&str]) {
    let dir = boundary();
    let caller = dir.path().join("caller");
    let source = dir.path().join("dependency/src/lib.pr");
    let good = fs::read_to_string(&source).unwrap();
    let output = cli("test", &caller, backend);
    assert!(output.status.success(), "{output:?}");
    let verified = cli("verify", &caller, &["--json"]);
    assert!(verified.status.success(), "{verified:?}");
    let proofs: Vec<Value> = serde_json::from_slice(&verified.stdout).unwrap();
    let purchase = proofs.iter().find(|r| r["function"] == "purchase").unwrap();
    assert_eq!(purchase["status"], "proved");
    assert!(purchase["message"]
        .as_str()
        .unwrap()
        .contains("conditional on 'debit' returning normally"));
    let assumptions = purchase["normal_return_assumptions"].as_array().unwrap();
    let [dependency] = assumptions.as_slice() else {
        panic!("{assumptions:?}")
    };
    assert_eq!(dependency["callee"], "debit");
    assert_eq!(dependency["file"], json!(source.canonicalize().unwrap()));
    assert_eq!(
        dependency["checks"],
        json!([{"start":185,"end":290},{"start":303,"end":326}])
    );
    assert!(proofs
        .iter()
        .find(|r| r["function"] == "debit")
        .unwrap()
        .get("normal_return_assumptions")
        .is_none());
    let checks = cli("check-report", &caller, &["--json"]);
    let rows: Vec<Value> = serde_json::from_slice(&checks.stdout).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r["operation"] == "postcondition" && r["status"] == "retained")
            .count(),
        2
    );
    let emitted = cli("emit", &caller, &["--copy-report"]);
    let report = String::from_utf8(emitted.stderr).unwrap();
    assert_eq!(
        report.matches("account.coins: capture one scalar").count(),
        1,
        "{report}"
    );
    fs::write(
        &source,
        good.replace("{ account.coins - price }", "{ account.coins }"),
    )
    .unwrap();
    let output = cli("test", &caller, backend);
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("R0006") && stderr.contains("postcondition false"),
        "{stderr}"
    );
    // Weakening the only clause connecting the post-state to its entry removes
    // the evidence for the caller's nonnegative return. Keep the build closed.
    fs::write(
        &source,
        good.lines()
            .filter(|l| !l.contains("ensures account.coins"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let output = cli("check", &caller, &["--json"]);
    let diagnostic: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(diagnostic["code"], "V0002", "{output:?}");
}

#[test]
fn reference_checks_an_unverified_return() {
    verify_release(&[]);
}

#[test]
fn conditional_replay_requires_a_checked_return_from_the_dependency() {
    let dir = boundary();
    let caller = dir.path().join("caller");
    let source = caller.join("src/lib.pr");
    let dependency = dir.path().join("dependency/src/lib.pr");
    let charge = "use ledger::debit;\npub fn charge(x:inout int)->int ensures result == 0 { debit(inout x) }";
    fs::write(&source, charge).unwrap();
    let contract = "pub fn debit(x:inout int)->int ensures result == x";

    for padding in ["", &format!("//{}\n", "雪".repeat(180))] {
        fs::write(
            &dependency,
            format!("{padding}{contract} {{ assert false; x }}"),
        )
        .unwrap();
        let out = cli("verify", &caller, &["--json"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let rows: Vec<Value> = serde_json::from_slice(&out.stderr).unwrap();
        let row = &rows[0];
        assert_eq!(row["code"], "V0002");
        assert_eq!(row["status"], "unknown");
        assert!(row.get("model").is_none());
        assert_eq!(row["file"], json!(source.canonicalize().unwrap()));
        assert_eq!(row["span"]["start"], charge.find("charge").unwrap());
        let message = row["message"].as_str().unwrap();
        assert!(
            message.contains("dependency returned no checked result") && message.contains("R0002")
        );
        assert!(message.contains(dependency.canonicalize().unwrap().to_str().unwrap()));
    }

    // The dependency really returns one and its own postcondition accepts it.
    fs::write(&dependency, format!("{contract} {{ x = 1; x }}")).unwrap();
    let out = cli("verify", &caller, &["--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let rows: Vec<Value> = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(rows[0]["code"], "V0001");
    assert_eq!(
        rows[0]["span"]["start"],
        charge.find("result == 0").unwrap()
    );
    assert!(rows[0]["model"]["x"].is_i64());

    // An assertion reached in the caller after a checked return is refutable.
    let local_fault = charge.replace("debit(inout x) }", "debit(inout x); assert false; 0 }");
    fs::write(&source, &local_fault).unwrap();
    let out = cli("verify", &caller, &["--json"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let rows: Vec<Value> = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(rows[0]["code"], "V0001");
    assert_eq!(rows[0]["span"]["start"], local_fault.find("false").unwrap());
}

#[test]
#[ignore = "requires pinned Lune"]
fn optimized_luau_checks_an_unverified_return() {
    verify_release(&["--backend", "lune", "--optimize", "2"]);
}

#[test]
fn entry_capture_scope_and_unsupported_paths() {
    for src in [
        "fn f(a:inout A)->int requires old(a.coins)==0 {0}",
        "fn f(a:A)->int ensures old(a.coins)==0 {0}",
        "fn f(a:inout A)->int {old(a.coins)}",
        "fn f(a:inout A)->int ensures old(a)==0 {0}",
        "fn f(a:inout A)->int ensures old(a.coins + 1)==0 {0}",
    ] {
        let d = pristine::compile(&format!("record A {{coins:int}} {src}"))
            .err()
            .unwrap();
        assert_eq!(d.code, "E0241");
    }
    let m = pristine::compile("record A {coins:int} fn f(a:inout A,b:bool)->int ensures a.coins==old(a.coins) { if b { a.coins=0; } else {} a.coins }").unwrap();
    let reports = m.verify_contracts();
    assert_eq!(reports[0].status, "refuted");
    assert_eq!(reports[0].model[1].1, pristine::Value::Bool(true));
    let nested = pristine::compile("record A {coins:int} fn f(a:inout A,b:bool)->int ensures a.coins==old(a.coins) { if b { if b { a.coins=0 } } a.coins }").unwrap();
    assert_eq!(nested.verify_contracts()[0].status, "unknown");
}
