mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use support::{assert_ok, luau_analyze, repo, run_linked_scenario};

const PURCHASE: &str = include_str!("fixtures/transactions/purchase.pr");
const ADAPTER: &str = include_str!("fixtures/transactions/linked/server/src/lib.pr");

fn fixture() -> PathBuf {
    repo().join("crates/pristine/tests/fixtures/transactions/linked")
}

fn prepare(root: &Path) {
    for name in ["server", "client", "protocol"] {
        let path = fixture().join(name);
        let source = if name == "server" {
            format!("{ADAPTER}\n{PURCHASE}")
        } else {
            fs::read_to_string(path.join("src/lib.pr")).unwrap()
        };
        support::write_package(
            &root.join(name),
            &fs::read_to_string(path.join("pristine.toml")).unwrap(),
            &source,
        );
    }
}

fn link(root: &Path, command: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([command, "server", "--client", "client", "--rojo"])
        .arg(fixture().join("shop.project.json"))
        .args(options)
        .output()
        .unwrap()
}

fn run_failure(place: &Path, scenario: &Path) -> Value {
    let output = Command::new(support::lune_bin())
        .arg("run")
        .arg(repo().join("tools/linked-runner.luau"))
        .arg(place)
        .arg("1")
        .arg(scenario)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let row: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
    assert_eq!(row["schema_version"], 1);
    assert_eq!(row["completed"], false);
    assert!(row["error"]["message"].is_string());
    row
}

#[test]
fn linked_purchase_isolated_recipients_denial_and_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    for release in [false, true] {
        for level in ["0", "1", "2"] {
            let mut opts = vec!["-o", "shop.rbxlx", "--optimize", level];
            if release {
                opts.push("--release");
            }
            assert_ok(link(root, "build", &opts));
            let place = root.join("shop.rbxlx");
            assert_eq!(luau_analyze::check_rbxlx("purchase", &place), 6);
            let report = run_linked_scenario(&place, level, &fixture().join("place.luau"));
            assert_eq!(report["name"], "purchase");
            assert_eq!(report["requests"], 10);
            assert_eq!(report["responses"], 8);
            assert_eq!(report["omitted"], 0);
            assert_eq!(
                report["result"],
                json!({"balance": 2, "purchased": 2, "otherBalance": 20})
            );
            let events = report["events"].as_array().unwrap();
            assert_eq!(events.len(), 18);
            let exchanges = events[..16].as_chunks::<2>().0;
            for ([request, response], buyer) in exchanges.iter().zip([1, 1, 2, 1, 1, 1, 1, 2]) {
                assert_eq!(request["direction"], "to_server");
                assert_eq!(request["remote"], "BuyItem");
                assert_eq!(request["player"], buyer);
                assert_eq!(response["direction"], "to_client");
                assert_eq!(response["remote"], "Receipt");
                assert_eq!(response["player"], buyer);
            }
            assert_eq!(events[16]["bytes"], 1);
            assert_eq!(events[17]["after_shutdown"], true);
        }
    }
}

#[test]
fn purchase_callback_rejects_yields_and_reports_cross_realm_faults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    let server = root.join("server/src/lib.pr");
    let source = fs::read_to_string(&server).unwrap();
    let manifest = root.join("server/pristine.toml");
    let allowed = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        allowed.replace("\"remotes\"", "\"remotes\", \"yields\""),
    )
    .unwrap();
    fs::write(
        &server,
        source.replace(
            "{ process(shop, player, request) }",
            "{ sleep(0.1); process(shop, player, request) }",
        ),
    )
    .unwrap();
    let rejected = link(root, "check", &[]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("E0222"),
        "{rejected:?}"
    );

    fs::write(&manifest, allowed).unwrap();
    fs::write(
        &server,
        source.replace(
            "let buyer = Engine.userId(player)",
            "assert request.item != 10\n    let buyer = Engine.userId(player)",
        ),
    )
    .unwrap();
    for opts in [
        vec!["-o", "bad.rbxlx"],
        vec!["-o", "bad.rbxlx", "--release"],
    ] {
        assert_ok(link(root, "build", &opts));
        let report = run_failure(&root.join("bad.rbxlx"), &fixture().join("place.luau"));
        assert_eq!(report["outcome"], "failed");
        assert_eq!(report["error"]["realm"], "server");
        assert_eq!(report["error"]["script"], "ServerScriptService.Shop");
        assert_eq!(report["error"]["precision"], "generated_luau");
        assert!(report["error"]["line"].as_u64().unwrap() > 0);
        assert!(report["error"]["message"]
            .as_str()
            .unwrap()
            .contains("R0002"));
    }
}

#[test]
fn partial_or_suspended_scenarios_cannot_pass() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    let place = root.join("shop.rbxlx");
    assert_ok(link(root, "build", &["-o", "shop.rbxlx"]));
    let scenario = root.join("probe.luau");
    for body in [
        "coroutine.yield()",
        "return {skipped = true}",
        "ctx:shutdown()",
    ] {
        fs::write(
            &scenario,
            format!("return {{name='probe', run=function(ctx) {body} end}}"),
        )
        .unwrap();
        let report = run_failure(&place, &scenario);
        assert_eq!(report["outcome"], "incomplete");
    }
    for index in [1, 2] {
        let body = format!("ctx.clients[{index}].submit(1, 'bad id')");
        fs::write(
            &scenario,
            format!("return {{name='probe', run=function(ctx) {body} end}}"),
        )
        .unwrap();
        let report = run_failure(&place, &scenario);
        assert_eq!(report["error"]["realm"], "client");
        assert_eq!(report["error"]["script"], "ReplicatedFirst.Shop");
        assert_eq!(report["error"]["player"], index);
    }
}
