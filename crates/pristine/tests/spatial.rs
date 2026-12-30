mod support;

use pristine::{project::compile_input, spatial, ModelInstance, Value};
use std::fs;
use support::luau_analyze;

const SOURCE: &str = include_str!("fixtures/spatial/steering.pr");
fn project(realm: &str, source: &str) -> tempfile::TempDir {
    support::temp_project(
        &format!("[crate]\nname='steering'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n"),
        source,
    )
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
            .run(
                "originX",
                &[Value::Spatial(spatial::SpatialValue::Pose(p.into()))],
            )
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
    hull.set_parent(None);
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
            instance: None,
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
            "fn f(a: Player) -> Option<Instance> uses reads { Engine.findChild(a, \"boat\") }",
            "Instance",
        ),
    ] {
        let dir = project(realm, source);
        let out = support::cli("check", dir.path(), &[]);
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(why),
            "{source}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

const NATIVE_CASTS: &str = r#"
pub fn nativeRay(m: Roblox.Model) -> bool uses reads,io(roblox) in frame {
    let v = Engine.vector(1,0,0)
    Engine.raycast(v,v,m) == None
}
pub fn nativeBlock(m: Roblox.Model) -> bool uses reads,io(roblox) in no_yield {
    let v = Engine.vector(1,1,1)
    Engine.blockcast(Engine.pose(v,0,0,0),v,v,m) == None
}
pub fn destroyedRay(m: Roblox.Model) uses reads,writes,io(roblox) {
    m.Destroy()
    let v = Engine.vector(1,0,0)
    let _ = Engine.raycast(v,v,m)
}
"#;

#[test]
fn native_cast_exclusions_require_specific_types_and_capabilities() {
    let missing = project("client", NATIVE_CASTS);
    let out = support::cli("check", missing.path(), &[]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("capability 'roblox'"),
        "{err}"
    );
    for (class, effects, why) in [
        ("Roblox.Model", "reads", "io(roblox)"),
        ("Roblox.Model", "io(roblox)", "reads"),
        (
            "Roblox.Instance",
            "reads,io(roblox)",
            "Model or Roblox.Model",
        ),
        (
            "Roblox.Variant",
            "reads,io(roblox)",
            "Model or Roblox.Model",
        ),
        (
            "Roblox.Workspace",
            "reads,io(roblox)",
            "Model or Roblox.Model",
        ),
    ] {
        for call in [
            "Engine.raycast(v,v,m)",
            "Engine.blockcast(Engine.pose(v,0,0,0),v,v,m)",
        ] {
            let source =
                format!("fn probe(m: {class}, v: Vector3) uses {effects} {{ let _ = {call} }}");
            let diag = pristine::compile(&source).err().expect(&source);
            assert!(diag.message.contains(why), "{source}: {diag:?}");
        }
    }
    assert!(pristine::compile(
        "fn bad(m: Roblox.Model) uses reads,io(roblox) { let _ = Engine.pivot(m) }"
    )
    .is_err());
}

#[test]
fn linked_client_calls_roblox_spatial_and_frame_apis() {
    let dir = support::temp_project(
        "[crate]\nname='steering'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes','yields','roblox']\n",
        &format!("{SOURCE}\n{NATIVE_CASTS}"),
    );
    let root = dir.path();
    fs::write(root.join("scene.project.json"),r#"{"name":"Steering","tree":{"$className":"DataModel","ReplicatedFirst":{"Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}},"Steering":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module steering"}}}}}"#).unwrap();
    fs::write(
        root.join("run.luau"),
        include_str!("fixtures/spatial/host.luau"),
    )
    .unwrap();
    for flags in [&[][..], &["--release"]] {
        let mut args = vec![
            "build",
            ".",
            "--rojo",
            "scene.project.json",
            "-o",
            "output.rbxlx",
        ];
        args.extend_from_slice(flags);
        support::assert_ok(support::cli_in(root, &args));
        assert_eq!(
            luau_analyze::check_rbxlx("steering", &root.join("output.rbxlx")),
            2
        );
        for level in ["0", "1", "2"] {
            support::run_lune_in(root, "run.luau", &[level]);
        }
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
    fs::write(
        dir.path().join("run.luau"),
        include_str!("fixtures/spatial/bridge.luau"),
    )
    .unwrap();
    support::run_lune_in(dir.path(), "run.luau", &[]);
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
    support::run_lune_in(dir.path(), "run.luau", &[]);
    for backend in ["reference", "lune"] {
        support::assert_ok(support::cli_in(
            dir.path(),
            &["test", "color.pr", "--backend", backend],
        ));
    }
}

#[test]
fn simulated_workspace_queries_miss_but_still_validate_arguments() {
    let queries = project(
        "client",
        r#"
test "no colliders" {
    provide { Clock.fixed(1) } {
        let origin = Engine.vector(0,5,0)
        let down = Engine.vector(0,-10,0)
        let pose = Engine.pose(origin,0,0,0)
        let size = Engine.vector(2,2,2)
        match Engine.create("Model", Engine.workspace()) {
            Some(instance) => match Engine.asModel(instance) {
                Some(model) => {
                    assert Engine.raycast(origin,down,model) == None
                    assert Engine.blockcast(pose,size,down,model) == None
                    Engine.destroy(instance)
                    let zero = Engine.vector(0,0,0)
                    assert Engine.raycast(origin,zero,model) == None
                    assert Engine.blockcast(pose,size,zero,model) == None
                },
                None => { assert false },
            },
            None => { assert false },
        }
        assert Engine.partsInBox(pose,size).len() == 0
        assert Engine.partsInRadius(origin,2.0).len() == 0
    }
}
test "implicit world" {
    assert Engine.raycastAll(Engine.vector(0,5,0),Engine.vector(0,-10,0)) == None
}
"#,
    );
    let invalid = project(
        "client",
        r#"
test "ray too long" {
    assert Engine.raycastAll(Engine.vector(0,0,0),Engine.vector(0,0,15001)) == None
}
test "empty radius" {
    assert Engine.partsInRadius(Engine.vector(0,0,0),0.0).len() == 0
}
test "box position exceeds native precision" {
    let pose = Engine.pose(Engine.vector(1e300,0,0),0,0,0)
    assert Engine.partsInBox(pose,Engine.vector(1,1,1)).len() == 0
}
fn stale_cast(block: bool) uses reads,writes {
    match Engine.create("Model", Engine.workspace()) {
        Some(instance) => match Engine.asModel(instance) {
            Some(model) => {
                Engine.destroy(instance)
                let v = Engine.vector(1,1,1)
                if block {
                    assert Engine.blockcast(Engine.pose(v,0,0,0),v,v,model) == None
                } else {
                    assert Engine.raycast(v,v,model) == None
                }
            },
            None => { assert false },
        },
        None => { assert false },
    }
}
test "stale ray exclusion" { stale_cast(false) }
test "stale block exclusion" { stale_cast(true) }
"#,
    );
    for flags in [
        &[][..],
        &["--backend", "lune", "--optimize", "0"],
        &["--release"],
    ] {
        let passed = support::assert_ok(support::cli("test", queries.path(), flags));
        assert!(passed.contains("2 tests passed"));
        let out = support::cli("test", invalid.path(), flags);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{err}");
        assert!(
            err.contains("invalid raycast") && err.contains("invalid overlap radius"),
            "{err}"
        );
        assert_eq!(err.matches("invalid Model handle").count(), 2, "{err}");
        assert!(err.contains("nonfinite spatial component"), "{err}");
    }
}

#[test]
fn vector_pose_math_and_raycast_queries() {
    let source = r#"
pub fn probe_ray(origin: Vector3, dir: Vector3) -> Option<SpatialHit> uses reads in frame {
    Engine.raycastAll(origin, dir)
}

pub fn probe_overlap(center: CFrame, size: Vector3, r: number) -> int uses reads in frame {
    let a = Engine.partsInBox(center, size)
    let b = Engine.partsInRadius(Engine.position(center), r)
    a.len() + b.len()
}

test "vector3 and cframe math" {
    let a = Engine.vector(1.0, 2.0, 3.0)
    let b = Engine.vector(4.0, 5.0, 6.0)
    let sum = Engine.add(a, b)
    assert Engine.x(sum) == 5.0 && Engine.y(sum) == 7.0 && Engine.z(sum) == 9.0

    let scaled = Engine.scale(a, 2.0)
    assert Engine.x(scaled) == 2.0 && Engine.y(scaled) == 4.0 && Engine.z(scaled) == 6.0

    assert Engine.dot(a, b) == 32.0
    let c = Engine.cross(Engine.vector(1.0, 0.0, 0.0), Engine.vector(0.0, 1.0, 0.0))
    assert Engine.x(c) == 0.0 && Engine.y(c) == 0.0 && Engine.z(c) == 1.0

    assert abs(Engine.magnitude(Engine.vector(3.0, 4.0, 0.0)) - 5.0) < 1e-12
    assert abs(Engine.distance(Engine.vector(1.0, 0.0, 0.0), Engine.vector(4.0, 4.0, 0.0)) - 5.0) < 1e-12

    assert match Engine.unit(Engine.vector(0.0, 0.0, 0.0)) {
        Some(_) => false,
        None => true,
    }
    assert match Engine.unit(Engine.vector(0.0, 3.0, 4.0)) {
        Some(u) => abs(Engine.y(u) - 0.6) < 1e-12 && abs(Engine.z(u) - 0.8) < 1e-12,
        None => false,
    }

    let lv = Engine.lerpVector(Engine.vector(0.0, 0.0, 0.0), Engine.vector(10.0, 20.0, 30.0), 0.25)
    assert abs(Engine.x(lv) - 2.5) < 1e-12 && abs(Engine.y(lv) - 5.0) < 1e-12 && abs(Engine.z(lv) - 7.5) < 1e-12

    let same_pos = Engine.lookAt(Engine.vector(1.0, 2.0, 3.0), Engine.vector(1.0, 2.0, 3.0))
    assert match same_pos { Some(_) => false, None => true }

    let facing = Engine.lookAt(Engine.vector(0.0, 0.0, 0.0), Engine.vector(10.0, 0.0, 0.0))
    assert match facing {
        Some(cf) => {
            let look = Engine.lookVector(cf)
            let up = Engine.upVector(cf)
            let right = Engine.rightVector(cf)
            abs(Engine.x(look) - 1.0) < 1e-9
                && abs(Engine.y(up) - 1.0) < 1e-9
                && abs(Engine.z(right) - 1.0) < 1e-9
        },
        None => false,
    }

    let p0 = Engine.pose(Engine.vector(0.0, 0.0, 0.0), 0.0, 0.0, 0.0)
    let p1 = Engine.pose(Engine.vector(10.0, 0.0, 0.0), 0.0, pi() / 2.0, 0.0)
    let mid = Engine.lerpPose(p0, p1, 0.5)
    let mid_pos = Engine.position(mid)
    let mid_look = Engine.lookVector(mid)
    assert abs(Engine.x(mid_pos) - 5.0) < 1e-9
    assert abs(Engine.x(mid_look) - (-0.7071067811865475)) < 1e-6
    assert abs(Engine.z(mid_look) - (-0.7071067811865475)) < 1e-6
}
"#;

    let module = pristine::compile(source).expect("compile vector_pose_math");
    module.run_tests().expect("reference spatial math");

    let luau_module = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("spatial-math-module", &luau_module);

    let luau_tests = module.emit(pristine::EmitTarget::Tests, None).unwrap();
    luau_analyze::check("spatial-math-tests", &luau_tests);

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("math.pr"), source).unwrap();
    for backend in ["reference", "lune"] {
        support::assert_ok(support::cli_in(
            dir.path(),
            &["test", "math.pr", "--backend", backend],
        ));
    }
}
