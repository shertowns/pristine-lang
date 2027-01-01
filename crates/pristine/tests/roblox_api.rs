mod support;

use pristine::bindings::api::{embedded, Access, Kind};
use pristine::bindings::{luau, native::NativeType, properties};
use pristine::project::{compile_input, InputError};
use pristine::{compile, EmitOptions, EmitTarget};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use support::luau_analyze;

const SOURCE: &str = include_str!("fixtures/bindings/native.pr");

#[test]
fn catalog_covers_all_declarations_and_preserves_audited_access() {
    let api = embedded();
    let mut counts = [0; 4];
    for cls in &api.classes {
        assert_eq!(
            NativeType::named(&cls.name).unwrap().class().unwrap().name,
            cls.name
        );
        assert!(properties::is_a(&cls.name, &cls.name));
        for m in &cls.members {
            counts[m.kind as usize] += 1;
            let (owner, found) = api.lookup(&cls.name, &m.name).unwrap();
            assert_eq!(owner.name, cls.name);
            assert!(std::ptr::eq(found, m));
        }
    }
    assert_eq!(properties::classes().len(), api.classes.len());
    if api.api_sha256 == "5f6076a8db5f6bf5c4469fef1ed9a03c2d4ee05d82dcaddd092b28630672b0de" {
        assert_eq!(api.classes.len(), 983);
        assert_eq!(api.enums.len(), 682);
        assert_eq!(api.enums.iter().map(|f| f.items.len()).sum::<usize>(), 3877);
        assert_eq!(counts[Kind::Property as usize], 4433);
        assert_eq!(counts[Kind::Function as usize], 3674);
        assert_eq!(counts[Kind::Event as usize], 1166);
        assert_eq!(counts[Kind::Callback as usize], 21);
    }
    let (owner, m) = api.lookup("Part", "FindFirstChild").unwrap();
    assert_eq!(owner.name, "Instance");
    assert_eq!(m.required_args(&owner.name), 1);
    assert_eq!(m.parameters[1].default, Some(json!("false")));
    assert_eq!(
        m.signature("Part", &owner.name, Access::Call).returns,
        ["Option<Roblox.Instance>"]
    );
    assert!(api.lookup("Instance", "WaitForChild").unwrap().1.yields());
    assert!(api.lookup("BindableEvent", "Fire").unwrap().1.variadic());
    assert!(api
        .lookup("Script", "Source")
        .unwrap()
        .1
        .restriction(Access::Read)
        .is_some());
    assert!(properties::lookup("DebuggerVariable", "Name").is_none());
    assert!(pristine::bindings::lookup("Part", "Parent", "read").is_err());
    assert!(pristine::bindings::lookup("StringValue", "Value", "write").is_err());
}

#[test]
fn callback_registrations_own_their_connections_including_yielding_methods() {
    let mut found = 0;
    for cls in &embedded().classes {
        for m in &cls.members {
            if m.kind == Kind::Function
                && m.plugin_restriction(Access::Call).is_none()
                && m.returns
                    .iter()
                    .any(|ty| ty.name.trim_end_matches('?') == "RBXScriptConnection")
            {
                let signature = m.signature(&cls.name, &cls.name, Access::Call);
                assert_eq!(signature.returns, ["Connection"], "{}.{}", cls.name, m.name);
                found += 1;
            }
        }
    }
    assert!(found > 0);
    for body in [
        "let c = d.AddConstraintFunction(1, f)",
        "let c = Roblox.call(d, \"AddConstraintFunction\", 1, f)",
        "let c = d.AddConstraintFunction(1, f) dispose(c) dispose(c)",
    ] {
        let src = format!("fn test_link(d: Roblox.DragDetector, f: Roblox.Function) uses io(roblox), reads, writes {{ {body} }}");
        let d = compile(&src).err().expect(&src);
        assert!(matches!(d.code, "E0230" | "E0232"), "{d:?}");
    }
    let package = support::temp_project(
        "[crate]\nname='listener'\nversion='1.0.0'\nrealm='server'\ncapabilities=['roblox','messaging','reads','writes','yields']\n",
        r#"pub fn subscribe(s: Roblox.MessagingService, f: Roblox.Function) -> Connection
           uses reads, writes, io(roblox), io(messaging), yields { s.SubscribeAsync("news", f) }"#,
    );
    let code = support::assert_ok(support::cli("emit", package.path(), &[]));
    assert!(code.contains("task_state.connection(engine.native.yielding("));
    luau_analyze::check_clean("subscribe", &code);
}

