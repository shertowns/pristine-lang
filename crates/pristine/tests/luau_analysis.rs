#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};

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
