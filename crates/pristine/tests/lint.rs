use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

fn lint(path: &Path, args: &[&str], outcome: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("lint")
        .arg(path)
        .arg("--json=v1")
        .args(args)
        .output()
        .unwrap();
    let data: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"));
    assert_eq!(data["outcome"], outcome, "{data}");
    assert_eq!(data["command"], "lint");
    assert_eq!(data["schema_version"], 1);
    assert_eq!(output.status.success(), outcome == "ok");
    data
}

const SOURCE: &str = r#"// if while for &&

pub
fn scan(
    items: Array<int>,
    flag: bool
) -> int {
    // && if
    let label = "for // while && match {}"
    var n = 0
    for v in items {
        if flag && v > 0 { n = n + 1 }
    }
    let head: Option<int> = items.get(0)
    match head { Some(x) => x, None => n }
}
test "if &&" { assert scan([], false) == 0 }"#;

#[test]
fn syntax_drives_metrics_and_inclusive_limits_locate_each_violation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.pr");
    let source = SOURCE.replace('\n', "\r\n");
    fs::write(&path, &source).unwrap();
    let result = &lint(
        &path,
        &[
            "--max-cc",
            "5",
            "--max-loc",
            "13",
            "--max-nesting",
            "2",
            "--max-params",
            "2",
            "--max-file-loc",
            "14",
        ],
        "ok",
    )["result"];
    assert_eq!(
        result["summary"],
        json!({"files":1,"loc":14,"functions":1,"max_cc":5,"issues":0})
    );
    let file = &result["files"][0];
    assert_eq!(file["comments"], 2);
    assert_eq!(file["blank"], 1);
    assert_eq!(file["lines"], 17);
    let routine = &file["functions"][0];
    let start = source.find("scan").unwrap();
    assert_eq!(
        routine,
        &json!({
            "name":"scan", "kind":"fn", "params":2, "loc":13, "start_line":3, "end_line":16,
            "cc":5, "nesting":2,"span":{"start":start,"end":start+4,"line":4,"column":4}
        })
    );
    let report = lint(
        &path,
        &[
            "--max-cc",
            "4",
            "--max-loc",
            "12",
            "--max-nesting",
            "1",
            "--max-params",
            "1",
            "--max-file-loc",
            "13",
        ],
        "failed",
    );
    for (i, d) in report["diagnostics"].as_array().unwrap().iter().enumerate() {
        assert_eq!(d["code"], format!("L000{}", i + 1));
        assert_eq!(d["file"], "main.pr");
        if i > 0 {
            assert_eq!(d["span"], routine["span"]);
        }
        assert_eq!(
            d["facts"]["actual"].as_u64().unwrap(),
            d["facts"]["limit"].as_u64().unwrap() + 1
        );
    }
    assert_eq!(report["result"]["summary"]["issues"], 5);
    let tests = lint(&path, &["--metrics-only", "--include-tests"], "ok");
    assert_eq!(tests["result"]["files"][0]["functions"][1]["kind"], "test");
    assert_eq!(tests["result"]["files"][0]["functions"][1]["cc"], 1);
    assert!(tests["result"]["limits"].is_null());
}

#[test]
fn lint_sees_original_modules_generics_and_no_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nseq={std='arrays'}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"use seq::reverse;
mod child;
mod empty;
pub fn ok() -> bool { wrap(5) == Some(5) && wrap(true) == Some(true) && reverse([0]) == [0] }
property "prop" (x: bool) { assert x || !x }
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/child.pr"),
        "// 雪\nfn wrap<T>(x:T) -> Option<T> { Some(x) }\nfn unused<T>(x:T) -> (T,T) { (x,x) }",
    )
    .unwrap();
    fs::write(root.join("src/empty.pr"), "").unwrap();
    fs::write(root.join("src/unlinked.pr"), "not part of this package").unwrap();
    let data = lint(root, &["--include-tests", "--max-cc", "2"], "failed");
    let files = data["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files[0]["file"], "src/child.pr");
    assert_eq!(files[0]["functions"].as_array().unwrap().len(), 2);
    assert_eq!(files[0]["functions"][0]["name"], "wrap");
    assert_eq!(
        files[0]["functions"][0]["span"]["start"],
        "// 雪\nfn ".len()
    );
    assert_eq!(files[0]["functions"][1]["name"], "unused");
    assert_eq!(files[1]["lines"], 0);
    assert_eq!(files[2]["loc"], 5);
    assert_eq!(files[2]["functions"][1]["kind"], "property");
    assert_eq!(data["diagnostics"][0]["span"]["line"], 4);
    assert_eq!(data["diagnostics"][0]["file"], "src/lib.pr");
    assert_eq!(data["diagnostics"].as_array().unwrap().len(), 1);
}

