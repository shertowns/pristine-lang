mod support;

use pristine::spatial::{Kind, SpatialValue};
use pristine::{compile, EmitTarget, Value};
use support::luau_analyze;

#[test]
fn authored_type_and_field_names_keep_their_meaning() {
    let m = compile(
        "record Font { Quad: int } record Settings { EasingStyle: Font }
        fn read(Enum: Settings) -> int { Enum.EasingStyle.Quad }
        pub fn run() -> int { read(Settings { EasingStyle: Font { Quad: 17 } }) }",
    )
    .unwrap();
    assert_eq!(m.run("run", &[]).unwrap(), Value::Int(17));
}

#[test]
fn declared_types_and_imports_take_precedence_over_handle_fallbacks() {
    let source = r#"
record Player { score: int }
pub type Frame = Player
fn copy<Folder>(item: Folder) -> Folder { item }
pub fn make(n:int) -> Frame { copy(Player { score: n }) }
pub fn score(f:Frame) -> int { f.score }
"#;
    let module = compile(&format!(
        "{source} pub fn run() -> int {{ make(42).score }}"
    ))
    .unwrap();
    assert_eq!(module.run("run", &[]).unwrap(), Value::Int(42));
    let root = support::temp_project(
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nmodel={path='model'}\n",
        "use model::{make, score, Frame}; fn read(f:Frame) -> int { score(f) } test \"imported\" { assert read(make(42)) == 42 }",
    );
    support::write_package(
        &root.path().join("model"),
        "[crate]\nname='model'\nversion='1.0.0'\n",
        source,
    );
    for flags in [vec![], vec!["--release"]] {
        support::assert_ok(support::cli("test", root.path(), &flags));
    }
}

#[test]
fn forward_alias_reports_the_declaration_order_instead_of_binding_a_roblox_handle() {
    for (name, body) in [("Frame", "Data"), ("Font", "int"), ("Item", "Data")] {
        let src = format!(
            "record Data {{ value:int }} fn show(x:{name}) -> int {{ 0 }} type {name} = {body}"
        );
        let issue = compile(&src).err().unwrap();
        assert_eq!(issue.code, "E0204");
        assert_eq!(&src[issue.span.start..issue.span.end], name);
        assert!(issue.message.contains("declared before use"), "{issue:?}");
    }
    let src = "fn read(x:Frame) -> int { x.value } record Frame { value:int }
        fn same<Folder>(item:Folder) -> Folder { item }
        type Folder = int
        pub fn run() -> Folder { read(same(Frame { value:42 })) }";
    assert_eq!(
        compile(src).unwrap().run("run", &[]).unwrap(),
        Value::Int(42)
    );
    // A contextual keyword at the end of one statement can precede
    // assignment to a local with the same spelling as a Roblox class.
    compile(
        "fn id(x:Frame) -> Frame { x } fn run(type:int) { var Frame = 0 let y = type Frame = y }",
    )
    .unwrap();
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
fn compiled_enum_items_match_lune() {
    let source = r#"
        pub fn key() -> KeyCode { Enum.KeyCode.W }
        pub fn accept(k: KeyCode) -> KeyCode { k }
        pub fn depth() -> HighlightDepthMode { Enum.HighlightDepthMode.Occluded }
        pub fn acceptAlignment(x: TextXAlignment) -> TextXAlignment { x }
        pub fn alignment() -> TextXAlignment { Enum.TextXAlignment.Right }
        test "enum items in lune" {
            assert Enum.EasingStyle.Quad == Enum.EasingStyle.Quad
            assert Enum.EasingStyle.Quad != Enum.EasingStyle.Linear
            assert Enum.EasingDirection.Out == Enum.EasingDirection.Out
            assert key() == Enum.KeyCode.W
            assert accept(Enum.KeyCode.W) == Enum.KeyCode.W
            assert Enum.FontWeight.Bold == Enum.FontWeight.Bold
            assert Enum.FontStyle.Normal != Enum.FontStyle.Italic
            assert Enum.Material.Metal == Enum.Material.Metal
            assert depth() == Enum.HighlightDepthMode.Occluded
            assert acceptAlignment(alignment()) == Enum.TextXAlignment.Right
            assert Enum.ApplyStrokeMode.Border == Enum.ApplyStrokeMode.Border
            assert Enum.BorderStrokePosition.Inner == Enum.BorderStrokePosition.Inner
        }
    "#;
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("enum-module", &code);
    let tests = module.emit(EmitTarget::Tests, None).unwrap();
    support::run_lune(&tests);
}
