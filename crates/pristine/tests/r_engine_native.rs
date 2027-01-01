mod support;

use pristine::{compile, project::compile_input, EmitOptions, EmitTarget};
use serde_json::Value;
use support::{assert_ok, cli, luau_analyze, temp_project};

const MANIFEST: &str = "[crate]\nname='world'\nversion='1.0.0'\nrealm='server'\ncapabilities=['reads','writes','roblox']\n";

const WORLD: &str = r#"
test "native world and deterministic clock" {
    provide { Clock.fixed(1) } {
        assert Roblox.getService("RunService").IsServer()
        let part = Roblox.new("Part")
        part.setParent(Roblox.getService("Workspace"))
        assert part.IsDescendantOf(Roblox.fromHandle(Engine.workspace()))
        let zero = Engine.vector(0, 0, 0)
        assert part.AssemblyLinearVelocity == zero && part.AssemblyAngularVelocity == zero
        let speed = Engine.vector(2, 3, 4)
        part.setAssemblyLinearVelocity(speed)
        assert part.AssemblyLinearVelocity == speed
        Clock.advance(0.25)
        assert Engine.clock() == 1.25
    }
}
test "state signal" {
    let human = Roblox.new("Humanoid")
    let changed = human.onStateChanged(|_, _| {})
    dispose(changed)
    human.Destroy()
}
test "player identity" {
    provide { Players.simulated() } {
        let first = Players.simulate(1)
        assert Roblox.fromHandle(first).UserId == 1
        let player = Players.simulate(42)
        assert Roblox.fromHandle(player).UserId == 42
        Players.leave(player)
        assert Players.simulate(42) != player
    }
}
test "new player world" {
    provide { Players.simulated() } {
        let player = Players.simulate(42)
        assert Engine.userId(player) == 42
    }
}
"#;

#[test]
fn r_engine_runs_native_tests_in_the_project_realm() {
    let dir = temp_project(MANIFEST, WORLD);
    let module = compile_input(dir.path()).ok().unwrap();
    assert!(module.uses_native_roblox());
    assert_eq!(module.r_engine_context(), "server");
    for options in [EmitOptions::default(), EmitOptions::release()] {
        let (script, _) = module
            .emit_for_r_engine(EmitTarget::Tests, options)
            .unwrap();
        for shim in ["@lune/", "luneMovement", "luneSignal", "luneRobloxHost"] {
            assert!(!script.contains(shim), "{shim} in r-engine");
        }
        luau_analyze::check_with_roblox_globals("native_world", &script);
        let mut flags = vec!["--backend", "r-engine", "--json=v1"];
        if options.release {
            flags.push("--release");
        }
        let result: Value =
            serde_json::from_str(&assert_ok(cli("test", dir.path(), &flags))).unwrap();
        assert_eq!(result["result"]["passed"], 4, "{result}");
    }
    let script = module.emit(EmitTarget::Tests, None).unwrap();
    assert!(script.contains("@lune/roblox") && script.contains("luneMovement"));
}

