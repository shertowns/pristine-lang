mod support;

use pristine::project::{compile_input, InputError};
use pristine::{compile, EmitOptions, EmitTarget, Module, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

const MANIFEST: &str = "[crate]\nname='app'\nversion='1.0.0'\n";
const COLLISION: &str = "
    mod a;
    mod b;
    pub fn combined() -> int { from_a() + from_b() }
    pub fn __m1_helper() -> int { 20 }
    pub fn top() -> int { __m1_helper() }
";

fn siblings(root: &Path) {
    for (name, value) in [("a", 1), ("b", 2)] {
        fs::write(
            root.join(format!("src/{name}.pr")),
            format!(
                "pub fn from_{name}() -> int {{ helper() }}
                 fn helper() -> int {{ {value} }}
                 test \"{name} helper\" {{ let callback = helper; assert callback() == {value} }}"
            ),
        )
        .unwrap();
    }
}

fn checked(input: &Path) -> Module {
    compile_input(input).unwrap_or_else(|e| match e {
        InputError::Source(d) => panic!("{}: {}", d.code, d.message),
        InputError::Load(m) => panic!("{m}"),
        InputError::Verification(r) => panic!("{}", r.diagnostic.message),
    })
}

fn check_exports(module: &Module, expected: &[(&str, i64)]) {
    let mut assertions = String::new();
    for &(name, value) in expected {
        assert_eq!(module.run(name, &[]).unwrap(), Value::Int(value));
        assertions.push_str(&format!("assert(api.{name}() == {value}, '{name}')\n"));
    }
    for options in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let luau = module
            .emit_with_options(EmitTarget::Module, options)
            .unwrap();
        support::luau_analyze::check("private-symbols", &luau);
        let script = format!("local api = (function()\n{luau}\nend)()\n{assertions}print('ok')");
        assert_eq!(
            support::run_lune_opt(&script, options.optimize.unwrap()).trim(),
            "ok"
        );
    }
}

#[test]
fn private_symbols_are_distinct_in_standalone_files_and_across_packages() {
    let dir = support::temp_project(MANIFEST, COLLISION);
    let root = dir.path();
    siblings(root);
    for input in [root.to_owned(), root.join("src/lib.pr")] {
        let module = checked(&input);
        module.run_tests().unwrap();
        check_exports(&module, &[("top", 20), ("combined", 3)]);
    }

    // Both packages use identical source spellings, including the old generated name.
    let dep = root.join("dep");
    support::write_package(
        &dep,
        &MANIFEST.replace("app", "dep"),
        &format!("{COLLISION} pub fn probe() -> int {{ top() + combined() }}"),
    );
    siblings(&dep);
    fs::write(
        dep.join("src/a.pr"),
        "fn helper()->int { 5 } pub fn from_a()->int { helper() }",
    )
    .unwrap();
    support::write_package(
        root,
        &format!("{MANIFEST}[dependencies]\ndep={{path='dep'}}\n"),
        &format!("use dep::probe; {COLLISION} pub fn linked()->int {{ probe() }}"),
    );
    check_exports(
        &checked(root),
        &[("top", 20), ("combined", 3), ("linked", 27)],
    );
    fs::write(root.join("src/lib.pr"), "use dep::helper;").unwrap();
    let Err(InputError::Source(d)) = compile_input(root) else {
        panic!("private helpers must not be importable");
    };
    assert_eq!(d.code, "E0402");
}

#[test]
fn private_lookup_prefers_the_defining_file_and_diagnoses_ambiguous_uses() {
    let dir = support::temp_project(MANIFEST, "mod a; mod b; pub fn probe()->int { abs(-1) }");
    let root = dir.path();
    fs::write(root.join("src/a.pr"), "fn abs(x:int)->int { 42 }").unwrap();
    fs::write(root.join("src/b.pr"), "fn other()->int { 0 }").unwrap();
    for input in [root.to_owned(), root.join("src/lib.pr")] {
        assert_eq!(checked(&input).run("probe", &[]).unwrap(), Value::Int(42));
    }
    fs::write(root.join("src/b.pr"), "fn abs(x:int)->int { x }").unwrap();
    for expr in ["abs(-1)", "let f = abs; f(-1)"] {
        fs::write(
            root.join("src/lib.pr"),
            format!("mod a; mod b; pub fn probe()->int {{ {expr} }}"),
        )
        .unwrap();
        for input in [root.to_owned(), root.join("src/lib.pr")] {
            let Err(InputError::Source(d)) = compile_input(&input) else {
                panic!("expected ambiguity for {expr}");
            };
            assert_eq!(d.code, "E0202");
            assert!(
                d.message.contains("ambiguous private function"),
                "{}",
                d.message
            );
        }
    }
}

