use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const PURCHASE: &str = include_str!("fixtures/transactions/purchase.pr");
const DEP: &str = include_str!("fixtures/contracts/collections/dependency.pr");
const CALLER: &str = include_str!("fixtures/contracts/collections/caller.pr");

fn cli(cmd: &str, target: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(cmd)
        .arg(target)
        .args(args)
        .env(
            "PRISTINE_LUNE",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"),
        )
        .env("PRISTINE_PROOF_CACHE", "off")
        .output()
        .unwrap()
}

#[test]
fn actual_transition_and_replayed_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        (
            "control",
            "",
            "",
            "proved",
            "",
        ),
        (
            "deny-eligible",
            "else { Ok(Purchase { request: req, price: price }) }",
            "else { Err(Deny.CannotAfford) }",
            "refuted",
            "result == Ok",
        ),
        (
            "panic-eligible",
            "let req = p.request",
            "let checked = 9007199254740991 + p.price\n    let req = p.request",
            "refuted",
            "9007199254740991 + p.price",
        ),
        (
            "wrong-buyer",
            "shop.coins.set(req.buyer, balance - p.price)",
            "shop.coins.set(req.item, balance - p.price)",
            "refuted",
            "shop.coins ==",
        ),
        (
            "extra-item",
            "shop.inventory.set(key, count + 1)",
            "shop.inventory.set(key, count + 1)\n    shop.inventory.set((req.buyer, req.request_id), 1)",
            "refuted",
            "shop.inventory ==",
        ),
        (
            "missing-receipt",
            "shop.receipts = shop.receipts.insert((req.buyer, req.request_id))",
            "",
            "refuted",
            "shop.receipts ==",
        ),
        (
            "drop-prior-receipts",
            "shop.receipts = shop.receipts.insert((req.buyer, req.request_id))",
            "let empty: Set<(int,int)> = Set.new()\n    shop.receipts = empty.insert((req.buyer, req.request_id))",
            "refuted",
            "shop.receipts ==",
        ),
        (
            "skip-zero",
            "shop.coins.set(req.buyer, balance - p.price)",
            "shop.coins = if let stored = shop.coins[req.buyer] { updated_balance(shop.coins, req.buyer, stored - p.price) } else { shop.coins }",
            "refuted",
            "shop.coins ==",
        ),
        (
            "unsupported",
            "let req = p.request",
            "let unused = [true, false]\n    let req = p.request",
            "unknown",
            "",
        ),
    ];
    for (name, old, new, status, span) in cases {
        let path = dir.path().join(format!("{name}.pr"));
        let source = if old.is_empty() {
            PURCHASE.to_owned()
        } else {
            assert_eq!(PURCHASE.matches(old).count(), 1);
            PURCHASE.replace(old, new)
        };
        fs::write(&path, &source).unwrap();
        let out = cli("verify", &path, &["--json"]);
        let rows: Value = serde_json::from_slice(if out.status.success() {
            &out.stdout
        } else {
            &out.stderr
        })
        .unwrap_or_else(|_| panic!("{name}: {out:?}"));
        let row = &rows[0];
        assert_eq!(row["status"], status, "{name}: {out:?}");
        if status == "refuted" {
            let start = row["span"]["start"].as_u64().unwrap() as usize;
            assert!(source[start..].starts_with(span), "{name}: {row}");
            assert!(row["model"]["shop"]["prices"].is_array());
            if name == "skip-zero" {
                let model = &row["model"];
                let req = &model["req"];
                assert!(model["shop"]["coins"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|e| e["key"] != req["buyer"]));
                assert!(model["shop"]["prices"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["key"] == req["item"] && e["value"] == 0));
            }
        }
    }
}

