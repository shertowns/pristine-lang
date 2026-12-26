mod support;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;

fn cli(command: &str, path: &Path, flags: &[&str], cache: &Path) -> (Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(path)
        .args(flags)
        .arg("--json=v1")
        .env("PRISTINE_PROOF_CACHE", cache)
        .env("PRISTINE_PROOF_CACHE_TRACE", "1")
        .env("PRISTINE_LUNE", support::lune_bin())
        .output()
        .unwrap();
    let row: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}: {output:?}", path.display()));
    assert_eq!(row["schema_version"], 1);
    assert_eq!(row["command"], command);
    assert_eq!(output.status.success(), row["outcome"] == "ok", "{row}");
    assert!(
        matches!(
            row["outcome"].as_str(),
            Some("ok" | "failed" | "inconclusive")
        ),
        "{row}"
    );
    (row, String::from_utf8(output.stderr).unwrap())
}

fn check_backends(path: &Path, tests: u64, fails: u64, code: &str) {
    for flags in [
        vec!["--root-only", "--fail-empty"],
        vec!["--root-only", "--fail-empty", "--release"],
    ] {
        let (row, _) = cli("test", path, &flags, Path::new("off"));
        let result = &row["result"];
        assert_eq!(result["completed"], tests, "{row}");
        assert_eq!(result["selected"], tests, "{row}");
        assert_eq!(result["failed"], fails, "{row}");
        assert_eq!(result["passed"], tests - fails, "{row}");
        if fails != 0 {
            assert_eq!(row["diagnostics"][0]["code"], code, "{row}");
        }
    }
}

fn verify(path: &Path, status: &str) -> Value {
    let (row, _) = cli("verify", path, &[], Path::new("off"));
    let proofs = row["result"]["proofs"].as_array().unwrap();
    let proof = proofs.last().unwrap();
    assert_eq!(proof["status"], status, "{row}");
    assert_eq!(proof["normal_return_assumptions"], json!([]));
    if status == "refuted" {
        assert_eq!(proof["reason"]["kind"], "counterexample", "{row}");
        assert_eq!(proof["replay"]["supported"], false);
        assert!(proof["replay"]["argv"].is_null());
        assert_eq!(proof["rerun"]["kind"], "solver");
    } else {
        assert!(proof.get("model").is_none());
    }
    proof.clone()
}

#[test]
fn frozen_field_cases_keep_each_named_verdict_and_runtime_result() {
    let cases: Value = serde_json::from_str(include_str!("fixtures/field/cases.json")).unwrap();
    let dir = support::repo().join("crates/pristine/tests/fixtures/field");
    let mut counts = [0; 3];
    for (name, case) in cases.as_object().unwrap() {
        let path = dir.join(format!("{name}.pr"));
        assert_eq!(
            case["sha256"],
            format!("{:x}", Sha256::digest(fs::read(&path).unwrap()))
        );
        let (row, _) = cli("verify", &path, &[], Path::new("off"));
        let rows = row["result"]["proofs"].as_array().unwrap();
        assert_eq!(rows.len(), case["candidate"].as_object().unwrap().len());
        for proof in rows {
            assert_eq!(
                proof["status"],
                case["candidate"][proof["function"].as_str().unwrap()],
                "{name}: {row}"
            );
            match proof["status"].as_str().unwrap() {
                "proved" => counts[0] += 1,
                "refuted" => {
                    counts[1] += 1;
                    assert_eq!(proof["reason"]["kind"], "counterexample");
                    assert_eq!(proof["replay"]["supported"], false);
                    assert!(proof["model"].is_object());
                }
                "unknown" => {
                    counts[2] += 1;
                    assert_eq!(proof["function"], "withdraw");
                    assert_eq!(proof["reason"]["kind"], "unsupported");
                }
                _ => panic!("{row}"),
            }
        }
        check_backends(&path, 1, u64::from(case["runtime"] == "failed"), "R0002");
    }
    assert_eq!(counts, [10, 6, 2]);
}

