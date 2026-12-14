use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn cli(command: &str, path: impl AsRef<Path>) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg(command)
        .arg(path.as_ref())
        .arg("--json=v1")
        .env("PRISTINE_PROOF_CACHE", "off")
        .env("PRISTINE_API_DUMP_OFFLINE", "1");
    cmd
}

fn report(cmd: &mut Command, outcome: &str) -> Value {
    let run = cmd.output().unwrap();
    let row: Value = serde_json::from_slice(&run.stdout).unwrap_or_else(|e| {
        panic!(
            "{cmd:?}: {e}: stdout={:?}, stderr={:?}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        )
    });
    assert_eq!(row["schema_version"], 1);
    assert_eq!(row["compiler_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(row["outcome"], outcome, "{row}");
    assert_eq!(run.status.success(), outcome == "ok", "{row}");
    assert!(row["diagnostics"].is_array());
    assert!(row["inputs"].is_object());
    assert!(row["result"].is_object());
    row
}

fn reject(case: &str) -> Value {
    let path = format!("tests/fixtures/diagnostics/{case}/reject.pr");
    let row = report(&mut cli("check", path), "failed");
    assert_eq!(row["command"], "check");
    assert_eq!(row["inputs"]["path"], "reject.pr");
    row["diagnostics"][0].clone()
}

#[test]
fn source_types_utf8_peers_and_prior_moves() {
    let nominal = reject("nominal-assignment");
    assert_eq!(nominal["facts"]["expected"], "Fighter");
    assert_eq!(nominal["facts"]["actual"], "Other");
    let utf8 = reject("utf8-byte-span");
    assert_eq!(utf8["precision"], "exact");
    assert_eq!(utf8["file"], "reject.pr");
    assert_eq!(utf8["span"]["line"], 2);
    let at = include_str!("fixtures/diagnostics/utf8-byte-span/reject.pr")
        .find("false")
        .unwrap();
    assert_eq!(utf8["span"]["start"], at);
    assert_eq!(utf8["span"]["end"], at + 5);

    for (case, name) in [
        ("resource-double-move", "live"),
        ("record-double-move", "session"),
        ("channel-receiver-twice", "rx"),
        ("channel-sender-twice", "tx"),
        ("task-scope-after-close", "owner"),
        ("spawner-double-dispose", "out"),
    ] {
        let d = reject(case);
        assert_eq!(d["facts"]["binding"], name, "{case} {d}");
        assert_eq!(d["facts"]["issue"], "already_consumed");
        let prior = &d["facts"]["prior_move"];
        let source =
            fs::read_to_string(format!("tests/fixtures/diagnostics/{case}/reject.pr")).unwrap();
        let start = prior["start"].as_u64().unwrap() as usize;
        let end = prior["end"].as_u64().unwrap() as usize;
        assert_eq!(&source[start..end], name);
        assert!(end < d["span"]["start"].as_u64().unwrap() as usize);
    }

    let effect = reject("task-scope-yields");
    assert_eq!(
        effect["facts"]["required_effects"],
        serde_json::json!(["yields"])
    );
    assert_eq!(effect["facts"]["declared_effects"], serde_json::json!([]));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("two.pr");
    fs::write(&file, "fn a() -> int { false } fn b() -> bool { 23 }").unwrap();
    let rows = report(&mut cli("check", &file), "failed");
    assert_eq!(rows["diagnostics"].as_array().unwrap().len(), 2);
    assert_eq!(rows["diagnostics"][1]["facts"]["actual"], "int");
}

#[test]
fn moved_package_and_submodule_byte_spans_are_relative() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("first");
    fs::create_dir_all(package.join("src")).unwrap();
    fs::write(
        package.join("pristine.toml"),
        "[crate]\nname=\"test\"\nversion=\"1.0.0\"\ncapabilities=[\"writes\"]\n",
    )
    .unwrap();
    fs::write(package.join("src/lib.pr"), "// 雪\nmod child;").unwrap();
    let child = include_str!("fixtures/diagnostics/resource-double-move/reject.pr");
    fs::write(package.join("src/child.pr"), child).unwrap();
    let first = report(&mut cli("check", &package), "failed");
    let renamed = dir.path().join("moved");
    fs::rename(package, &renamed).unwrap();
    let second = report(&mut cli("check", &renamed), "failed");
    assert_eq!(first, second);
    let d = &second["diagnostics"][0];
    assert_eq!(d["file"], "src/child.pr");
    assert_eq!(
        d["facts"]["prior_move"]["start"],
        child.find("move live").unwrap() + 5
    );
}

#[test]
fn bad_cli_and_link_errors_are_always_structured() {
    for argv in [
        vec!["check", "--json=v1"],
        vec!["--json=v1"],
        vec!["check", "file.pr", "--broken", "--json=v1"],
        vec!["verify", "file.pr", "--json", "--json=v1"],
        vec!["test", "file.pr", "--seed", "--json=v1"],
        vec!["build", "pkg", "--json=v1", "--rojo", "missing"],
        vec!["check", "pkg", "--json=v1", "--json=v1"],
        vec!["unknown", "file.pr", "--json=v1"],
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
        let row = report(cmd.args(argv), "invalid_input");
        assert_eq!(row["diagnostics"][0]["precision"], "unavailable");
    }
    let missing = report(&mut cli("check", "nonexistent.pr"), "invalid_input");
    assert_eq!(missing["diagnostics"][0]["code"], "E0000");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("server");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname=\"server\"\nversion=\"1.0.0\"\nrealm=\"server\"\n",
    )
    .unwrap();
    fs::write(root.join("src/lib.pr"), "pub fn run() -> int { 1 }").unwrap();
    let mut cmd = cli("build", &root);
    cmd.arg("--rojo")
        .arg(dir.path().join("missing.project.json"))
        .arg("-o")
        .arg(dir.path().join("place.rbxlx"))
        .env("PRISTINE_ROJO", dir.path().join("missing-rojo"));
    let row = report(&mut cmd, "tool_error");
    assert_eq!(row["diagnostics"][0]["facts"]["tool"], "rojo");
}

#[test]
fn linked_client_solver_rerun_selects_the_failed_project() {
    let dir = tempfile::tempdir().unwrap();
    let server = dir.path().join("server");
    let client = dir.path().join("client");
    for realm in ["server", "client"] {
        let package = dir.path().join(realm);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(
            package.join("pristine.toml"),
            format!(
                "[crate]\nname=\"{realm}\"\nversion=\"1.0.0\"\nrealm=\"{realm}\"\nverify=true\n"
            ),
        )
        .unwrap();
    }
    fs::write(server.join("src/lib.pr"), "pub fn run() -> int { 1 }").unwrap();
    fs::write(
        client.join("src/lib.pr"),
        "pub fn keep(x: u32) -> u32 ensures result == x { x }",
    )
    .unwrap();
    let linked = report(
        cli("check", &server)
            .arg("--client")
            .arg(&client)
            .arg("--rojo")
            .arg(dir.path().join("scene.project.json")),
        "inconclusive",
    );
    assert_eq!(linked["diagnostics"][0]["file"], "../client/src/lib.pr");
    let argv = linked["result"]["proofs"][0]["rerun"]["argv"]
        .as_array()
        .unwrap();
    let rerun = report(
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(argv[1..].iter().map(|arg| arg.as_str().unwrap())),
        "inconclusive",
    );
    assert_eq!(rerun["result"]["proofs"][0]["function"], "keep");
    assert_eq!(rerun["diagnostics"][0]["file"], "src/lib.pr");
}

#[test]
fn v1_check_success_and_legacy_behavior() {
    let path = "tests/fixtures/diagnostics/nominal-assignment/control.pr";
    let ok = report(&mut cli("check", path), "ok");
    assert!(ok["diagnostics"].as_array().unwrap().is_empty());
    let old = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args(["check", path, "--json"])
        .output()
        .unwrap();
    assert!(old.status.success() && old.stdout.is_empty() && old.stderr.is_empty());
}

#[test]
#[ignore = "requires Z3"]
fn proof_reports_distinguish_verification_and_witness_execution() {
    let path = "tests/fixtures/contracts/strict_debit.pr";
    let failed = report(&mut cli("verify", path), "failed");
    let r = &failed["result"]["proofs"][0];
    assert_eq!(r["status"], "refuted");
    assert_eq!(r["replay"]["supported"], true);
    assert_eq!(r["replay"]["argv"][1], "run");
    assert_eq!(r["rerun"]["argv"][1], "verify");
    let cmd = r["replay"]["argv"].as_array().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args(cmd[1..].iter().map(|x| x.as_str().unwrap()))
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), "-1");
    assert_eq!(r["model"]["balance"], r["model"]["price"]);
    let good = report(
        &mut cli("verify", "tests/fixtures/contracts/debit.pr"),
        "ok",
    );
    assert_eq!(
        good["result"]["proofs"][0]["runtime_checks"]["preconditions"],
        false
    );
    let record = report(
        &mut cli("verify", "tests/fixtures/contracts/aggregate/mutant.pr"),
        "failed",
    );
    assert_eq!(record["result"]["proofs"][0]["replay"]["supported"], false);
    assert!(record["result"]["proofs"][0]["replay"]["argv"].is_null());
    let invalid = report(
        cli("verify", path).env("PRISTINE_Z3_TIMEOUT_MS", "bad"),
        "invalid_input",
    );
    assert_eq!(
        invalid["result"]["proofs"][0]["reason"]["kind"],
        "invalid_configuration"
    );
}

