mod support;

use std::fs;
use support::{assert_ok, cli_in, luau_analyze, write_package};

const CLIENT: &str = r#"
signal changed: fn(bool) uses writes in no_yield;

pub fn controls(app: AppScope, state: atom<bool>) uses reads,writes {
    let life = Engine.lifetime(app)
    let link = changed.connect(|down| { state.set(down) })
    life.own(link)
    let _ = Engine.bindAction(life,"toggle",1,true,[Enum.KeyCode.E],None,
        |down| { changed.emit(down) }, || { Engine.endLifetime(life) })
}

pub fn mount(surface: UiSurface, state: atom<bool>) -> Connection uses reads,writes {
    surface.mount_sized(state,|down,w,h| {
        UiCore.column().max_size(w,h).keyed_rows([1,2],|n| n,|n| {
            UiCore.button(int_text(n)).visible(down).on_click(|| { changed.emit(false) })
        })
    })
}

pub fn resize(emitter: Roblox.ParticleEmitter) uses reads,writes,io(roblox) {
    emitter.setSize(emitter.Size)
}
"#;

const SERVER: &str = r#"
pub fn save() uses reads,writes,yields,io(datastore) {
    for player in Engine.getPlayers() {
        let _ = Engine.datastoreUpdateUser("scores","all",Engine.userId(player),|old| old)
    }
}
"#;

#[test]
fn linked_engine_and_ui_are_strict_under_both_solvers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (realm, capability, source) in [
        ("client", "roblox", CLIENT),
        ("server", "datastore", SERVER),
    ] {
        write_package(
            &root.join(realm),
            &format!("[crate]\nname='app'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields','{capability}']\n"),
            source,
        );
    }
    fs::write(root.join("app.project.json"), r#"{"name":"App","tree":{"$className":"DataModel",
        "ServerScriptService":{
            "App":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module server/app"}},
            "Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap server"}}
        },
        "ReplicatedFirst":{
            "App":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module client/app"}},
            "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap client"}}
        }
    }}"#).unwrap();
    assert_ok(cli_in(
        root,
        &[
            "build",
            "server",
            "--client",
            "client",
            "--rojo",
            "app.project.json",
            "-o",
            "app.rbxlx",
        ],
    ));
    let sources = luau_analyze::rbxlx_sources(&root.join("app.rbxlx"));
    for (name, marker) in [
        ("client", "local ui_host"),
        ("server", "state.playersService ="),
    ] {
        let code = sources.iter().find(|code| code.contains(marker)).unwrap();
        luau_analyze::check_roblox(name, code);
        luau_analyze::check_v2(name, code, true);
    }
    let standalone = assert_ok(cli_in(root, &["emit", "client"]));
    luau_analyze::check_clean("standalone_ui", &standalone);
    luau_analyze::check_v2("standalone_ui", &standalone, false);
}

#[test]
fn standalone_lifetime_handles_optional_cleanup_capture() {
    let source = assert_ok(cli_in(&support::repo(), &["emit", "std/roblox/lifecycle"]));
    luau_analyze::check_clean("lifecycle", &source);
    luau_analyze::check_v2("lifecycle", &source, false);
}
