#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, spatial::SpatialValue, EmitTarget, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = r#"
    pub fn anchor(x: number, y: number) -> Vector2 { Engine.vector2(x, y) }
    pub fn radius(s: number, o: int) -> UDim { Engine.udim(s, o) }
    pub fn size(s: number, o: int, t: number, p: int) -> UDim2 { Engine.udim2(s, o, t, p) }
"#;

#[test]
fn layout_constructors_preserve_offsets_and_reject_invalid_components() {
    use Value::{Int, Number, Spatial};
    let module = compile(SOURCE).unwrap();
    assert_eq!(
        module.run("anchor", &[Number(0.17), Number(0.11)]).unwrap(),
        Spatial(SpatialValue::Vector2([0.17, 0.11]))
    );
    assert_eq!(
        module.run("radius", &[Number(0.5), Int(16777217)]).unwrap(),
        Spatial(SpatialValue::UDim(0.5, 16777217))
    );
    let size = |xs, xo, ys, yo| module.run("size", &[Number(xs), Int(xo), Number(ys), Int(yo)]);
    assert_eq!(
        size(1., -2147483648, 0., 2147483647).unwrap(),
        Spatial(SpatialValue::UDim2([(1., i32::MIN), (0., i32::MAX)]))
    );
    for args in [
        (1., -2147483649, 0., 0),
        (1., 0, 0., 2147483648),
        (1., 0, 1e100, 0),
    ] {
        assert_eq!(
            size(args.0, args.1, args.2, args.3).unwrap_err().code,
            "R0001"
        );
    }
    for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(module.run("anchor", &[Number(x), Number(0.)]).is_err());
    }
    assert!(compile("fn f(n: number) -> UDim { Engine.udim(0, n) }").is_err());
    assert!(compile("fn f() -> Vector2 { Engine.udim(0, 0) }").is_err());
}

#[test]
fn native_layout_factories_match_lune() {
    let source = format!(
        "{SOURCE}
        record Layout {{ anchor: Vector2, radius: UDim, size: UDim2 }}
        fn defaults() -> Layout {{
            Layout {{ anchor: anchor(0.17, 0.11), radius: radius(0.5, 16777217),
                      size: size(1, -2147483648, 0, 2147483647) }}
        }}
        pub factory newLayout = defaults;
    "
    );
    let module = compile(&source).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("layout_values", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("api.luau"), code).unwrap();
    fs::write(dir.path().join("test.luau"), r#"
        local rbx = require("@lune/roblox")
        local load = require("@lune/luau").load
        local code = require("@lune/fs").readFile("api.luau")
        local api = load(code, {
            environment = {Vector2 = rbx.Vector2, UDim = rbx.UDim, UDim2 = rbx.UDim2},
            injectGlobals = true,
        })()
        local layout = api.newLayout()
        assert(typeof(layout.anchor) == "Vector2" and layout.anchor == rbx.Vector2.new(.17, .11))
        assert(typeof(layout.radius) == "UDim" and layout.radius.Scale == .5 and layout.radius.Offset == 16777217)
        assert(typeof(layout.size) == "UDim2" and layout.size.X.Scale == 1 and layout.size.Y.Scale == 0)
        assert(layout.size.X.Offset == -2147483648 and layout.size.Y.Offset == 2147483647)
        assert(not pcall(api.radius, 0, .5))
        assert(not pcall(api.size, 1, -2147483649, 0, 0))
        assert(not pcall(api.size, 1, 0, 0, 2147483648))
        assert(not pcall(api.anchor, 0, 1e100))
        assert(not pcall(api.anchor, 0/0, 0))
        assert(not pcall(api.radius, math.huge, 0))
    "#).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path())
        .args(["run", "test.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
