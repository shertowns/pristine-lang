#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const CONFIG: &str = r#"
record Zone { modelName: string, holdSeconds: number }
record Settings { zone: Zone }
pub const HOLD_SECONDS: number = 3.0
pub const SETTINGS: Settings = Settings { zone: Zone { modelName: "SurfaceZone", holdSeconds: 3.0 } };
const PRIVATE: string = "local";
pub fn model() -> string { SETTINGS.zone.modelName }
"#;

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn package(path: &Path, name: &str, deps: &str, source: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(
        path.join("pristine.toml"),
        format!("[crate]\nname='{name}'\nversion='1.0.0'\n[dependencies]\n{deps}"),
    )
    .unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
}

fn cli(path: &Path, command: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn standalone_constants_expose_deeply_frozen_named_fields_to_luau() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let input = path.join("settings.pr");
    fs::write(&input, CONFIG).unwrap();
    assert_eq!(
        success(cli(&input, "run", &["model"])).trim(),
        "SurfaceZone"
    );
    let emitted = success(cli(&input, "emit", &[]));
    luau_analyze::check("constants", &emitted);
    fs::write(path.join("settings.luau"), emitted).unwrap();
    fs::create_dir(path.join("src")).unwrap();
    fs::write(path.join("src/lib.pr"), CONFIG).unwrap();
    fs::write(
        path.join("pristine.toml"),
        "[crate]\nname='settings'\nversion='1.0.0'\nrealm='client'",
    )
    .unwrap();
    fs::write(path.join("settings.project.json"), r#"{
        "name":"Settings",
        "tree":{"$className":"DataModel","ReplicatedFirst":{
            "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}},
            "Settings":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module settings"}}
        }}
    }"#).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(path)
            .args([
                "build",
                ".",
                "--rojo",
                "settings.project.json",
                "-o",
                "settings.rbxlx",
            ])
            .output()
            .unwrap(),
    );
    fs::write(path.join("driver.luau"), r#"
local place = require("@lune/roblox").deserializePlace(require("@lune/fs").readFile("settings.rbxlx"))
local linked = require("@lune/luau").load(place.ReplicatedFirst.Settings.Source, {
    environment = {game = {}, task = require("@lune/task")}, injectGlobals = true
})()
for _, config in {require("./settings"), linked} do
assert(config.HOLD_SECONDS == 3 and config.PRIVATE == nil)
assert(config.SETTINGS.zone.modelName == "SurfaceZone" and config.SETTINGS.zone.holdSeconds == 3)
assert(table.isfrozen(config.SETTINGS) and table.isfrozen(config.SETTINGS.zone))
assert(config.SETTINGS.zone.f_modelName == nil)
assert(config.model() == config.SETTINGS.zone.modelName)
end
"#).unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    success(
        Command::new(std::env::var_os("PRISTINE_LUNE").unwrap_or(lune.into_os_string()))
            .current_dir(path)
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn packages_import_constants_as_values() {
    let dir = tempfile::tempdir().unwrap();
    package(&dir.path().join("settings"), "settings", "", CONFIG);
    package(
        dir.path(),
        "app",
        "settings={path='settings'}",
        r#"
use settings::HOLD_SECONDS;
use settings::SETTINGS;
pub fn read()->number { let settings = SETTINGS; settings.zone.holdSeconds + HOLD_SECONDS }
pub fn shadow(HOLD_SECONDS: int)->int { HOLD_SECONDS }
"#,
    );
    for backend in ["reference", "lune"] {
        assert_eq!(
            success(cli(dir.path(), "run", &["read", "--backend", backend])).trim(),
            "6"
        );
        assert_eq!(
            success(cli(
                dir.path(),
                "run",
                &["shadow", "12", "--backend", backend]
            ))
            .trim(),
            "12"
        );
    }
    assert!(!success(cli(dir.path(), "emit", &[])).contains("[\"SETTINGS\"] = "));
    fs::write(dir.path().join("src/lib.pr"), "use settings::PRIVATE;").unwrap();
    assert!(String::from_utf8_lossy(&cli(dir.path(), "check", &[]).stderr).contains("private"));
}

#[test]
fn constants_require_checked_complete_literal_values() {
    for source in [
        "const X: number = true",
        "const X: number = value() fn value()->number { 3.0 }",
        "record Zone { x: int } const X: Zone = Zone {}",
        "record Zone { x: int } const X: Zone = Zone { x: false }",
        "record Zone { x: int } const X: Zone = Zone { x: 1, x: 2 }",
        "const X: int = 0 pub fn X() {}",
        "const X: int = 0 const X: int = 1",
        "const X: int = 1 fn bad() { X = 2; }",
        "const X: int = 1 fn bad() -> int { X() }",
        "const X: i32 = 2147483648",
        "opaque record Secret {} const S: Secret = Secret {}",
    ] {
        assert!(pristine::compile(source).is_err(), "{source}");
    }
}
