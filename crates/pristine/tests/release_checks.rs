use pristine::MAX_INT;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn increment() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contracts/increment.pr")
}
fn cli(path: &Path, cmd: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(cmd)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}
fn success(out: Output) -> String {
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}
fn report(path: &Path) -> Vec<Value> {
    serde_json::from_str(&success(cli(path, "check-report", &["--json"]))).unwrap()
}
fn expression<'a>(src: &'a str, row: &Value) -> &'a str {
    let span = &row["span"];
    &src[span["start"].as_u64().unwrap() as usize..span["end"].as_u64().unwrap() as usize]
}
fn stale(path: &Path) {
    fs::write(
        path,
        "fn replace(x: inout int) { x = 9007199254740991 }
pub fn stale(x: inout int)->int {
    if x < 9007199254740991 { replace(inout x); x + 1 } else { x }
}",
    )
    .unwrap();
}
#[test]
fn report_matches_lowered_operations_and_premises() {
    let src = fs::read_to_string(increment()).unwrap();
    let rows = report(&increment());
    assert_eq!(rows.len(), 2);
    let g = rows.iter().find(|r| r["function"] == "guarded").unwrap();
    let a = rows.iter().find(|r| r["function"] == "advisory").unwrap();
    for row in [g, a] {
        assert_eq!(row["file"], json!(increment()));
        assert_eq!(row["operation"], "add");
        assert_eq!(expression(&src, row), "x + 1");
    }
    assert_eq!(a["status"], "retained");
    assert!(a["proof"].is_null());
    assert_eq!(g["status"], "elided");
    assert_eq!(g["proof"]["result_range"], json!([-MAX_INT + 1, MAX_INT]));
    let p = &g["proof"]["premises"];
    assert_eq!(p[0]["kind"], "entry-int");
    assert_eq!(expression(&src, &p[0]), "x");
    assert_eq!(p[1]["kind"], "guard-true");
    assert_eq!(expression(&src, &p[1]), "x < 9007199254740991");
    let code = success(cli(&increment(), "emit", &["--optimize", "2"]));
    assert!(code.contains("then (v_x + 1) else v_x"));
    assert_eq!(code.matches("assert(numeric.int_add(v_x, 1)").count(), 1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stale.pr");
    stale(&path);
    let rows = report(&path);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["function"], "stale");
    assert_eq!(rows[0]["status"], "retained");
    assert!(success(cli(&path, "emit", &[])).contains("assert(numeric.int_add(v_x.get(), 1)"));
}

#[test]
fn same_operation_in_opposite_arms_uses_only_its_own_facts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("split.pr");
    let source = "pub fn split(x:int)->int {
        if x >= 9007199254740991 { x + 1 } else { x + 1 }
    }";
    fs::write(&path, source).unwrap();
    let rows = report(&path);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["status"], "retained");
    assert_eq!(rows[0]["span"]["start"], source.find("x + 1").unwrap());
    assert_eq!(rows[1]["span"]["start"], source.rfind("x + 1").unwrap());
    assert_eq!(rows[1]["proof"]["premises"][1]["kind"], "guard-false");
    let code = success(cli(&path, "emit", &[]));
    assert!(code.contains("then (assert(numeric.int_add(v_x, 1)"));
    assert!(code.contains("else (v_x + 1)"));
}

fn run(path: &Path, name: &str, x: i64, lune: bool, expected: Result<i64, &str>) {
    let x = x.to_string();
    let mut args = vec![name, &x];
    if lune {
        args.extend(["--backend", "lune", "--optimize", "2"]);
    }
    let out = cli(path, "run", &args);
    match expected {
        Ok(v) => assert_eq!(success(out).trim(), v.to_string()),
        Err(code) => {
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(code),
                "{out:?}"
            );
        }
    }
}
fn exercise(lune: bool) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stale.pr");
    stale(&path);
    run(&path, "stale", 1, lune, Err("R0001"));
    for x in [MAX_INT - 1, MAX_INT] {
        run(&increment(), "guarded", x, lune, Ok(MAX_INT));
    }
    run(&increment(), "advisory", MAX_INT, lune, Err("R0001"));
    let dep = dir.path().join("provider");
    fs::create_dir_all(dep.join("src")).unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(
        dep.join("pristine.toml"),
        "[crate]\nname='provider'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    fs::copy(increment(), dep.join("src/lib.pr")).unwrap();
    fs::write(
        dir.path().join("pristine.toml"),
        "[crate]\nname='caller'\nversion='1.0.0'\n[dependencies]\nprovider={path='provider'}\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("src/lib.pr"),
        "use provider::advisory;
type Increment = fn(int) -> int;
fn factory() -> Increment { advisory }
pub fn direct(x:int)->int { advisory(x) }
pub fn indirect(x:int)->int { let f = factory() f(x) }",
    )
    .unwrap();
    for name in ["direct", "indirect"] {
        run(dir.path(), name, MAX_INT - 1, lune, Ok(MAX_INT));
        run(dir.path(), name, MAX_INT, lune, Err("R0003"));
    }
    let rows = report(&dep);
    let a = rows.iter().find(|r| r["function"] == "advisory").unwrap();
    assert_eq!(a["proof"]["premises"][1]["kind"], "checked-requires");
}

#[test]
fn release_reference_boundaries() {
    exercise(false);
}

#[test]
#[ignore = "requires pinned Lune"]
fn optimized_luau_boundaries() {
    exercise(true);
}
