#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};

#[test]
fn scoped_completion_outcomes() {
    let source = include_str!("fixtures/tasks/typed_completion.pr");
    let module = compile(source).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("typed_completion", &code);
    let done = module.run("snapshot", &[]).unwrap();
    let args = std::slice::from_ref(&done);
    assert_eq!(module.run("pass", args).unwrap(), done);
    assert_eq!(module.run("expect_count", args).unwrap_err().code, "E0301");
    assert_eq!(
        compile(source).unwrap().run("pass", args).unwrap_err().code,
        "E0301"
    );
    assert_eq!(module.run("owned", &[]).unwrap_err().code, "E0222");
}