#[test]
fn r_engine_raycast_hits_the_shared_wedge_edge_but_misses_a_gap() {
    let source = r#"
fn wedge(x: number) -> Roblox.Part uses reads, writes, io(roblox) {
    let part = Roblox.new("Part")
    part.setAnchored(true)
    part.setShape(Enum.PartType.Wedge)
    part.setSize(Engine.vector(6, 10, 30))
    part.setCFrame(Engine.pose(Engine.vector(x, 5, -15), 0, 0, 0))
    part.setParent(Roblox.getService("Workspace"))
    part
}

fn hit_part(hit: SpatialHit, part: Roblox.Part) -> bool uses reads, io(roblox) {
    match Engine.hitInstance(hit) {
        Some(instance) => match Engine.asPart(instance) {
            Some(handle) => Roblox.fromHandle(handle) == part,
            None => false,
        },
        None => false,
    }
}

test "ray on a shared wedge edge" {
    let character = Roblox.new("Model")
    character.setParent(Roblox.getService("Workspace"))
    let left = wedge(-3.0)
    let right = wedge(3.0)
    let ray = Engine.vector(0, 0, -5.2)
    for x in [-0.00015, 0.00015, 0.0] {
        let origin = Engine.vector(x, 8.35, 0.95)
        match Engine.raycast(origin, ray, character) {
            Some(hit) => {
                assert hit_part(hit, left) || hit_part(hit, right)
                assert Engine.distance(Engine.hitPosition(hit), Engine.vector(x, 8.35, 0)) < 1e-5
                assert Engine.distance(Engine.hitNormal(hit), Engine.vector(0, 0, 1)) < 1e-5
                assert abs(Engine.hitDistance(hit) - 0.95) < 1e-5
            },
            None => { assert false },
        }
    }

    match Engine.raycastAll(Engine.vector(0, 11.2, -0.18), Engine.vector(0, -4, 0)) {
        Some(hit) => {
            assert hit_part(hit, left) || hit_part(hit, right)
            assert Engine.distance(Engine.hitPosition(hit), Engine.vector(0, 9.94, -0.18)) < 1e-5
            assert match Engine.unit(Engine.vector(0, 3, -1)) {
                Some(normal) => Engine.distance(Engine.hitNormal(hit), normal) < 1e-5,
                None => false,
            }
        },
        None => { assert false },
    }

    let origin = Engine.vector(0, 8.35, 0.95)
    assert Engine.raycast(origin, Engine.vector(0, 0, -0.94), character) == None
    let foreground = Roblox.new("Part")
    foreground.setAnchored(true)
    foreground.setSize(Engine.vector(1, 1, 0.2))
    foreground.setCFrame(Engine.pose(Engine.vector(0, 8.35, 0.5), 0, 0, 0))
    foreground.setParent(Roblox.getService("Workspace"))
    assert match Engine.raycast(origin, ray, character) {
        Some(hit) => hit_part(hit, foreground) && abs(Engine.hitDistance(hit) - 0.35) < 1e-5,
        None => false,
    }
    foreground.Destroy()

    right.setParent(character)
    assert Engine.raycast(origin, ray, character) == None
    right.setParent(Roblox.getService("Workspace"))
    left.setCFrame(Engine.pose(Engine.vector(-3.0001, 5, -15), 0, 0, 0))
    right.setCFrame(Engine.pose(Engine.vector(3.0001, 5, -15), 0, 0, 0))
    assert Engine.raycast(origin, ray, character) == None
    left.Destroy()
    right.Destroy()
    character.Destroy()
}
"#;
    let manifest = MANIFEST.replace("server", "client");
    let dir = temp_project(&manifest, source);
    let module = compile_input(dir.path()).ok().unwrap();
    for options in [EmitOptions::default(), EmitOptions::release()] {
        let (script, _) = module
            .emit_for_r_engine(EmitTarget::Tests, options)
            .unwrap();
        luau_analyze::check_with_roblox_globals("native_wedge", &script);
        let mut flags = vec!["--backend", "r-engine", "--json=v1"];
        if options.release {
            flags.push("--release");
        }
        let result: Value =
            serde_json::from_str(&assert_ok(cli("test", dir.path(), &flags))).unwrap();
        assert_eq!(result["result"]["backend"], "r-engine");
        assert_eq!(result["result"]["passed"], 1, "{result}");
    }
}

#[test]
fn realm_selection_is_independent_of_transport_capabilities() {
    for (realm, context) in [
        ("plugin", "edit"),
        ("shared", "client"),
        ("client", "client"),
    ] {
        let manifest = MANIFEST.replace("server", realm);
        let dir = temp_project(&manifest, "pub fn pure() -> bool { true }");
        let m = compile_input(dir.path()).ok().unwrap();
        assert!(!m.uses_native_roblox());
        assert_eq!(m.r_engine_context(), context);
    }
    let module = compile(r#"pub fn literal() -> string { "@lune/roblox" }"#).unwrap();
    let (source, _) = module
        .emit_for_r_engine(EmitTarget::Call("literal", &[]), EmitOptions::default())
        .unwrap();
    assert!(source.contains("@lune/roblox"));
}