#[test]
fn targeted_diagnostic_fixtures_expose_source_facts() {
    let mut cases = 0;
    for dir in fs::read_dir("tests/fixtures/diagnostics").unwrap() {
        let path = dir.unwrap().path().join("reject.pr");
        if !path.is_file() {
            continue;
        }
        let row = report(&mut cli("check", &path), "failed");
        let d = &row["diagnostics"][0];
        let kind = match d["code"].as_str().unwrap() {
            "E0201" => "type_mismatch",
            "E0222" => "effects",
            "E0230" | "E0232" => "ownership",
            _ => continue,
        };
        assert_eq!(d["facts"]["kind"], kind, "{path:?} {d}");
        cases += 1;
    }
    assert!(cases >= 52);
}

#[test]
fn unsupported_proof_and_absent_contracts_differ() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test.pr");
    fs::write(
        &file,
        "pub fn keep(x: u32) -> u32 ensures result == x { x }",
    )
    .unwrap();
    let unknown = report(&mut cli("verify", &file), "inconclusive");
    assert_eq!(unknown["diagnostics"][0]["code"], "V0002");
    assert_eq!(unknown["result"]["proofs"][0]["status"], "unknown");
    assert_eq!(
        unknown["result"]["proofs"][0]["reason"]["kind"],
        "unsupported"
    );
    fs::write(&file, "pub fn keep(x: u32) -> u32 { x }").unwrap();
    let none = report(&mut cli("verify", &file), "failed");
    assert_eq!(none["diagnostics"][0]["code"], "V0004");
    assert_eq!(none["result"]["proofs"], serde_json::json!([]));
}

