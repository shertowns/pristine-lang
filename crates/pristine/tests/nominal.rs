use pristine::compile;
const FIGHTER: &str = include_str!("fixtures/fighter.pr");
#[test]
fn fighter_runs() {
    compile(FIGHTER).unwrap().run_tests().unwrap();
}

#[test]
fn verifier_fails_closed_on_aggregates() {
    use pristine::verify::{verify, Contract, Outcome};
    let module = compile("enum E { A } fn probe()->int { match E.A { A => 1 } }").unwrap();
    assert!(matches!(
        verify(&module, "probe", Contract::default()),
        Outcome::Unknown(_)
    ));
}

#[test]
fn aggregate_arguments_require_the_owning_module() {
    let source = "record A { x:int } pub fn create()->A { A { x:3 } } pub fn get(a:A)->int { a.x }";
    let module = compile(source).unwrap();
    let value = module.run("create", &[]).unwrap();
    assert_eq!(
        module.run("get", std::slice::from_ref(&value)).unwrap(),
        pristine::Value::Int(3)
    );
    assert_eq!(
        compile(source)
            .unwrap()
            .run("get", &[value])
            .unwrap_err()
            .code,
        "E0301"
    );
}

#[test]
fn stored_options_and_results() {
    let source = include_str!("fixtures/options.pr");
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    let args = module
        .parse_args("read", &["Some(Some(false))".into()])
        .unwrap();
    assert_eq!(module.run("read", &args).unwrap(), pristine::Value::Int(3));
    assert_eq!(
        module
            .parse_args("read", &["Some(Err(false))".into()])
            .unwrap_err()
            .code,
        "E0301"
    );
    assert!(matches!(
        pristine::verify::verify(&module, "mapped", Default::default()),
        pristine::verify::Outcome::Unknown(_)
    ));
    let nested = module
        .run("nested", &[pristine::Value::Bool(true)])
        .unwrap();
    assert_eq!(nested.to_string(), "Some(None)");
    assert_eq!(
        module.run("read", std::slice::from_ref(&nested)).unwrap(),
        pristine::Value::Int(1)
    );
    assert_eq!(
        compile(source)
            .unwrap()
            .run("read", &[nested])
            .unwrap_err()
            .code,
        "E0301"
    );
    assert_eq!(
        module
            .run("mapped", &[pristine::Value::Bool(false)])
            .unwrap()
            .to_string(),
        "Err(None)"
    );
}
