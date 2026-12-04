#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use serde_json::json;
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path, process::Command};

const ADAPTER: &str = include_str!("fixtures/host_libraries/adapter.pr");
const NATIVE: &str = include_str!("fixtures/host_libraries/adapter.luau");

fn review(root: &Path, interface: &str) {
    let digest = |text: &str| format!("{:x}", Sha256::digest(text));
    let manifest = json!({"adapter":{
        "interface_sha256":digest(interface),
        "host_library":{"name":"Charm","realm":"client","capability":"writes"},
        "modules":[{"path":"adapter/adapter.luau","sha256":digest(NATIVE),"imports":{},"init_authority":[]}]
    }});
    fs::write(root.join("native-review.json"), manifest.to_string()).unwrap();
}

fn fixture(root: &Path) {
    for (path, name, deps, src) in [
        (
            root.to_owned(),
            "app",
            "[dependencies]\nadapter={path='adapter'}",
            include_str!("fixtures/host_libraries/consumer.pr"),
        ),
        (root.join("adapter"), "adapter", "", ADAPTER),
    ] {
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join("src/lib.pr"), src).unwrap();
        fs::write(path.join("pristine.toml"), format!(
            "[crate]\nname='{name}'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes']\n{deps}\n"
        )).unwrap();
    }
    fs::write(root.join("adapter/adapter.luau"), NATIVE).unwrap();
    review(root, ADAPTER);
    for (file, marker) in [
        ("boot.client", "bootstrap"),
        ("app", "module app"),
        ("adapter", "module adapter"),
    ] {
        fs::write(
            root.join(format!("{file}.luau")),
            format!("-- pristine:{marker}\n"),
        )
        .unwrap();
    }
    let charm = if let Some(installed) = env::var_os("PRISTINE_CHARM_DIR") {
        let src = Path::new(&installed).join("src");
        fs::create_dir(root.join("charm")).unwrap();
        for file in ["init.luau", "system.luau"] {
            fs::copy(src.join(file), root.join("charm").join(file)).unwrap();
        }
        "charm"
    } else {
        fs::write(
            root.join("charm.luau"),
            include_str!("fixtures/host_libraries/charm.luau"),
        )
        .unwrap();
        "charm.luau"
    };
    fs::write(
        root.join("game.client.luau"),
        include_str!("fixtures/host_libraries/game.client.luau"),
    )
    .unwrap();
    fs::write(
        root.join("driver.luau"),
        include_str!("fixtures/host_libraries/driver.luau"),
    )
    .unwrap();
    let place = json!({"name":"host","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Boot":{"$path":"boot.client.luau"},"App":{"$path":"app.luau"},"Adapter":{"$path":"adapter.luau"},
        "Charm":{"$path":charm},"Game":{"$path":"game.client.luau"}
    }}});
    fs::write(root.join("client.project.json"), place.to_string()).unwrap();
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
}

fn success(root: &Path, command: &mut Command) {
    let out = command.current_dir(root).output().unwrap();
    assert!(
        out.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn exercise_place(root: &Path) {
    let xml = fs::read_to_string(root.join("client.rbxlx")).unwrap();
    let place = roxmltree::Document::parse(&xml).unwrap();
    for name in ["App", "Adapter", "Boot", "Game"] {
        let properties = place
            .descendants()
            .find(|p| {
                p.has_tag_name("Properties")
                    && p.children()
                        .any(|n| n.attribute("name") == Some("Name") && n.text() == Some(name))
            })
            .unwrap();
        let source = properties
            .children()
            .find(|n| n.attribute("name") == Some("Source"))
            .unwrap()
            .text()
            .unwrap();
        let code = source.replacen(
            "--!strict\n",
            "--!strict\nlocal game:any, task:any, warn:any, require:any = nil,nil,nil,nil\n",
            1,
        );
        luau_analyze::check(name, &code);
    }
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    success(root, Command::new(lune).args(["run", "driver.luau"]));
}

#[test]
fn game_binds_initialized_library_on_both_rojo_build_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    success(
        root,
        cli().args([
            "build",
            ".",
            "--rojo",
            "client.project.json",
            "-o",
            "client.rbxlx",
        ]),
    );
    exercise_place(root);
    success(
        root,
        cli().args(["emit-tree", ".", "--rojo", "client.project.json"]),
    );
    fs::remove_file(root.join("client.rbxlx")).unwrap();
    let rojo = env::var_os("PRISTINE_ROJO").unwrap_or_else(|| "rojo".into());
    success(
        root,
        Command::new(rojo).args(["build", "client.project.json", "-o", "client.rbxlx"]),
    );
    exercise_place(root);
}

#[test]
fn review_checks_each_native_capability_and_callback_context() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    success(root, cli().args(["check", "."]));
    let report = cli()
        .current_dir(root)
        .args(["guarantees", ".", "--json"])
        .output()
        .unwrap();
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let summary: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    let promises = summary["trusted_native"].as_object().unwrap();
    assert_eq!(promises.len(), 1);
    let evidence = promises.values().next().unwrap()["evidence"]
        .as_str()
        .unwrap();
    assert!(evidence.contains("host-supplied Charm") && evidence.contains("capability writes"));
    for (bad, expected) in [
        (
            format!("{ADAPTER}\nnative fn bypass() uses reads;"),
            "host library capability",
        ),
        (
            ADAPTER.replace(
                "ready: fn() -> bool in no_yield",
                "ready: fn() -> bool in serial",
            ),
            "callback",
        ),
    ] {
        fs::write(root.join("adapter/src/lib.pr"), &bad).unwrap();
        review(root, &bad);
        let out = cli()
            .current_dir(root)
            .args(["check", "."])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(expected), "{err}");
    }
}
