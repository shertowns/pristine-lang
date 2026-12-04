use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const CONTROLS: &str = include_str!("fixtures/host_config/controls.pr");

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn field<'a>(record: &'a Value, key: &str) -> &'a Value {
    record["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == key)
        .unwrap()
}

#[test]
fn config_is_a_cached_writable_value_in_standalone_and_linked_modules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir(path.join("src")).unwrap();
    fs::write(path.join("src/lib.pr"), CONTROLS).unwrap();
    fs::write(
        path.join("pristine.toml"),
        "[crate]\nname='controls'\nversion='1.0.0'\nrealm='shared'\n",
    )
    .unwrap();
    for consumer in ["writer.luau", "reader.luau"] {
        fs::write(
            path.join(consumer),
            "return require('./module').DIVE_CONTROLS",
        )
        .unwrap();
    }
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/host_config/driver.luau"),
    )
    .unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    for input in ["src/lib.pr", "."] {
        success(cli(path, &["emit", input, "-o", "emitted.luau"]));
        // Supply Roblox globals in each module environment so Lune itself resolves and caches the modules.
        let emitted = fs::read_to_string(path.join("emitted.luau")).unwrap();
        let module = format!("getfenv().Enum = require('@lune/roblox').Enum\n{emitted}");
        fs::write(path.join("module.luau"), &module).unwrap();
        fs::write(path.join("independent.luau"), &module).unwrap();
        success(
            Command::new(&lune)
                .current_dir(path)
                .args(["run", "driver.luau"])
                .output()
                .unwrap(),
        );

        let abi: Value = serde_json::from_slice(&success(cli(path, &["host-abi", input]))).unwrap();
        let config = &abi["exports"]["DIVE_CONTROLS"];
        assert_eq!(config["kind"], "config");
        assert_eq!(config["initialization"], "module");
        assert!(config.get("parameters").is_none() && config.get("result").is_none());
        let factory = &abi["exports"]["newDefaults"];
        assert_eq!(factory["kind"], "factory");
        let definition = |shape: &Value| &abi["definitions"][shape["ref"].as_str().unwrap()];
        for (shape, fresh) in [(&config["type"], false), (&factory["result"], true)] {
            let record = definition(shape);
            let bindings = &field(record, "bindings")["type"];
            let binding = definition(&bindings["value"]);
            let keys = &field(binding, "keys")["type"];
            for table in [record, bindings, binding, keys] {
                assert_eq!(table["brand"], "none");
                assert_eq!(table["mutability"], "writable");
                assert_eq!(table["fresh"] == true, fresh);
            }
            assert_eq!(bindings["kind"], "map");
            assert_eq!(keys["kind"], "array");
            assert_eq!(keys["item"]["name"], "KeyCode");
            assert_eq!(keys["item"]["typeof"], "EnumItem");
            assert_eq!(field(binding, "alternate")["absent"], "omitted");
        }
    }
}

#[test]
fn config_alias_is_host_only_and_requires_a_valid_producer() {
    for (control, invalid) in [
        (
            "fn defaults() -> int { 1 }",
            "pub fn leak() -> int { DIVE_CONTROLS }",
        ),
        (
            "fn defaults() -> int { 1 }",
            "pub fn leak() -> int { DIVE_CONTROLS() }",
        ),
        (
            "fn defaults() -> int { 1 }",
            "pub factory DIVE_CONTROLS = defaults;",
        ),
        (
            "fn defaults() -> int { 1 }",
            "pub config DIVE_CONTROLS = defaults;",
        ),
        (
            "fn defaults() -> int uses reads,writes { let n = atom(1); n.get() }",
            "",
        ),
        ("fn defaults(x: int) -> int { x }", ""),
        ("fn defaults() -> Option<int> { Some(1) }", ""),
        ("fn other() -> int { 1 }", ""),
    ] {
        pristine::compile(control).unwrap();
        let source = format!("{control}\npub config DIVE_CONTROLS = defaults;\n{invalid}");
        assert!(pristine::compile(&source).is_err(), "accepted {source}");
    }

    let measured = "pub config radius: number<studs> where 0 < self && self <= 100 = 24 <studs> doc \"Radius.\";";
    pristine::compile(&format!(
        "{CONTROLS}\n{measured}\npub fn range() -> number<studs> {{ radius() }}"
    ))
    .unwrap();
}

#[test]
fn consumer_cannot_import_host_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir(path.join("src")).unwrap();
    fs::create_dir_all(path.join("provider/src")).unwrap();
    fs::write(
        path.join("pristine.toml"),
        "[crate]\nname='consumer'\nversion='1.0.0'\n[dependencies]\nprovider={path='provider'}\n",
    )
    .unwrap();
    fs::write(
        path.join("provider/pristine.toml"),
        "[crate]\nname='provider'\nversion='1.0.0'\n",
    )
    .unwrap();
    fs::write(
        path.join("provider/src/lib.pr"),
        format!("{CONTROLS}\npub fn available() -> bool {{ true }}"),
    )
    .unwrap();
    let file = path.join("src/lib.pr");
    let valid = "use provider::available; pub fn probe() -> bool { available() }";
    fs::write(&file, valid).unwrap();
    success(cli(path, &["check", "."]));
    fs::write(file, format!("use provider::DIVE_CONTROLS;\n{valid}")).unwrap();
    let result = cli(path, &["check", "."]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("DIVE_CONTROLS"));
}
