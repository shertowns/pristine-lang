mod support;

use pristine::{project::compile_input, EmitTarget};
use serde_json::Value;
use support::{assert_ok, cli, luau_analyze, temp_project};

const MANIFEST: &str = "[crate]\nname='world'\nversion='0.1.0'\nrealm='server'\ncapabilities=['reads','writes','yields','datastore','marketplace','entropy']\n";

#[test]
fn providers_run_unchanged_application_code_in_fresh_worlds() {
    let dir = temp_project(MANIFEST, include_str!("fixtures/providers.pr"));
    for flags in [
        &[][..],
        &["--backend", "lune", "--optimize", "0"],
        &["--release", "--optimize", "2"],
    ] {
        assert!(assert_ok(cli("test", dir.path(), flags)).contains("6 tests passed"));
    }
    let module = compile_input(dir.path()).ok().unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    assert!(!code.contains("__provide") && !code.contains("control.simulate"));
    luau_analyze::check_clean("ordinary", &code);
    let code = module.emit(EmitTarget::Tests, None).unwrap();
    luau_analyze::check_clean("provided", &code);
}

#[test]
fn failing_tests_restore_the_previous_world() {
    let dir = temp_project(
        MANIFEST,
        r#"
test "interrupted" {
    provide { DataStore.simulated() } {
        assert Engine.datastoreSet("gear","1","lost") == Ok(())
        DataStore.fail_next_read()
        assert false
    }
}
test "intact" { assert Engine.datastoreGet("gear","1") == Ok(None) }
"#,
    );
    for backend in ["reference", "lune"] {
        let out = cli("test", dir.path(), &["--json=v1", "--backend", backend]);
        assert!(!out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["result"]["failed"], 1, "{report}");
        assert_eq!(report["result"]["passed"], 1);
    }
}

#[test]
fn providers_are_lexical_typed_and_respect_realm_and_effects() {
    for (manifest, src, why) in [
        (MANIFEST.to_string(), "pub fn bad() { DataStore.lose_next_reply() }", ""),
        (MANIFEST.to_string(), "test \"bad\" { provide { DataStore.simulated() } { let p = Players.simulate(42) } }", "missing from provide"),
        (MANIFEST.to_string(), "test \"bad\" { provide { Players.simulated(), Players.simulated() } {} }", "duplicate test provider"),
        (MANIFEST.to_string(), "test \"bad\" { provide { Players.simulated() } { let p = Players.simulate(true) } }", "Int"),
        (MANIFEST.to_string(), "test \"bad\" { provide { Clock.fixed(-1) } {} }", "literal"),
        (MANIFEST.to_string(), "property \"bad\"(x: int) { provide { Clock.fixed(1) } {} }", "ordinary test"),
        (MANIFEST.replace("server", "client"), "test \"bad\" { provide { Players.simulated() } { let p = Players.simulate(5) } }", "server crate"),
        (MANIFEST.replace("'datastore',",""), "test \"bad\" { provide { DataStore.simulated() } { DataStore.fail_next_write() } }", "datastore"),
        (MANIFEST.to_string(), "test \"bad\" { provide { DataStore.simulated() } { let r = Engine.datastoreUpdate(\"s\",\"k\",|old| { DataStore.lose_next_reply() old }) } }", ""),
    ] {
        let dir = temp_project(&manifest, src);
        let out = cli("check",dir.path(), &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(why), "{src}: {err}");
    }
}

#[test]
fn provided_world_keeps_module_type_identity_clock_and_implicit_player_model() {
    let dir = temp_project(
        MANIFEST,
        r#"
enum DataStore { Backup, Active }
test "world" {
    provide { Clock.fixed(10) } {
        let mode = DataStore.Backup
        assert mode != DataStore.Active
        assert Engine.getPlayers().len() == 0
        let owner = Scope.new()
        Engine.playerAdded(owner, |p| { assert false })
        dispose(owner)
        sleep(0.01)
        assert Engine.serverTime() == 10.0 && Engine.clock() == 10.0
        let root = Engine.workspace()
        match Engine.create("Part", root) {
            Some(part) => match Engine.asPart(part) {
                Some(target) => {
                    target.setSize(Engine.vector(2.0,3.0,4.0))
                    assert Engine.x(target.Size) == 2.0
                },
                None => { assert false },
            },
            None => { assert false },
        }
    }
}
"#,
    );
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert_ok(cli("test", dir.path(), flags));
    }
}

#[test]
fn provided_test_cannot_grant_prod_engine_or_unauthorized_service_controls() {
    let source = r#"pub fn add(a: int,b: int) -> int { a+b }
test "pure" { provide { Clock.fixed(3) } { assert Engine.clock() == 3.0 && add(2,2) == 4 } }"#;
    let dir = temp_project(MANIFEST, source);
    assert_ok(cli("test", dir.path(), &["--release"]));
    let code = assert_ok(cli("emit", dir.path(), &["--release"]));
    assert!(!code.contains("newEngine") && !code.contains("$engineHandle"));
    for manifest in [
        MANIFEST.replace("server", "client"),
        MANIFEST.replace("'datastore',", ""),
    ] {
        let dir = temp_project(
            &manifest,
            r#"test "unavailable" { provide { DataStore.simulated() } { assert true } }"#,
        );
        assert!(!cli("check", dir.path(), &[]).status.success());
    }
}

#[test]
fn simulated_removal_clears_the_current_association_even_when_the_reply_is_lost() {
    let dir = temp_project(
        MANIFEST,
        r#"
test "the current version no longer associates a removed key" {
    provide { DataStore.simulated() } {
        assert Engine.datastoreUpdateUser("s","k",41,|old| Some("a")) == Ok(Some("a"))
        assert DataStore.associated("s","k",41)
        DataStore.fail_next_write()
        assert Engine.datastoreRemove("s","k") != Ok(())
        assert DataStore.associated("s","k",41)
        DataStore.lose_next_reply()
        assert Engine.datastoreRemove("s","k") != Ok(())
        assert !DataStore.associated("s","k",41)
        assert Engine.datastoreUpdate("s","k",|old| Some("b")) == Ok(Some("b"))
        assert !DataStore.associated("s","k",41)
    }
}
"#,
    );
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert_ok(cli("test", dir.path(), flags));
    }
}
