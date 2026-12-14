mod support;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use support::{assert_ok, luau_analyze as analyzer};

fn link(example: &Path, layout: &Path, place: Option<&Path>) -> Output {
    link_profile(example, layout, place, false, "1")
}

fn link_profile(
    example: &Path,
    layout: &Path,
    place: Option<&Path>,
    release: bool,
    level: &str,
) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg(if place.is_some() { "build" } else { "check" })
        .arg(example.join("server"))
        .arg("--client")
        .arg(example.join("client"))
        .arg("--rojo")
        .arg(layout);
    if let Some(place) = place {
        cmd.arg("-o").arg(place).args(["--optimize", level]);
    }
    if release {
        cmd.arg("--release");
    }
    cmd.output().unwrap()
}

#[test]
fn two_client_steering_and_atomic_place_validation() {
    let root = support::repo();
    let example = root.join("examples/dive-steering");
    let scratch = tempfile::tempdir().unwrap();
    let layout = example.join("dive.project.json");
    let output = scratch.path().join("game.rbxlx");
    assert_ok(link(&example, &layout, None));
    let place_driver = root.join("crates/pristine/tests/fixtures/steering/place.luau");
    for release in [false, true] {
        for level in ["0", "1", "2"] {
            assert_ok(link_profile(
                &example,
                &layout,
                Some(&output),
                release,
                level,
            ));
            assert_eq!(analyzer::check_rbxlx("steering", &output), 6);
            let report = support::run_linked_scenario(&output, level, &place_driver);
            assert_eq!(report["result"]["casts"], 4);
            assert_eq!(report["responses"], 2);
            assert_eq!(report["events"][2]["player"], 17);
            assert_eq!(report["events"][4]["player"], 23);
            assert_eq!(report["events"][6]["after_shutdown"], true);
            let loaded = report["loaded"].as_array().unwrap();
            assert_eq!(loaded.len(), 9);
            for [boot, steering, protocol] in loaded.as_chunks::<3>().0 {
                assert!(boot["script"].as_str().unwrap().ends_with(".Boot"));
                assert!(steering["script"].as_str().unwrap().ends_with(".Steering"));
                assert!(protocol["script"].as_str().unwrap().ends_with(".Protocol"));
            }
        }
    }
    let xml = fs::read_to_string(&output).unwrap();

    let original = fs::read_to_string(layout).unwrap();
    let bad = scratch.path().join("bad.project.json");
    for (from, to, why) in [
        (
            "-- pristine:bootstrap client",
            "-- pristine:bootstrap server",
            "multiple bootstrap",
        ),
        (
            "-- pristine:module client/protocol",
            "-- pristine:module protocol",
            "require server/ or client/",
        ),
        (
            "-- pristine:bootstrap client",
            "-- pristine:bootstrap",
            "bootstrap server and bootstrap client",
        ),
        (
            "\"Correction\":",
            "\"MissingCorrection\":",
            "missing Correction",
        ),
        (
            "\"RemoteEvent\"",
            "\"Folder\"",
            "expected exactly one RemoteEvent",
        ),
    ] {
        fs::write(&bad, original.replace(from, to)).unwrap();
        for path in [None, Some(output.as_path())] {
            let out = link(&example, &bad, path);
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success() && error.contains(why), "{error}");
        }
        assert_eq!(fs::read_to_string(&output).unwrap(), xml);
    }

    // Correct marker names in invalid physical locations must still fail linking.
    let mut exposed: serde_json::Value = serde_json::from_str(&original).unwrap();
    let tree = &mut exposed["tree"];
    let server = tree["ServerScriptService"]["Steering"].take();
    let client = tree["ReplicatedFirst"]["Steering"].take();
    tree["ServerScriptService"]["Steering"] = client;
    tree["ReplicatedFirst"]["Steering"] = server;
    fs::write(&bad, exposed.to_string()).unwrap();
    let out = link(&example, &bad, Some(&output));
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("server module steering-server exposed"));
    assert_eq!(fs::read_to_string(output).unwrap(), xml);
}

#[test]
fn overlapping_endpoint_names_require_agreeing_wire_contracts() {
    let root = support::repo().join("examples/dive-steering");
    let tmp = tempfile::tempdir().unwrap();
    for dir in ["server", "client", "protocol", "fork"] {
        let original = root.join(if dir == "fork" { "protocol" } else { dir });
        let copy = tmp.path().join(dir);
        fs::create_dir_all(copy.join("src")).unwrap();
        let mut manifest = fs::read_to_string(original.join("pristine.toml")).unwrap();
        if dir == "client" {
            manifest = manifest.replace("../protocol", "../fork");
        }
        fs::write(copy.join("pristine.toml"), manifest).unwrap();
        fs::copy(original.join("src/lib.pr"), copy.join("src/lib.pr")).unwrap();
    }
    let layout = root.join("dive.project.json");
    assert_ok(link(tmp.path(), &layout, None));
    let fork = tmp.path().join("fork/src/lib.pr");
    let original = fs::read_to_string(&fork).unwrap();
    // Changing only declaration order changes the meaning of the bytes.
    for (before, after) in [
        (
            "x: number, z: number, yaw: number }",
            "z: number, x: number, yaw: number }",
        ),
        ("rate: 10 per 1 s", "rate: 5 per 1 s"),
        ("bytes: 200", "bytes: 184"),
    ] {
        fs::write(&fork, original.replace(before, after)).unwrap();
        let out = link(tmp.path(), &layout, None);
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && message.contains("incompatible wire contracts"),
            "{message}"
        );
    }
}
