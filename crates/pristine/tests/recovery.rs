mod support;

use serde_json::Value;
use std::{fs, process::Command};
use support::{assert_ok, luau_analyze, lune_bin, repo};

#[test]
fn generated_studio_probe_checks_its_scope_and_cleans_up_after_failures() {
    check_probe(&[], "recovery_probe.luau", "scoped and cleaned");
}

#[test]
fn profile_probe_preserves_metadata_confirms_commits_and_only_removes_its_own_key() {
    check_probe(
        &["--profile"],
        "profile_recovery_probe.luau",
        "profile recovery scoped and cleaned",
    );
}

fn check_probe(flags: &[&str], fixture: &str, expected: &str) {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first probe.luau");
    let second = dir.path().join("second probe.luau");
    let prepare = |path: &std::path::Path, place: &str, universe: &str| {
        Command::new("python3")
            .arg(repo().join("tools/studio/prepare-recovery.py"))
            .arg(env!("CARGO_BIN_EXE_pristine"))
            .args(flags)
            .args(["--place-id", place, "--universe-id", universe, "-o"])
            .arg(path)
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    for (place, universe) in [("0", "456"), ("123", "0"), ("123", "9007199254740992")] {
        assert!(!prepare(&first, place, universe).status.success());
        assert!(!first.exists());
    }
    let a = assert_ok(prepare(&first, "123", "456"));
    let b = assert_ok(prepare(&second, "123", "456"));
    assert_ne!(a.lines().next(), b.lines().next());
    assert_eq!(a.lines().last(), b.lines().last());
    let original = fs::read(&first).unwrap();
    assert!(!prepare(&first, "123", "456").status.success());
    assert_eq!(fs::read(&first).unwrap(), original);
    let output = assert_ok(
        Command::new(lune_bin())
            .arg("run")
            .arg(repo().join("crates/pristine/tests/fixtures").join(fixture))
            .arg(&first)
            .arg(&second)
            .output()
            .unwrap(),
    );
    assert_eq!(output.trim(), expected);
}

#[test]
fn retry_and_confirmation_on_the_linked_datastore_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = repo().join("tools/studio/recovery");
    let cli = env!("CARGO_BIN_EXE_pristine");
    for flags in [vec![], vec!["--release"]] {
        let report = assert_ok(
            Command::new(cli)
                .arg("test")
                .arg(&fixture)
                .args(&flags)
                .args(["--root-only", "--fail-empty", "--json=v1"])
                .env("PRISTINE_LUNE", lune_bin())
                .output()
                .unwrap(),
        );
        let report: Value = serde_json::from_str(&report).unwrap();
        assert_eq!(report["result"]["passed"], 2);
        for level in ["0", "1", "2"] {
            let place = dir.path().join("probe.rbxlx");
            assert_ok(
                Command::new(cli)
                    .arg("build")
                    .arg(&fixture)
                    .args(&flags)
                    .arg("--rojo")
                    .arg(fixture.join("recovery.project.json"))
                    .args(["--optimize", level, "-o"])
                    .arg(&place)
                    .output()
                    .unwrap(),
            );
            assert_eq!(luau_analyze::check_rbxlx("recovery", &place), 2);
            let source = luau_analyze::rbxlx_sources(&place)
                .into_iter()
                .find(|s| s.contains("datastoreGetFresh"))
                .unwrap();
            let module = dir.path().join("recovery.luau");
            fs::write(&module, source).unwrap();
            let out = assert_ok(
                Command::new(lune_bin())
                    .arg("run")
                    .arg(repo().join("crates/pristine/tests/fixtures/recovery.luau"))
                    .arg(module)
                    .arg(level)
                    .output()
                    .unwrap(),
            );
            assert_eq!(out.trim(), "recovered");
        }
    }
}

#[test]
fn fresh_get_requires_server_store_authority_and_a_yielding_context() {
    let dir = tempfile::tempdir().unwrap();
    for (realm, capabilities, context) in [
        ("client", r#""yields""#, ""),
        ("server", r#""yields""#, ""),
        ("server", r#""datastore", "yields""#, "in no_yield"),
        ("server", r#""datastore", "yields""#, ""),
    ] {
        let source = format!(
            r#"pub fn check(key: string) -> Result<Option<string>, string> uses yields, io(datastore) {context} {{
            Engine.datastoreGetFresh("test", key)
        }}"#
        );
        support::write_package(dir.path(), &format!(
            "[crate]\nname = \"reads\"\nversion = \"1.0.0\"\nrealm = \"{realm}\"\ncapabilities = [{capabilities}]\n"
        ), &source);
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("check")
            .arg(dir.path())
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            realm == "server" && capabilities.contains("datastore") && context.is_empty(),
            "{output:?}"
        );
    }
}

#[test]
fn update_transform_panics_are_never_downgraded_to_service_errors() {
    let dir = support::temp_project(
        include_str!("../../../tools/studio/recovery/pristine.toml"),
        r#"
fn broken(old: Option<string>) -> Option<string> {
    assert false
    old
}
test "transform assertion" {
    let _ = Engine.datastoreUpdate("A", "k", broken)
}
test "transform overflow" {
    let n = 9007199254740991
    let _ = Engine.datastoreUpdate("A", "k", |_old| Some(int_text(n + 1)))
}
"#,
    );
    for flags in [vec![], vec!["--backend", "lune"], vec!["--release"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("test")
            .arg(dir.path())
            .args(flags)
            .args(["--json=v1", "--root-only", "--fail-empty"])
            .env("PRISTINE_LUNE", lune_bin())
            .output()
            .unwrap();
        assert!(!out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["outcome"], "failed", "{report}");
        assert_eq!(report["result"]["completed"], 2);
        assert_eq!(report["result"]["failed"], 2);
        assert_eq!(report["diagnostics"][0]["code"], "R0002", "{report}");
        assert_eq!(report["diagnostics"][1]["code"], "R0001", "{report}");
    }
}
