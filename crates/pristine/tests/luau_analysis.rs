mod support;

use pristine::{compile, EmitTarget};
use support::luau_analyze;

#[test]
fn strict_luau_scalar_numeric_and_nominal() {
    for (name, source) in [
        ("maps", include_str!("fixtures/maps.pr")),
        ("strings", include_str!("fixtures/strings.pr")),
        ("options", include_str!("fixtures/options.pr")),
        ("debit", include_str!("fixtures/debit.pr")),
        ("numeric", include_str!("fixtures/numeric.pr")),
        ("fighter", include_str!("fixtures/fighter.pr")),
    ] {
        let module = compile(source).unwrap();
        luau_analyze::check(name, &module.emit(EmitTarget::Module, None).unwrap());
        luau_analyze::check(
            &format!("{name}-tests"),
            &module.emit(EmitTarget::Tests, None).unwrap(),
        );
    }
}

#[test]
fn strict_luau_rejects_mistyped_return() {
    let module = compile("pub fn sample()->int { 42 }").unwrap();
    let emitted = module.emit(EmitTarget::Module, None).unwrap();
    let invalid = emitted.replace("return 42", "return false");
    assert_ne!(emitted, invalid);
    let (ok, diagnostics) = luau_analyze::analyze("mistyped", &invalid);
    assert!(!ok && diagnostics.contains("TypeError:"), "{diagnostics}");
}

#[test]
fn unused_bindings_keep_initializers_and_writebacks_in_both_profiles() {
    let source = r#"
fn bump(x:inout int) -> int { x = x + 1; x }
pub fn use_inputs(flag:bool) -> int {
    var count = 0
    let spare = bump(inout count)
    let receipt = if flag { bump(inout count) } else { 4 }
    let marker = "v_spare v_receipt = 0"
    assert marker == "v_spare v_receipt = 0"
    let add = count
    let read:fn(int)->int = |arg| arg+add
    let total = read(3)
    if total == 0 { assert false; return 0 }
    total
}
test "writebacks survive unused results" {
    assert use_inputs(true) == 5 && use_inputs(false) == 4
}
"#;
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for opts in [
        pristine::EmitOptions::dev(None),
        pristine::EmitOptions::release(),
    ] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        let (mapped, _) = module
            .emit_with_sourcemap_options(EmitTarget::Module, opts)
            .unwrap();
        assert_eq!(code, mapped);
        assert!(code.contains("v_spare v_receipt = 0"));
        luau_analyze::check_clean("unread_results", &code);
        let tests = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        support::run_lune(&tests);
    }
}

#[test]
fn linked_analysis_rejects_lints_without_injecting_lines_or_locals() {
    let source = "--!strict\nlocal ignored = game:GetService('Players')\nreturn true\n";
    let (_, warnings) = luau_analyze::analyze_roblox("lint_probe", source);
    assert!(
        warnings.contains("lint_probe.luau(2,7): LocalUnused"),
        "{warnings}"
    );
    assert_eq!(warnings.lines().count(), 1, "{warnings}");
    assert!(std::panic::catch_unwind(|| luau_analyze::check_roblox("lint_probe", source)).is_err());
}
