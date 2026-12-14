mod support;

use pristine::{project::compile_input, spatial::Pose, ModelCamera, Value};
use std::fs;
use support::luau_analyze;

const SOURCE: &str = include_str!("fixtures/spatial/camera.pr");

fn project(realm: &str, source: &str) -> tempfile::TempDir {
    support::temp_project(
        &format!("[crate]\nname='camera'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n"),
        source,
    )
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
        let output = support::cli_in(dir.path(), &["check", "."]);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(why),
            "{err}: expected {why}"
        );
    }
}

#[test]
fn linked_camera_override_restores_prior_state_on_each_instance() {
    let dir = project("client", SOURCE);
    fs::write(
        dir.path().join("camera.project.json"),
        r#"{"name":"Camera","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Camera":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module camera"}},
        "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#,
    )
    .unwrap();
    support::assert_ok(support::cli_in(
        dir.path(),
        &[
            "build",
            ".",
            "--rojo",
            "camera.project.json",
            "-o",
            "camera.rbxlx",
        ],
    ));
    assert_eq!(
        luau_analyze::check_rbxlx("camera", &dir.path().join("camera.rbxlx")),
        2
    );
    fs::write(
        dir.path().join("driver.luau"),
        include_str!("fixtures/spatial/camera.luau"),
    )
    .unwrap();
    support::run_lune_in(dir.path(), "driver.luau", &[]);
}
