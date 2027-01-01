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
