mod support;

use std::path::Path;
use std::process::{Command, Output};

fn cli(command: &str, args: &[&str]) -> Output {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/debit.pr");
    support::cli(command, &source, args)
}

#[test]
fn subcommand_help_shows_all_its_usage_lines_without_touching_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| support::cli_in(dir.path(), args);
    let usage = support::assert_ok(run(&["--help"]));
    let mut commands = std::collections::BTreeMap::<_, Vec<_>>::new();
    for line in usage.lines() {
        if let Some((name, _)) = line
            .strip_prefix("pristine ")
            .and_then(|s| s.split_once(' '))
        {
            commands.entry(name).or_default().push(line);
        }
    }
    assert!(commands.contains_key("init") && commands.contains_key("resolve"));
    for (name, lines) in commands {
        let help = support::assert_ok(run(&[name, "--help"]));
        assert_eq!(support::assert_ok(run(&[name, "-h"])), help);
        let shown: Vec<_> = help
            .lines()
            .filter(|s| s.starts_with("pristine "))
            .collect();
        assert_eq!(shown, lines, "{name}");
    }
    assert!(!run(&["unknown", "--help"]).status.success());
    assert!(dir.path().read_dir().unwrap().next().is_none());
}

#[test]
fn project_commands_require_explicit_paths_for_option_like_directory_names() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| support::cli_in(dir.path(), args);
    assert!(!run(&["init", "--help", "--realm", "dual"]).status.success());
    assert!(!run(&["init", "--realm"]).status.success());
    assert!(!run(&["init", ""]).status.success());
    assert!(dir.path().read_dir().unwrap().next().is_none());

    support::assert_ok(run(&["init", "./--help"]));
    let project = dir.path().join("--help");
    support::assert_ok(run(&["resolve", "--help"]));
    assert!(!run(&["resolve", "--help", "--offline"]).status.success());
    assert!(!project.join("pristine.lock").exists());
    assert!(!project.join(".pristine").exists());
    support::assert_ok(run(&["resolve", "./--help"]));
    assert!(project.join("pristine.lock").is_file());
}

#[test]
fn malformed_help_invocations_never_load_an_option_named_project() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| support::cli_in(dir.path(), args);
    support::assert_ok(run(&["init", "./--help"]));
    for args in [
        &["check", "--help", "--json"][..],
        &["check", "--help", "--json=v1"],
        &["test", "--help", "--root-only"],
        &["verify", "--help", "--json"],
        &["check-report", "--help", "--json"],
        &["run", "--help", "missing"],
        &["emit", "--help", "-o", "out.luau"],
        &["build", "--help", "--rojo", "game.json", "-o", "game.rbxlx"],
        &["emit-tree", "--help", "--rojo", "game.json"],
    ] {
        assert!(!run(args).status.success(), "{args:?}");
    }
    let project = dir.path().join("--help");
    assert!(!project.join("pristine.lock").exists());
    assert!(!project.join(".pristine").exists());
    assert!(!dir.path().join("out.luau").exists());
    support::assert_ok(run(&["test", "./--help", "--root-only", "--fail-empty"]));
}

#[test]
fn missing_path_values_cannot_consume_options_or_write_files() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| support::cli_in(dir.path(), args);
    std::fs::write(
        dir.path().join("-file.pr"),
        "pub fn echo(n: int) -> int { n }",
    )
    .unwrap();
    for option in ["-o", "--output", "--sourcemap"] {
        let out = run(&["emit", "./-file.pr", option, "--release"]);
        assert!(!out.status.success(), "{option}");
        assert!(!dir.path().join("--release").exists());
    }
    for option in ["--client", "--rojo"] {
        let out = run(&["check", "./-file.pr", option, "-h", "--json=v1"]);
        assert!(!out.status.success());
        let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["outcome"], "invalid_input");
        assert!(data["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("./"));
    }
    support::assert_ok(run(&["emit", "./-file.pr", "-o", "./--release"]));
    assert!(dir.path().join("--release").is_file());
    assert_eq!(
        support::assert_ok(run(&["run", "./-file.pr", "echo", "-5"])),
        "-5\n"
    );
}

