use pristine::{compile, EmitTarget, Value, MAX_INT};

const DEBIT: &str = include_str!("fixtures/debit.pr");

#[test]
fn debit_and_visibility() {
    let m = compile(DEBIT).unwrap();
    m.run_tests().unwrap();
    assert_eq!(m.test_count(), 2);
    assert_eq!(
        m.run("debit", &[Value::Int(50), Value::Int(11)]).unwrap(),
        Value::Int(39)
    );
    let out = m.emit(EmitTarget::Module, None).unwrap();
    assert!(out.contains("[\"debit\"] = functions.f_debit"));
    for omitted in [
        "--!optimize",
        "--!native",
        "@native",
        "exact balance",
        "[\"affordable\"]",
    ] {
        assert!(!out.contains(omitted));
    }
    assert!(m.emit(EmitTarget::Module, Some(3)).is_err());
    assert!(m.run("debit", &[Value::Bool(true), Value::Int(2)]).is_err());
    assert!(m
        .run("debit", &[Value::Int(MAX_INT + 1), Value::Int(2)])
        .is_err());
}

#[test]
fn compile_rejections_have_codes_and_primary_spans() {
    let cases = [
        (
            "fn f()->int { -9007199254740992 }",
            "E0101",
            "9007199254740992",
        ),
        (
            "fn f()->int { 999999999999999999999999 }",
            "E0101",
            "999999999999999999999999",
        ),
        ("fn f()->int {true}", "E0201", "true"),
        ("fn f(x:int)->int {let x = 1 x}", "E0202", "x"),
        ("fn f()->int {if true {let x = 1 x} else {x}}", "E0204", "x"),
        ("fn f()->int {g()} fn g()->int {f()}", "E0206", "f"),
        ("fn f()->int {f(2)}", "E0205", "f(2)"),
        ("test \"bad\" {assert 1}", "E0201", "1"),
        ("fn f()->int {if 0 {1} else {2}}", "E0201", "0"),
        ("fn f()->int {if true {1} else {false}}", "E0201", "{false}"),
        ("fn f()->int {1 * false}", "E0201", "false"),
        ("fn f()->int {let x = 1}", "E0203", "{let x = 1}"),
        ("fn f()->int {let x = 2 a}", "E0204", "a"),
        ("fn f()->int {1💥}", "E0001", "💥"),
    ];
    for (src, code, span) in cases {
        let d = compile(src).err().unwrap();
        assert_eq!(
            (d.code, &src[d.span.start..d.span.end]),
            (code, span),
            "{src}"
        );
    }
}
#[test]
fn runtime_rejections_and_precedence() {
    for s in [
        "9007199254740991 + 2",
        "-9007199254740991 - 2",
        "3 * 3002399751580331",
        "3 * -3002399751580331",
    ] {
        let m = compile(&format!("fn f()->int {{ {s} }}")).unwrap();
        assert_eq!(m.run("f", &[]).unwrap_err().code, "R0001");
    }
    let m = compile("test \"math\" { assert 1 + 3 * 2 == 7 && (false || !false) assert true || 9007199254740991 + 1 == 0 }").unwrap();
    m.run_tests().unwrap();
    assert_eq!(
        compile("test \"bad\" {assert false}")
            .unwrap()
            .run_tests()
            .unwrap_err()
            .code,
        "R0002"
    );
}
