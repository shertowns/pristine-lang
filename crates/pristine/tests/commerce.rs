mod support;

use std::{fs, process::Command};
use support::{assert_ok, cli, cli_in, luau_analyze, lune_bin, repo, temp_project};

const MANIFEST: &str = r#"
[crate]
name = "shop_app"
version = "1.0.0"
realm = "server"
capabilities = ["reads","writes","yields","datastore","marketplace","entropy"]
[dependencies]
profile_store = { std = "roblox/profile" }
shop = { std = "roblox/commerce" }
"#;

#[test]
fn receipt_decisions_are_server_only_serial_and_authority_checked() {
    let registration = r#"fn init(app: AppScope) uses writes,io(marketplace) in no_yield {
        let reg = Engine.bindReceiptHandler(app,|user,product,id,spent| {
            let current = Engine.datastoreGetFresh("shop",id)
            current == Ok(None)
        })
    }"#;
    let project = temp_project(MANIFEST, registration);
    assert_ok(cli("check", project.path(), &[]));
    for (manifest, source, needle) in [
        (MANIFEST.replace("\"datastore\",", ""), registration.to_string(), "datastore"),
        (MANIFEST.replace("\"marketplace\",", ""), registration.to_string(), "marketplace"),
        (MANIFEST.to_string(), registration.replace("current == Ok(None)", "2"), "Bool"),
        (MANIFEST.to_string(), registration.replace("id,spent","id"), "parameter count"),
        (MANIFEST.to_string(), registration.replace("in no_yield", "in no_yield authority(writes,io(marketplace))"), "authority"),
        (MANIFEST.to_string(), registration.replace("Engine.datastoreGetFresh(\"shop\",id)", "Engine.httpGet(id)"), "http"),
        ("[crate]\nname='app'\nversion='0.1.0'\nrealm='client'\ncapabilities=['reads','writes','marketplace','datastore','yields']".to_owned(),registration.replace("bindReceiptHandler","processReceipt"),"server crate")
    ] {
        let project = temp_project(&manifest, &source);
        let out = cli("check",project.path(),&[]);
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && why.contains(needle), "{needle}: {why}");
    }
}

#[test]
fn both_linked_marketplace_callbacks_gate_decisions_on_atomic_confirmation() {
    let project = temp_project(MANIFEST, include_str!("fixtures/commerce/shop.pr"));
    let dir = project.path();
    assert_ok(cli_in(dir, &["resolve", "."]));
    let rojo = include_str!("../../../tools/studio/recovery/recovery.project.json")
        .replace("module recovery", "module shop_app");
    fs::write(dir.join("app.project.json"), rojo).unwrap();
    for level in ["0", "1", "2"] {
        let mut flags = vec![
            "build",
            ".",
            "--rojo",
            "app.project.json",
            "--optimize",
            level,
            "-o",
            "shop.rbxlx",
        ];
        if level != "0" {
            flags.push("--release");
        }
        assert_ok(cli_in(dir, &flags));
        let place = dir.join("shop.rbxlx");
        assert_eq!(luau_analyze::check_rbxlx("shop", &place), 2);
        let source = luau_analyze::rbxlx_sources(&place)
            .into_iter()
            .find(|s| s.contains("BindReceiptHandler"))
            .unwrap();
        for hook in [
            "__provide(",
            "deliverReceipt",
            "testServiceHost",
            "mockServices",
        ] {
            assert!(!source.contains(hook), "test host leak {hook}");
        }
        let module = dir.join("shop.luau");
        fs::write(&module, source).unwrap();
        let out = assert_ok(
            Command::new(lune_bin())
                .arg("run")
                .arg(repo().join("crates/pristine/tests/fixtures/commerce/shop.luau"))
                .arg(&module)
                .arg(level)
                .output()
                .unwrap(),
        );
        assert_eq!(out.trim(), "confirmed");
    }
}

#[test]
fn profiles_preserve_recovery_headroom_and_stop_prompting_at_capacity() {
    let project = temp_project(MANIFEST, include_str!("fixtures/commerce/profile_edge.pr"));
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        let mut args = vec!["--root-only", "--fail-empty", "--json=v1"];
        args.extend_from_slice(flags);
        let report: serde_json::Value =
            serde_json::from_str(&assert_ok(cli("test", project.path(), &args))).unwrap();
        assert_eq!(report["result"]["passed"], 11);
    }
}
