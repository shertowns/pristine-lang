mod support;

use pristine::{compile, Value, MAX_INT};
use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use support::cli;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/contracts")
        .join(name)
}

fn json_result(command: &str, path: &Path, success: bool) -> Json {
    let output = cli(command, path, &["--json"]);
    assert_eq!(output.status.success(), success, "{output:?}");
    serde_json::from_slice(if success {
        &output.stdout
    } else {
        &output.stderr
    })
    .unwrap()
}

#[test]
fn scalar_helper_calls_use_real_bodies_and_check_the_callers_obligations() {
    let dir = support::temp_project(
        "[crate]\nname='helpers'\nversion='1.0.0'\nverify=true\n",
        "fn nonnegative(x: int) -> int ensures result >= 0 { if x < 0 { 0 } else { x } }
         pub fn clamp(x: int) -> int ensures result >= 0 { nonnegative(x) }
         fn step(x: int) -> int requires x >= 0 ensures result >= 0 { x }
         pub fn safe(x: int) -> int ensures result >= 0 { step(clamp(x)) }",
    );
    let file = dir.path().join("src/lib.pr");
    let checked = json_result("verify", dir.path(), true);
    let advisory = json_result("verify", &file, true);
    assert_eq!(checked[2]["runtime_checks"]["preconditions"], true);
    assert_eq!(advisory[2]["runtime_checks"]["preconditions"], false);
    assert_eq!(checked[3]["status"], "proved");
    let source = fs::read_to_string(&file).unwrap();
    fs::write(&file, source.replace("step(clamp(x))", "step(x)")).unwrap();
    let error = json_result("verify", dir.path(), false);
    assert_eq!(error[0]["status"], "refuted", "{error}");
    assert!(error[0]["message"].as_str().unwrap().contains("R0003"));
    // A false assertion on a helper must never be assumed in its caller.
    fs::write(&file, source.replace("if x < 0 { 0 } else { x }", "x")).unwrap();
    let false_proof = json_result("verify", &file, false);
    assert_eq!(false_proof[1]["status"], "refuted", "{false_proof}");
    assert!(false_proof[1]["model"]["x"].as_i64().unwrap() < 0);
}

#[test]
fn advisory_proof_replays_nested_preconditions_without_changing_normal_calls() {
    let source = "
        fn step(x:int) -> int requires x >= 0 ensures result >= 0 { x }
        pub fn body(x:int) -> int ensures result == x { step(x) }
        pub fn pre(x:int) -> int requires step(x) >= 0 ensures result == x { x }
        pub fn post(x:int) -> int ensures step(x) == result { x }
        pub fn guarded(x:int) -> int requires x >= 0 ensures result == x { step(x) }";
    let dir = support::temp_project("[crate]\nname='helpers'\nversion='1.0.0'\n", source);
    for path in [dir.path().to_owned(), dir.path().join("src/lib.pr")] {
        let rows = json_result("verify", &path, false);
        for i in 1..=3 {
            assert_eq!(rows[i]["code"], "V0001", "{rows}");
            assert!(rows[i]["message"].as_str().unwrap().contains("R0003"));
            assert!(rows[i]["model"]["x"].as_i64().unwrap() < 0);
        }
        assert_eq!(rows[4]["status"], "proved");
        assert_eq!(
            support::assert_ok(cli("run", &path, &["body", "-1"])).trim(),
            "-1"
        );
    }
}

#[test]
fn debit_and_floating_cli_reports() {
    let path = fixture("debit.pr");
    assert_eq!(json_result("verify", &path, true)[0]["status"], "proved");
    let path = fixture("strict_debit.pr");
    let results = json_result("verify", &path, false);
    let r = &results[0];
    let price = r["model"]["price"].as_i64().unwrap();
    assert!((1..=100).contains(&price));
    assert_eq!(
        r,
        &json!({
            "code":"V0001", "file":path, "function":"debit", "status":"refuted",
            "message":format!("debit: refuted by debit(balance={price}, price={price}): V0001 postcondition false"),
            "span":{"start":142,"end":213,"line":4,"column":13},
            "model":{"balance":price,"price":price}
        })
    );
    let m = compile(include_str!("fixtures/contracts/strict_debit.pr")).unwrap();
    assert_eq!(
        m.run("debit", &[Value::Int(price), Value::Int(price)])
            .unwrap(),
        Value::Int(-1)
    );
    let path = fixture("floating.pr");
    assert_eq!(json_result("verify", &path, true)[0]["status"], "proved");
}

#[test]
fn clause_scopes_and_types() {
    for (src, code, token) in [
        ("fn f(x:int)->int requires x {x}", "E0201", "x {"),
        ("fn f(x:int)->int ensures result {x}", "E0201", "result"),
        (
            "fn f(x:int)->int requires result > 0 {x}",
            "E0204",
            "result",
        ),
        (
            "fn f(x:int)->int ensures tmp == 2 {let tmp=2 tmp}",
            "E0204",
            "tmp",
        ),
        (
            "fn f(result:int)->int ensures true {result}",
            "E0202",
            "result",
        ),
    ] {
        let d = compile(src).err().unwrap();
        assert_eq!((d.code, d.span.start), (code, src.find(token).unwrap()));
        assert_eq!(
            &src[d.span.start..d.span.end],
            token.split_whitespace().next().unwrap()
        );
    }
    let source = "fn __ensures_0(result:int)->bool {false}
                  fn f(__requires_0:int)->int requires __requires_0 > 0 ensures result == __requires_0 {__requires_0}";
    let module = compile(source).unwrap();
    let reports = module.verify_contracts();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].status, "proved");
    assert_eq!(
        module.run("__ensures_0", &[Value::Int(1)]).unwrap(),
        Value::Bool(false)
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.pr");
    fs::write(&path, "fn plain()->int {1}").unwrap();
    assert_eq!(
        json_result("verify", &path, false),
        json!({"code":"V0004","file":path,
        "message":"no declared contracts to verify","span":{"line":1,"column":1,"start":0,"end":0}})
    );
}

