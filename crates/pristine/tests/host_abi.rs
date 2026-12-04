use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const HOLD: &str = include_str!("fixtures/host_abi/hold.pr");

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

fn definition<'a>(manifest: &'a Value, shape: &Value) -> &'a Value {
    let name = shape["ref"].as_str().expect("expected nominal reference");
    manifest["definitions"].get(name).expect(name)
}

fn field<'a>(record: &'a Value, name: &str, key: &str) -> &'a Value {
    assert_eq!(record["kind"], "record");
    let field = record["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap();
    assert_eq!(field["key"], key);
    field.get("type").unwrap()
}

#[test]
fn manifest_describes_emitted_host_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("hold.pr"), HOLD).unwrap();
    let bytes = success(cli(path, &["host-abi", "hold.pr", "--json"]));
    let manifest: Value = serde_json::from_slice(&bytes).unwrap();
    let api = &manifest["exports"];

    let held = &api["held"];
    assert_eq!(held["kind"], "function");
    assert_eq!(held["parameters"][0]["name"], "hold");
    let input = definition(&manifest, &held["parameters"][0]["type"]);
    assert_eq!(input["brand"], "module-instance");
    field(input, "finds", "f_finds");
    let rows = &held["result"];
    assert_eq!(rows["kind"], "array");
    assert_eq!(rows["indexBase"], 1);
    assert_eq!(rows["dense"], true);
    assert_eq!(rows["mutability"], "mutable-or-frozen");
    let row = definition(&manifest, &rows["item"]);
    assert_eq!(row["mutability"], "readonly");
    for (name, key, kind) in [
        ("asset", "f_asset", "string"),
        ("tier", "f_tier", "int"),
        ("displayName", "f_displayName", "string"),
        ("rarity", "f_rarity", "string"),
    ] {
        assert_eq!(field(row, name, key)["kind"], kind);
    }

    let checked = definition(&manifest, &api["fresh"]["result"]);
    assert_eq!(checked["mutability"], "readonly");
    assert_eq!(field(checked, "flagged", "f_flagged")["none"], "nil");
    assert_eq!(api["flag"]["result"]["kind"], "optional");
    assert_eq!(api["flag"]["result"]["boxed"], false);
    assert_eq!(api["flag"]["result"]["value"]["kind"], "bool");
    assert_eq!(api["flag"]["result"]["none"], "nil");

    let factory = &api["newHold"];
    assert_eq!(factory["kind"], "factory");
    let writable = definition(&manifest, &factory["result"]);
    assert_eq!(writable["brand"], "none");
    assert_eq!(writable["mutability"], "writable");
    let rows = field(writable, "finds", "finds");
    assert_eq!(rows["mutability"], "writable");
    let row = definition(&manifest, &rows["item"]);
    assert_eq!(row["mutability"], "writable");
    assert_eq!(field(row, "asset", "asset")["kind"], "string");

    let decoder = &api["decodeFind"];
    assert_eq!(decoder["kind"], "decoder");
    let raw = definition(&manifest, &decoder["parameters"][0]["type"]);
    assert_eq!(raw["brand"], "none");
    field(raw, "asset", "asset");
    assert_eq!(decoder["result"]["kind"], "optional");
    assert_eq!(decoder["result"]["none"], "nil");
    let decoded_shape = &decoder["result"]["value"];
    assert!(decoded_shape["ref"].as_str().unwrap().ends_with("@decoded"));
    let decoded = definition(&manifest, decoded_shape);
    assert_eq!(decoded["brand"], "module-instance");
    assert_eq!(decoded["mutability"], "readonly");
    field(decoded, "asset", "f_asset");
    assert_eq!(api["CAPACITY"]["kind"], "constant");
    assert!(api.get("defaults").is_none());

    fs::write(path.join("abi.json"), bytes).unwrap();
    fs::write(
        path.join("driver.luau"),
        include_str!("fixtures/host_abi/driver.luau"),
    )
    .unwrap();
    success(cli(path, &["emit", "hold.pr", "-o", "module.luau"]));
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    success(
        Command::new(lune)
            .current_dir(path)
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn project_snapshot_tracks_public_names_and_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::create_dir(path.join("src")).unwrap();
    fs::create_dir_all(path.join("library/src")).unwrap();
    fs::write(
        path.join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nlibrary={path='library'}\n",
    )
    .unwrap();
    fs::write(
        path.join("library/pristine.toml"),
        "[crate]\nname='library'\nversion='1.0.0'\n",
    )
    .unwrap();
    fs::write(
        path.join("library/src/lib.pr"),
        "pub fn helper() -> int { 2 }",
    )
    .unwrap();
    let project = format!("use library::helper;\n{HOLD}\npub fn limit() -> int {{ helper() }}");
    let file = path.join("src/lib.pr");
    fs::write(&file, &project).unwrap();

    let generate = || success(cli(path, &["host-abi", "."]));
    let bytes = generate();
    assert_eq!(bytes, generate());
    let manifest: Value = serde_json::from_slice(&bytes).unwrap();
    let exports = manifest["exports"].as_object().unwrap();
    assert_eq!(exports.len(), 9);
    assert!(exports.contains_key("limit"));
    assert!(!exports.contains_key("helper") && !exports.contains_key("defaults"));
    // Deliberately change whitespace so a byte-by-byte snapshot comparison would fail.
    fs::write(path.join("snapshot.json"), format!("\n{}\n", manifest)).unwrap();
    let check = || cli(path, &["host-abi", ".", "--check", "snapshot.json"]);
    success(check());

    let moved = project
        .replace(
            "record Find",
            "record Private { ignored: int }\n\nrecord Find",
        )
        .replace("pub const CAPACITY: int = 2;", "")
        + "\npub const CAPACITY: int = 2;";
    fs::write(&file, &moved).unwrap();
    success(check());

    for changed in [
        moved.replace("fn held(", "fn stored("),
        moved
            .replace("asset:", "item:")
            .replace("row.asset", "row.item"),
    ] {
        fs::write(&file, &changed).unwrap();
        generate(); // The altered API must still compile.
        assert!(!check().status.success(), "public ABI drift accepted");
    }
}