#[test]
fn checked_call_retains_collection_contracts_across_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let caller = dir.path().join("caller");
    let dep = dir.path().join("dependency");
    for path in [&caller, &dep] {
        fs::create_dir_all(path.join("src")).unwrap();
    }
    fs::write(
        dep.join("pristine.toml"),
        include_str!("fixtures/contracts/accounts/boundary/dependency/pristine.toml"),
    )
    .unwrap();
    fs::write(
        caller.join("pristine.toml"),
        include_str!("fixtures/contracts/accounts/boundary/caller/pristine.toml"),
    )
    .unwrap();
    fs::write(caller.join("src/lib.pr"), CALLER).unwrap();
    let source = dep.join("src/lib.pr");
    fs::write(&source, DEP).unwrap();
    let proof = cli("verify", &caller, &["--json"]);
    assert!(proof.status.success(), "{proof:?}");
    let rows: Value = serde_json::from_slice(&proof.stdout).unwrap();
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["function"] == "record_receipt")
        .unwrap();
    assert_eq!(row["normal_return_assumptions"][0]["callee"], "apply");
    let report = cli("check-report", &caller, &["--json"]);
    let checks: Vec<Value> = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(
        checks
            .iter()
            .filter(|c| c["operation"] == "postcondition" && c["status"] == "retained")
            .count(),
        2
    );
    let guarantees = cli("guarantees", &caller, &["--json"]);
    let summary: Value = serde_json::from_slice(&guarantees.stdout).unwrap();
    let export = &summary["functions"]["record_receipt"];
    assert_eq!(export["ensures"][0]["evidence"], "verified proof");
    let checks = export["normal_return_assumptions"][0]["checks"]
        .as_array()
        .unwrap();
    assert_eq!(checks.len(), 2);
    assert!(checks
        .iter()
        .all(|c| c["evidence"] == "release postcheck on direct verified call"));
    let emitted = cli("emit", &caller, &["--copy-report"]);
    let copies = String::from_utf8_lossy(&emitted.stderr);
    for field in ["coins", "receipts"] {
        assert_eq!(
            copies
                .matches(&format!("s.{field}: capture one collection"))
                .count(),
            1,
            "{copies}"
        );
    }
    for backend in [&[][..], &["--backend", "lune", "--optimize", "2"][..]] {
        fs::write(&source, DEP).unwrap();
        let good = cli("test", &caller, backend);
        assert!(good.status.success(), "{good:?}");
        for (old, new) in [
            ("s.coins.set(k, value)", "s.coins.set(id, value)"),
            ("s.receipts.insert((k,id))", "s.receipts.insert((id,k))"),
        ] {
            fs::write(&source, DEP.replace(old, new)).unwrap();
            let bad = cli("test", &caller, backend);
            assert!(
                !bad.status.success()
                    && String::from_utf8_lossy(&bad.stderr).contains("postcondition false"),
                "{bad:?}"
            );
        }
    }
    let weak = DEP
        .lines()
        .filter(|line| !line.contains("ensures s.receipts"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&source, weak).unwrap();
    let rejected = cli("check", &caller, &["--json"]);
    let row: Value = serde_json::from_slice(&rejected.stderr).unwrap();
    assert_eq!(row["code"], "V0002", "{rejected:?}");
}

#[test]
fn unit_parameters_have_exactly_one_inhabitant() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("unit.pr");
    for (op, body, code) in [
        ("==", "true", "V0000"),
        ("!=", "true", "V0002"),
        ("==", "false", "V0001"),
    ] {
        let source = format!(
            "pub fn enter(m: inout Map<int,int>, token: ()) -> bool
             requires token {op} () ensures result {{ {body} }}"
        );
        fs::write(&file, source).unwrap();
        let out = cli("verify", &file, &["--json"]);
        let bytes = if out.status.success() { &out.stdout } else { &out.stderr };
        let report: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(out.status.success(), code == "V0000", "{report}");
        assert_eq!(report[0]["code"], code, "{report}");
        if code == "V0001" {
            assert_eq!(report[0]["model"].get("token"), Some(&Value::Null));
        }
    }
}
