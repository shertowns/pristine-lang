#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{project::compile_input, EmitTarget};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/client_adapter/consumer.pr");
const CATALOG: &str = include_str!("../../../std/client/src/lib.pr");

fn project(realm: &str, consumer: &str, catalog: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir_all(root.join("client/src")).unwrap();
    fs::write(
        root.join("client/pristine.toml"),
        include_str!("../../../std/client/pristine.toml"),
    )
    .unwrap();
    fs::write(root.join("client/src/lib.pr"), catalog).unwrap();
    fs::write(root.join("src/lib.pr"), consumer).unwrap();
    fs::write(root.join("pristine.toml"), format!("[crate]\nname='consumer'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes']\n[dependencies]\nclient={{path='client'}}\n")).unwrap();
    dir
}

#[test]
fn rejects_unreviewed_operations_and_incompatible_consumers() {
    for (realm, source, catalog, expected) in [
        ("server", SOURCE.into(), CATALOG.into(), "realm"),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace("workspaceRoot()", "readService()"),
            "E0240",
        ),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace(
                "workspaceRoot() -> ClientNode uses reads",
                "workspaceRoot() -> ClientNode uses writes",
            ),
            "E0240",
        ),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace(
                "camera: Camera, subject: CameraSubject",
                "subject: Camera, subject: CameraSubject",
            ),
            "E0240",
        ),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace("opaque record BasePartHandle", "record BasePartHandle"),
            "E0240",
        ),
        (
            "client",
            SOURCE.replace("partSubject(part)", "partSubject(workspaceRoot())"),
            CATALOG.into(),
            "E0201",
        ),
        (
            "client",
            SOURCE.replace(
                "lookup(name: string) -> Option<BasePart> uses reads",
                "lookup(name: string) -> Option<BasePart>",
            ),
            CATALOG.into(),
            "reads",
        ),
    ] {
        let dir = project(realm, &source, &catalog);
        let result = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["check", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && err.contains(expected),
            "expected {expected}: {err}"
        );
    }
}

fn strict(name: &str, source: &str) {
    luau_analyze::check(name, &source.replacen("--!strict\n", "--!strict\nlocal game, task, require, warn: any = nil :: any, nil :: any, nil :: any, nil :: any\n", 1));
}

#[test]
fn exercises_standalone_and_linked_client_bindings() {
    let dir = project("client", SOURCE, CATALOG);
    let root = dir.path();
    let module = compile_input(root).unwrap_or_else(|e| match e {
        pristine::project::InputError::Source(d) => panic!("{}", d.message),
        pristine::project::InputError::Load(s) => panic!("{s}"),
        _ => panic!("verification failed"),
    });
    let standalone = module.emit(EmitTarget::Module, None).unwrap();
    strict("standalone", &standalone);
    fs::write(root.join("standalone.luau"), standalone).unwrap();
    fs::write(root.join("client.project.json"), r#"{"name":"Client","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Consumer":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module consumer"}},
        "Client":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module client"}},
        "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "build",
            ".",
            "--rojo",
            "client.project.json",
            "-o",
            "client.rbxlx",
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let xml = fs::read_to_string(root.join("client.rbxlx")).unwrap();
    for script in roxmltree::Document::parse(&xml)
        .unwrap()
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        strict("linked", script.text().unwrap());
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let run = Command::new(repo.join("../../tools/.bin/lune"))
        .arg("run")
        .arg(repo.join("tests/fixtures/client_adapter/driver.luau"))
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
