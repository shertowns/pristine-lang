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
        assert!(assert_ok(cli("test", dir.path(), flags)).contains("7 tests passed"));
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
        (MANIFEST.replace("'writes',",""), "test \"bad\" { provide { Players.simulated() } { let p = Players.simulate(5) } }", "capability 'writes'"),
        (MANIFEST.to_string(), "test \"bad\" { provide { Players.simulated() } { let s = Scope.new() Engine.playerAdded(s, |_| { sleep(1) }) dispose(s) } }", "effect 'yields'"),
        (MANIFEST.replace("'yields',",""), "test \"bad\" { provide { Marketplace.simulated() } { let _ = Marketplace.deliver(1,1,\"id\",1) } }", "capability 'yields'"),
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
fn receipt_delivery_can_suspend_but_player_controls_do_not() {
    let dir = temp_project(
        MANIFEST,
        r#"test "receipt delivery" {
    provide { Players.simulated(), Marketplace.simulated() } {
        let p = Players.simulate(1)
        let owner = Scope.new()
        let _ = Players.respawn(p)
        Engine.characterRemoving(owner,p,|_| {})
        let _ = Marketplace.deliver(1,1,"receipt",1)
        Engine.kick(p,"done")
        dispose(owner)
    }
}"#,
    );
    let out = cli("lint", dir.path(), &["--include-tests", "--json=v1"]);
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let issues = report["diagnostics"].as_array().unwrap();
    assert_eq!(issues.len(), 1, "{report}");
    assert_eq!(issues[0]["code"], "L0006");
    assert_eq!(issues[0]["span"]["line"], 8);
    assert_eq!(issues[0]["facts"]["suspension"]["line"], 7);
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

#[test]
fn provided_only_types_and_services_do_not_become_a_production_runtime() {
    let source = r#"pub fn add(a: int, b: int) -> int { a+b }
test "world" {
    provide { Clock.fixed(1), Players.simulated(), Marketplace.simulated() } {
        let s = Scope.new()
        Engine.playerAdded(s,|p| { Engine.logCustomEvent(p,"arrival",1.0) })
        let p = Players.simulate(42)
        let roster = Engine.getPlayers()
        assert roster.len() == 1
        let v = Engine.vector(1.0,2.0,3.0)
        assert Engine.x(v) == 1.0 && add(1,2) == 3
        assert Engine.bindReceiptHandler(s,|a,b,id,spent| { false }) == Ok(())
        dispose(s)
    }
}
"#;
    let dir = temp_project(
        &MANIFEST.replace("'entropy'", "'entropy','analytics'"),
        source,
    );
    let code = assert_ok(cli("emit", dir.path(), &["--release"]));
    for hook in [
        "newEngine",
        "EngineHandle",
        "task_state",
        "$setTaskHost",
        "spatialKinds",
        "testServiceHost",
        "bindProducts(",
    ] {
        assert!(
            !code.contains(hook),
            "{hook} leaked into pure release module"
        );
    }
    luau_analyze::check_clean("pure_consumer", &code);
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert_ok(cli("test", dir.path(), flags));
    }
    let project = include_str!("../../../tools/studio/recovery/recovery.project.json")
        .replace("module recovery", "module world");
    let path = dir.path();
    std::fs::write(path.join("app.project.json"), project).unwrap();
    assert_ok(support::cli_in(
        path,
        &[
            "build",
            ".",
            "--rojo",
            "app.project.json",
            "-o",
            "out.rbxlx",
            "--release",
        ],
    ));
    let place = path.join("out.rbxlx");
    assert_eq!(luau_analyze::check_rbxlx("provided_place", &place), 2);
    for script in luau_analyze::rbxlx_sources(&place) {
        assert!(!script.contains("newEngine") && !script.contains("EngineHandle"));
    }
}

#[test]
fn locals_and_local_enum_aliases_can_shadow_provider_names() {
    let dir = temp_project(
        MANIFEST,
        r#"
enum StoreKind { Remote(id:int), Local }
type DataStore = StoreKind
test "shadow" {
    provide { Clock.fixed(5) } {
        let Players = [1,2,3]
        assert Players.len() == 3
        let s = DataStore.Remote(7)
        assert s != DataStore.Local
        let Clock = Players.push(4)
        assert Clock.len() == 4
    }
}
test "local affine bindings shadow services too" {
    provide { Clock.fixed(1) } {
        let (Clock, rx) = oneshot<int>()
        let sent = Clock.send(5)
        let received = rx.finish()
        assert sent == Ok(()) && received == Some(5)
        let Players = Scope.new()
        let child = Scope.new()
        Players.own(child)
        dispose(Players)
    }
}
"#,
    );
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert_ok(cli("test", dir.path(), flags));
    }
}