#[test]
fn inspection_checks_the_implicit_calls_of_native_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let mut dump: Value =
        serde_json::from_str(include_str!("fixtures/bindings/local_api.json")).unwrap();
    dump["Classes"][0]["Name"] = json!("Instance");
    dump["Classes"][0]["Members"] = json!([
        {"Name":"Destroy", "MemberType":"Function", "Security":"None",
         "Parameters":[], "ReturnType":{"Category":"Primitive", "Name":"null"}},
        {"Name":"GetDescendants", "MemberType":"Function", "Security":"None",
         "Parameters":[], "ReturnType":{"Category":"DataType", "Name":"Instances"}}
    ]);
    let inspect = |dump: &Value| {
        fs::write(dir.path().join("adapter.json"), dump.to_string()).unwrap();
        let out = support::assert_ok(support::cli_in(
            dir.path(),
            &[
                "bindings",
                "inspect",
                "Instance",
                "Destroy",
                "call",
                "--dump",
                "adapter.json",
            ],
        ));
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["scriptable"], true);
        result["native"]["restriction"].clone()
    };
    assert!(inspect(&dump).is_null());
    for (field, value) in [
        ("Capabilities", json!(["DataStore"])),
        ("Security", json!("RobloxScriptSecurity")),
        ("Tags", json!(["Yields"])),
        ("ReturnType", json!({"Category":"DataType", "Name":"Array"})),
    ] {
        let mut modified = dump.clone();
        modified["Classes"][0]["Members"][1][field] = value;
        assert_eq!(
            inspect(&modified),
            "unsupported or inaccessible tracked Instance method"
        );
    }
}

#[test]
fn unsupported_connection_results_are_restricted_even_for_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let mut dump: Value =
        serde_json::from_str(include_str!("fixtures/bindings/local_api.json")).unwrap();
    for returns in [
        json!({"Category":"DataType", "Name":"RBXScriptConnection?"}),
        json!([{"Category":"DataType", "Name":"RBXScriptConnection"}, {"Category":"Primitive", "Name":"string"}]),
    ] {
        dump["Classes"][0]["Members"][2]["ReturnType"] = returns;
        fs::write(dir.path().join("connection.json"), dump.to_string()).unwrap();
        let out = support::assert_ok(support::cli_in(
            dir.path(),
            &[
                "bindings",
                "inspect",
                "NewClass",
                "Get Pair",
                "call",
                "--dump",
                "connection.json",
            ],
        ));
        let result: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(result["scriptable"], false);
        assert_eq!(result["plugin_scriptable"], false);
        assert_eq!(
            result["restriction"],
            "unsupported optional or tuple connection ownership"
        );
    }
}

// Compile the signatures clients actually see. Batch the probes so failures
// identify the exact member without generating giant production source files.
#[test]
fn every_available_signature_and_enum_item_compiles_and_emits() {
    let mut probes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for cls in &embedded().classes {
        for m in &cls.members {
            for &mode in m.accesses() {
                if m.plugin_restriction(mode).is_some() {
                    continue;
                }
                let sig = m.signature(&cls.name, &cls.name, mode);
                if sig.restriction.is_some() {
                    continue;
                }
                let realm = if sig.realm == "any" {
                    "server"
                } else {
                    sig.realm
                };
                let group = probes.entry(realm).or_default();
                let mut params = format!("h:Roblox.{}", cls.name);
                let mut args = format!("h, {:?}", m.name);
                for (i, ty) in sig.arguments.iter().enumerate() {
                    if sig.service_name_argument == Some(i) {
                        args += ", \"Lighting\"";
                        continue;
                    }
                    if sig.retryable_argument == Some(i) {
                        args += ", |args| { args }";
                        continue;
                    }
                    params += &format!(", p{i}:{ty}");
                    args += &format!(", p{i}");
                }
                let ret = match sig.returns.as_slice() {
                    [] => String::new(),
                    [v] => format!(" -> {v}"),
                    _ => format!(" -> ({})", sig.returns.join(",")),
                };
                group.push(format!(
                    "pub fn probe{}({params}){ret} uses {} {{ Roblox.{}({args}) }}",
                    group.len(),
                    sig.effects.join(", "),
                    mode.name()
                ));
            }
        }
    }
    let group = probes.entry("server").or_default();
    for family in &embedded().enums {
        let name = &family.name;
        for item in &family.items {
            group.push(format!(
                "pub fn probe{}() -> Enum.{name} {{ Enum.{name}.{} }}",
                group.len(),
                item.name
            ));
        }
    }
    let dir = tempfile::tempdir().unwrap();
    for (realm, probes) in probes {
        let manifest = format!("[crate]\nname='probe'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields','roblox','remotes','marketplace','http','analytics','messaging','datastore','entropy','moderation','capability_control']\n");
        for batch in probes.chunks(160) {
            let src = batch.join("\n");
            support::write_package(dir.path(), &manifest, &src);
            let module = compile_input(dir.path()).unwrap_or_else(|e| match e {
                InputError::Source(e) => {
                    let i = src[..e.span.start].lines().count().saturating_sub(1);
                    panic!("{realm} {:?}: {e:?}", batch.get(i))
                }
                InputError::Load(e) => panic!("{e}"),
                InputError::Verification(_) => panic!("unexpected verification request"),
            });
            let code = module.emit(EmitTarget::Module, Some(2)).unwrap();
            luau_analyze::check_clean("studio_signature", &code);
        }
    }
}

