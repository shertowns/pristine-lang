use pristine::{
    compile,
    verify::{verify, Contract, Outcome},
    EmitTarget, Value,
};

const SOURCE: &str = include_str!("fixtures/strings.pr");
const SPECIAL: &str = "雪\"\\\n\r\t\x007";

#[test]
fn string_values_and_typed_arguments() {
    let m = compile(SOURCE).unwrap();
    m.run_tests().unwrap();
    let value = Value::String(SPECIAL.into());
    assert_eq!(m.run("special", &[]).unwrap(), value);
    let args = m
        .parse_args("echo", &[r#""雪\"\\\n\r\t\07""#.into()])
        .unwrap();
    assert_eq!(m.run("echo", &args).unwrap(), value);
    assert_eq!(
        m.run("echo", &[Value::Bool(true)]).unwrap_err().code,
        "E0301"
    );
    let args = m
        .parse_args("array", &[r#"["a,]","\"(", ""]"#.into()])
        .unwrap();
    assert_eq!(
        m.run("array", &args).unwrap(),
        Value::Array(["a,]", "\"(", ""].map(|s| Value::String(s.into())).into())
    );
    assert!(matches!(
        verify(&m, "special", Contract::default()),
        Outcome::Unknown(_)
    ));
    for source in [
        r#"fn f() -> bool { "" < "" }"#,
        r#"fn f() -> bool { "" == 0 }"#,
    ] {
        assert_eq!(compile(source).err().unwrap().code, "E0201");
    }
}

#[test]
fn literal_nul_in_source() {
    let m = compile("pub fn f()->string { \"a\0b\" }").unwrap();
    assert_eq!(m.run("f", &[]).unwrap(), Value::String("a\0b".into()));
    assert!(!m.emit(EmitTarget::Module, None).unwrap().contains('\0'));
}

#[test]
fn string_equality_in_a_boolean_body_is_unverified() {
    let m = compile(r#"fn f() -> bool { "a" != "b" }"#).unwrap();
    assert!(matches!(
        verify(&m, "f", Contract::default()),
        Outcome::Unknown(_)
    ));
}

#[test]
fn string_primitives_reject_wrong_argument_types() {
    for (expression, result) in [
        (r#"concat("asset", 0)"#, "string"),
        ("ascii_upper(1)", "string"),
        ("ascii_alnum(false)", "string"),
        ("byte_len(true)", "int"),
        (r#"truncate_bytes("text", 1.5)"#, "string"),
        ("int_text(1.5)", "string"),
    ] {
        let source = format!("fn invalid() -> {result} {{ {expression} }}");
        let err = compile(&source).err().expect(expression);
        assert_eq!(err.code, "E0201", "{expression}: {err:?}");
    }
}

#[test]
fn concat_checks_arity_and_respects_source_functions() {
    let err = compile(r#"fn f() -> string { concat("x") }"#)
        .err()
        .unwrap();
    assert_eq!(err.code, "E0205");

    let module =
        compile("fn concat(x: int) -> int { x + 1 } pub fn f() -> int { concat(41) }").unwrap();
    assert_eq!(module.run("f", &[]).unwrap(), Value::Int(42));
}