#[test]
#[ignore = "requires Z3"]
fn timeout_and_conditional_assumptions() {
    let timeout = report(
        cli("verify", "tests/fixtures/contracts/aggregate/control.pr")
            .env("PRISTINE_Z3_TIMEOUT_MS", "1"),
        "inconclusive",
    );
    assert_eq!(timeout["diagnostics"][0]["code"], "V0003");
    assert_eq!(timeout["result"]["proofs"][0]["reason"]["kind"], "timeout");

    let boundary = Path::new("tests/fixtures/contracts/accounts/boundary");
    let dir = tempfile::tempdir().unwrap();
    for package in ["caller", "dependency"] {
        fs::create_dir_all(dir.path().join(package).join("src")).unwrap();
        for path in ["pristine.toml", "src/lib.pr"] {
            fs::copy(
                boundary.join(package).join(path),
                dir.path().join(package).join(path),
            )
            .unwrap();
        }
    }
    let row = report(&mut cli("verify", dir.path().join("caller")), "ok");
    let proofs = row["result"]["proofs"].as_array().unwrap();
    let p = proofs.iter().find(|r| r["function"] == "purchase").unwrap();
    let assumption = &p["normal_return_assumptions"][0];
    assert_eq!(assumption["file"], "../dependency/src/lib.pr");
    assert_eq!(assumption["callee"], "debit");
    assert_eq!(assumption["checks"].as_array().unwrap().len(), 2);
    assert!(!p["diagnostic"]["message"]
        .as_str()
        .unwrap()
        .contains(dir.path().to_str().unwrap()));
}

#[test]
#[ignore = "requires Rojo"]
fn linked_profiles_and_structural_link_errors() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("server");
    fs::create_dir_all(input.join("src")).unwrap();
    fs::write(
        input.join("pristine.toml"),
        "[crate]\nname=\"server\"\nversion=\"1.0.0\"\nrealm=\"server\"\nrelease=true\n",
    )
    .unwrap();
    fs::write(input.join("src/lib.pr"), "pub fn run() -> int { 1 }").unwrap();
    let project = dir.path().join("scene.project.json");
    let output = dir.path().join("game.rbxlx");
    let json = r#"{"name":"Sample","tree":{"$className":"DataModel","ServerScriptService":{"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}},"Root":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module server"}}}}}"#;
    fs::write(&project, json).unwrap();
    let build = report(
        cli("build", &input)
            .arg("--rojo")
            .arg(&project)
            .arg("-o")
            .arg(&output)
            .arg("--no-native"),
        "ok",
    );
    assert!(output.exists());
    assert_eq!(build["result"]["profiles"][0]["release"], true);
    assert_eq!(build["result"]["profiles"][0]["native"], false);
    assert_eq!(build["result"]["output"], "../game.rbxlx");
    assert_eq!(build["inputs"]["rojo"], "../scene.project.json");
    fs::write(&project, json.replace("module server", "module other")).unwrap();
    let failed = report(cli("check", &input).arg("--rojo").arg(&project), "failed");
    assert_eq!(failed["result"]["linked"], false);
    assert_eq!(failed["diagnostics"][0]["facts"]["kind"], "link");
}