#[test]
fn guarded_state_uses_entry_snapshots_and_guards_all_arithmetic_and_assertions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("guard.pr");
    for name in ["guard", "tag", "alias"] {
        let path = support::repo().join(format!(
            "crates/pristine/tests/fixtures/proof_updates/{name}.pr"
        ));
        let source = fs::read_to_string(path).unwrap();
        fs::write(&file, &source).unwrap();
        verify(&file, "proved");
        check_backends(&file, 1, 0, "");
        if name == "alias" {
            continue;
        }
        let without_bound = source
            .lines()
            .filter(|l| !l.trim_start().starts_with("requires "))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&file, without_bound).unwrap();
        let p = verify(&file, "refuted");
        assert!(
            p["reason"]["detail"].as_str().unwrap().contains("R0001"),
            "{p}"
        );
        assert_eq!(p["model"]["s"]["balance"], 9007199254740991i64);
        let mutant = source
            .replace("s.balance = s.previous + 1", "s.balance = s.previous")
            .replace("s.balance = x + 1", "s.balance = x");
        fs::write(&file, mutant).unwrap();
        let p = verify(&file, "refuted");
        assert!(
            p["reason"]["detail"].as_str().unwrap().contains("R0002"),
            "{p}"
        );
        check_backends(&file, 1, 1, "R0002");
    }
}

#[test]
fn multi_entry_models_use_real_text_tuple_keys_and_replay_on_both_backends() {
    let root = support::repo().join("crates/pristine/tests/fixtures/proof_updates");
    let path = root.join("labels.pr");
    let p = verify(&path, "refuted");
    assert_eq!(p["model"]["key"], json!([7, "abc"]));
    assert_eq!(p["model"]["m"], json!([[7, ""], [7, "雪"]]));
    check_backends(&path, 1, 1, "R0002");
    let path = root.join("tuple.pr");
    let p = verify(&path, "refuted");
    assert_eq!(p["model"]["k"], json!([1, 3]));
    assert_eq!(
        p["model"]["m"],
        json!([{"key":[1,2],"value":3},{"key":[1,3],"value":0}])
    );
    check_backends(&path, 1, 1, "R0002");

    let path = root.join("multi.pr");
    let p = verify(&path, "refuted");
    let model = &p["model"];
    let mut source = fs::read_to_string(path).unwrap();
    source.push_str("\ntest \"generated model\" { var m: Map<string,int> = Map.new()\n");
    for entry in model["m"].as_array().unwrap() {
        source.push_str(&format!("m.set({}, {})\n", entry["key"], entry["value"]));
    }
    source.push_str(&format!(
        "assert probe(inout m, {}) == m.contains(\"水\")\n}}\n",
        model["k"]
    ));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("replay.pr");
    fs::write(&path, source).unwrap();
    check_backends(&path, 1, 1, "R0002");

    let source = fs::read_to_string(root.join("oversize.pr")).unwrap();
    fs::write(&path, &source).unwrap();
    let p = verify(&path, "unknown");
    assert!(p["reason"]["detail"]
        .as_str()
        .unwrap()
        .contains("4 entries"));
    // The limit on counterexample decoding must never restrict the proof.
    fs::write(&path, source.replace("false", "true")).unwrap();
    verify(&path, "proved");
}

#[test]
fn guarded_unsupported_effects_and_contradictions_do_not_turn_into_proofs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unsupported.pr");
    for source in [
        "record State { n:int } fn mutate(s:inout State) { s.n = 2 }
         fn f(s:inout State, c:bool) -> bool ensures s.n == old(s.n) { if c { mutate(inout s) } true }",
        "record State { n:int, seen:Set<string> } fn mutate(s:inout State) { s.n = 2 }
         fn f(s:inout State, c:bool) -> bool ensures s.n == old(s.n) { if c { mutate(inout s) } true }",
        "record State { n:int, seen:Set<int> }
         fn f(s:inout State, c:bool) -> bool ensures s.n == old(s.n) { if c { if c { s.n = 1 } true } else { false } }",
        "record State { n:int, seen:Set<int> }
         fn f(s:inout State, c:bool) -> bool ensures s.n == old(s.n) { if c { s.n = 1; return true } false }",
        "record State { n:int }
         fn f(s:inout State, c:bool) -> bool ensures s.n == old(s.n) { if c { s.n = 1; return true } false }",
        "fn f(s:inout Set<(int,int)>, k:(int,int)) -> bool requires k == (1,2) && k == (1,3) ensures result { false }",
        "fn f(s:inout Map<string,int>, k:string) -> bool requires s.get(k) == None && s.get(k) == Some(0) ensures result { false }",
        "record State { n:int } fn f(s:inout State) -> bool requires s.n > 0 && s.n < 0 ensures result { false }",
    ] {
        fs::write(&path, source).unwrap();
        let p = verify(&path, "unknown");
        assert!(matches!(p["reason"]["kind"].as_str(), Some("unsupported" | "unknown")), "{p}");
    }
}

