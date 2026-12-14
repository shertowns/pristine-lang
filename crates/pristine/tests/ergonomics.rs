mod support;

use pristine::project::{compile_input, InputError};
use pristine::{compile, EmitTarget, Value};
use std::fs;
use support::luau_analyze;

#[test]
fn else_if_statement_if_spread_and_discard_match_between_reference_and_lune() {
    let source = r#"
record Config { a: int, b: int, label: string }

pub fn grade(score: int) -> string {
    if score >= 90 { "A" }
    else if score >= 80 { "B" }
    else if score >= 70 { "C" }
    else { "F" }
}

pub fn classify_stmt(n: int) -> int {
    var out = 0
    if n < 0 {
        out = -1
    } else if n == 0 {
        out = 0
    } else if n < 10 {
        out = 1
    } else {
        out = 2
    }
    if n == 5 {
        out = out + 10
    }
    out
}

pub fn omitted_else_chain(x: int) -> int {
    var total = 1
    if x == 1 {
        total = total + 10
    } else if x == 2 {
        total = total + 20
    }
    total
}

fn side_effect(acc: inout int, delta: int) -> int {
    acc = acc + delta
    acc
}

pub fn discard_and_unit_if(flag: bool) -> int {
    var acc = 0
    let _ = side_effect(inout acc, 3)
    let _ = side_effect(inout acc, 4)
    if flag {
        let _ = side_effect(inout acc, 10)
    }
    acc
}

pub fn spread_leading_and_trailing(base: Config, b: int) -> int {
    let c1 = Config { ..base, b, label: "first" }
    let c2 = Config { a: 100, ..c1 }
    let c3 = Config { ..c2, a: c2.a + c1.a }
    c3.a + c3.b
}
"#;

    let module = compile(source).unwrap();
    assert_eq!(
        module.run("grade", &[Value::Int(95)]).unwrap(),
        Value::String("A".into())
    );
    assert_eq!(
        module.run("grade", &[Value::Int(82)]).unwrap(),
        Value::String("B".into())
    );
    assert_eq!(
        module.run("grade", &[Value::Int(71)]).unwrap(),
        Value::String("C".into())
    );
    assert_eq!(
        module.run("grade", &[Value::Int(40)]).unwrap(),
        Value::String("F".into())
    );

    assert_eq!(
        module.run("classify_stmt", &[Value::Int(-3)]).unwrap(),
        Value::Int(-1)
    );
    assert_eq!(
        module.run("classify_stmt", &[Value::Int(0)]).unwrap(),
        Value::Int(0)
    );
    assert_eq!(
        module.run("classify_stmt", &[Value::Int(5)]).unwrap(),
        Value::Int(11)
    );
    assert_eq!(
        module.run("classify_stmt", &[Value::Int(20)]).unwrap(),
        Value::Int(2)
    );

    assert_eq!(
        module.run("omitted_else_chain", &[Value::Int(1)]).unwrap(),
        Value::Int(11)
    );
    assert_eq!(
        module.run("omitted_else_chain", &[Value::Int(2)]).unwrap(),
        Value::Int(21)
    );
    assert_eq!(
        module.run("omitted_else_chain", &[Value::Int(3)]).unwrap(),
        Value::Int(1)
    );

    assert_eq!(
        module
            .run("discard_and_unit_if", &[Value::Bool(false)])
            .unwrap(),
        Value::Int(7)
    );
    assert_eq!(
        module
            .run("discard_and_unit_if", &[Value::Bool(true)])
            .unwrap(),
        Value::Int(17)
    );

    let luau = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("ergonomics", &luau);

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("erg.luau"), &luau).unwrap();
    let harness = r#"
local m = require("./erg")
assert(m.grade(95) == "A" and m.grade(82) == "B" and m.grade(71) == "C" and m.grade(40) == "F")
assert(m.classify_stmt(-3) == -1 and m.classify_stmt(0) == 0 and m.classify_stmt(5) == 11 and m.classify_stmt(20) == 2)
assert(m.omitted_else_chain(1) == 11 and m.omitted_else_chain(2) == 21 and m.omitted_else_chain(3) == 1)
assert(m.discard_and_unit_if(false) == 7 and m.discard_and_unit_if(true) == 17)
"#;
    fs::write(dir.path().join("run.luau"), harness).unwrap();
    support::run_lune_in(dir.path(), "run.luau", &[]);
}

#[test]
fn rejects_invalid_expression_if_duplicate_spread_and_discarded_resources() {
    for (source, expected) in [
        ("fn f(c: bool) -> int { let x = if c { 1 }; x }", "expected else"),
        ("fn f(c: bool, d: bool) -> int { let x = if c { 1 } else if d { 2 }; x }", "expected else"),
        ("fn f(c: bool) -> int { if c { 1 } }", "block result"),
        ("record R { a: int, b: int } fn f(r: R) -> R { R { ..r, ..r } }", "duplicate record spread"),
        ("mod foo; fn f() -> int { 1 }", "file or package"),
        (
            "fn f() -> int uses writes { let (tx, rx) = oneshot<int>(); let _ = tx; 0 }",
            "channel endpoint",
        ),
        (
            "signal Tick: fn(int) -> (); fn on_tick(x: int) {} fn f() uses writes { let _ = Tick.connect(on_tick) }",
            "consuming operation",
        ),
    ] {
        let err = compile(source).err().expect(source);
        assert!(err.message.contains(expected), "{source}: {}", err.message);
    }
}

