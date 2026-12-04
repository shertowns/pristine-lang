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