#[test]
fn reference_commands_and_bad_options() {
    assert!(cli("check", &[]).status.success());
    let out = cli("run", &["debit", "11", "10"]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"1\n");
    let out = cli("test", &[]);
    assert!(out.status.success());
    assert_eq!(out.stdout, b"2 tests passed\n");
    for options in [
        &["--optimize", "3"][..],
        &["--optimize", "-1"],
        &["--optimize"],
        &["--optimize", "1", "--optimize", "0"],
    ] {
        assert!(!cli("emit", options).status.success());
    }
    assert!(!cli("test", &["--backend", "bogus"]).status.success());
    assert!(!cli("run", &["debit", "false", "10"]).status.success());
}

#[test]
#[ignore = "requires pinned Lune"]
fn lune_cli_runs_calls_and_inline_tests() {
    let run = cli("run", &["debit", "0", "1", "--backend", "lune"]);
    assert!(run.status.success(), "{:?}", run.stderr);
    assert_eq!(run.stdout, b"-1\n");
    let test = cli("test", &["--backend", "lune", "--optimize", "2"]);
    assert!(test.status.success(), "{:?}", test.stderr);
    assert_eq!(test.stdout, b"2 tests passed\n");
}

#[test]
#[ignore = "requires pinned Lune"]
fn lune_rejects_suspended_calls_and_partial_test_results() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("suspended.pr");
    std::fs::write(
        &file,
        r#"
        pub fn wait() -> Option<int> uses writes, yields {
            let (tx, rx) = channel<int>()
            let head = rx.receive()
            let rest = rx.finish()
            head
        }
        test "before" { assert true }
        test "blocked" { let x = wait() }
        test "after" { assert false }
    "#,
    )
    .unwrap();
    for opts in [
        &["--backend", "lune"][..],
        &["--backend", "lune", "--release"],
    ] {
        let run = |cmd, args: &[&str]| support::cli(cmd, &file, &[opts, args].concat());
        let call = run("run", &["wait"]);
        assert!(!call.status.success());
        assert!(
            String::from_utf8_lossy(&call.stderr).contains("R0007"),
            "{call:?}"
        );
        let suite = run("test", &["--json"]);
        assert!(!suite.status.success());
        let report: serde_json::Value = serde_json::from_slice(&suite.stderr).unwrap();
        assert_eq!(report["expected"], 3);
        assert_eq!(report["received"], 1);
        assert_eq!(report["tests"][0]["name"], "before");
        assert!(report["error"].as_str().unwrap().contains("blocked"));
        for (filter, count) in [("before", 1), ("no match", 0)] {
            let text = support::assert_ok(run("test", &["--json", "--filter", filter]));
            let report: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(report["passed"], count);
            assert_eq!(report["backend"], "lune");
        }
        let after = run("test", &["--filter", "after"]);
        assert!(!after.status.success());
        assert!(String::from_utf8_lossy(&after.stderr).contains("R0002"));
    }
}

