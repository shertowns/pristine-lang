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
        (Kind::Material, "Air", 1792),
        (Kind::Material, "ForceField", 1584),
        (Kind::Material, "Metal", 1088),
        (Kind::Material, "CorrodedMetal", 1040),
        (Kind::Material, "Aluminum", 1072),
        (Kind::Material, "Foil", 1072),
        (Kind::Material, "Neon", 288),
        (Kind::Material, "Rock", 896),
        (Kind::Material, "Sand", 1296),
        (Kind::Material, "Slate", 800),
        (Kind::Material, "SmoothPlastic", 272),
        (Kind::Material, "Water", 2048),
        (Kind::Material, "Wood", 512),
        (Kind::HighlightDepthMode, "AlwaysOnTop", 0),
        (Kind::HighlightDepthMode, "Occluded", 1),
        (Kind::ApplyStrokeMode, "Contextual", 0),
        (Kind::ApplyStrokeMode, "Border", 1),
        (Kind::BorderStrokePosition, "Outer", 0),
        (Kind::BorderStrokePosition, "Center", 1),
        (Kind::BorderStrokePosition, "Inner", 2),
        (Kind::TextXAlignment, "Left", 0),
        (Kind::TextXAlignment, "Center", 2),
        (Kind::TextXAlignment, "Right", 1),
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
        "fn pick() -> ApplyStrokeMode { Enum.BorderStrokePosition.Center }",
        "fn pick() -> BorderStrokePosition { Enum.ApplyStrokeMode.Border }",
        "fn pick() -> TextXAlignment { Enum.HighlightDepthMode.Occluded }",
        "fn pick() -> HighlightDepthMode { Enum.TextXAlignment.Right }",
        "fn pick() -> Material { Enum.Material.Occluded }",
        "fn pick() -> Material { Enum.Material.Corroded }",
        "fn pick() -> HighlightDepthMode { Enum.HighlightDepthMode.Neon }",
        "fn pick() -> TextXAlignment { Enum.TextXAlignment.Middle }",
    ] {
        assert!(compile(source).is_err(), "{source}");
    }
}

#[test]
fn compiled_factory_materializes_native_enum_items() {
    let source = r#"
        record Style { easing: EasingStyle, direction: EasingDirection, key: KeyCode, weight: FontWeight, styles: Array<FontStyle>,
                       material: Material, metals: Array<Material>, depth: HighlightDepthMode, alignment: TextXAlignment,
                       stroke: ApplyStrokeMode, position: BorderStrokePosition }
        fn defaults() -> Style {
            Style { easing: Enum.EasingStyle.Quad, direction: Enum.EasingDirection.Out,
                    key: Enum.KeyCode.W, weight: Enum.FontWeight.Bold,
                    styles: [Enum.FontStyle.Normal, Enum.FontStyle.Italic], material: Enum.Material.Metal,
                    metals: [Enum.Material.CorrodedMetal, Enum.Material.Aluminum],
                    depth: Enum.HighlightDepthMode.Occluded, alignment: Enum.TextXAlignment.Right,
                    stroke: Enum.ApplyStrokeMode.Border, position: Enum.BorderStrokePosition.Inner }
        }
        pub fn key() -> KeyCode { Enum.KeyCode.W }
        pub fn accept(k: KeyCode) -> KeyCode { k }
        pub fn depth() -> HighlightDepthMode { Enum.HighlightDepthMode.Occluded }
        pub fn acceptAlignment(x: TextXAlignment) -> TextXAlignment { x }
        pub fn alignment() -> TextXAlignment { Enum.TextXAlignment.Right }
        pub factory build = defaults;
    "#;
    let module = compile(source).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("enum-factory", &code);
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("style.pr");
    fs::write(&source_path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("host-abi")
        .arg(&source_path)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let abi: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let exports = &abi["exports"];
    let result_ref = exports["build"]["result"]["ref"].as_str().unwrap();
    let fields = abi["definitions"][result_ref]["fields"].as_array().unwrap();
    for (field, family) in [
        ("material", "Material"),
        ("stroke", "ApplyStrokeMode"),
        ("position", "BorderStrokePosition"),
        ("depth", "HighlightDepthMode"),
        ("alignment", "TextXAlignment"),
    ] {
        let field = fields.iter().find(|f| f["name"] == field).unwrap();
        assert_eq!(field["type"]["name"], family);
        assert_eq!(field["type"]["representation"], "native");
        assert_eq!(field["type"]["typeof"], "EnumItem");
    }
    let input = &exports["acceptAlignment"]["parameters"][0]["type"];
    assert_eq!(input["name"], "TextXAlignment");
    assert_eq!(input["representation"], "opaque");
    assert_eq!(input["brand"], "module-instance");
    assert_eq!(&exports["alignment"]["result"], input);

    fs::write(dir.path().join("module.luau"), code).unwrap();
    fs::write(dir.path().join("test.luau"), r#"
        local roblox = require("@lune/roblox")
        local enum = roblox.Enum
        local src = require("@lune/fs").readFile("module.luau")
        local api = require("@lune/luau").load(src, {environment = { Enum = enum }, injectGlobals = true})()
        local result = api.build()
        assert(typeof(result.key) == "EnumItem" and result.key == enum.KeyCode.W)
        assert(result.easing == enum.EasingStyle.Quad and result.direction == enum.EasingDirection.Out)
        assert(result.weight == enum.FontWeight.Bold)
        assert(result.styles[1] == enum.FontStyle.Normal and result.styles[2] == enum.FontStyle.Italic)
        for _, case in {
            {"UIStroke", "ApplyStrokeMode", result.stroke, enum.ApplyStrokeMode.Border},
            {"UIStroke", "BorderStrokePosition", result.position, enum.BorderStrokePosition.Inner},
            {"Part", "Material", result.material, enum.Material.Metal},
            {"Highlight", "DepthMode", result.depth, enum.HighlightDepthMode.Occluded},
            {"TextLabel", "TextXAlignment", result.alignment, enum.TextXAlignment.Right},
        } do
            local instance = roblox.Instance.new(case[1])
            assert(typeof(case[3]) == "EnumItem" and case[3] == case[4])
            instance[case[2]] = case[3]
            assert(instance[case[2]] == case[4])
        end
        assert(result.metals[1] == enum.Material.CorrodedMetal and result.metals[2] == enum.Material.Foil)
        assert(table.isfrozen(api.alignment()) and api.acceptAlignment(api.alignment())[1] == 1)
        assert(not pcall(api.acceptAlignment, api.depth()))
        assert(not pcall(api.acceptAlignment, result.alignment))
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
