mod support;

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn cli(command: &str, path: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg(command).arg(path);
    cmd
}

fn report(cmd: &mut Command, outcome: &str) -> Value {
    let out = cmd.output().unwrap();
    let data: Value =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
    assert_eq!(data["outcome"], outcome, "{data}");
    assert_eq!(out.status.success(), outcome == "ok", "{data}");
    data
}

fn replay(data: &Value) -> Command {
    let argv = data["result"]["replay"]["argv"].as_array().unwrap();
    assert!(argv
        .windows(2)
        .any(|p| p[0] == "--backend" && p[1] == "r-engine"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_pristine"));
    command.args(argv.iter().skip(1).map(|a| a.as_str().unwrap()));
    command
}

const NATIVE: &str = r#"
pub fn checkIce() -> bool uses reads, writes, io(roblox) {
    let part = Roblox.new("Part")
    part.setMaterial(Enum.Material.Ice)
    let ice = part.CurrentPhysicalProperties
    let props = Roblox.physicalProperties(
        ice.Density, ice.Friction, 0, ice.FrictionWeight, 100, ice.AcousticAbsorption
    )
    part.setCustomPhysicalProperties(Some(props))
    let custom = part.CurrentPhysicalProperties
    part.setCustomPhysicalProperties(None)
    let restored = part.CurrentPhysicalProperties
    part.Destroy()
    custom.Elasticity == 0 && custom.ElasticityWeight == 100 &&
        custom.Density == ice.Density && custom.Friction == ice.Friction &&
        custom.FrictionWeight == ice.FrictionWeight && custom.AcousticAbsorption == ice.AcousticAbsorption &&
        restored.Friction == ice.Friction && restored.Elasticity == ice.Elasticity
}
test "reads actual material" { assert checkIce() }
"#;

#[test]
fn native_run_and_test_use_r_engine_without_lune() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ice.pr");
    fs::write(&path, NATIVE).unwrap();
    let make = |command| {
        let mut cmd = cli(command, &path);
        cmd.env("PRISTINE_LUNE", dir.path().join("absent"));
        cmd
    };
    for options in [
        &[][..],
        &["--release"],
        &["--backend", "r-engine", "--optimize", "1"],
    ] {
        let out = make("run").arg("checkIce").args(options).output().unwrap();
        assert_eq!(support::assert_ok(out).trim(), "true");
        let result = report(make("test").arg("--json=v1").args(options), "ok");
        assert_eq!(result["result"]["passed"], 1);
        assert_eq!(result["result"]["backend"], "r-engine");
        assert_eq!(report(&mut replay(&result), "ok"), result);
    }
    let out = make("test").arg("--json").output().unwrap();
    let legacy: Value = serde_json::from_str(&support::assert_ok(out)).unwrap();
    assert_eq!(legacy["backend"], "r-engine");
    assert_eq!(legacy["passed"], 1);
    let reference = make("run")
        .args(["checkIce", "--backend", "reference"])
        .output()
        .unwrap();
    assert!(!reference.status.success(), "{reference:?}");
}

#[test]
fn missing_r_engine_never_falls_back_to_another_backend() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pure.pr");
    fs::write(&path, r#"test "pure" { assert true }"#).unwrap();
    let make = |options: &[&str]| {
        let mut cmd = cli("test", &path);
        cmd.arg("--json=v1")
            .args(options)
            .env("PRISTINE_R_ENGINE", dir.path().join("unavailable"));
        cmd
    };
    let default = report(&mut make(&[]), "ok");
    assert_eq!(default["result"]["backend"], "reference");
    for options in [&["--backend", "r-engine"][..], &["--release"]] {
        let result = report(&mut make(options), "tool_error");
        assert_eq!(result["result"]["backend"], "r-engine");
        assert_eq!(result["diagnostics"][0]["facts"]["tool"], "r-engine");
        assert_eq!(result["result"]["completed"], 0);
        assert_eq!(result["result"]["replay"]["supported"], false);
    }
    let lune = report(&mut make(&["--release", "--backend", "lune"]), "ok");
    assert_eq!(lune["result"]["backend"], "lune");
}

#[test]
#[cfg(unix)]
fn changed_r_engine_invalidates_replay_and_green_cache() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.pr");
    let cache = dir.path().join("cache");
    fs::write(&path, r#"test "checked" { assert true }"#).unwrap();
    let make = || {
        let mut cmd = cli("test", &path);
        cmd.args(["--backend", "r-engine", "--affected", "--json=v1"])
            .env("PRISTINE_TEST_CACHE", &cache);
        cmd
    };
    let initial = report(&mut make(), "ok");
    assert_eq!(initial["result"]["passed"], 1);
    assert_eq!(
        report(&mut make(), "ok")["result"]["affected"]["cache"],
        "hit"
    );
    let runner = dir.path().join("changed");
    fs::write(&runner, "#!/bin/sh\ncat >/dev/null\nexit 2\n").unwrap();
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o700)).unwrap();
    let stale = report(
        replay(&initial).env("PRISTINE_R_ENGINE", &runner),
        "invalid_input",
    );
    assert_eq!(stale["diagnostics"][0]["facts"]["issue"], "stale_replay");
    let failed = report(make().env("PRISTINE_R_ENGINE", &runner), "tool_error");
    assert_eq!(failed["result"]["affected"]["reason"], "invalidated");
    assert_eq!(failed["result"]["affected"]["cache"], "unchanged");
    assert_eq!(failed["diagnostics"][0]["facts"]["tool"], "r-engine");
    assert_eq!(
        report(&mut make(), "ok")["result"]["affected"]["cache"],
        "hit"
    );
}
