mod support;

use serde_json::json;
use std::{fs, path::Path};
use support::{assert_ok, cli_in, luau_analyze, repo, run_linked_scenario, write_package};

fn prepare(root: &Path, name: &str) -> std::path::PathBuf {
    let fixtures = repo().join("crates/pristine/tests/fixtures").join(name);
    let alias = if name == "prediction" {
        "predict"
    } else {
        "syncing"
    };
    for part in ["client", "server", "protocol"] {
        let source = fs::read_to_string(fixtures.join(format!("{part}.pr"))).unwrap();
        let (realm, caps) = match part {
            "server" => ("server", "['reads','writes','yields','remotes']"),
            "client" => ("client", "['reads','writes','yields','remotes','entropy']"),
            _ => ("shared", "[]"),
        };
        let mut manifest = format!("[crate]\nname='relay-{part}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities={caps}\n[dependencies]\n{alias} = {{ std = 'roblox/{name}' }}\n");
        if realm != "shared" {
            manifest.push_str(&format!("protocol = {{ path = '../protocol' }}\ntransport = {{ std = 'roblox/{name}_{realm}' }}\n"));
        }
        write_package(&root.join(part), &manifest, &source);
    }
    let template = include_str!("../../../examples/reef-relay/relay.project.json")
        .replace("Paddle", "PristineReady")
        .replace("Position", "PristineReplica");
    let mut project: serde_json::Value = serde_json::from_str(&template).unwrap();
    if name == "prediction" {
        project["tree"]["ReplicatedStorage"]["Remotes"]["PristineCommand"] =
            json!({"$className":"RemoteEvent"});
    }
    fs::write(root.join("test.project.json"), project.to_string()).unwrap();
    for realm in ["server", "client"] {
        assert_ok(cli_in(root, &["resolve", realm]));
        assert_ok(cli_in(root, &["check", realm]));
        for args in [vec!["emit", realm], vec!["emit", realm, "--release"]] {
            luau_analyze::check_clean(&format!("{name}_{realm}"), &assert_ok(cli_in(root, &args)));
        }
    }
    fixtures
}

fn check_scenarios(
    name: &str,
    auto: (serde_json::Value, usize, usize),
    delayed: (serde_json::Value, usize, usize),
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixtures = prepare(root, name);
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
            assert_eq!(luau_analyze::check_rbxlx(name, &path), 6);
            let immediate = run_linked_scenario(&path, level, &fixtures.join("auto.luau"));
            assert_eq!(immediate["result"], auto.0);
            assert_eq!(immediate["requests"], auto.1);
            assert_eq!(immediate["responses"], auto.2);
            assert_eq!(immediate["omitted"], 0);
            let queued = run_linked_scenario(&path, level, &fixtures.join("queued.luau"));
            assert_eq!(queued["result"], delayed.0);
            assert_eq!(queued["schedule"]["pending"], 0);
            assert_eq!(queued["requests"], delayed.1);
            assert_eq!(queued["responses"], delayed.2);
            let mut reports = vec![
                immediate["events"].clone(),
                queued["schedule"]["actions"].clone(),
            ];
            if name == "replica" {
                let sessions = run_linked_scenario(&path, level, &fixtures.join("sessions.luau"));
                assert_eq!(sessions["result"], json!({"wallet":15,"gear":52}));
                assert_eq!(sessions["requests"], 3);
                assert_eq!(sessions["responses"], 7);
                assert_eq!(sessions["schedule"]["pending"], 0);
                assert_eq!(sessions["omitted"], 0);
                reports.push(sessions["schedule"]["actions"].clone());
            } else if name == "prediction" {
                let timing = run_linked_scenario(&path, level, &fixtures.join("timing.luau"));
                assert_eq!(timing["result"], json!({"confirmed":3,"rejoined":50}));
                assert_eq!(timing["requests"], 10);
                assert_eq!(timing["responses"], 6);
                assert_eq!(timing["schedule"]["pending"], 0);
                assert_eq!(timing["omitted"], 0);
                reports.push(timing["schedule"]["actions"].clone());
            }
            let trace: Vec<_> = reports
                .iter()
                .flat_map(|events| events.as_array().unwrap())
                .collect();
            let previous =
                baseline.get_or_insert_with(|| trace.iter().copied().cloned().collect::<Vec<_>>());
            assert_eq!(previous.len(), trace.len());
            for (i, (a, b)) in previous.iter().zip(trace).enumerate() {
                assert_eq!(a, b, "{name} release={release}, level={level}, event={i}");
            }
        }
    }
}

#[test]
fn linked_owner_streams_recover_loss_and_reconnect_without_crossing_sessions() {
    check_scenarios(
        "replica",
        (json!({"reloaded":6,"other":90}), 45, 7),
        (json!({"rejoined":30,"other":20}), 10, 11),
    );
}

#[test]
fn linked_predictions_replay_unconfirmed_inputs_and_guard_authoritative_rounds() {
    check_scenarios(
        "prediction",
        (json!({"corrected":5,"other":33}), 11, 9),
        (json!({"replayed":12,"controller":13,"round":80}), 12, 9),
    );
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
    prepare(root, "prediction");
    for endpoint in ["PristineReplica", "PristineReady", "PristineCommand"] {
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