#[test]
fn multi_file_crate_compiles_tests_emits_and_reports_exact_submodule_locations() {
    let dir = tempfile::tempdir().unwrap();
    let dep = dir.path().join("helper");
    fs::create_dir_all(dep.join("src")).unwrap();
    fs::write(
        dep.join("pristine.toml"),
        "[crate]\nname = \"helper\"\nversion = \"0.1.0\"\nrealm = \"shared\"\n",
    )
    .unwrap();
    fs::write(
        dep.join("src/lib.pr"),
        "pub type Bonus = int;\npub fn bonus(n: Bonus) -> Bonus { n + 10 }\n",
    )
    .unwrap();

    let app = dir.path().join("app");
    fs::create_dir_all(app.join("src/nested")).unwrap();
    fs::write(
        app.join("pristine.toml"),
        "[crate]\nname = \"app\"\nversion = \"0.1.0\"\nrealm = \"shared\"\n[dependencies]\nhelper = { path = \"../helper\" }\n",
    )
    .unwrap();
    fs::write(
        app.join("src/lib.pr"),
        "use helper::Bonus;\nuse helper::bonus;\nmod state;\nmod nested;\n\npub fn run_all(x: Bonus) -> int {\n    let s = make_state(bonus(x))\n    compute_nested(s)\n}\n",
    )
    .unwrap();
    fs::write(
        app.join("src/state.pr"),
        "use helper::Bonus;\nrecord State { value: Bonus }\nfn make_state(v: Bonus) -> State { State { value: v } }\n",
    )
    .unwrap();
    fs::write(
        app.join("src/nested/mod.pr"),
        "mod leaf;\nfn compute_nested(s: State) -> int { leaf_double(s.value) }\n",
    )
    .unwrap();
    fs::write(
        app.join("src/nested/leaf.pr"),
        "use helper::bonus;\nfn leaf_double(n: int) -> int {\n    assert n > 0\n    bonus(n * 2)\n}\n\ntest \"leaf works\" {\n    assert leaf_double(5) == 20\n}\n",
    )
    .unwrap();

    let module = compile_input(&app).unwrap_or_else(|e| match e {
        InputError::Load(msg) => panic!("load error: {msg}"),
        InputError::Source(d) => panic!(
            "source error: {} ({:?})",
            d.message,
            d.source.map(|s| s.path.clone())
        ),
        InputError::Verification(_) => panic!("verification error"),
    });
    assert_eq!(
        module.run("run_all", &[Value::Int(5)]).unwrap(),
        Value::Int(40)
    );
    assert_eq!(module.test_count(), 1);
    module.run_tests().unwrap();

    // Reference runtime failure points to src/nested/leaf.pr!
    let ref_err = module.run("run_all", &[Value::Int(-20)]).unwrap_err();
    let ref_src = ref_err.source.expect("reference error has source");
    assert!(
        ref_src.path.ends_with("src/nested/leaf.pr"),
        "expected src/nested/leaf.pr, got {}",
        ref_src.path.display()
    );
    assert_eq!(&ref_src.text[ref_err.span.start..ref_err.span.end], "n > 0");

    // Emitted Luau assertion also references src/nested/leaf.pr!
    let luau = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("multi_file_app", &luau);
    assert!(
        luau.contains("src/nested/leaf.pr:3:"),
        "expected submodule line in emitted Luau:\n{luau}"
    );

    // Compile-time type error in src/nested/leaf.pr points directly to src/nested/leaf.pr!
    fs::write(
        app.join("src/nested/leaf.pr"),
        "fn leaf_double(n: int) -> int {\n    \"wrong\"\n}\n",
    )
    .unwrap();
    match compile_input(&app) {
        Err(InputError::Source(d)) => {
            let src = d.source.expect("compile error has source");
            assert!(
                src.path.ends_with("src/nested/leaf.pr"),
                "expected src/nested/leaf.pr, got {}",
                src.path.display()
            );
            assert_eq!(&src.text[d.span.start..d.span.end], "\"wrong\"");
        }
        other => panic!("expected source error in leaf.pr, got {:?}", other.is_ok()),
    }
}

#[test]
fn multi_file_crate_rejects_missing_ambiguous_and_cyclic_modules() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("bad");
    fs::create_dir_all(pkg.join("src")).unwrap();
    fs::write(
        pkg.join("pristine.toml"),
        "[crate]\nname = \"bad\"\nversion = \"0.1.0\"\nrealm = \"shared\"\n",
    )
    .unwrap();

    // Missing module
    fs::write(pkg.join("src/lib.pr"), "mod missing;\n").unwrap();
    let Err(InputError::Source(d)) = compile_input(&pkg) else {
        panic!("expected missing module error");
    };
    assert!(d.message.contains("not found"), "{}", d.message);

    // Ambiguous module (both foo.pr and foo/mod.pr)
    fs::write(pkg.join("src/lib.pr"), "mod foo;\n").unwrap();
    fs::write(pkg.join("src/foo.pr"), "fn a() -> int { 1 }\n").unwrap();
    fs::create_dir_all(pkg.join("src/foo")).unwrap();
    fs::write(pkg.join("src/foo/mod.pr"), "fn b() -> int { 2 }\n").unwrap();
    let Err(InputError::Source(d)) = compile_input(&pkg) else {
        panic!("expected ambiguous module error");
    };
    assert!(d.message.contains("ambiguous"), "{}", d.message);

    // Duplicate module
    fs::remove_dir_all(pkg.join("src/foo")).unwrap();
    fs::write(pkg.join("src/lib.pr"), "mod foo;\nmod foo;\n").unwrap();
    let Err(InputError::Source(d)) = compile_input(&pkg) else {
        panic!("expected duplicate module error");
    };
    assert!(d.message.contains("duplicate"), "{}", d.message);
}
