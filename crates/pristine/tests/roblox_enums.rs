#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::spatial::{Kind, SpatialValue};
use pristine::{compile, EmitTarget, Value};
use std::fs;
use std::process::Command;

#[test]
fn authored_type_and_field_names_keep_their_meaning() {
    let m = compile("record Font { Quad: int } record Settings { EasingStyle: Font }
        fn read(Enum: Settings) -> int { Enum.EasingStyle.Quad }
        pub fn run() -> int { read(Settings { EasingStyle: Font { Quad: 17 } }) }").unwrap();
    assert_eq!(m.run("run", &[]).unwrap(), Value::Int(17));
}

#[test]
fn enum_literals_use_pinned_values_and_distinct_family_types() {
    for (family, item, code) in [
        (Kind::EasingStyle, "Quad", 3),
        (Kind::EasingStyle, "Sine", 1),
        (Kind::EasingDirection, "Out", 1),
        (Kind::KeyCode, "W", 119),
        (Kind::KeyCode, "Unknown", 0),
        (Kind::FontWeight, "Bold", 700),
        (Kind::FontStyle, "Normal", 0),
        (Kind::FontStyle, "Italic", 1),
    ] {
        let ty = family.name();
        let source =
            format!("fn pick() -> {ty} {{ Enum.{ty}.{item} }} fn accept(x: {ty}) -> {ty} {{ x }}");
        let module = compile(&source).unwrap();
        let expected = Value::Spatial(SpatialValue::Enum(family, code));
        assert_eq!(module.run("pick", &[]).unwrap(), expected);
        assert_eq!(
            module
                .run("accept", std::slice::from_ref(&expected))
                .unwrap(),
            expected
        );
        let invalid = Value::Spatial(SpatialValue::Enum(family, -1));
        assert!(module.run("accept", &[invalid]).is_err());
    }
    for source in [
        "fn pick() -> FontStyle { Enum.EasingDirection.Out }",
        "fn pick() -> KeyCode { Enum.KeyCode.NotAKey }",
        "fn pick() -> FontWeight { Enum.FontStyle.Bold }",
        "fn pick() -> FontStyle { Enum.UnknownFamily.Italic }",
        "fn pick() -> FontStyle { 1 }",
    ] {
        assert!(compile(source).is_err(), "{source}");
    }
}

#[test]
fn compiled_factory_materializes_native_enum_items() {
    let source = r#"
        record Style { easing: EasingStyle, direction: EasingDirection, key: KeyCode, weight: FontWeight, styles: Array<FontStyle> }
        fn defaults() -> Style {
            Style { easing: Enum.EasingStyle.Quad, direction: Enum.EasingDirection.Out,
                    key: Enum.KeyCode.W, weight: Enum.FontWeight.Bold,
                    styles: [Enum.FontStyle.Normal, Enum.FontStyle.Italic] }
        }
        pub fn key() -> KeyCode { Enum.KeyCode.W }
        pub fn accept(k: KeyCode) -> KeyCode { k }
        pub factory build = defaults;
    "#;
    let module = compile(source).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("enum-factory", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("module.luau"), code).unwrap();
    fs::write(dir.path().join("test.luau"), r#"
        local enum = require("@lune/roblox").Enum
        local src = require("@lune/fs").readFile("module.luau")
        local api = require("@lune/luau").load(src, {environment = { Enum = enum }, injectGlobals = true})()
        local result = api.build()
        assert(typeof(result.key) == "EnumItem" and result.key == enum.KeyCode.W)
        assert(result.easing == enum.EasingStyle.Quad and result.direction == enum.EasingDirection.Out)
        assert(result.weight == enum.FontWeight.Bold)
        assert(result.styles[1] == enum.FontStyle.Normal and result.styles[2] == enum.FontStyle.Italic)
        assert(table.isfrozen(api.key()) and api.accept(api.key())[1] == 119)
        assert(not pcall(api.accept, table.freeze({119})))
    "#).unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune")
        });
    let output = Command::new(lune)
        .current_dir(dir.path())
        .args(["run", "test.luau"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