#[test]
fn private_scopes_do_not_hide_duplicate_initializers_or_same_file_declarations() {
    let dir = support::temp_project(MANIFEST, "mod a; mod b;");
    let root = dir.path();
    for (a, b, duplicate) in [
        (
            "fn init(app: AppScope) {}",
            "fn init(app: AppScope) {}",
            "b.pr",
        ),
        ("fn helper() {} fn helper() {}", "fn helper() {}", "a.pr"),
        ("fn helper() {}", "pub fn helper() {}", "b.pr"),
    ] {
        fs::write(root.join("src/a.pr"), a).unwrap();
        fs::write(root.join("src/b.pr"), b).unwrap();
        for input in [root.to_owned(), root.join("src/lib.pr")] {
            let Err(InputError::Source(d)) = compile_input(&input) else {
                panic!("expected duplicate declarations in {a} and {b}");
            };
            assert_eq!(d.code, "E0202");
            assert!(d.source.unwrap().path.ends_with(duplicate));
        }
    }
}

#[test]
fn false_contract_cannot_reuse_a_private_helpers_proof() {
    let source = "mod a; mod b; pub fn __m1_helper()->int ensures result == 1 { 20 }";
    let dir = support::temp_project(MANIFEST, source);
    let root = dir.path();
    fs::write(
        root.join("src/a.pr"),
        "fn helper()->int ensures result == 1 { 1 }",
    )
    .unwrap();
    fs::write(root.join("src/b.pr"), "fn helper()->int { 2 }").unwrap();
    let cache = root.join("cache");
    let verify = |cache: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("verify")
            .arg(root)
            .arg("--json")
            .env("PRISTINE_PROOF_CACHE", cache)
            .env("PRISTINE_PROOF_CACHE_TRACE", "1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let trace = String::from_utf8(out.stderr).unwrap();
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(trace.lines().last().unwrap()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["function"], "helper");
        assert_eq!(rows[0]["code"], "V0000");
        assert_eq!(rows[1]["function"], "__m1_helper");
        assert_eq!(rows[1]["code"], "V0001");
        (rows, trace)
    };
    let (cold, cold_trace) = verify(&cache);
    let (warm, warm_trace) = verify(&cache);
    let (off, _) = verify(Path::new("off"));
    assert_eq!(cold, off);
    assert_eq!(warm, off);
    assert!(!cold_trace.contains("proof cache hit"));
    assert!(warm_trace.contains("proof cache hit"));
    assert!(warm_trace.contains("proof cache miss __m1_helper"));

    // Same flattened bytes and generated symbols, different declaration site.
    fs::rename(root.join("src/a.pr"), root.join("src/c.pr")).unwrap();
    fs::write(root.join("src/lib.pr"), source.replace("mod a", "mod c")).unwrap();
    let (moved, trace) = verify(&cache);
    assert!(moved[0]["file"].as_str().unwrap().ends_with("c.pr"));
    assert!(!trace.contains("proof cache hit"));
}

#[test]
fn inout_callables_require_exact_effects_but_values_can_widen() {
    let definitions = "
        fn clean() -> int { 1 }
        fn noisy() -> int uses writes { 2 }
        fn swap(cb: inout fn()->int uses writes) { cb = noisy }
    ";
    for (program, place) in [
        (
            "pub fn entry()->int { var cb = clean; swap(inout cb); cb() }",
            "inout cb",
        ),
        (
            "record Slots { cb: fn()->int }
          fn entry() { var s = Slots { cb: clean }; swap(inout s.cb) }",
            "inout s.cb",
        ),
        (
            "type Wide = fn()->int uses writes;
          fn replace<T>(cb: inout T, next: T) { cb = next }
          fn entry() { var cb = clean; replace<Wide>(inout cb, noisy) }",
            "inout cb",
        ),
    ] {
        let bad = format!("{definitions}{program}");
        let d = compile(&bad).err().expect("writable argument widened");
        assert_eq!(d.code, "E0201");
        assert_eq!(&bad[d.span.start..d.span.end], place);
    }
    support::run_both_backends(
        "callable-slots",
        &format!(
            "{definitions}
        fn read(cb: fn()->int uses writes)->int uses writes {{ cb() }}
        test \"matching slot\" {{
            let original = clean
            var cb: fn()->int uses writes = original
            assert read(original) == 1
            swap(inout cb)
            assert cb() == 2
        }}"
        ),
    );
}

#[test]
fn closure_identity_survives_optimization_capture_and_rebinding() {
    support::run_both_backends(
        "closure-equality",
        r#"
        fn make() -> fn()->int { || 7 }
        fn add(n:int) -> fn(int)->int { |x| n+x }
        fn named() -> int { 7 }
        fn same<T>(a:T, b:T) -> bool { a == b }
        test "callable identity" {
            let a = make()
            let alias = a
            assert a == alias
            assert make() != make()
            assert add(1) != add(1)
            assert named == named
            assert [a] == [alias]
            assert [a] != [make()]
            assert !same(a, make())
            let wide: fn()->int uses writes = a
            let again: fn()->int uses writes = alias
            let other: fn()->int uses writes = make()
            assert wide == again
            assert wide != other
        }
        "#,
    );
}
