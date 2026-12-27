mod support;

use std::{fs, process::Command};
use support::{assert_ok, cli_in, luau_analyze, lune_bin, repo, temp_project};

fn linked_client(deps: &str, name: &str) {
    let dir = repo().join("crates/pristine/tests/fixtures/roblox_client");
    let source = fs::read_to_string(dir.join(format!("{name}.pr"))).unwrap();
    let manifest = format!("[crate]\nname='consumer'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes','yields']\n[dependencies]\n{deps}\n");
    let project = temp_project(&manifest, &source);
    let root = project.path();
    assert_ok(cli_in(root, &["resolve", "."]));
    fs::write(root.join("client.project.json"), r#"{"name":"Client","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Consumer":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module consumer"}},
        "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#).unwrap();
    for level in ["0", "1", "2"] {
        let mut args = vec![
            "build",
            ".",
            "--rojo",
            "client.project.json",
            "-o",
            "client.rbxlx",
            "--optimize",
            level,
        ];
        if level != "0" {
            args.push("--release");
        }
        assert_ok(cli_in(root, &args));
        let path = root.join("client.rbxlx");
        assert_eq!(luau_analyze::check_rbxlx(name, &path), 2);
        let source = luau_analyze::rbxlx_sources(&path)
            .into_iter()
            .find(|code| code.contains("local function newEngine("))
            .unwrap();
        assert!(
            !source.contains("testServiceHost")
                && !source.contains("worldTags")
                && !source.contains("input simulation not provided")
                && !source.contains("control.press")
        );
        let module = root.join("client.luau");
        fs::write(&module, source).unwrap();
        let out = assert_ok(
            Command::new(lune_bin())
                .arg("run")
                .arg(dir.join(format!("{name}.luau")))
                .arg(&module)
                .arg(level)
                .output()
                .unwrap(),
        );
        assert_eq!(out.trim(), "confirmed");
    }
}

#[test]
fn streamed_out_instances_end_their_scope_before_reattachment() {
    linked_client("entities = { std = 'roblox/entities' }", "tagged");
}

#[test]
fn logical_actions_install_native_controls_and_rollback_partial_contexts() {
    linked_client("actions = { std = 'roblox/input' }", "actions");
}

#[test]
fn keyed_hud_recovers_from_player_gui_replacement_and_reverses_exits() {
    linked_client("widgets = { std = 'roblox/ui' }", "hud");
}