#[test]
fn lint_rejects_bad_options_and_propagates_check_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invalid.pr");
    fs::write(&path, "fn wrong() -> int { false }").unwrap();
    assert_eq!(
        lint(&path, &[], "failed")["diagnostics"][0]["code"],
        "E0201"
    );
    for args in [
        &["--max-cc", "-1"][..],
        &["--max-loc"],
        &["--max-params", "0", "--max-params", "1"],
        &["--metrics-only", "--max-nesting", "3"],
        &["--include-tests", "--include-tests"],
        &["--invalid"],
    ] {
        lint(&path, args, "invalid_input");
    }
}

#[test]
fn quality_commands_do_not_publish_or_rewrite_project_locks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nseq={std='arrays'}\n",
    )
    .unwrap();
    fs::write(
        src.join("lib.pr"),
        r#"use seq::reverse;
property "involution" (n: int) { assert reverse(reverse([n, 2])) == [n, 2] }
"#,
    )
    .unwrap();
    let lock = root.join("pristine.lock");
    for existing in [false, true] {
        let stale = "format = 2\n[git]\n[packages]\n";
        if existing {
            fs::write(&lock, stale).unwrap();
        }
        for cmd in ["lint", "fuzz"] {
            let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
                .args([cmd, ".", "--json=v1"])
                .current_dir(root)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            if existing {
                assert_eq!(fs::read_to_string(&lock).unwrap(), stale, "{cmd}");
            } else {
                assert!(!lock.exists(), "{cmd} created a lockfile");
            }
            assert!(!root.join(".pristine").exists(), "{cmd} created a cache");
        }
    }
}

#[test]
fn standard_library_and_usage_examples_meet_the_default_limits() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for package in pristine::packages::STANDARD_LIBRARY {
        lint(&root.join("std").join(package.name), &[], "ok");
    }
    for example in [
        "expense-report",
        "daily-rewards",
        "reef-patrol",
        "harbor-ferry",
        "treasure-haul",
    ] {
        lint(&root.join("examples").join(example), &[], "ok");
    }
}

#[test]
fn quality_commands_explain_their_modes_and_format_aliases() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/daily-rewards");
    for name in ["fuzz", "lint", "std"] {
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args([name, "--help"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains(&format!("pristine {name} ")));
    }
    for name in ["fuzz", "lint"] {
        let invoke = |format: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
                .arg(name)
                .arg(&path)
                .arg(format)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        assert_eq!(invoke("--json"), invoke("--json=v1"));
    }
}

#[test]
fn else_if_counts_each_decision_at_the_same_level_in_statement_and_expression_forms() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chain.pr");
    fs::write(
        &path,
        r#"
fn choose(n:int) -> int {
    if n == 1 { 1 } else if n == 2 { 2 } else if n == 3 { 3 }
    else if n == 4 { 4 } else if n == 5 { 5 } else { 6 }
}
fn update(n:int, v:Option<int>) -> int {
    var x = 0
    if n == 1 { x = 1 } else // chain with comments
    if let y = v[] { x = y } else if n == 3 { x = 3 } else { x = 4 }
    x
}
fn explicit(n:int) -> int {
    if n == 1 { 1 } else { if n == 2 { 2 } else { 3 } }
}
fn branch(n:int) -> int {
    var x = 3
    if n == 1 { x = 1 } else { if n == 2 { x = 2 } }
    x
}
fn unbraced(r:Result<int,int>, ok:bool) -> int {
    match r { Ok(x) => if ok { x } else { 0 }, Err(e) => e }
}
fn identifiers(r:Result<int,int>) -> int {
    match r { Ok(if_a) => if_a, Err(if_b) => if_b }
}
fn braced(r:Result<int,int>, ok:bool) -> int {
    match r { Ok(x) => { if ok { x } else { 0 } }, Err(e) => e }
}
"#,
    )
    .unwrap();
    let report = lint(&path, &["--max-nesting", "1"], "failed");
    let routines = report["result"]["files"][0]["functions"]
        .as_array()
        .unwrap();
    let expected = [(6, 1), (4, 1), (3, 2), (3, 2), (3, 2), (2, 1), (3, 2)];
    assert_eq!(routines.len(), expected.len());
    for (routine, (cc, nesting)) in routines.iter().zip(expected) {
        assert_eq!(routine["cc"], cc, "{routine}");
        assert_eq!(routine["nesting"], nesting, "{routine}");
    }
    assert_eq!(report["result"]["summary"]["issues"], 4);
}