#[test]
fn client_input_uses_typed_keys_non_yielding_callbacks_and_lexical_controls() {
    let client = MANIFEST.replace("server", "client");
    let sample = r#"test "input" { provide { Input.simulated() } {
        let scope = Scope.new()
        let life = Engine.lifetime(scope)
        let buttons = atom(0)
        let result = Engine.bindAction(life,"carry",10,true,[Enum.KeyCode.Q],None,|down| {
            if down { buttons.update(|n| n+1) }
        })
        assert result == Ok(())
        Input.press("carry")
        assert buttons.get() == 1
        Input.detach("carry")
        Input.press("carry")
        assert buttons.get() == 1 && Engine.alive(life)
        assert Engine.create("TextButton", Engine.workspace()) == None
        let edges = atom<Array<bool>>([])
        assert Engine.bindAction(life,"carry",10,true,[Enum.KeyCode.Q],None,|down| {
            edges.update(|xs| xs.push(down))
        }) == Ok(())
        Input.press("carry")
        Input.detach("carry")
        Input.detach("carry")
        assert edges.get() == [true,false]
        dispose(scope)
    } }"#;
    let no_provider = r#"test "no input" {
        let scope = Scope.new()
        let life = Engine.lifetime(scope)
        assert Engine.bindAction(life,"carry",0,false,[Enum.KeyCode.Q],None,|_| {}) == Err("input simulation not provided")
        dispose(scope)
    }"#;
    let dir = temp_project(&client, &format!("{sample}\n{no_provider}"));
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert!(assert_ok(cli("test", dir.path(), flags)).contains("2 tests passed"));
    }
    let module = compile_input(dir.path()).ok().unwrap();
    let code = module.emit(EmitTarget::Tests, None).unwrap();
    luau_analyze::check_clean("input", &code);
    let release = module.emit(EmitTarget::Module, None).unwrap();
    assert!(!release.contains("bindInput") && !release.contains("control.press"));
    for (manifest, src, why) in [
        (MANIFEST.to_owned(), sample.to_owned(), "client crate"),
        (
            client.clone(),
            sample.replace("Input.simulated()", "Clock.fixed(10)"),
            "missing from provide",
        ),
        (client.clone(), sample.replace("Enum.KeyCode.Q", "12"), ""),
        (
            client.clone(),
            sample.replace("if down", "sleep(1) if down"),
            "",
        ),
        (
            client.clone(),
            sample.replace("|down|", "|down, other|"),
            "",
        ),
        (
            client.clone(),
            sample.replace("Input.press(\"carry\")", "Input.press(32)"),
            "String",
        ),
        (
            client.clone(),
            sample.replace(
                "})\n        assert result",
                "},|| { sleep(1) })\n        assert result",
            ),
            "",
        ),
        (
            client.clone(),
            sample.replace(
                "})\n        assert result",
                "},|wrong| {})\n        assert result",
            ),
            "",
        ),
        (client.replace("'writes',", ""), sample.to_owned(), "writes"),
        (client.replace("'reads',", ""), sample.to_owned(), "reads"),
    ] {
        let dir = temp_project(&manifest, &src);
        let out = cli("check", dir.path(), &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains(why),
            "{manifest} {src}: {err}"
        );
    }
}

#[test]
fn standalone_modules_cannot_acknowledge_a_simulated_save() {
    let dir = temp_project(
        MANIFEST,
        r#"
pub fn save() -> Result<(), string> uses yields,io(datastore) {
    Engine.datastoreSet("Saves","User_1","payload")
}
pub fn listen(s:Lifetime) uses reads,writes in no_yield {
    Engine.tagAdded(s,"Chest",|_| {})
}
pub fn products(s:Lifetime) -> Result<(), string> uses reads,writes,io(marketplace) in no_yield {
    Engine.bindReceiptHandler(s,|_,_,_,_| { false })
}
test "only a test gets a store" {
    provide { DataStore.simulated() } { assert save() == Ok(()) }
}
"#,
    );
    for args in [&[][..], &["--release"]] {
        let code = assert_ok(cli("emit", dir.path(), args));
        for marker in [
            "testServiceHost",
            "mockServices",
            "testWorld",
            "deliverReceipt",
            "worldTags",
            "luneRobloxHost",
            "__provide",
        ] {
            assert!(
                !code.contains(marker),
                "standalone module included {marker}"
            );
        }
        luau_analyze::check_clean("unlinked", &code);
        std::fs::write(dir.path().join("unlinked.luau"), code).unwrap();
        std::fs::write(dir.path().join("probe.luau"), r#"
local m = require("./unlinked")
local saved = m.save()
assert(saved.tag == "Err" and string.find(saved.p_0,"requires linked Roblox service: DataStoreService",1,true))
"#).unwrap();
        support::run_lune_in(dir.path(), "probe.luau", &[]);
        assert_ok(cli("test", dir.path(), args));
    }
}
