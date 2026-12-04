#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use pristine::{project::compile_input, spatial::Pose, ModelCamera, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/spatial/camera.pr");

fn project(realm: &str, source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/lib.pr"), source).unwrap();
    fs::write(dir.path().join("pristine.toml"),format!("[crate]\nname='camera'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n")).unwrap();
    dir
}

#[test]
fn reference_samples_the_live_camera_and_restores_it_on_close() {
    let dir = project("client", SOURCE);
    let module = compile_input(dir.path()).ok().unwrap();
    let camera = ModelCamera::new("Track", Pose::default());
    module.queue_model_frame(true, 0.01).unwrap();
    assert_eq!(
        module.run("diveCamera", &[Value::Number(12.)]).unwrap(),
        Value::Int(7)
    );
    module.set_model_camera(Some(camera.clone()));
    module.queue_model_frame(true, 0.25).unwrap();
    assert_eq!(
        module.run("diveCamera", &[Value::Number(12.)]).unwrap(),
        Value::Int(7)
    );
    assert_eq!(camera.snapshot(), ("Track".into(), Pose::default()));
    module.queue_model_frame(true, 0.01).unwrap();
    assert_eq!(
        module
            .run("diveCamera", &[Value::Number(12.)])
            .unwrap_err()
            .code,
        "R0002"
    );
    assert_eq!(camera.snapshot(), ("Track".into(), Pose::default()));
}

#[test]
fn camera_requires_client_authority_and_a_frame_safe_pose_provider() {
    for (realm, source, why) in [
        (
            "client",
            SOURCE.replace("uses reads,writes,yields", "uses writes,yields"),
            "reads",
        ),
        (
            "client",
            SOURCE.replace("cameraPose(target.get() + dt)", "42"),
            "E0201",
        ),
        (
            "client",
            SOURCE.replace(
                "cameraPose(target.get() + dt)",
                "sleep(dt); cameraPose(target.get() + dt)",
            ),
            "yields",
        ),
        ("server", SOURCE.into(), "client crate"),
        ("shared", SOURCE.into(), "client crate"),
    ] {
        let dir = project(realm, &source);
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["check", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(why),
            "{err}: expected {why}"
        );
    }
}

#[test]
fn linked_camera_override_restores_prior_state_on_each_instance() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = project("client", SOURCE);
    fs::write(
        dir.path().join("camera.project.json"),
        r#"{"name":"Camera","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Camera":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module camera"}},
        "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#,
    )
    .unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "build",
            ".",
            "--rojo",
            "camera.project.json",
            "-o",
            "camera.rbxlx",
        ])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let xml = fs::read_to_string(dir.path().join("camera.rbxlx")).unwrap();
    for script in roxmltree::Document::parse(&xml)
        .unwrap()
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        luau_analyze::check(
            "camera",
            &script.text().unwrap().replacen(
                "--!strict\n",
                "--!strict\nlocal game, task, require, warn: any = nil :: any, nil :: any, nil :: any, nil :: any\n",
                1,
            ),
        );
    }
    fs::write(
        dir.path().join("driver.luau"),
        include_str!("fixtures/spatial/camera.luau"),
    )
    .unwrap();
    let run = Command::new(root.join("tools/.bin/lune"))
        .args(["run", "driver.luau"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
