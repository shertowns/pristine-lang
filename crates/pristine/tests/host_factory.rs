#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const CONFIG: &str = include_str!("fixtures/host_factory/config.pr");

fn success(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn factory_exports_mutable_native_configs_from_module_and_package() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir(path.join("src")).unwrap();
    fs::write(path.join("src/lib.pr"), CONFIG).unwrap();
    fs::write(
        path.join("pristine.toml"),
        "[crate]\nname='settings'\nversion='1.0.0'\nrealm='shared'\n",
    )
    .unwrap();
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/host_factory/driver.luau"),
    )
    .unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    for input in ["src/lib.pr", "."] {
        success(
            Command::new(env!("CARGO_BIN_EXE_pristine"))
                .current_dir(path)
                .args(["emit", input, "-o", "module.luau"]),
        );
        luau_analyze::check(
            "host-factory",
            &fs::read_to_string(path.join("module.luau")).unwrap(),
        );
        success(
            Command::new(&lune)
                .current_dir(path)
                .args(["run", "driver.luau"]),
        );
        fs::remove_file(path.join("module.luau")).unwrap();
    }
}

#[test]
fn ui_and_particle_defaults_assign_to_native_properties() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/native-ui-defaults");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir(path.join("src")).unwrap();
    fs::copy(example.join("defaults.pr"), path.join("src/lib.pr")).unwrap();
    fs::write(path.join("pristine.toml"),
        "[crate]\nname='defaults'\nversion='1.0.0'\nrealm='server'\n").unwrap();
    fs::write(path.join("place.project.json"), r#"{"name":"defaults","tree":{"$className":"DataModel",
        "ServerScriptService":{"Bootstrap":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}},
        "ServerStorage":{"Defaults":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module defaults"}}}
    }}"#).unwrap();
    let cli = || Command::new(env!("CARGO_BIN_EXE_pristine"));
    success(cli().current_dir(path).args(["test", "src/lib.pr"]));
    success(cli().current_dir(path).args(["emit", "src/lib.pr", "-o", "defaults.luau"]));
    success(cli().current_dir(path).args(["build", ".", "--rojo", "place.project.json", "-o", "defaults.rbxlx"]));
    luau_analyze::check("native-ui-defaults", &fs::read_to_string(path.join("defaults.luau")).unwrap());
    let lune = std::env::var_os("PRISTINE_LUNE").map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    for output in ["defaults.luau", "defaults.rbxlx"] {
        success(Command::new(&lune).current_dir(path).arg("run").arg(example.join("smoke.luau")).arg(output));
    }
}

#[test]
fn factory_rejects_unsupported_shapes_producers_and_name_collisions() {
    let ordinary = "fn defaults() -> int { 1 }";
    for (control, export, code) in [
        ("record Tree { children: Array<Tree> } fn defaults() -> Tree { Tree { children: [] } }", "newConfig", "E0240"),
        ("record Node { child: Option<Node> } fn defaults() -> Node { Node { child: None } }", "newConfig", "E0240"),
        ("record Row { count: Option<Option<int>> } fn defaults() -> Row { Row { count: None } }", "newConfig", "E0240"),
        ("fn defaults() -> Option<int> { Some(1) }", "newConfig", "E0240"),
        ("fn defaults() -> Map<string, Option<int>> { Map() }", "newConfig", "E0240"),
        ("opaque record Secret {} fn defaults() -> Array<Secret> { [] }", "newConfig", "E0240"),
        ("resource Token { deinit {} } resource record Kit { token: Token } fn defaults() -> Kit { let token = Token.new(); Kit { token } }", "newConfig", "E0240"),
        ("fn defaults() -> Map<(int,int),int> { Map() }", "newConfig", "E0240"),
        ("fn defaults() -> int uses reads,writes { let n = atom(1); n.get() }", "newConfig", "E0240"),
        ("fn defaults(n: int) -> int { n }", "newConfig", "E0240"),
        ("fn defaults<T>() -> int { 1 }", "newConfig", "E0240"),
        ("pub fn newConfig() -> int { 1 } fn defaults() -> int { 2 }", "newConfig", "E0202"),
        ("pub const newConfig: int = 1; fn defaults() -> int { 2 }", "newConfig", "E0202"),
        ("pub decoder newConfig: int; fn defaults() -> int { 2 }", "newConfig", "E0202"),
        (ordinary, "defaults", "E0202"),
    ] {
        pristine::compile(control).unwrap_or_else(|err| panic!("{control}: {err:?}"));
        let source = format!("{control}\npub factory {export} = defaults;");
        let error = pristine::compile(&source).err().expect(&source);
        assert_eq!(error.code, code, "{source}: {error:?}");
    }

    for (declarations, code) in [
        ("pub factory newConfig = missing;", "E0204"),
        (
            "pub factory newConfig = defaults; pub factory newConfig = defaults;",
            "E0202",
        ),
    ] {
        let source = format!("{ordinary}\n{declarations}");
        let error = pristine::compile(&source).err().expect(&source);
        assert_eq!(error.code, code, "{source}: {error:?}");
    }
}

#[test]
fn factory_producer_must_be_local_even_if_an_import_is_callable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir_all(path.join("provider/src")).unwrap();
    fs::create_dir(path.join("src")).unwrap();
    fs::write(
        path.join("provider/pristine.toml"),
        "[crate]\nname='provider'\nversion='1.0.0'\n",
    )
    .unwrap();
    fs::write(
        path.join("provider/src/lib.pr"),
        "pub fn defaults() -> int { 1 }",
    )
    .unwrap();
    fs::write(
        path.join("pristine.toml"),
        "[crate]\nname='consumer'\nversion='1.0.0'\n[dependencies]\nprovider={path='provider'}\n",
    )
    .unwrap();
    let consumer = path.join("src/lib.pr");
    let source = "use provider::defaults; fn localDefaults() -> int { defaults() }";
    fs::write(
        &consumer,
        format!("{source}\npub factory newConfig = localDefaults;"),
    )
    .unwrap();
    let mut check = Command::new(env!("CARGO_BIN_EXE_pristine"));
    check.current_dir(path).args(["check", "."]);
    success(&mut check);

    fs::write(
        &consumer,
        format!("{source}\npub factory newConfig = defaults;"),
    )
    .unwrap();
    let output = check.output().unwrap();
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && diagnostic.contains("E0204"),
        "{diagnostic}"
    );
}
