#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn fixture(dir: &Path, name: &str, data: &str) {
    fs::write(dir.join(name), data).unwrap();
}
fn schedule(dir: &Path, name: &str) {
    fixture(
        dir,
        "offline.luau",
        include_str!("fixtures/store/offline.luau"),
    );
    run(Command::new(root().join("tools/.bin/lune"))
        .current_dir(dir)
        .args(["run", name]));
}

#[test]
fn linked_receipts_confirm_only_the_durable_product() {
    let dir = tempfile::tempdir().unwrap();
    let input = root().join("examples/marketplace-receipts");
    let place = dir.path().join("receipts.rbxlx");
    run(Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(&input)
        .args(["build", ".", "--rojo", "receipts.project.json", "-o"])
        .arg(&place));
    let xml = fs::read_to_string(place).unwrap();
    let tree = roxmltree::Document::parse(&xml).unwrap();
    for script in tree
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        let code = script.text().unwrap().replacen("--!strict\n","--!strict\nlocal game, Enum, task, warn, require: any = nil :: any, nil :: any, nil :: any, nil :: any, nil :: any\n",1);
        luau_analyze::check("receipts", &code);
    }
    fixture(
        dir.path(),
        "receipts.luau",
        include_str!("fixtures/store/receipts.luau"),
    );
    schedule(dir.path(), "receipts.luau");
}

#[test]
fn marketplace_requires_server_authority_and_a_checked_grant() {
    let dir = tempfile::tempdir().unwrap();
    let files = root().join("examples/marketplace-receipts");
    fs::create_dir(dir.path().join("src")).unwrap();
    let manifest = fs::read_to_string(files.join("pristine.toml")).unwrap();
    let schema = fs::read_to_string(files.join("wallet.json")).unwrap();
    let lib = fs::read_to_string(files.join("src/lib.pr")).unwrap();
    for (m, s, p, expected) in [
        (
            manifest.replace(", \"marketplace\"", ""),
            schema.clone(),
            lib.clone(),
            "marketplace, datastore and yields",
        ),
        (
            manifest.replace("server", "client"),
            schema.clone(),
            lib.clone(),
            "server project",
        ),
        (
            manifest.clone(),
            schema.clone(),
            lib.replace(
                "receipt(purchase_id: string, product_id: int)",
                "receipt(product_id: int, purchase_id: string)",
            ),
            "purchase_id: string, product_id: int",
        ),
        (
            manifest.clone(),
            schema.clone(),
            lib.replace("Option<Wallet>, bool", "Option<Wallet>, int")
                .replace("50 }), true", "50 }), 1")
                .replace("None, false", "None, 0"),
            "bool grant outcome",
        ),
        (
            manifest.clone(),
            schema.replace("wallets", "bad/name"),
            lib.clone(),
            "datastore name",
        ),
    ] {
        fixture(dir.path(), "pristine.toml", &m);
        fixture(dir.path(), "wallet.json", &s);
        fixture(dir.path(), "src/lib.pr", &p);
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(dir.path())
            .args(["check", "."])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && err.contains(expected),
            "{err}: expected {expected}"
        );
    }
}

#[test]
fn promo_reconciles_ambiguous_reservations_grants_and_compensation() {
    let dir = tempfile::tempdir().unwrap();
    let input = root().join("examples/promo-redemption");
    let code = dir.path().join("promo.luau");
    run(Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(&input)
        .args(["emit", ".", "--optimize", "2", "-o"])
        .arg(&code));
    fixture(
        dir.path(),
        "redeem.luau",
        include_str!("../../../examples/promo-redemption/redeem.luau"),
    );
    run(Command::new(root().join("tools/.bin/luau-analyze"))
        .current_dir(dir.path())
        .args(["promo.luau", "redeem.luau"]));
    fixture(
        dir.path(),
        "driver.luau",
        include_str!("fixtures/store/promo.luau"),
    );
    schedule(dir.path(), "driver.luau");
}
