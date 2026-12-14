mod support;

use pristine::project::{compile_input, InputError};
use pristine::{EmitTarget, Value};
use std::fs;
use std::path::Path;
use support::luau_analyze as analyzer;

const CONTROL: &str = include_str!("fixtures/arrays/control.pr");
const REJECT: &str = include_str!("fixtures/arrays/reject.pr");

fn package(path: &Path, name: &str, deps: &str, src: &str) {
    support::write_package(
        path,
        &format!("[crate]\nname='{name}'\nversion='1.0.0'\n[dependencies]\n{deps}"),
        src,
    );
}
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    package(
        &dir.path().join("base"),
        "base",
        "",
        include_str!("fixtures/arrays/provider.pr"),
    );
    package(
        &dir.path().join("middle"),
        "middle",
        "base={path='../base'}",
        include_str!("fixtures/arrays/forward.pr"),
    );
    package(dir.path(), "app", "middle={path='middle'}", CONTROL);
    dir
}
fn checked(dir: &Path) -> pristine::Module {
    match compile_input(dir) {
        Ok(m) => m,
        Err(InputError::Source(d)) => panic!("{d:?}"),
        Err(InputError::Load(e)) => panic!("{e}"),
        _ => panic!("unexpected verification failure"),
    }
}

#[test]
fn forwarding_checks_dense_optional_arrays_and_recovers() {
    let dir = fixture();
    let file = dir.path().join("src/lib.pr");
    let direct = include_str!("fixtures/arrays/reject-forward.pr");
    for source in [CONTROL, REJECT, direct, CONTROL] {
        fs::write(&file, source).unwrap();
        let m = checked(dir.path());
        m.run_tests().unwrap();
        if source == CONTROL {
            assert_eq!(
                m.run("batch", &[Value::Int(7)]).unwrap(),
                Value::Array(vec![Value::Int(7)])
            );
            assert_eq!(
                m.run("check_batch", &[Value::Array(vec![Value::Bool(true)])])
                    .unwrap_err()
                    .code,
                "E0301"
            );
        }
    }
}

#[test]
#[ignore = "requires pinned Lune and Luau analyzer"]
fn strict_native_exports_at_all_optimization_levels() {
    let dir = fixture();
    let m = checked(dir.path());
    let source = m.emit(EmitTarget::Module, None).unwrap();
    analyzer::check("array_exports", &source);
    for level in 0..=2 {
        let source = m.emit(EmitTarget::Module, Some(level)).unwrap();
        let driver = format!(
            r#"local luau = require('@lune/luau')
local api = luau.load(luau.compile([==[{source}]==], {{optimizationLevel={level}}}))()
local batch = api.batch(7)
assert(type(batch) == "table" and getmetatable(batch) == nil and #batch == 1 and batch[1] == 7)
assert(api.check_batch(batch) and api.check_nested({{{{7}}}}))
for _, invalid in {{{{[2]=7}}, {{wrong=7}}, {{false}}, setmetatable({{}}, {{}})}} do
    assert(not pcall(api.check_batch, invalid))
end
assert(not pcall(api.check_nested, {{{{false}}}}))
"#
        );
        support::run_lune(&driver);
    }
}

#[test]
fn aliases_allow_nested_optional_arrays_and_verified_packages_fail_closed() {
    let src =
        "type Maybe<T>=Option<T>; type Nested<T>=Array<Array<T>>; type Grid=Nested<Maybe<int>>; pub fn cell(g: Grid) -> Option<int> { g[0][0] ?? None }";
    let m = pristine::compile(src).expect("nested Array<Option<T>> alias should compile");
    let _ = m.emit(EmitTarget::Module, None).unwrap();
    let dir = fixture();
    let manifest = dir.path().join("base/pristine.toml");
    let text = fs::read_to_string(&manifest)
        .unwrap()
        .replace("[crate]", "[crate]\nverify=true");
    fs::write(manifest, text).unwrap();
    let Err(InputError::Verification(report)) = compile_input(dir.path()) else {
        panic!("expected failed proof")
    };
    assert_eq!(report.diagnostic.code, "V0002");
}

#[test]
fn finite_loop_exit_lowering() {
    let plain = pristine::compile(include_str!("fixtures/arrays/iteration.pr"))
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    assert!(
        !plain.contains("finite_iteration"),
        "plain loops emitted the guarded wrapper"
    );
    assert!(
        !plain.contains("finite_exit"),
        "plain loops emitted the exit sentinel"
    );
    let weighted = plain
        .split_once("local function f_weighted_index(")
        .unwrap()
        .1;
    let weighted = weighted.split_once("\nend\n").unwrap().0;
    assert!(
        weighted.split_whitespace().any(|word| word == "break"),
        "{weighted}"
    );
    assert!(plain.split_whitespace().any(|word| word == "continue"));

    let closure = pristine::compile(include_str!("fixtures/arrays/expression_exit.pr"))
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    assert!(closure.contains("finite_iteration(function()"), "{closure}");
    assert!(closure.contains("finite_exit(true)"), "{closure}");
    assert!(closure.contains("finite_exit(false)"), "{closure}");
}

#[test]
fn finite_iteration_and_replayable_gameplay_randomness() {
    let root = support::repo();
    for path in [
        root.join("crates/pristine/tests/fixtures/arrays/iteration.pr"),
        root.join("crates/pristine/tests/fixtures/arrays/expression_exit.pr"),
        root.join("std/random"),
    ] {
        let m = checked(&path);
        m.run_tests().unwrap();
        analyzer::check(
            "finite_iteration",
            &m.emit(EmitTarget::Module, None).unwrap(),
        );
        for level in ["0", "1", "2"] {
            support::assert_ok(support::cli(
                "test",
                &path,
                &["--backend", "lune", "--optimize", level],
            ));
        }
    }
    for source in [
        "fn f() { for x in range(0.0, 2) {} }",
        "fn f(xs: int) { for x in xs {} }",
        "resource R { deinit {} } fn f() uses writes { for i in range(0, 2) { let r = R.new(); break; dispose(r) } }",
    ] {
        assert!(pristine::compile(source).is_err(), "{source}");
    }
}

#[test]
fn raw_nested_arrays_and_lexical_cleanup() {
    let source = include_str!("fixtures/arrays/snapshot.pr");
    let module = pristine::compile(source).unwrap();
    module.run_tests().unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    analyzer::check("array_snapshot", &code);
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("array.luau"), code).unwrap();
    fs::write(temp.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        temp.path().join("driver.luau"),
        include_str!("fixtures/arrays/snapshot.luau"),
    )
    .unwrap();
    support::run_lune_in(temp.path(), "driver.luau", &[]);
    let file = temp.path().join("test.pr");
    fs::write(&file, source).unwrap();
    for level in ["0", "1", "2"] {
        support::assert_ok(support::cli(
            "test",
            &file,
            &["--backend", "lune", "--optimize", level],
        ));
    }
}