#[test]
fn typed_native_calls_and_connections_run_in_strict_luau() {
    let module = compile(SOURCE).unwrap();
    let error = module.run("env", &[]).unwrap_err();
    assert_eq!(error.code, "E0301");
    assert!(error.message.contains("Luau host"));
    for name in ["mood", "fruit", "axis"] {
        module.run(name, &[]).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.luau");
    let test = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bindings/native.luau");
    for options in [EmitOptions::default(), EmitOptions::release()] {
        let code = module
            .emit_with_options(EmitTarget::Module, options)
            .unwrap();
        luau_analyze::check_clean("native", &code);
        fs::write(&path, code).unwrap();
        for level in ["0", "1", "2"] {
            let out = support::run_lune_file(&test, &[path.to_str().unwrap(), level]);
            assert_eq!(out.trim(), "passed");
        }
    }
}

#[test]
fn physical_properties_reject_invalid_construction_and_access() {
    for (args, reason) in [
        ("", "E0205"),
        ("0.5", "E0201"),
        ("Enum.Font.Gotham", "E0201"),
        ("1, 0", "E0205"),
        ("1, 0, true", "E0201"),
        ("1, 0, 0, 1", "E0205"),
        ("1, 0, 0, 1, 1, 0, 0", "E0205"),
    ] {
        let src = format!("fn f() uses io(roblox) {{ let _ = Roblox.physicalProperties({args}) }}");
        assert_eq!(compile(&src).err().expect(&src).code, reason, "{src}");
    }
    for (body, reason) in [
        ("p.friction", "unknown Roblox member"),
        ("p.Friction()", "unknown Roblox member"),
        ("p.setFriction(0)", "unknown Roblox member"),
        ("Roblox.write(p, \"Friction\", 0)", "ReadOnly"),
        ("Roblox.read(p, \"Friction\", 0)", "no arguments"),
        ("Roblox.new(\"PhysicalProperties\")", "unknown Roblox class"),
    ] {
        let src = format!("fn f(p: Roblox.PhysicalProperties) uses reads, writes, io(roblox) {{ let _ = {body} }}");
        let error = compile(&src).err().expect(&src);
        assert!(error.message.contains(reason), "{src}: {error:?}");
    }
    for src in [
        "fn f() { let _ = Roblox.physicalProperties(1, 0.5, 0) }",
        "fn f(p: Roblox.PhysicalProperties) uses io(roblox) { let _ = p.Density }",
        "fn f(p: Roblox.PhysicalProperties) uses reads { let _ = Roblox.read(p, \"Density\") }",
    ] {
        assert_eq!(compile(src).err().expect(src).code, "E0222", "{src}");
    }
}

#[test]
fn physical_properties_inspect_as_native_datatype_operations() {
    assert!(NativeType::named("PhysicalProperties")
        .unwrap()
        .class()
        .is_none());
    let dir = tempfile::tempdir().unwrap();
    let inspect = |member, mode| {
        support::cli_in(
            dir.path(),
            &["bindings", "inspect", "PhysicalProperties", member, mode],
        )
    };
    let ctor: Value = serde_json::from_str(&support::assert_ok(inspect("new", "call"))).unwrap();
    assert_eq!(ctor["origin"], "native_datatype");
    assert_eq!(ctor["reviewed"], false);
    assert_eq!(ctor["native"]["name"], "Roblox.physicalProperties");
    assert_eq!(
        ctor["native"]["returns"],
        json!(["Roblox.PhysicalProperties"])
    );
    assert_eq!(ctor["native"]["effects"], json!(["io(roblox)"]));
    assert_eq!(ctor["overloads"][0]["arguments"], json!(["Enum.Material"]));
    for (i, n) in [3, 5, 6].into_iter().enumerate() {
        assert_eq!(
            ctor["overloads"][i + 1]["arguments"],
            json!(vec!["number"; n])
        );
    }
    let field: Value =
        serde_json::from_str(&support::assert_ok(inspect("Friction", "read"))).unwrap();
    assert_eq!(field["read_only"], true);
    assert_eq!(field["native"]["returns"], json!(["number"]));
    assert_eq!(field["native"]["effects"], json!(["reads", "io(roblox)"]));
    assert!(!inspect("Friction", "write").status.success());
    assert!(!inspect("Missing", "read").status.success());
}

#[test]
fn lune_round_trips_physical_properties_on_native_parts() {
    let source = r#"test "part override" {
    let part = Roblox.new("Part")
    let material = Roblox.physicalProperties(Enum.Material.Neon)
    let basic = Roblox.physicalProperties(material.Density, 0.25, 0.5)
    let weighted = Roblox.physicalProperties(basic.Density, basic.Friction, basic.Elasticity, 3, 4)
    let custom = Roblox.physicalProperties(
        weighted.Density, weighted.Friction, weighted.Elasticity,
        weighted.FrictionWeight, weighted.ElasticityWeight, 0.125
    )
    part.setCustomPhysicalProperties(Some(custom))
    match part.CustomPhysicalProperties {
        Some(saved) => {
            assert saved.Density == material.Density
            assert Roblox.read(saved, "Friction") == 0.25
            assert saved.Elasticity == 0.5
            assert saved.FrictionWeight == 3
            assert saved.ElasticityWeight == 4
            assert saved.AcousticAbsorption == 0.125
        },
        None => { assert false }
    }
    part.setCustomPhysicalProperties(None)
    assert match part.CustomPhysicalProperties { None => true, Some(_) => false }
    part.Destroy()
}"#;
    let dir = support::temp_project(
        "[crate]\nname='physics'\nversion='1.0.0'\nrealm='shared'\ncapabilities=['reads','writes','roblox']\n",
        source,
    );
    let module = compile_input(dir.path()).ok().unwrap();
    for opts in [EmitOptions::default(), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        luau_analyze::check_clean("physical_properties", &code);
        let mut args = vec!["--backend", "lune", "--root-only", "--json=v1"];
        if opts.release {
            args.push("--release");
        }
        let out = support::assert_ok(support::cli("test", dir.path(), &args));
        let report: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["result"]["passed"], 1, "{report}");
    }
}