#[test]
#[cfg(unix)]
fn failed_lune_runner_reports_stderr_once() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let runner = dir.path().join("runner");
    std::fs::write(
        &runner,
        "#!/bin/sh\ncat >/dev/null\necho runner-failed >&2\nexit 2\n",
    )
    .unwrap();
    std::fs::set_permissions(&runner, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", runner)
        .arg("test")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/debit.pr"))
        .args(["--backend", "lune"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stderr.matches("runner-failed").count(), 1, "{stderr}");
}

#[test]
fn manifest_release_is_a_default_and_cli_overrides_are_respected() {
    let package = support::temp_project(
        "[crate]\nname = 'profiles'\nversion = '1.0.0'\nrelease = true\n",
        "pub fn value() -> int { 42 }",
    );
    let emit = |flags: &[&str]| support::assert_ok(support::cli("emit", package.path(), flags));
    let release = emit(&[]);
    assert_eq!(release, emit(&["--release"]));
    assert!(release.starts_with("--!native\n--!optimize 2\n"));
    let custom = emit(&["--no-native", "--optimize", "0"]);
    assert!(custom.starts_with("--!optimize 0\n--!strict\n"));
    let module = pristine::project::compile_input(package.path())
        .unwrap_or_else(|_| panic!("profile package failed to compile"));
    assert_eq!(
        module.emit(pristine::EmitTarget::Module, None).unwrap(),
        release
    );
    let dev = module
        .emit_with_options(
            pristine::EmitTarget::Module,
            pristine::EmitOptions::dev(None),
        )
        .unwrap();
    assert!(dev.starts_with("--!strict\n"));
    assert!(!cli("test", &["--backend", "reference", "--release"])
        .status
        .success());
}

#[test]
fn linked_builds_select_the_profile_of_each_realm_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    support::assert_ok(support::cli("init", root, &["--realm", "dual"]));
    let manifest = root.join("server/pristine.toml");
    let source = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        source.replace("[crate]", "[crate]\nrelease = true"),
    )
    .unwrap();
    support::assert_ok(support::cli_in(
        root,
        &[
            "build",
            "server",
            "--client",
            "client",
            "--rojo",
            "default.project.json",
            "-o",
            "game.rbxlx",
        ],
    ));
    let xml = std::fs::read_to_string(root.join("game.rbxlx")).unwrap();
    let place = roxmltree::Document::parse(&xml).unwrap();
    let scripts: Vec<_> = place
        .descendants()
        .filter(|node| node.attribute("name") == Some("Source"))
        .filter_map(|node| node.text())
        .collect();
    // Both server package parts share their root profile. The client stays in dev.
    assert_eq!(
        scripts
            .iter()
            .filter(|s| s.starts_with("--!native\n--!optimize 2\n"))
            .count(),
        2
    );
    assert_eq!(
        scripts
            .iter()
            .filter(|s| s.contains("--!optimize 2"))
            .count(),
        2
    );
}

fn failing_label(backend: &str) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("label.pr");
    std::fs::write(&file, "test \"left\0right\" { assert false }").unwrap();
    let run = support::cli("test", &file, &["--backend", backend]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        !run.status.success() && stderr.contains("R0002"),
        "{backend}: {run:?}"
    );
}

#[test]
fn test_label_keeps_reference_failure() {
    failing_label("reference");
}

#[test]
#[ignore = "requires pinned Lune"]
fn test_label_keeps_lune_failure() {
    failing_label("lune");
}

#[test]
fn resolver_creates_replayable_lock() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("pristine.toml"),
        "[crate]\nname = 'demo'\nversion = '0.1.0'\n",
    )
    .unwrap();
    for options in [&[][..], &["--offline"][..]] {
        support::assert_ok(support::cli("resolve", dir.path(), options));
        assert!(dir.path().join("pristine.lock").is_file());
    }
}

#[test]
fn check_json_reports_utf8_byte_span() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.pr");
    let source = "// é\nfn f()->int { false }";
    std::fs::write(&path, source).unwrap();
    let run = support::cli("check", &path, &["--json"]);
    assert!(!run.status.success());
    let json: serde_json::Value = serde_json::from_slice(&run.stderr).unwrap();
    assert_eq!(json["code"], "E0201");
    assert_eq!(json["span"]["start"], source.find("false").unwrap());
    assert_eq!(json["span"]["end"], source.find("false").unwrap() + 5);
    assert_eq!(json["span"]["line"], 2);
}

fn check_string_cli(options: &[&str]) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/strings.pr");
    let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("run")
        .arg(source)
        .args(["echo", r#""雪\"\\\n\07" "#])
        .args(options)
        .output()
        .unwrap();
    assert!(run.status.success(), "{:?}", run.stderr);
    assert_eq!(run.stdout, "雪\"\\\n\x007\n".as_bytes());
}

#[test]
fn string_cli_reference_output() {
    check_string_cli(&[]);
}

#[test]
#[ignore = "requires pinned Lune"]
fn string_cli_lune_output() {
    for level in ["0", "1", "2"] {
        check_string_cli(&["--backend", "lune", "--optimize", level]);
    }
}
