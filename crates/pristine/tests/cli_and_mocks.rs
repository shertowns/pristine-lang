mod support;

use pristine::project::compile_input;
use std::process::Command;

fn pristine_bin() -> &'static str {
    env!("CARGO_BIN_EXE_pristine")
}

#[test]
fn in_memory_server_services_work_in_reference_and_lune_tests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("pristine.toml"),
        r#"[crate]
name = "svc-mock"
version = "0.1.0"
realm = "server"
capabilities = ["fails", "reads", "writes", "yields", "datastore", "messaging", "marketplace", "http"]
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.pr"),
        r#"
record Save { level: int, name: string }

pub fn fetch_url(url: string) -> Result<string, string> uses yields, io(http) {
    Engine.httpGet(url)
}

pub fn check_vip(uid: int, pass: int) -> Result<bool, string> uses yields, io(marketplace) {
    Engine.userOwnsGamePass(uid, pass)
}

test "datastore, messaging, and marketplace work in memory" {
    let encoded = json_encode(Save { level: 7, name: "Hero" })
    assert match Engine.datastoreSet("Saves", "u1", encoded) { Ok(_) => true, Err(_) => false }
    let loaded = match Engine.datastoreGet("Saves", "u1") {
        Ok(opt) => match opt {
            Some(raw) => match json_decode<Save>(raw) {
                Ok(s) => s.level == 7 && s.name == "Hero",
                Err(_) => false,
            },
            None => false,
        },
        Err(_) => false,
    }
    assert loaded

    assert match Engine.datastoreRemove("Saves", "u1") { Ok(_) => true, Err(_) => false }
    assert match Engine.datastoreGet("Saves", "u1") {
        Ok(opt) => match opt { None => true, Some(_) => false },
        Err(_) => false,
    }

    assert match Engine.messagingPublish("global", "hello") { Ok(_) => true, Err(_) => false }
    assert match Engine.userOwnsGamePass(42, 999) { Ok(owns) => !owns, Err(_) => false }
    assert match Engine.httpGet("https://unstubbed.test") { Ok(_) => false, Err(_) => true }
}
"#,
    )
    .unwrap();

    // Test via Rust API with HTTP + GamePass mocks configured.
    let module = compile_input(root).unwrap_or_else(|e| {
        panic!(
            "compile server mock crate: {}",
            match e {
                pristine::project::InputError::Source(d) => format!("{}: {}", d.code, d.message),
                pristine::project::InputError::Verification(r) =>
                    format!("{}: {}", r.diagnostic.code, r.diagnostic.message),
                pristine::project::InputError::Load(m) => m,
            }
        )
    });
    module.set_model_http_response("https://api.test/status", "{\"ok\":true}");
    module.set_model_game_pass(42, 777, true);
    let http_val = module
        .run(
            "fetch_url",
            &[pristine::Value::String("https://api.test/status".into())],
        )
        .expect("run mocked httpGet");
    assert!(
        http_val.to_string().contains("{\"ok\":true}"),
        "got {http_val}"
    );
    let vip_val = module
        .run(
            "check_vip",
            &[pristine::Value::Int(42), pristine::Value::Int(777)],
        )
        .expect("run mocked userOwnsGamePass");
    assert!(vip_val.to_string().contains("true"), "got {vip_val}");

    // Test via CLI on both reference and Lune backends.
    for backend in ["reference", "lune"] {
        let out = Command::new(pristine_bin())
            .args(["test", root.to_str().unwrap(), "--backend", backend])
            .output()
            .expect("run pristine test");
        assert!(
            out.status.success(),
            "pristine test --backend {backend} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn bindings_props_cli_lists_classes_properties_and_suggests_typos() {
    let list = Command::new(pristine_bin())
        .args(["bindings", "props", "--json"])
        .output()
        .unwrap();
    assert!(list.status.success());
    let classes: Vec<String> = serde_json::from_slice(&list.stdout).unwrap();
    assert!(classes.contains(&"Part".to_string()));
    assert!(classes.contains(&"Humanoid".to_string()));
    assert!(classes.len() >= 50);

    let part = Command::new(pristine_bin())
        .args(["bindings", "props", "Part", "--json"])
        .output()
        .unwrap();
    assert!(part.status.success());
    let body: serde_json::Value = serde_json::from_slice(&part.stdout).unwrap();
    assert_eq!(body["class"], "Part");
    let props = body["properties"].as_array().unwrap();
    assert!(props
        .iter()
        .any(|p| p["name"] == "Anchored" && p["writable"] == true));
    assert!(props
        .iter()
        .any(|p| p["name"] == "ClassName" && p["writable"] == false));

    let typo = Command::new(pristine_bin())
        .args(["bindings", "props", "part"])
        .output()
        .unwrap();
    assert!(!typo.status.success());
    assert!(String::from_utf8_lossy(&typo.stderr).contains("did you mean \"Part\"?"));
}

#[test]
fn init_cli_scaffolds_compiling_single_and_dual_realm_projects() {
    let dir = tempfile::tempdir().unwrap();

    let shared = dir.path().join("starter");
    support::assert_ok(support::cli("init", &shared, &[]));
    support::assert_ok(support::cli("verify", &shared, &["--json"]));

    // Server template passes check, reference test, and lune test out of the box.
    let srv = dir.path().join("my-server");
    let out = Command::new(pristine_bin())
        .args(["init", srv.to_str().unwrap(), "--realm", "server"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "init server: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for backend in ["reference", "lune"] {
        let t = Command::new(pristine_bin())
            .args(["test", srv.to_str().unwrap(), "--backend", backend])
            .output()
            .unwrap();
        assert!(
            t.status.success(),
            "server template test ({backend}): {}",
            String::from_utf8_lossy(&t.stderr)
        );
    }

    // Dual-realm template passes check, test, verify, and Rojo place build!
    let dual = dir.path().join("my-game");
    let out = Command::new(pristine_bin())
        .args(["init", dual.to_str().unwrap(), "--realm", "dual"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "init dual: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let project: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dual.join("default.project.json")).unwrap()).unwrap();
    assert_eq!(
        project["tree"]["Workspace"]["$properties"]["UseNewLuauTypeSolver"],
        "Enabled"
    );
    for realm in ["shared", "server", "client"] {
        let package = dual.join(realm);
        support::assert_ok(support::cli("verify", &package, &["--json"]));
        support::assert_ok(support::cli("test", &package, &["--release"]));
    }
    let place = dual.join("place.rbxlx");
    let build = Command::new(pristine_bin())
        .args([
            "build",
            dual.join("server").to_str().unwrap(),
            "--client",
            dual.join("client").to_str().unwrap(),
            "--rojo",
            dual.join("default.project.json").to_str().unwrap(),
            "-o",
            place.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "dual template build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(place.is_file());
}

#[test]
fn rejected_frame_handler_does_not_change_the_next_tests_context() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("handlers.pr");
    std::fs::write(
        &file,
        r#"test "invalid frame" {
    let r = Roblox.getService("RunService")
    let c = r.onHeartbeat(|dt| { sleep(1) })
    dispose(c)
}
test "serial" { sleep(1) }
test "independent error" { let x: int = "wrong" assert x == 0 }
"#,
    )
    .unwrap();
    let out = Command::new(pristine_bin())
        .arg("check")
        .arg(file)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let diagnostics = serde_json::Deserializer::from_slice(&out.stderr)
        .into_iter::<serde_json::Value>()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["span"]["line"], 3);
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("yields"));
    assert_eq!(diagnostics[1]["span"]["line"], 7);
    assert_eq!(diagnostics[1]["code"], "E0201");
}

#[test]
fn check_reports_multiple_errors_with_snippets_hints_and_json_load_errors() {
    let dir = tempfile::tempdir().unwrap();
    let multi = dir.path().join("multi.pr");
    std::fs::write(
        &multi,
        r#"
pub fn f1(p: Part) -> bool uses reads {
    p.Anchered
}

pub fn f2(count: int) -> int {
    cunt + 1
}

pub fn f3() -> string {
    json_encde(1)
}

test "bad test" {
    let x: int = "wrong"
    assert x == 1
}
"#,
    )
    .unwrap();

    // JSON mode reports all 4 independent diagnostics as NDJSON in a single check pass.
    let json_out = Command::new(pristine_bin())
        .args(["check", multi.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!json_out.status.success());
    let diags: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&json_out.stderr)
        .into_iter::<serde_json::Value>()
        .map(|r| r.expect("valid NDJSON diagnostic"))
        .collect();
    assert_eq!(
        diags.len(),
        4,
        "expected 4 independent errors, got {diags:?}"
    );
    assert!(diags[0]["message"]
        .as_str()
        .unwrap()
        .contains("did you mean 'Anchored'?"));
    assert!(diags[1]["message"]
        .as_str()
        .unwrap()
        .contains("did you mean 'count'?"));
    assert!(diags[2]["message"]
        .as_str()
        .unwrap()
        .contains("did you mean 'json_encode'?"));
    assert_eq!(diags[3]["code"], "E0201");

    // Text mode includes source snippets with carets for every error.
    let text_out = Command::new(pristine_bin())
        .args(["check", multi.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!text_out.status.success());
    let stderr = String::from_utf8_lossy(&text_out.stderr);
    assert!(stderr.contains("p.Anchered"), "{stderr}");
    assert!(stderr.contains("^^^^^^^^"), "{stderr}");
    assert!(stderr.contains("did you mean 'Anchored'?"), "{stderr}");
    assert!(stderr.contains("did you mean 'count'?"), "{stderr}");
    assert!(stderr.contains("did you mean 'json_encode'?"), "{stderr}");

    // Missing file under --json emits valid structured JSON.
    let missing = dir.path().join("does_not_exist.pr");
    let load_out = Command::new(pristine_bin())
        .args(["check", missing.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(!load_out.status.success());
    let parsed: serde_json::Value =
        serde_json::from_slice(&load_out.stderr).expect("valid JSON on load error");
    assert_eq!(parsed["code"], "E0000");

    // Verify hints on Engine op, type name, and effect name.
    let e_op = pristine::compile(
        "pub fn f(x: Folder) -> Option<Instance> uses reads { Engine.fndChild(x, \"a\") }",
    )
    .err()
    .unwrap();
    assert!(
        e_op.message.contains("did you mean 'findChild'?"),
        "{}",
        e_op.message
    );
    let e_ty = pristine::compile("pub fn f(x: Int) -> int { x }")
        .err()
        .unwrap();
    assert!(
        e_ty.message.contains("did you mean 'int'?"),
        "{}",
        e_ty.message
    );
    let e_eff = pristine::compile("pub fn f() uses raeds {}").err().unwrap();
    assert!(
        e_eff.message.contains("did you mean 'reads'?"),
        "{}",
        e_eff.message
    );
}

#[test]
fn test_cli_supports_filter_json_and_runs_all_tests_on_both_backends() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("suite.pr");
    std::fs::write(
        &file,
        r#"
test "alpha passes" {
    assert 1 + 1 == 2
}

test "beta fails one" {
    assert 2 + 2 == 5
}

test "gamma fails two" {
    assert 3 + 3 == 7
}
"#,
    )
    .unwrap();

    for backend in ["reference", "lune"] {
        // Run all tests in JSON mode: reports 1 passed and 2 failed (does not stop at first failure).
        let out = Command::new(pristine_bin())
            .args([
                "test",
                file.to_str().unwrap(),
                "--backend",
                backend,
                "--json",
            ])
            .output()
            .unwrap();
        assert!(!out.status.success(), "expected failure on {backend}");
        let report: serde_json::Value =
            serde_json::from_slice(&out.stderr).expect("valid JSON test report");
        assert_eq!(report["passed"], 1, "{backend}: {report}");
        assert_eq!(report["failed"], 2, "{backend}: {report}");
        assert_eq!(report["tests"].as_array().unwrap().len(), 3);

        // Filter to passing test only -> exit 0 and passed == 1, failed == 0.
        let flt = Command::new(pristine_bin())
            .args([
                "test",
                file.to_str().unwrap(),
                "--backend",
                backend,
                "--filter",
                "alpha",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            flt.status.success(),
            "filtered test ({backend}) failed: {}",
            String::from_utf8_lossy(&flt.stderr)
        );
        let ok_report: serde_json::Value =
            serde_json::from_slice(&flt.stdout).expect("valid JSON filtered report");
        assert_eq!(ok_report["passed"], 1);
        assert_eq!(ok_report["failed"], 0);
    }
}
