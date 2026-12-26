mod support;

use std::fs;
use std::process::Command;
use support::{
    assert_ok, cli, luau_analyze, lune_bin, repo, run_lune_opt, temp_project, write_package,
};

const MANIFEST: &str = r#"
[crate]
name = "loans"
version = "1.0.0"
realm = "server"
capabilities = ["reads", "yields", "awaits", "writes"]
[dependencies]
opt = { std = "options" }
"#;
const APP: &str = include_str!("fixtures/dispatch/app.pr");

#[test]
fn proven_safe_divisors_still_read_the_left_operand_before_any_writeback() {
    let path = repo().join("crates/pristine/tests/fixtures/dispatch/order.pr");
    assert_ok(cli("test", &path, &[]));
    for level in ["0", "1", "2"] {
        for release in [false, true] {
            let mut args = vec!["--backend", "lune", "--optimize", level];
            if release {
                args.push("--release");
            }
            assert_ok(cli("test", &path, &args));
        }
    }
}

#[test]
fn large_table_dispatch_accepts_absent_generic_values_without_relaxing_host_checks() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = String::new();
    for i in 0..80 {
        source.push_str(&format!("fn filler_{i}(x: int) -> int {{ x }}\n"));
    }
    source.push_str(
        r#"
type Values<T> = Array<T>
pub fn first<T>(xs: Values<T>, fallback: T) -> T { xs[0] ?? fallback }
pub fn repeat_value<T>(v: T) -> Array<T> { Array.repeat(v, 3) }
pub fn collect<T>(v:T) -> Array<T> { [v] }
pub fn exercise() -> bool {
    let none: Option<int> = None
    let empty: Array<Option<int>> = []
    let all = repeat_value(none)
    first(empty, none) == none && first([none],Some(3)) == none
        && all.len() == 3 && all.get(2) == Some(none)
        && collect(none).get(0) == Some(none)
}
test "absent elements" { assert exercise() }
"#,
    );
    let path = dir.path().join("big.pr");
    fs::write(&path, source).unwrap();
    assert_ok(cli("test", &path, &[]));
    for flags in [vec![], vec!["--release", "--no-mangle"]] {
        let code = assert_ok(cli("emit", &path, &flags));
        assert!(code.contains("function functions.f_first"));
        luau_analyze::check("table-generic", &code);
        for level in 0..=2 {
            let script = format!(
                r#"
local api = (function()
{code}
end)()
assert(api.exercise())
assert(api.first({{}}, nil) == nil)
assert(not pcall(api.first, {{[2] = 3}}, nil))
print("ok")"#
            );
            assert_eq!(run_lune_opt(&script, level).trim(), "ok");
        }
    }
}

#[test]
fn linked_instances_share_one_engine_and_accept_internal_task_results() {
    let dir = temp_project(MANIFEST, APP);
    let fixtures = repo().join("crates/pristine/tests/fixtures/dispatch");
    for level in ["0", "1", "2"] {
        for release in [false, true] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
            let place = dir.path().join("app.rbxlx");
            cmd.arg("build")
                .arg(dir.path())
                .arg("--rojo")
                .arg(fixtures.join("app.project.json"))
                .args(["--optimize", level, "-o"])
                .arg(&place);
            if release {
                cmd.arg("--release");
            }
            assert_ok(cmd.output().unwrap());
            assert_eq!(luau_analyze::check_rbxlx("dispatch", &place), 3);
            let chunks = luau_analyze::rbxlx_sources(&place);
            assert_eq!(
                chunks
                    .iter()
                    .filter(|s| s.contains("local function newEngine("))
                    .count(),
                1
            );
            let helpers = chunks
                .iter()
                .find(|s| s.contains("_value_or(") && !s.contains("newEngine"))
                .unwrap();
            assert_eq!(
                helpers.matches("E0301").count(),
                1,
                "only the callable signature check"
            );
            assert!(!helpers.contains("engine.spatial.valid"));
            let out = assert_ok(
                Command::new(lune_bin())
                    .arg("run")
                    .arg(fixtures.join("host.luau"))
                    .arg(&place)
                    .arg(level)
                    .output()
                    .unwrap(),
            );
            assert_eq!(out.trim(), "passed");
        }
    }
}

#[test]
fn dependency_function_values_are_still_guarded_and_advisory_only_helpers_are_dead() {
    let root = temp_project(
        &format!("{MANIFEST}user = {{path='user'}}\n"),
        r#"
use user::{plain, callback};
use opt::value_or;
pub fn identity(n:int) -> int requires value_or(Some(n), 0) >= 0 ensures result == n { plain(n) }
pub fn exported() -> fn(int) -> int { callback }
"#,
    );
    write_package(
        &root.path().join("user"),
        "[crate]\nname='helper'\nversion='1.0.0'\nrealm='shared'\ncapabilities=[]\n",
        "pub fn plain(n:int) -> int { n } pub fn callback(n:int) -> int { n }",
    );
    for flags in [vec![], vec!["--release", "--no-mangle"]] {
        let code = assert_ok(cli("emit", root.path(), &flags));
        assert!(!code.contains("_value_or("));
        luau_analyze::check("callback-boundary", &code);
        let script = format!(
            r#"
local api = (function()
{code}
end)()
local f = api.exported()
assert(f.invoke(9) == 9 and api.identity(-1) == -1)
for _, target in {{f.invoke, api.identity}} do
    local ok, err = pcall(target, "bad")
    assert(not ok and string.find(tostring(err), "E0301", 1, true))
end
print("ok")"#
        );
        assert_eq!(run_lune_opt(&script, 2).trim(), "ok");
    }
}

#[test]
fn inline_closures_and_nested_bounded_generics_validate_the_host_boundary() {
    let path = repo().join("crates/pristine/tests/fixtures/dispatch/callbacks.pr");
    let host = include_str!("fixtures/dispatch/callbacks.luau");
    for flags in [vec![], vec!["--release"]] {
        let code = assert_ok(cli("emit", &path, &flags));
        luau_analyze::check("host-callbacks", &code);
        let script = format!("local api = (function()\n{code}\nend)()\n{host}");
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&script, level).trim(), "ok");
        }
    }
}
