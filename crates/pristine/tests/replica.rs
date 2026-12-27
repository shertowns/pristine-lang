mod support;

use serde_json::json;
use std::{fs, path::Path};
use support::{assert_ok, cli_in, luau_analyze, repo, run_linked_scenario, write_package};

fn prepare(root: &Path) {
    for (name, source) in [
        ("client", include_str!("fixtures/replica/client.pr")),
        ("server", include_str!("fixtures/replica/server.pr")),
        ("protocol", include_str!("fixtures/replica/protocol.pr")),
    ] {
        let client = "['reads','writes','yields','remotes','entropy']";
        let server = "['reads','writes','yields','remotes']";
        let (realm, caps) = match name {
            "server" => ("server", server),
            "client" => ("client", client),
            _ => ("shared", "[]"),
        };
        let mut manifest = format!("[crate]\nname='relay-{name}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities={caps}\n[dependencies]\nsyncing = {{ std = 'roblox/replica' }}\n");
        if realm != "shared" {
            manifest.push_str(&format!("protocol = {{ path = '../protocol' }}\ntransport = {{ std = 'roblox/replica_{name}' }}\n"));
        }
        write_package(&root.join(name), &manifest, source);
    }
    let project = include_str!("../../../examples/reef-relay/relay.project.json")
        .replace("Paddle", "PristineReady")
        .replace("Position", "PristineReplica");
    fs::write(root.join("test.project.json"), project).unwrap();
    for realm in ["server", "client"] {
        assert_ok(cli_in(root, &["resolve", realm]));
        assert_ok(cli_in(root, &["check", realm]));
    }
}

#[test]
fn linked_owner_streams_recover_loss_and_reconnect_without_crossing_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    let fixtures = repo().join("crates/pristine/tests/fixtures/replica");
    let mut baseline = None;
    for release in [false, true] {
        for level in ["0", "1", "2"] {
            let mut args = vec![
                "build",
                "server",
                "--client",
                "client",
                "--rojo",
                "test.project.json",
                "-o",
                "rep.rbxlx",
                "--optimize",
                level,
            ];
            if release {
                args.push("--release");
            }
            assert_ok(cli_in(root, &args));
            let path = root.join("rep.rbxlx");
            assert_eq!(luau_analyze::check_rbxlx("replica", &path), 6);
            let immediate = run_linked_scenario(&path, level, &fixtures.join("auto.luau"));
            assert_eq!(immediate["result"], json!({"reloaded":6,"other":90}));
            assert_eq!(immediate["requests"], 45);
            assert_eq!(immediate["responses"], 7);
            assert_eq!(immediate["omitted"], 0);
            let queued = run_linked_scenario(&path, level, &fixtures.join("queued.luau"));
            assert_eq!(queued["result"], json!({"rejoined":30,"other":20}));
            assert_eq!(queued["schedule"]["pending"], 0);
            assert_eq!(queued["requests"], 10);
            assert_eq!(queued["responses"], 11);
            let trace = (&immediate["events"], &queued["schedule"]["actions"]);
            let trace = json!(trace);
            assert_eq!(baseline.get_or_insert_with(|| trace.clone()), &trace);
        }
    }
}

#[test]
fn placement_requires_events_only_for_reachable_transport_functions() {
    // All the endpoint templates (and the bundle's own tests) are available
    // but no transport call is reachable from this root.
    let project = support::temp_project(
        "[crate]\nname='consumer'\nversion='1.0.0'\nrealm='server'\ncapabilities=[]\n[dependencies]\ntransport={std='roblox/replica_server'}\n",
        "pub fn f()->int {1}",
    );
    let root = project.path();
    let template = include_str!("../../../tools/studio/recovery/recovery.project.json")
        .replace("module recovery", "module consumer");
    fs::write(root.join("unused.project.json"), template).unwrap();
    assert_ok(cli_in(root, &["resolve", "."]));
    assert_ok(cli_in(
        root,
        &[
            "build",
            ".",
            "--rojo",
            "unused.project.json",
            "-o",
            "unused.rbxlx",
        ],
    ));
    assert_eq!(
        luau_analyze::check_rbxlx("unused", &root.join("unused.rbxlx")),
        2
    );

    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    prepare(root);
    for endpoint in ["PristineReplica", "PristineReady"] {
        let template = fs::read_to_string(root.join("test.project.json")).unwrap();
        fs::write(
            root.join("missing.project.json"),
            template.replace(endpoint, "Other"),
        )
        .unwrap();
        let out = cli_in(
            root,
            &[
                "build",
                "server",
                "--client",
                "client",
                "--rojo",
                "missing.project.json",
                "-o",
                "bad.rbxlx",
            ],
        );
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(&format!("missing {endpoint}")));
        assert!(!root.join("bad.rbxlx").exists());
    }
}
