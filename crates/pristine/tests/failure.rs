#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn reference_and_lune_agree_on_failure_and_panic() {
    let m = compile(include_str!("fixtures/failure.pr")).unwrap();
    m.run_tests().unwrap();
    for (name, code) in [("assertion", "R0002"), ("overflow", "R0001")] {
        assert_eq!(m.run(name, &[]).unwrap_err().code, code);
    }
    let tests = m.emit(EmitTarget::Tests, None).unwrap();
    let exports = m.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("failure-exports", &exports);
    luau_analyze::check("failure-tests", &tests);
    let src = format!(
        r#"
local luau=require('@lune/luau')
for level=0,2 do
    local config={{optimizationLevel=level}}
    luau.load(luau.compile([==[{tests}]==], config))()
    local m=luau.load(luau.compile([==[{exports}]==], config))()
    assert(m.maybe_quotient(0) == nil and m.maybe_quotient(1) == 1)
    assert(1 / m.ratio(-0.0) == math.huge)
    for name, code in {{assertion='R0002', overflow='R0001'}} do
        local ok, err=pcall(m[name])
        assert(not ok and string.find(tostring(err),code,1,true), tostring(err))
    end
end
"#
    );
    let mut child =
        Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
            .args(["run", "-"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(src.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn effects_and_fresh_places_are_checked_at_each_boundary() {
    for (source, code) in [
        (
            "fn f()->bool { if mod[0,2] == 0 { true } else { false } }",
            "E0209",
        ),
        ("fn f()->int uses fails { 1 } fn g()->int { f() }", "E0209"),
        ("fn f()->int { 1 } fn g()->int { f[] ?? 0 }", "E0209"),
        ("fn f()->int { let x=0; x=1; x }", "E0211"),
        (
            "fn f()->int uses fails { var x=0; ({ x=1; mod[1,2] } ?? 42) }",
            "E0210",
        ),
        (
            "fn f()->number { var x=1; if x != 0 { x=0; 1/x } else { 0 } }",
            "E0207",
        ),
    ] {
        assert_eq!(compile(source).err().unwrap().code, code, "{source}");
    }
}

#[test]
fn scalar_verifier_reports_unknown_for_failure_and_proves_local_mutation() {
    use pristine::verify::{verify, Contract, Outcome};
    let m = compile(
        "fn a()->int uses fails {1} fn b()->int { var x=1; x=2; x } fn c()->int { 1 ?? 2 }",
    )
    .unwrap();
    for name in ["a", "c"] {
        assert!(matches!(
            verify(&m, name, Contract::default()),
            Outcome::Unknown(_)
        ));
    }
    assert_eq!(verify(&m, "b", Contract::default()), Outcome::Proved);
}
