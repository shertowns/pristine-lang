use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("../../../examples/durable-purchase/src/lib.pr");
const SCHEMA: &str = include_str!("../../../examples/durable-purchase/accounts.json");

#[test]
fn historical_replay_and_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let project = root.join("examples/durable-purchase");
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("emit")
        .arg(&project)
        .arg("--store")
        .arg(project.join("accounts.json"))
        .arg("--optimize")
        .arg("2")
        .arg("-o")
        .arg(dir.path().join("purchase.luau"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for (name, body) in [
        ("offline.luau", include_str!("fixtures/store/offline.luau")),
        (
            "acceptance.luau",
            include_str!("fixtures/store/acceptance.luau"),
        ),
    ] {
        fs::write(dir.path().join(name), body).unwrap();
    }
    for (tool, args) in [
        (
            "luau-analyze",
            vec!["acceptance.luau", "offline.luau", "purchase.luau"],
        ),
        ("lune", vec!["run", "acceptance.luau"]),
    ] {
        let run = Command::new(root.join("tools/.bin").join(tool))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{tool}: {}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn rejects_impure_callbacks_and_ambiguous_schema_ids() {
    for name in ["purchase", "migrate", "initial"] {
        let needle = SOURCE
            .lines()
            .find(|line| line.starts_with(&format!("pub fn {name}(")))
            .unwrap();
        let body = needle.find('{').unwrap();
        let changed = SOURCE.replace(
            needle,
            &format!("{} uses io(analytics) {}", &needle[..body], &needle[body..]),
        );
        let mut module = pristine::compile(&changed).unwrap();
        assert!(
            module.bind_store(SCHEMA).unwrap_err().contains("pure"),
            "{name}"
        );
    }
    let hidden = SOURCE.replace(
        "fn authorize(item: string, balance: int) -> bool {",
        "fn authorize(item: string, balance: int) -> bool uses io(analytics) {",
    );
    assert_eq!(pristine::compile(&hidden).err().unwrap().code, "E0222");
    let mut m = pristine::compile(SOURCE).unwrap();
    for invalid in [
        SCHEMA.replace("\"Outcome.Conflict\": 51", "\"Outcome.Conflict\": 42"),
        SCHEMA.replace("\"Account.counts\": 20", "\"Account.counts\": 10"),
        SCHEMA.replace("\"1\": \"migrate\"", ""),
        SCHEMA.replace("Outcome.Granted.balance", "Outcome.Granted.missing"),
    ] {
        assert!(m.bind_store(&invalid).is_err());
    }
}

fn wallet_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/durable-purchase");
    for name in [
        "pristine.toml",
        "schema.lock.json",
        "accounts.json",
        "wallet-v1.json",
        "src/lib.pr",
        "purchase.project.json",
    ] {
        fs::copy(example.join(name), root.join(name)).unwrap();
    }
    dir
}

#[test]
fn release_checks_the_read_only_baseline_and_runs_historical_fixtures() {
    let dir = wallet_project();
    let root = dir.path();
    let run = |cmd: &str| {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg(cmd)
            .arg(root)
            .output()
            .unwrap()
    };
    let fails = |message: &str| {
        let out = run("check");
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(root)
            .args([
                "build",
                ".",
                "--rojo",
                "purchase.project.json",
                "-o",
                "out.rbxlx",
            ])
            .output()
            .unwrap()
    };
    let built = build();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let place = fs::read_to_string(root.join("out.rbxlx")).unwrap();
    assert!(place.contains("$robloxStore"));
    let baseline = fs::read(root.join("schema.lock.json")).unwrap();
    let lock = run("store-lock");
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    assert!(run("check").status.success());
    assert_eq!(fs::read(root.join("schema.lock.json")).unwrap(), baseline);
    let manifest = fs::read_to_string(root.join("pristine.toml")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        manifest.replace("[\"wallet-v1.json\"]", "[]"),
    )
    .unwrap();
    fails("missing passing historical payload fixture");
    fs::write(root.join("pristine.toml"), manifest).unwrap();
    let fixture = fs::read_to_string(root.join("wallet-v1.json")).unwrap();
    fs::write(
        root.join("wallet-v1.json"),
        fixture.replacen("\"10\":23", "\"10\":24", 1),
    )
    .unwrap();
    fails("different value");
    assert!(!build().status.success());
    assert_eq!(fs::read_to_string(root.join("out.rbxlx")).unwrap(), place);
    fs::write(
        root.join("wallet-v1.json"),
        fixture.replace(",\"99\":{\"carry\":true}", ""),
    )
    .unwrap();
    assert!(run("check").status.success());
    fs::write(
        root.join("wallet-v1.json"),
        fixture.replacen("\"carry\":true", "\"carry\":false", 1),
    )
    .unwrap();
    fails("different value");
    fs::write(root.join("wallet-v1.json"), fixture).unwrap();
    fs::write(
        root.join("accounts.json"),
        SCHEMA.replace("\"WalletV1.coins\": 10", "\"WalletV1.coins\": 11"),
    )
    .unwrap();
    fails("differs from locked schema");
    fs::write(root.join("accounts.json"), SCHEMA).unwrap();
    fs::write(root.join("schema.lock.json"), &lock.stdout).unwrap();
    fs::write(
        root.join("src/lib.pr"),
        SOURCE
            .replace(
                "Granted(balance: int, count: int), Conflict, Denied",
                "Denied, Conflict, Granted(balance: int, count: int)",
            )
            .replace(
                "item: string, outcome: Outcome",
                "outcome: Outcome, item: string",
            ),
    )
    .unwrap();
    assert!(run("check").status.success());
    assert_eq!(run("store-lock").stdout, lock.stdout);
    for desc in [
        SCHEMA.replace("\"Outcome.Conflict\": 51", "\"Outcome.Conflict\": 55"),
        SCHEMA.replace("\"Receipt.item\": 1", "\"Receipt.item\": 3"),
        SCHEMA.replace(
            "\"Outcome.Granted.balance\": 8",
            "\"Outcome.Granted.balance\": 9",
        ),
    ] {
        fs::write(root.join("accounts.json"), desc).unwrap();
        fails("version bump");
    }
    fs::write(root.join("accounts.json"), SCHEMA).unwrap();
    let mut previous: serde_json::Value = serde_json::from_slice(&lock.stdout).unwrap();
    let nodes = previous["layouts"]["2"]["nodes"].as_array_mut().unwrap();
    let scalar = nodes.iter_mut().find(|n| n["kind"] == "int").unwrap();
    scalar["kind"] = "string".into();
    fs::write(root.join("schema.lock.json"), previous.to_string()).unwrap();
    fails("version bump");
    assert_eq!(
        fs::read_to_string(root.join("schema.lock.json")).unwrap(),
        previous.to_string()
    );
}

#[test]
fn release_compares_refinement_intervals_by_inclusion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    let src = "record Meter { value: number where 0 <= self && self <= 100 }
pub fn initial() -> Meter { Meter { value: 10.0 } }
pub fn change(state: Meter, q: bool) -> (Option<Meter>, bool) { (None, q) }";
    fs::write(root.join("src/lib.pr"), src).unwrap();
    let manifest = "[crate]\nname='meter'\nversion='1.0.0'\nrealm='server'\ncapabilities=['datastore','yields']\nrelease=false\n[store]\nschema='meter.json'\nlock='schema.lock.json'\n";
    fs::write(root.join("pristine.toml"), manifest).unwrap();
    fs::write(root.join("meter.json"),r#"{"schema":"meter","version":1,"initial":"initial","transition":"change","ids":{"Meter.value":4},"migrations":{}}"#).unwrap();
    let run = |cmd: &str| {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg(cmd)
            .arg(root)
            .output()
            .unwrap()
    };
    let lock = run("store-lock");
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    fs::write(root.join("schema.lock.json"), lock.stdout).unwrap();
    fs::write(
        root.join("pristine.toml"),
        manifest.replace("release=false", "release=true"),
    )
    .unwrap();
    for (max, ok) in [("120", true), ("90", false)] {
        fs::write(
            root.join("src/lib.pr"),
            src.replace("<= 100", &format!("<= {max}")),
        )
        .unwrap();
        let checked = run("check");
        assert_eq!(
            checked.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        if !ok {
            assert!(String::from_utf8_lossy(&checked.stderr).contains("version bump"));
        }
    }
}

fn wallet_cli(root: &Path, args: &[&str], error: Option<&str>) -> Vec<u8> {
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.success(),
        error.is_none(),
        "{args:?} {stderr}"
    );
    if let Some(message) = error {
        assert!(stderr.contains(message), "{args:?} {stderr}");
    }
    output.stdout
}

#[test]
fn promoted_wallet_lock_rejects_a_fixture_compatible_decoder_change() {
    let project = wallet_project();
    let root = project.path();
    let lock = wallet_cli(root, &["store-lock", "."], None);
    fs::write(root.join("schema.lock.json"), &lock).unwrap();
    let emit = ["emit", ".", "--optimize", "2", "-o", "released.luau"];
    let build = [
        "build",
        ".",
        "--rojo",
        "purchase.project.json",
        "-o",
        "wallet.rbxlx",
    ];
    wallet_cli(root, &emit, None);
    wallet_cli(root, &build, None);
    let module = fs::read(root.join("released.luau")).unwrap();
    let place = fs::read(root.join("wallet.rbxlx")).unwrap();
    fs::write(
        root.join("src/lib.pr"),
        SOURCE.replace(
            "WalletV1 { coins: int }",
            "WalletV1 { coins: int, flags: Map<string,bool> }",
        ),
    )
    .unwrap();
    let mut schema: serde_json::Value = serde_json::from_str(SCHEMA).unwrap();
    schema["ids"]["WalletV1.flags"] = 99.into();
    fs::write(root.join("accounts.json"), schema.to_string()).unwrap();
    for args in [&["check", "."][..], &emit, &build, &["store-lock", "."]] {
        wallet_cli(root, args, Some("version 1 differs from locked schema"));
    }
    assert_eq!(fs::read(root.join("released.luau")).unwrap(), module);
    assert_eq!(fs::read(root.join("wallet.rbxlx")).unwrap(), place);
    assert_eq!(fs::read(root.join("schema.lock.json")).unwrap(), lock);

    // Emit the rejected decoder in development mode to observe its public behavior.
    let manifest = fs::read_to_string(root.join("pristine.toml")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        manifest.replace("release = true", "release = false"),
    )
    .unwrap();
    wallet_cli(
        root,
        &["emit", ".", "--optimize", "2", "-o", "candidate.luau"],
        None,
    );
    fs::write(
        root.join("wallet.luau"),
        include_str!("fixtures/store/promoted-wallet.luau"),
    )
    .unwrap();
    let result = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(root)
        .args(["run", "wallet.luau"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn third_release_checks_both_historical_layouts_and_requires_complete_evidence() {
    use serde_json::{Value as Json, json};
    let project = wallet_project();
    let root = project.path();
    let baseline = root.join("schema.lock.json");
    let v2 = wallet_cli(root, &["store-lock", "."], None);
    let lock: Json = serde_json::from_slice(&v2).unwrap();
    let mut legacy = lock["layouts"]["2"].clone();
    legacy["format"] = 1.into();
    legacy["schema"] = lock["schema"].clone();
    legacy["version"] = 2.into();
    fs::write(&baseline, legacy.to_string()).unwrap();
    wallet_cli(
        root,
        &["store-lock", "."],
        Some("lacks historical layout evidence"),
    );

    fs::write(&baseline, v2).unwrap();
    let mut schema: Json = serde_json::from_str(SCHEMA).unwrap();
    schema["version"] = 3.into();
    schema["migrations"]["2"] = "migrate_account".into();
    let descriptor = root.join("accounts.json");
    fs::write(&descriptor, schema.to_string()).unwrap();
    fs::write(
        root.join("src/lib.pr"),
        format!("{SOURCE}\npub fn migrate_account(old: Account) -> Account {{ old }}"),
    )
    .unwrap();
    let manifest = fs::read_to_string(root.join("pristine.toml")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        manifest.replace(
            "[\"wallet-v1.json\"]",
            "[\"wallet-v1.json\",\"wallet-v2.json\"]",
        ),
    )
    .unwrap();
    let mut fixture: Json =
        serde_json::from_slice(&fs::read(root.join("wallet-v1.json")).unwrap()).unwrap();
    let account = fixture["expected"].clone();
    fixture["expected"]["version"] = 3.into();
    fs::write(root.join("wallet-v1.json"), fixture.to_string()).unwrap();
    fs::write(
        root.join("wallet-v2.json"),
        json!({"input":account, "expected":fixture["expected"]}).to_string(),
    )
    .unwrap();
    let v3 = wallet_cli(root, &["store-lock", "."], None);
    fs::write(&baseline, &v3).unwrap();
    wallet_cli(root, &["check", "."], None);
    for (version, migration) in [("1", "migrate_account"), ("2", "migrate")] {
        let mut changed = schema.clone();
        changed["migrations"][version] = migration.into();
        fs::write(&descriptor, changed.to_string()).unwrap();
        wallet_cli(
            root,
            &["check", "."],
            Some(&format!("version {version} differs from locked schema")),
        );
    }
    fs::write(&descriptor, schema.to_string()).unwrap();
    let mut incomplete: Json = serde_json::from_slice(&v3).unwrap();
    incomplete["layouts"].as_object_mut().unwrap().remove("1");
    fs::write(&baseline, incomplete.to_string()).unwrap();
    wallet_cli(
        root,
        &["check", "."],
        Some("layout for every released version"),
    );
}
