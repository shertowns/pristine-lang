#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use pristine::{project::compile_input, spatial, ModelInstance, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/spatial/steering.pr");
fn project(realm: &str, source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/lib.pr"), source).unwrap();
    fs::write(dir.path().join("pristine.toml"),format!("[crate]\nname='steering'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n")).unwrap();
    dir
}
#[test]
fn reference_query_streaming_frames_and_transforms() {
    let dir = project("client", SOURCE);
    let module = compile_input(dir.path()).ok().unwrap();
    assert_eq!(module.run("maths", &[]).unwrap(), Value::Number(4.));
    assert_eq!(module.run("coords", &[]).unwrap(), Value::Bool(true));
    for rotation in [
        [[2., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        [[1., 0., 0.], [0., 1., 0.], [0., 0., -1.]],
        [[1., 0., 0.], [1., 0., 0.], [0., 0., 1.]],
    ] {
        let p = spatial::Pose {
            position: [0.; 3],
            rotation,
        };
        let failure = module
            .run("originX", &[Value::Spatial(spatial::SpatialValue::Pose(p.into()))])
            .unwrap_err();
        assert_eq!(failure.code, "E0301");
    }
    let hull = ModelInstance::new("Model", "boat", vec![], false, true);
    let arg = Value::Engine(hull.clone());
    let hangar = ModelInstance::new("Folder", "hangar", vec![hull.clone()], false, true);
    let root = Value::Engine(ModelInstance::new(
        "Folder",
        "session",
        vec![hangar.clone()],
        false,
        true,
    ));
    let Value::Engine(session) = &root else {
        unreachable!()
    };
    let reference = ModelInstance::new("ObjectValue", "Vehicle", vec![], false, true);
    let workspace = ModelInstance::new("Workspace", "Workspace", vec![], false, true);
    let vehicle = ModelInstance::new("Model", "current", vec![], false, true);
    let target = || {
        module
            .run("referenced", std::slice::from_ref(&root))
            .unwrap()
            .to_string()
    };
    let width = || module.run("width", std::slice::from_ref(&root)).unwrap();
    assert_eq!(target(), "None");
    reference.set_parent(Some(session));
    reference.set_object_value(Some(&vehicle));
    assert_eq!(target(), "None");
    vehicle.set_parent(Some(&workspace));
    assert_eq!(target(), "Some(<Instance>)");
    reference.set_object_value(Some(&hangar));
    assert_eq!(target(), "None");
    let copied_parent=ModelInstance::new("Folder","copies",vec![],false,true);
    copied_parent.set_parent(Some(&workspace));
    let copied_target=ModelInstance::new("Model","hull",vec![],false,true);
    copied_target.set_parent(Some(session));
    reference.set_object_value(Some(&copied_target));
    assert_eq!(module.run("clonedRef",&[root.clone(),Value::Engine(copied_parent)]).unwrap(),Value::Bool(true));
    assert_eq!(width(), Value::Number(0.));
    session.set_hull_size(Some([6., 3., 1.]));
    assert_eq!(width(), Value::Number(6.));
    for size in [[1., 513., 1.], [1., 0., 1.], [f64::NAN, 1., 1.]] {
        session.set_hull_size(Some(size));
        assert_eq!(width(), Value::Number(0.));
    }
    assert!(module.run("tooFar", std::slice::from_ref(&arg)).is_err());
    for (size, dist) in [(0., 1.), (512.0000001, 1.), (1., 1024.000001), (1e-100, 1.)] {
        assert!(module
            .run(
                "query",
                &[arg.clone(), Value::Number(size), Value::Number(dist)]
            )
            .is_err());
    }
    let lookup = || {
        module
            .run("vehicle", std::slice::from_ref(&root))
            .unwrap()
            .to_string()
    };
    assert_eq!(lookup(), "Some(<Instance>)");
    let other = ModelInstance::new("Model", "boat", vec![], false, true);
    other.set_parent(Some(&hangar));
    assert_eq!(lookup(), "None");
    hull.set_parent(None);
    assert_eq!(lookup(), "Some(<Instance>)");
    other.set_parent(None);
    assert_eq!(lookup(), "None");
    assert_eq!(
        module.run("drive", std::slice::from_ref(&arg)).unwrap(),
        Value::Number(0.)
    );
    let expected = hull.clone();
    module.set_model_blockcast(move |pose, size, dir, exclude| {
        assert_eq!(pose.position, [1., 0., 0.]);
        assert_eq!(size, [2.; 3]);
        assert_eq!(dir, [1., 0., 0.]);
        assert_eq!(*exclude, expected);
        Ok(Some(spatial::Hit {
            distance: 0.75,
            position: [1.75, 0., 0.],
            normal: [-1., 0., 0.],
        }))
    });
    assert_eq!(
        module.run("drive", std::slice::from_ref(&arg)).unwrap(),
        Value::Number(0.75)
    );
    assert_eq!(
        module.run("baseX", std::slice::from_ref(&arg)).unwrap(),
        Value::Number(1.)
    );
    for render in [true, false, true] {
        module.queue_model_frame(render, 0.125).unwrap();
    }
    assert_eq!(module.run("frames", &[arg]).unwrap(), Value::Number(132.));
}

#[test]
fn compiler_rejects_wrong_authority_realm_and_yielding_frames() {
    for (realm, source, why) in [
        (
            "client",
            "fn f(m: Model) -> CFrame {Engine.pivot(m)}",
            "reads",
        ),
        (
            "shared",
            "fn f(a: AppScope) uses writes { Engine.renderStep(a,200, |dt| {}) }",
            "client crate",
        ),
        (
            "server",
            "fn f(a: AppScope) uses writes { Engine.renderStep(a,200, |dt| {}) }",
            "client crate",
        ),
        (
            "client",
            "fn f(a: AppScope) uses yields,writes { Engine.heartbeat(a, |dt| {sleep(dt)}) }",
            "yields",
        ),
        (
            "client",
            "fn f(a: Player) -> Option<Model> uses reads { Engine.findModel(a,[\"boat\"]) }",
            "Folder or Model",
        ),
    ] {
        let dir = project(realm, source);
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("check")
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(why),
            "{source}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn linked_client_calls_roblox_spatial_and_frame_apis() {
    let dir = project("client", SOURCE);
    let root = dir.path();
    fs::write(root.join("scene.project.json"),r#"{"name":"Steering","tree":{"$className":"DataModel","ReplicatedFirst":{"Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}},"Steering":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module steering"}}}}}"#).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([
            "build",
            ".",
            "--rojo",
            "scene.project.json",
            "-o",
            "output.rbxlx",
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let xml = fs::read_to_string(root.join("output.rbxlx")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for n in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        luau_analyze::check(
            "steering",
            &n.text().unwrap().replacen(
                "--!strict\n",
                "--!strict\nlocal game:any,task:any,require:any,warn:any=nil,nil,nil,nil\n",
                1,
            ),
        );
    }
    fs::write(
        root.join("run.luau"),
        include_str!("fixtures/spatial/host.luau"),
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    for level in ["0", "1", "2"] {
        let out = Command::new(&lune)
            .current_dir(root)
            .args(["run", "run.luau", level])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{level}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn standalone_geometry_signatures_enable_host_conversions() {
    // All geometry comes from signatures. No Engine operations enable the runtime here.
    let source = "fn identity(v: Vector3) -> Vector3 { v }
        pub fn callback() -> fn(Vector3) -> Vector3 { identity }
        pub fn poses(values: Array<CFrame>) -> Array<CFrame> { values }";
    let module = pristine::compile(source).unwrap();
    let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("geometry_bridge", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("api.luau"), code).unwrap();
    fs::write(dir.path().join("run.luau"), include_str!("fixtures/spatial/bridge.luau")).unwrap();
    let output = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path())
        .args(["run", "run.luau"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn native_point_to_local_matches_lune_at_tile_seams() {
    let source = r#"
        pub fn native(p: CFrame, v: Vector3) -> Vector3 { Engine.nativePointToLocal(p, v) }
        pub fn portable(p: CFrame, v: Vector3) -> Vector3 { Engine.pointToLocal(p, v) }
        pub fn vector(x: number, y: number, z: number) -> Vector3 { Engine.vector(x, y, z) }
        pub fn pose(v: Vector3, x: number, y: number, z: number) -> CFrame {
            Engine.pose(v, x, y, z)
        }
        pub fn x(v: Vector3) -> number { Engine.x(v) }
        pub fn y(v: Vector3) -> number { Engine.y(v) }
        pub fn z(v: Vector3) -> number { Engine.z(v) }
        pub fn ring(v: Vector3) -> int {
            let x = Engine.x(v)
            let z = Engine.z(v)
            let ax = if x < 0 { -x } else { x }
            let az = if z < 0 { -z } else { z }
            let d = if ax > az { ax } else { az }
            let r = floor[d / 200.0 + 0.5] ?? 3
            if r > 3 { 3 } else { r }
        }
    "#;
    let module = pristine::compile(source).unwrap();
    let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("native_seam", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("api.luau"), code).unwrap();
    fs::write(
        dir.path().join("run.luau"),
        include_str!("fixtures/spatial/native_seam.luau"),
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let output = Command::new(lune)
        .current_dir(dir.path())
        .args(["run", "run.luau"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn lune_cli_constructs_native_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("geometry.pr");
    fs::write(
        &path,
        "pub fn rounded() -> number {
            let frame = Engine.pose(Engine.vector(0, 0, 0), 0, 0, 0)
            let point = Engine.vector(16777217, 0, 0)
            Engine.x(Engine.nativePointToLocal(frame, point))
        }",
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", lune)
        .arg("run")
        .arg(path)
        .args(["rounded", "--backend", "lune"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"16777216\n");
}

#[test]
fn authored_rgb_checks_channels_and_exports_native_color() {
    let source = "
        pub fn rgb(r: int, g: int, b: int) -> Color3 { Engine.rgb(r, g, b) }
        pub fn identity(color: Color3) -> Color3 { color }
        test \"authored colors\" {
            assert rgb(0, 17, 255) == Engine.rgb(0, 17, 255)
            assert rgb(0, 17, 255) != Engine.rgb(0, 18, 255)
        }";
    let module = pristine::compile(source).unwrap();
    let channels = [0, 17, 255].map(Value::Int);
    assert_eq!(
        module.run("rgb", &channels).unwrap(),
        Value::Spatial(spatial::SpatialValue::Color([0, 17, 255]))
    );
    for bad in [[-1, 0, 255], [0, 256, 255], [0, 0, -1]] {
        assert_eq!(
            module.run("rgb", &bad.map(Value::Int)).unwrap_err().code,
            "R0001"
        );
    }
    assert!(pristine::compile("fn bad() -> Color3 { Engine.rgb(1.5, 0, 0) }").is_err());
    let dir = tempfile::tempdir().unwrap();
    let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
    fs::write(dir.path().join("api.luau"), code).unwrap();
    fs::write(dir.path().join("color.pr"), source).unwrap();
    fs::write(
        dir.path().join("run.luau"),
        r#"
        local rbx = require("@lune/roblox")
        local source = require("@lune/fs").readFile("api.luau")
        local api = require("@lune/luau").load(source, {
            environment = {Color3 = rbx.Color3}, injectGlobals = true
        })()
        local convert = api["$toColor3"]
        for channel = 0, 255 do
            local color = api.rgb(channel, 128, 255-channel)
            assert(convert(api.identity(color)) == rbx.Color3.fromRGB(channel, 128, 255-channel))
            assert(api["$toVector3"](color) == nil)
        end
        local foreign = require("./api").rgb(1, 2, 3)
        for _, bad in {foreign, table.freeze({1, 2, 3}), rbx.Color3.fromRGB(1, 2, 3)} do
            assert(convert(bad) == nil and not pcall(api.identity, bad))
        end
        assert(not pcall(api.rgb, -1, 0, 0) and not pcall(api.rgb, 0, 256, 0))
        assert(not pcall(api.rgb, 0, 0, 1.5))
    "#,
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let output = Command::new(&lune)
        .current_dir(dir.path())
        .args(["run", "run.luau"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for backend in ["reference", "lune"] {
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(dir.path())
            .env("PRISTINE_LUNE", &lune)
            .args(["test", "color.pr", "--backend", backend])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{backend}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