#[test]
fn checked_updates_survive_cache_hits_and_invalidate_on_helper_key_and_clause_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transition.pr");
    let cache = dir.path().join("proofs");
    let source = r#"
fn next(x:int) -> int { x + 1 }
record Wallet { total:int, ids:Set<string> }
fn apply(w:inout Wallet, id:string) -> bool
    requires w.total < 9007199254740991
    ensures result == !old(w.ids).contains(id)
    ensures w.total == (if result { old(w.total) + 1 } else { old(w.total) })
{
    if w.ids.contains(id) { false } else {
        w.total = next(w.total)
        w.ids = w.ids.insert(id)
        true
    }
}"#;
    for (text, status) in [
        (source.to_owned(), "proved"),
        (source.replace("x + 1", "x"), "refuted"),
        (source.replace("string", "int"), "proved"),
        (
            source.replace(" < 9007199254740991", " <= 9007199254740991"),
            "refuted",
        ),
    ] {
        fs::write(&path, text).unwrap();
        let (off, _) = cli("verify", &path, &[], Path::new("off"));
        let (cold, trace) = cli("verify", &path, &[], &cache);
        assert!(trace.contains("proof cache miss apply"), "{trace}");
        let (warm, trace) = cli("verify", &path, &[], &cache);
        assert_eq!(trace.contains("proof cache hit apply"), status == "proved");
        assert_eq!(cold["result"]["proofs"][0]["status"], status, "{cold}");
        assert_eq!(cold, warm);
        assert_eq!(off, warm);
    }
}

#[test]
fn independent_lease_epoch_cannot_be_replaced_by_worker_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lease.pr");
    let source = include_str!("fixtures/delivery/lease.pr");
    fs::write(&path, source).unwrap();
    verify(&path, "proved");
    check_backends(&path, 2, 0, "");
    fs::write(&path, source.replace(" && epoch == job.epoch", "")).unwrap();
    verify(&path, "refuted");
    check_backends(&path, 2, 2, "R0002");
}

#[test]
fn manifest_verification_sees_the_concrete_helper_but_still_checks_every_template() {
    let source = r#"
use helper::mirror;
pub fn set_value(items: inout Map<int,int>, key:int, value:int)
    ensures items.get(key) == Some(value) {
    items.set(key, mirror(value, Some(0)))
}
test "insert" {
    var m: Map<int,int> = Map.new()
    set_value(inout m, 3, 5)
    assert m.get(3) == Some(5)
}
"#;
    let project = support::temp_project(
        "[crate]\nname='app'\nversion='1.0.0'\nverify=true\n[dependencies]\nhelper={path='dep'}\n",
        source,
    );
    let root = project.path();
    let dep = root.join("dep");
    let helper = "pub fn mirror<T>(x:T, other:Option<T>) -> T { x }";
    support::write_package(&dep, "[crate]\nname='helper'\nversion='1.0.0'\n", helper);
    let cache = root.join("cache");
    let (checked, trace) = cli("check", root, &[], &cache);
    assert_eq!(checked["outcome"], "ok", "{checked}");
    assert!(trace.contains("proof cache miss set_value"));
    let (proof, trace) = cli("verify", root, &[], &cache);
    assert_eq!(proof["result"]["proofs"][0]["status"], "proved", "{proof}");
    assert!(trace.contains("proof cache hit set_value"));
    check_backends(root, 1, 0, "");

    fs::write(
        dep.join("src/lib.pr"),
        helper.replace("{ x }", "{ other[] ?? x }"),
    )
    .unwrap();
    let (bad, trace) = cli("verify", root, &[], &cache);
    assert!(trace.contains("proof cache miss set_value"));
    assert_eq!(bad["result"]["proofs"][0]["status"], "refuted", "{bad}");

    fs::write(dep.join("src/lib.pr"), helper).unwrap();
    fs::write(
        dep.join("pristine.toml"),
        "[crate]\nname='helper'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    for caller in [source, "pub fn unrelated() -> int { 1 }"] {
        fs::write(root.join("src/lib.pr"), caller).unwrap();
        let (blocked, _) = cli("verify", root, &[], &cache);
        let proof = &blocked["result"]["proofs"][0];
        assert_eq!(proof["function"], "mirror", "{blocked}");
        assert_eq!(proof["status"], "unknown");
        assert_eq!(
            proof["reason"]["detail"],
            "generic functions require instantiation"
        );
    }
}