#[test]
fn lune_initializes_assembly_velocities_on_new_base_parts() {
    let source = r#"test "borrowed part" {
    let created = Engine.create("Part", Engine.workspace())
    match created {
        Some(raw) => match Engine.asBasePart(raw) {
            Some(handle) => {
                let part = Roblox.fromHandle(handle)
                let zero = Engine.vector(0, 0, 0)
                assert part.AssemblyLinearVelocity == zero
                assert part.AssemblyAngularVelocity == zero
                let motion = Engine.vector(2, -3.5, 1)
                part.setAssemblyLinearVelocity(motion)
                assert part.AssemblyAngularVelocity == zero
                part.setAssemblyAngularVelocity(Engine.vector(0, 4, 0))
                let again = Roblox.fromHandle(handle)
                assert again.AssemblyLinearVelocity == motion
                assert again.AssemblyAngularVelocity == Engine.vector(0, 4, 0)
            },
            None => { assert false }
        },
        None => { assert false }
    }
}
test "native parts" {
    let zero = Engine.vector(0, 0, 0)
    let part = Roblox.new("Part")
    assert part.AssemblyLinearVelocity == zero
    assert part.AssemblyAngularVelocity == zero
    part.Destroy()
    let scope = Scope.new()
    let pad = Roblox.newIn(scope, "SpawnLocation")
    assert pad.AssemblyLinearVelocity == zero
    assert pad.AssemblyAngularVelocity == zero
    dispose(scope)
}"#;
    let dir = support::temp_project(
        "[crate]\nname='motion'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes','roblox']\n",
        source,
    );
    let module = compile_input(dir.path()).ok().unwrap();
    for opts in [EmitOptions::default(), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        luau_analyze::check_clean("assembly_velocity", &code);
        let mut args = vec!["--backend", "lune", "--root-only", "--json=v1"];
        if opts.release {
            args.push("--release");
        }
        let out = support::assert_ok(support::cli("test", dir.path(), &args));
        let report: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["result"]["passed"], 2, "{report}");
    }
}