#[test]
fn guarded_and_advisory_proofs_preserve_reference_checks() {
    let reports = json_result("verify", &fixture("increment.pr"), true);
    assert_eq!(reports.as_array().unwrap().len(), 2);
    assert!(reports
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["status"] == "proved"));
    let m = compile(include_str!("fixtures/contracts/increment.pr")).unwrap();
    for x in [MAX_INT - 1, MAX_INT] {
        assert_eq!(
            m.run("guarded", &[Value::Int(x)]).unwrap(),
            Value::Int(MAX_INT)
        );
    }
    let d = m.run("advisory", &[Value::Int(MAX_INT)]).unwrap_err();
    assert_eq!((d.code, d.message.as_str()), ("R0001", "integer overflow"));
    assert_eq!(
        &include_str!("fixtures/contracts/increment.pr")[d.span.start..d.span.end],
        "x + 1"
    );
}

fn verified_fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    fs::copy(fixture("increment.pr"), dir.path().join("src/lib.pr")).unwrap();
    dir
}

#[test]
fn project_counterexample_matches_standalone_and_replays() {
    let dir = verified_fixture();
    let source = dir.path().join("src/lib.pr").canonicalize().unwrap();
    fs::copy(fixture("strict_debit.pr"), &source).unwrap();
    let report = json_result("verify", dir.path(), false);
    assert_eq!(report, json_result("verify", &source, false));
    let witness = &report[0]["model"];
    let balance = witness["balance"].as_i64().unwrap();
    let price = witness["price"].as_i64().unwrap();
    assert_eq!(balance, price);
    let replay = cli(
        "run",
        &source,
        &["debit", &balance.to_string(), &price.to_string()],
    );
    assert!(replay.status.success());
    assert_eq!(replay.stdout, b"-1\n");
}

#[test]
fn manifest_verifies_totality_and_enforces_preconditions() {
    let dir = verified_fixture();
    let source = dir.path().join("src/lib.pr");
    let max = MAX_INT.to_string();
    let out = cli("run", dir.path(), &["advisory", &max]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("R0003: precondition false"));
    for (src, code) in [
        ("fn private(x:int)->int {x+1}", "V0001"),
        ("fn private(x:u32)->u32 {x}", "V0002"),
    ] {
        fs::write(&source, src).unwrap();
        let d = json_result("check", dir.path(), false);
        assert_eq!(d["code"], code);
        assert_eq!(d["file"], json!(source.canonicalize().unwrap()));
    }
}

#[test]
#[ignore = "requires pinned Lune"]
fn optimized_luau_exports_enforce_verified_and_advisory_boundaries() {
    let dir = verified_fixture();
    for (path, error) in [
        (dir.path().to_owned(), "R0003"),
        (fixture("increment.pr"), "R0001"),
    ] {
        let module = support::assert_ok(cli("emit", &path, &["--optimize", "2"]));
        let script = format!("local api = (function()\n{module}\nend)()\nassert(api.guarded({MAX_INT}) == {MAX_INT})\nassert(api.advisory(3) == 4)\nlocal ok, failure = pcall(api.advisory, {MAX_INT})\nassert(not ok and string.find(tostring(failure), '{error}', 1, true), tostring(failure))");
        support::run_lune_opt(&script, 2);
    }
}

#[test]
fn contracts_across_package_boundaries() {
    let owner = verified_fixture();
    let app = tempfile::tempdir().unwrap();
    let manifest = app.path().join("pristine.toml");
    let source = app.path().join("src/lib.pr");
    fs::create_dir(app.path().join("src")).unwrap();
    let configure = |verify| {
        fs::write(&manifest, format!("[crate]\nname='caller'\nversion='1.0.0'\nverify={verify}\n[dependencies]\nlib={{path='{}'}}\n", owner.path().display())).unwrap();
    };
    fs::write(
        &source,
        "use lib::advisory; pub fn call(x:int)->int {advisory(x)}",
    )
    .unwrap();
    configure(false);
    let output = cli("run", app.path(), &["call", &MAX_INT.to_string()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("R0003: precondition false"), "{stderr}");
    assert!(stderr.contains(
        &owner
            .path()
            .join("src/lib.pr")
            .canonicalize()
            .unwrap()
            .display()
            .to_string()
    ));
    configure(true);
    fs::write(
        owner.path().join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\nverify=false\n",
    )
    .unwrap();
    fs::write(
        owner.path().join("src/lib.pr"),
        "pub fn advisory(x:int)->int ensures result == x {0}",
    )
    .unwrap();
    let diagnostic = json_result("check", app.path(), false);
    assert_eq!(diagnostic["code"], "V0002");
    assert!(diagnostic["message"]
        .as_str()
        .unwrap()
        .contains("unsupported call"));
}