fn checked_collection_project(caller: &str, dependency: &str) -> tempfile::TempDir {
    let dir = support::temp_project(
        "[crate]\nname='app'\nversion='1.0.0'\nverify=true\n[dependencies]\nledger={path='dep'}\n",
        caller,
    );
    support::write_package(
        &dir.path().join("dep"),
        "[crate]\nname='ledger'\nversion='1.0.0'\n",
        dependency,
    );
    dir
}

#[test]
fn normal_returns_supply_typed_results_and_exclusive_loans_even_without_a_value_postcondition() {
    // The dependency does not specify *which* integer it returns, writes to x
    // or leaves at key 3. Each is nevertheless a Pristine int on normal return.
    let caller = r#"
use ledger::reset;
pub fn caller(m:inout Map<int,int>, x:inout int) -> int
    ensures result >= -9007199254740991 && result <= 9007199254740991
    ensures x >= -9007199254740991 && x <= 9007199254740991
    ensures (m[3] ?? 0) >= -9007199254740991 && (m[3] ?? 0) <= 9007199254740991
{ reset(inout m, inout x) }
test "checked return" {
    var m:Map<int,int> = Map.new()
    var x = 1
    assert caller(inout m, inout x) == 0
    assert x == 0 && m.get(3) == Some(0)
}"#;
    let dep = r#"pub fn reset(m:inout Map<int,int>, x: inout int) -> int ensures true {
        m.set(3, 0)
        x = 0
        0
    }"#;
    let dir = checked_collection_project(caller, dep);
    let path = dir.path();
    let cache = path.join("proofs");
    let (off, _) = cli("check", path, &[], Path::new("off"));
    assert_eq!(off["outcome"], "ok", "{off}");
    let (cold, log) = cli("verify", path, &[], &cache);
    assert!(log.contains("proof cache miss caller"), "{log}");
    let (warm, log) = cli("verify", path, &[], &cache);
    assert!(log.contains("proof cache hit caller"), "{log}");
    assert_eq!(cold, warm);
    assert_eq!(warm["outcome"], "ok", "{warm}");
    check_backends(path, 1, 0, "");
    for field in ["result", "x", "(m[3] ?? 0)"] {
        let mutant = caller.replace(
            &format!("{field} <= 9007199254740991"),
            &format!("{field} < 0"),
        );
        fs::write(path.join("src/lib.pr"), mutant).unwrap();
        let (bad, trace) = cli("verify", path, &[], &cache);
        assert!(trace.contains("proof cache miss caller"));
        assert_eq!(bad["result"]["proofs"][0]["status"], "refuted", "{bad}");
    }
}

#[test]
fn specialization_reports_the_source_return_boundary_once_and_checks_each_instance() {
    let caller = r#"
use ledger::bump;
pub fn caller(m:inout Map<int,int>, x:inout int, fail_first:bool) -> int ensures result == 1 {
    let n = bump(inout x, 0, fail_first)
    bump(inout x, true, !fail_first)
}
test "int instance" {
    var m:Map<int,int> = Map.new()
    var x = 12
    assert caller(inout m, inout x, true) == 1
}
test "bool instance" {
    var m:Map<int,int> = Map.new()
    var x = 12
    assert caller(inout m, inout x, false) == 1
}"#;
    let dep = r#"pub fn bump<T>(x:inout int, opt:T, bad:bool) -> int ensures result == 1 {
        let boxed = Some(opt)
        x = 0
        if bad { 0 } else { 1 }
    }"#;
    let dir = checked_collection_project(caller, dep);
    let path = dir.path();
    let (out, _) = cli("verify", path, &[], Path::new("off"));
    let proofs = out["result"]["proofs"].as_array().unwrap();
    assert_eq!(proofs.len(), 2, "{out}");
    let template = proofs.iter().find(|r| r["function"] == "bump").unwrap();
    assert_eq!(template["status"], "unknown");
    assert_eq!(
        template["runtime_checks"]["postconditions_for_verified_callers"],
        true
    );
    let proof = proofs.iter().find(|r| r["function"] == "caller").unwrap();
    assert_eq!(proof["status"], "proved");
    let relied = proof["normal_return_assumptions"].as_array().unwrap();
    assert_eq!(relied.len(), 1, "{proof}");
    assert_eq!(relied[0]["callee"], "bump");
    assert_eq!(relied[0]["checks"].as_array().unwrap().len(), 1);
    check_backends(path, 2, 2, "R0006");
    fs::write(
        path.join("dep/src/lib.pr"),
        dep.replace("if bad { 0 } else { 1 }", "1"),
    )
    .unwrap();
    check_backends(path, 2, 0, "");
}