#[test]
fn lune_tracks_world_space_humanoid_input_without_simulating_physics() {
    let source = r#"pub fn steer(h: Roblox.Humanoid, direction: Vector3) uses reads, writes, io(roblox) {
    h.Move(direction, false)
}
test "movement input" {
    provide { Clock.fixed(1) } {
        let scope = Scope.new()
        let human = Roblox.newIn(scope, "Humanoid")
        let other = Roblox.newIn(scope, "Humanoid")
        let zero = Engine.vector(0, 0, 0)
        assert human.GetMoveVelocity() == zero
        assert human.MoveDirection == zero
        human.setWalkSpeed(10)
        steer(human, Engine.vector(0.5, 0, 0))
        assert human.MoveDirection == Engine.vector(1, 0, 0)
        assert human.GetMoveVelocity() == Engine.vector(5, 0, 0)
        assert other.GetMoveVelocity() == zero
        match Roblox.cloneIn(scope, human) {
            Some(copy) => match Roblox.cast(copy, "Humanoid") {
                Some(clone) => {
                    assert clone.MoveDirection == zero
                    assert clone.GetMoveVelocity() == zero
                },
                None => { assert false }
            },
            None => { assert false }
        }
        human.setWalkSpeed(6)
        assert human.GetMoveVelocity() == Engine.vector(3, 0, 0)
        human.Move(Engine.vector(0, 0, -2))
        assert human.GetMoveVelocity() == Engine.vector(0, 0, -6)
        human.Move(zero, false)
        assert human.GetMoveVelocity() == zero
        assert human.MoveDirection == zero
        dispose(scope)
    }
}
fn borrowed() uses reads, writes, io(roblox) {
    let created = Engine.create("Model", Engine.workspace())
    let model = created[] ?? { assert false return }
    let instance = Engine.create("Humanoid", model)
    let raw = instance[] ?? { assert false return }
    let handle = Engine.asHumanoid(raw)[] ?? { assert false return }
    let first = Roblox.fromHandle(handle)
    first.setWalkSpeed(10)
    first.Move(Engine.vector(3, 0, 4))
    let again = Roblox.fromHandle(handle)
    assert again.GetMoveVelocity() == Engine.vector(6, 0, 8)
}
test "borrowed humanoid" { borrowed() }
test "camera relative" {
    let human = Roblox.new("Humanoid")
    human.Move(Engine.vector(0, 0, -1), true)
}
test "destroyed humanoid" {
    let human = Roblox.new("Humanoid")
    human.Destroy()
    let _ = human.GetMoveVelocity()
}"#;
    let dir = support::temp_project(
        "[crate]\nname='movement'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes','roblox']\n",
        source,
    );
    let module = compile_input(dir.path()).ok().unwrap();
    for opts in [EmitOptions::default(), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        luau_analyze::check_clean("humanoid_movement", &code);
        let production = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        assert!(!production.contains("luneMovement"));
        let mut args = vec!["--backend", "lune", "--root-only", "--json=v1"];
        if opts.release {
            args.push("--release");
        }
        let out = support::cli("test", dir.path(), &args);
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["result"]["passed"], 2, "{report}");
        assert_eq!(report["result"]["failed"], 2, "{report}");
        let errors = &report["diagnostics"];
        let camera = errors[0]["message"].as_str().unwrap();
        assert!(
            camera.contains("camera-relative Humanoid.Move") && camera.contains("Studio Play"),
            "{camera}"
        );
        let destroyed = errors[1]["message"].as_str().unwrap();
        assert!(
            destroyed.contains("native Roblox instance was destroyed"),
            "{destroyed}"
        );
    }
}

#[test]
fn lune_reports_missing_native_events_at_the_subscription() {
    let source = r#"test "borrowed humanoid" {
    let model = Engine.create("Model", Engine.workspace())
    if let parent = model[] {
        let instance = Engine.create("Humanoid", parent)
        if let entity = instance[] {
            if let body = Engine.asHumanoid(entity)[] {
                let human = Roblox.fromHandle(body)
                let scope = Scope.new()
                let changed = human.onStateChanged(|_, _| {})
                scope.own(changed)
                dispose(scope)
            }
        }
    }
}
test "native part" {
    let part = Roblox.new("Part")
    let touched = part.onTouched(|_| {})
    dispose(touched)
}
test "destroyed part" {
    let part = Roblox.new("Part")
    part.Destroy()
    let touched = part.onTouched(|_| {})
    dispose(touched)
}"#;
    let dir = support::temp_project(
        "[crate]\nname='events'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes','roblox']\n",
        source,
    );
    let module = compile_input(dir.path()).ok().unwrap();
    for opts in [EmitOptions::default(), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        luau_analyze::check_clean("native_events", &code);
        let mut args = vec!["--backend", "lune", "--root-only", "--json=v1"];
        if opts.release {
            args.push("--release");
        }
        let out = support::cli("test", dir.path(), &args);
        assert!(!out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["result"]["failed"], 3, "{report}");
        let errors = &report["diagnostics"];
        for (index, event, line) in [(0, "Humanoid.StateChanged", 9), (1, "Part.Touched", 18)] {
            let error = &errors[index];
            let message = error["message"].as_str().unwrap();
            assert!(
                message.contains(event)
                    && message.contains("Lune")
                    && message.contains("Studio Play"),
                "{message}"
            );
            assert_eq!(error["file"], "src/lib.pr");
            assert_eq!(error["span"]["line"], line);
        }
        let disposed = errors[2]["message"].as_str().unwrap();
        assert!(
            disposed.contains("native Roblox instance was destroyed"),
            "{disposed}"
        );
    }
}