#[test]
fn manifest_distinguishes_failure_pairs_inout_and_decoder_limits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(
        path.join("calls.pr"),
        r#"
        record Inventory { counts: Map<bytes,int> }
        pub decoder decodeCounts: Map<bytes,int> max_entries 3;
        pub decoder decodeInventory: Inventory;
        pub fn share(a: inout int, b: int) -> int uses fails { div_floor[a, b] }
    "#,
    )
    .unwrap();
    let manifest: Value =
        serde_json::from_slice(&success(cli(path, &["host-abi", "calls.pr"]))).unwrap();
    let exports = &manifest["exports"];
    let share = &exports["share"];
    assert_eq!(share["returns"], "failure-pair");
    let input = &share["parameters"][0]["type"];
    assert_eq!(input["kind"], "inout");
    assert_eq!(input["getResult"]["kind"], "int");
    assert_eq!(input["setParameter"]["kind"], "int");
    assert_eq!(
        exports["decodeCounts"]["parameters"][0]["type"]["maxEntries"],
        3
    );
    let raw = definition(
        &manifest,
        &exports["decodeInventory"]["parameters"][0]["type"],
    );
    assert_eq!(field(raw, "counts", "counts")["maxEntries"], 2000);

    for (saved, diagnostic) in [
        ("{", "saved.json"),
        (r#"{"format":"old"}"#, "expected pristine-host-abi-v1"),
        (
            r#"{"format":"pristine-host-abi-v1","exports":[]}"#,
            "invalid ABI exports",
        ),
    ] {
        fs::write(path.join("saved.json"), saved).unwrap();
        let output = cli(path, &["host-abi", "calls.pr", "--check", "saved.json"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(diagnostic));
    }
}