#[test]
fn rejects_missing_authority_wrong_types_and_inaccessible_operations() {
    for (src, reason) in [
        ("fn f(p:Roblox.Part) -> string uses reads { p.Name }", "roblox"),
        ("fn f(p:Roblox.Part) uses io(roblox) { p.setName(\"p\") }", "writes"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads,writes { let _ = p.WaitForChild(\"p\",1.0) }", "yields"),
        ("fn f(p:Roblox.Part) uses io(roblox),writes { p.setClassName(\"Cheese\") }", "ReadOnly"),
        ("fn f(p:Roblox.AudioPlayer) uses io(roblox),writes { p.setIsPlaying(false) }", "RobloxSecurity"),
        ("fn f(p:Roblox.Script) uses io(roblox),reads { let _ = p.Source }", "PluginOrOpenCloud"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads { let _ = Roblox.read(p,\"Pivot Offset\") }", "NotScriptable"),
        ("fn f(p:Roblox.Part) uses io(roblox),writes { p.setMaterial(Enum.Font.Gotham) }", "Material"),
        ("fn f(p:Roblox.Part) uses io(roblox),writes { p.setMaterial(3) }", "Material"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads { let _ = p.NoSuchAttribute }", "unknown Roblox member"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads,writes { let _ = p.FindFirstChild() }", "arguments"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads,writes { let _ = p.FindFirstChild(\"p\",true,1) }", "arguments"),
        ("fn f(p:Roblox.Part,n:string) uses io(roblox),reads { let _ = Roblox.read(p,n) }", "string literal"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads { let _ = Roblox.read(p,\"Name\",1) }", "no arguments"),
        ("fn f(p:Roblox.Part) uses io(roblox),reads { let _ = Roblox.read(p,\"Destroy\") }", "wrong member kind"),
        ("fn f(p:Roblox.Part) -> Connection uses io(roblox),writes { p.onTouched(|| {}) }", "parameter"),
        ("fn f(p:Roblox.Part) -> Connection uses io(roblox),writes,yields { p.onTouched(|x| { sleep(1) }) }", "yield"),
        ("fn f(p:Roblox.BindableEvent) uses io(roblox),writes { let c = p.onEvent(|_| {}) }", "consume"),
        ("fn f(p:Roblox.DataStore) uses io(roblox),reads,writes,yields { let _ = p.GetAsync(\"k\") }", "server crate"),
        ("fn f(p:Roblox.DataStorePages) uses io(roblox),reads,writes { let _ = p.GetCurrentPage() }", "server crate"),
        ("fn f(p:Roblox.MemoryStoreHashMapPages) uses io(roblox),reads,writes { let _ = p.GetCurrentPage() }", "server crate"),
        ("fn f(p:Roblox.HttpService) uses io(roblox),io(http),reads,writes,yields { let _ = p.GetAsync(\"https://example.com\", false, None) }", "server crate"),
        ("fn f(p:Roblox.RemoteEvent) uses io(roblox),reads,writes { p.FireServer() }", "client crate"),
        ("fn f() uses io(roblox),writes { let _ = Roblox.new(\"BasePart\") }", "cannot be constructed"),
        ("fn f() uses reads,writes,io(roblox) { let s = Scope.new() let _ = Roblox.newIn(s, \"Instance\") dispose(s) }", "cannot be constructed"),
        ("fn f() uses reads,writes,io(roblox) { let s = Scope.new() dispose(s) let _ = Roblox.newIn(s, \"Part\") }", "already consumed"),
        ("fn f() uses reads,writes,io(roblox) { let s = Scope.new() let _ = Roblox.cloneIn(s, 1) dispose(s) }", "expects a native instance"),
        ("fn f() uses reads,writes { let s = Scope.new() let _ = Roblox.newIn(s, \"Folder\") dispose(s) }", "io(roblox)"),
        ("fn f() uses reads,writes,io(roblox) { let _ = Roblox.newIn(1, \"Part\") }", "AppScope"),
        ("fn f() uses io(roblox),reads { let _ = Roblox.getService(\"Part\") }", "not a Roblox service"),
        ("fn f(c:string) uses io(roblox),writes { let _ = Roblox.new(c) }", "string literal"),
        ("fn f(p:Roblox.UnknownType) {}", "unknown native Roblox type"),
        ("fn f() -> Enum.Material { Enum.AccessoryType.Hat }", "Material"),
    ] {
        let err = compile(src).err().expect(src);
        assert!(err.message.contains(reason), "{src}: {err:?}");
    }
}

#[test]
fn cli_reports_live_shapes_and_audited_overloads_separately() {
    let dir = tempfile::tempdir().unwrap();
    let query = |args: &[&str]| -> Value {
        let out = support::assert_ok(support::cli_in(dir.path(), args));
        serde_json::from_str(&out).unwrap()
    };
    let stats = query(&["bindings", "stats"]);
    assert_eq!(stats["build"], embedded().build);
    assert_eq!(stats["classes"], embedded().classes.len());
    if embedded().api_sha256 == "5f6076a8db5f6bf5c4469fef1ed9a03c2d4ee05d82dcaddd092b28630672b0de" {
        assert_eq!(
            stats["accesses"],
            json!({
                "total":13727, "scriptable":7185, "plugin_only":833, "restricted":5709
            })
        );
    }
    let pages = query(&[
        "bindings",
        "inspect",
        "DataStorePages",
        "GetCurrentPage",
        "call",
    ]);
    assert_eq!(pages["declared_on"], "Pages");
    assert_eq!(pages["native"]["realm"], "server");
    assert!(pages["native"]["effects"]
        .as_array()
        .unwrap()
        .contains(&json!("io(datastore)")));
    let ordinary = query(&[
        "bindings",
        "inspect",
        "FriendPages",
        "GetCurrentPage",
        "call",
    ]);
    assert_eq!(ordinary["native"]["realm"], "any");
    let receipt = query(&[
        "bindings",
        "inspect",
        "MarketplaceService",
        "BindReceiptHandler",
        "call",
    ]);
    assert_eq!(receipt["native"]["realm"], "server");
    let info = query(&["bindings", "inspect", "Model", "GetBoundingBox", "call"]);
    assert_eq!(info["native"]["returns"], json!(["CFrame", "Vector3"]));
    assert_eq!(info["engine_returns"][0]["category"], "DataType");
    assert_eq!(info["scriptable"], true);
    let inherited = query(&["bindings", "generate", "StringValue"]);
    assert!(inherited["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["member"] == "FindFirstChild" && b["declared_on"] == "Instance"));
    let p = query(&["bindings", "inspect", "Script", "Source", "read"]);
    assert_eq!(p["scriptable"], false);
    assert_eq!(p["plugin_scriptable"], true);
    assert!(p["engine_capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("PluginOrOpenCloud")));
    let items = query(&["bindings", "enums", "PlaybackState"]);
    assert!(items["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["name"] == "Completed"));
    let reviewed = query(&["bindings", "generate", "--reviewed"]);
    assert_eq!(
        reviewed["bindings"].as_array().unwrap().len(),
        pristine::bindings::catalog().unwrap().bindings.len()
    );
}

#[test]
fn luau_module_exports_all_classes_without_side_effects_or_privilege_escalation() {
    let api = embedded();
    let code = luau::generate(api, None).unwrap();
    luau_analyze::check_clean("generated_api", &code);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.luau");
    fs::write(&path, code).unwrap();
    let plugin = dir.path().join("plugin.luau");
    fs::write(
        &plugin,
        luau::generate_for(api, Some("Plugin"), true).unwrap(),
    )
    .unwrap();
    let test = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bindings/generated.luau");
    for level in ["0", "1", "2"] {
        let out = support::run_lune_file(
            &test,
            &[
                path.to_str().unwrap(),
                level,
                plugin.to_str().unwrap(),
                &api.classes.len().to_string(),
                &api.enums.len().to_string(),
            ],
        );
        assert_eq!(out.trim(), "passed");
    }
}

#[test]
fn an_installed_compiler_selects_one_complete_snapshot_for_every_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let dump = path.join("future dump.json");
    let free = json!({"Read":"None","Write":"None"});
    let ty = json!({"Category":"Enum","Name":"FutureMode"});
    let future = json!({
        "Version":1,
        "Classes":[
            {"Name":"Part","Superclass":"Instance","Members":[
                {"MemberType":"Property","Name":"Display","ValueType":ty,"Security":free}
            ]},
            {"Name":"FuturePart","Superclass":"Part","Members":[
                {"MemberType":"Property","Name":"Display","ValueType":ty,
                    "Security":{"Read":"RobloxSecurity","Write":"RobloxSecurity"}},
                {"MemberType":"Function","Name":"Get Mode","Parameters":[],"ReturnType":ty,"Security":"None"},
                {"MemberType":"Event","Name":"ModeChanged","Security":"None","Parameters":[{"Name":"mode","Type":ty}]},
                {"MemberType":"Property","Name":"code\"]; error('unexpected') --","ValueType":ty,"Security":free}
            ]},
            {"Name":"Instance","Superclass":"<<<ROOT>>>","Members":[]}
        ],
        "Enums":[{"Name":"FutureMode","Items":[{"Name":"Flying","Value":1234,"LegacyNames":["Gliding"]}]}]
    });
    fs::write(&dump, future.to_string()).unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(path)
            .env("PRISTINE_API_DUMP_OFFLINE", "1")
            .env("PRISTINE_API_DUMP", &dump)
            .args(args)
            .output()
            .unwrap()
    };
    let src = r#"
        pub fn nativeValue(p: Roblox.FuturePart) -> Enum.FutureMode uses reads,writes,io(roblox) {
            Roblox.call(p, "Get Mode")
        }
        pub fn observe(p: Roblox.FuturePart) -> Connection uses writes,io(roblox) {
            Roblox.connect(p, "ModeChanged", |mode| { assert mode == Enum.FutureMode.Gliding })
        }
        pub fn legacy(p: Part) -> Enum.FutureMode uses reads,writes {
            p.setDisplay(Enum.FutureMode.Flying)
            p.Display
        }
    "#;
    fs::write(path.join("future.pr"), src).unwrap();
    support::assert_ok(run(&["emit", "future.pr", "-o", "future.luau"]));
    let code = fs::read_to_string(path.join("future.luau")).unwrap();
    luau_analyze::check_clean("future", &code);
    assert!(code.contains("Get Mode") && code.contains("FutureMode"));
    let stats: Value =
        serde_json::from_str(&support::assert_ok(run(&["bindings", "stats"]))).unwrap();
    assert_eq!(stats["build"], "local");
    assert_eq!(stats["classes"], 3);
    assert!(
        !run(&["bindings", "inspect", "PhysicalProperties", "new", "call"])
            .status
            .success()
    );
    fs::write(
        path.join("physics.pr"),
        "fn f() uses io(roblox) { let _ = Roblox.physicalProperties(1, 0, 0) }",
    )
    .unwrap();
    let missing = run(&["check", "physics.pr"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no PhysicalProperties datatype"));
    let query: Value = serde_json::from_str(&support::assert_ok(support::cli_in(
        path,
        &[
            "bindings",
            "inspect",
            "FuturePart",
            "Get Mode",
            "call",
            "--dump",
            "future dump.json",
        ],
    )))
    .unwrap();
    assert_eq!(query["reviewed"], false);
    assert_eq!(query["native"]["returns"], json!(["Enum.FutureMode"]));
    let generated = support::assert_ok(run(&["bindings", "luau"]));
    luau_analyze::check_clean("future_bindings", &generated);
    let out = support::run_lune(&format!(
        r#"
        local api = (function()
        {generated}
        end)()
        assert(api.classes.Part.write.Display and not api.classes.FuturePart.write.Display)
        assert(not api.classes.FuturePart.read.Display and api.classes.FuturePart.call["Get Mode"])
        assert(api.enums.FutureMode.Gliding == 1234)
        print("passed")
    "#
    ));
    assert_eq!(out.trim(), "passed");
    fs::write(
        path.join("future.pr"),
        "fn f(p:Roblox.FuturePart) uses reads,io(roblox) { let _ = p.Display }",
    )
    .unwrap();
    let out = run(&["check", "future.pr"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RobloxSecurity"));
    fs::write(&dump, "{ broken").unwrap();
    let out = run(&["check", "future.pr"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("extraction failed"));
    assert!(!support::cli_in(
        path,
        &[
            "bindings",
            "stats",
            "--dump",
            "future dump.json",
            "--latest"
        ]
    )
    .status
    .success());
}

#[test]
fn linked_place_observes_cancellation_after_a_yielding_native_call() {
    native_cancellation(false);
    native_cancellation(true);
}

fn native_cancellation(subscribe: bool) {
    let (caps, extra, operation, provider_location, args): (_, _, _, _, &[&str]) = if subscribe {
        (
            "io(roblox), io(messaging)",
            ",'messaging'",
            r#"let s = Roblox.getService("MessagingService")
               let c = s.SubscribeAsync("news", Roblox.callback(|args| { args }))
               dispose(c)"#,
            "ServerStorage",
            &["subscribe"],
        )
    } else {
        (
            "io(roblox)",
            "",
            r#"let _ = item.WaitForChild("late", 1.0)"#,
            "ReplicatedStorage",
            &[],
        )
    };
    let owner = include_str!("fixtures/bindings/engine_task.pr").replace(
        "uses reads, writes, yields",
        &format!("uses reads, writes, yields, {caps}"),
    );
    let manifest = format!(
        "[crate]\nversion='1.0.0'\ncapabilities=['reads','writes','yields','roblox'{extra}]\n"
    );
    let dir = support::temp_project(
        &format!(
            "{manifest}name='game'\nrealm='server'\n[dependencies]\nprovider={{path='provider'}}\n"
        ),
        &owner,
    );
    let root = dir.path();
    support::write_package(
        &root.join("provider"),
        &format!(
            "{manifest}name='provider'\nrealm='{}'\n",
            if subscribe { "server" } else { "shared" }
        ),
        &format!(
            r#"
        pub fn finish(root: Folder) uses reads, writes, yields, {caps} {{
            let item = Roblox.fromHandle(root)
            {operation}
            item.setName("continued")
        }}
    "#
        ),
    );
    let mut scene = json!({"name":"Native cancellation","tree":{
        "$className":"DataModel",
        "ServerScriptService":{"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}},
        "ServerStorage":{"App":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module game"}}}
    }});
    scene["tree"][provider_location]["Provider"] =
        json!({"$className":"ModuleScript","$properties":{"Source":"-- pristine:module provider"}});
    fs::write(root.join("scene.project.json"), scene.to_string()).unwrap();
    fs::write(
        root.join("run.luau"),
        include_str!("fixtures/bindings/engine_task.luau"),
    )
    .unwrap();
    support::assert_ok(support::cli_in(
        root,
        &[
            "build",
            ".",
            "--rojo",
            "scene.project.json",
            "-o",
            "output.rbxlx",
        ],
    ));
    luau_analyze::check_rbxlx("native_place", &root.join("output.rbxlx"));
    let stdout = support::run_lune_in(root, "run.luau", args);
    assert!(stdout.contains("engine task finished"), "{stdout}");
    if subscribe {
        for failure in ["invalid", "error"] {
            let stdout = support::run_lune_in(root, "run.luau", &["subscribe", failure]);
            assert!(stdout.contains("engine task finished"), "{stdout}");
        }
    }
    fs::write(
        root.join("pristine.toml"),
        fs::read_to_string(root.join("pristine.toml"))
            .unwrap()
            .replace(",'roblox'", ""),
    )
    .unwrap();
    let out = support::cli("check", root, &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("crate lacks capability 'roblox'"));
}
