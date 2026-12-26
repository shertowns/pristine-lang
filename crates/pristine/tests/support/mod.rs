#![allow(dead_code)]

pub mod luau_analyze;

use pristine::{compile, EmitOptions, EmitTarget};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn lune_bin() -> PathBuf {
    std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
}

pub fn assert_ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "command failed ({:?}):\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8(out.stdout).unwrap()
}

pub fn run_lune(script: &str) -> String {
    let mut child = Command::new(lune_bin())
        .args(["run", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lune");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert_ok(child.wait_with_output().unwrap())
}

pub fn run_lune_opt(script: &str, opt: u8) -> String {
    let mut equals = String::new();
    while script.contains(&format!("]{equals}]")) {
        equals.push('=');
    }
    let wrapped = format!(
        "local luau = require('@lune/luau')\nluau.load(luau.compile([{equals}[{script}]{equals}], {{optimizationLevel = {opt}}}))()\n"
    );
    run_lune(&wrapped)
}

pub fn run_lune_file(path: &Path, args: &[&str]) -> String {
    let out = Command::new(lune_bin())
        .arg("run")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert_ok(out)
}

pub fn run_linked_scenario(place: &Path, level: &str, scenario: &Path) -> serde_json::Value {
    let stdout = run_lune_file(
        &repo().join("tools/linked-runner.luau"),
        &[place.to_str().unwrap(), level, scenario.to_str().unwrap()],
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["level"], level.parse::<u8>().unwrap());
    assert_eq!(report["outcome"], "passed");
    assert_eq!(report["completed"], true);
    assert_eq!(report["shutdown"], true);
    report
}

pub fn run_lune_in(dir: &Path, script: &str, args: &[&str]) -> String {
    let out = Command::new(lune_bin())
        .current_dir(dir)
        .arg("run")
        .arg(script)
        .args(args)
        .output()
        .unwrap();
    assert_ok(out)
}

/// Typecheck the same local require graph as the scheduler harness, then
/// require a completion marker. Lune may exit successfully on suspension.
pub fn run_schedule(dir: &Path, fixture: &str, runner: &str) {
    // The pinned analyzer intermittently aborted with parallel workers
    // checking independent tasks and compiled modules in the same graph.
    assert_ok(
        Command::new(repo().join("tools/.bin/luau-analyze"))
            .current_dir(dir)
            .args([
                "-j1",
                "--mode=strict",
                "tasks.luau",
                "compiled.luau",
                fixture,
            ])
            .output()
            .expect("install the pinned analyzer with tools/setup-luau-analyze.sh"),
    );
    let mut entry = fs::OpenOptions::new()
        .append(true)
        .open(dir.join(runner))
        .unwrap();
    writeln!(entry, "\nprint('__schedule_complete__')").unwrap();
    drop(entry);
    let output = run_lune_in(dir, runner, &[]);
    assert_eq!(
        output.lines().last(),
        Some("__schedule_complete__"),
        "incomplete schedule: {output}"
    );
}

pub fn cli(command: &str, path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

pub fn cli_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

pub fn write_package(path: &Path, manifest: &str, source: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(path.join("pristine.toml"), manifest).unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
}

pub fn temp_project(manifest: &str, source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write_package(dir.path(), manifest, source);
    dir
}

pub fn run_both_backends(name: &str, source: &str) -> String {
    let module = compile(source).unwrap_or_else(|e| {
        let snippet = source.get(e.span.start..e.span.end).unwrap_or("");
        panic!(
            "{name} compile failed ({}) at {:?} ({snippet:?}): {}",
            e.code, e.span, e.message
        )
    });
    module
        .run_tests()
        .unwrap_or_else(|e| panic!("{name} reference tests failed ({}): {}", e.code, e.message));

    let luau_mod = module.emit(EmitTarget::Module, None).expect("emit module");
    luau_analyze::check(&format!("{name}-mod"), &luau_mod);

    let luau_rel = module
        .emit_with_options(
            EmitTarget::Module,
            EmitOptions {
                optimize: Some(2),
                release: true,
                mangle: false,
                ..Default::default()
            },
        )
        .expect("emit release module");
    luau_analyze::check(&format!("{name}-rel"), &luau_rel);

    let luau_mangled = module
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .expect("emit mangled release module");
    luau_analyze::check(&format!("{name}-mangled"), &luau_mangled);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("{name}.pr"));
    fs::write(&file, source).unwrap();
    for level in ["0", "2"] {
        assert_ok(cli(
            "test",
            &file,
            &["--backend", "lune", "--optimize", level],
        ));
    }

    // Also emit and execute `EmitTarget::Tests` in release mode at -O2 so SROA,
    // dual direct_inout, flat concat, and AOT JSON `_je`/`_jd` all execute at runtime!
    let luau_tests_rel = module
        .emit_with_options(EmitTarget::Tests, EmitOptions::release())
        .expect("emit release tests");
    let rel_file = dir.path().join(format!("{name}_rel_tests.luau"));
    fs::write(&rel_file, &luau_tests_rel).unwrap();
    let rel_runner = format!(
        "local fs = require(\"@lune/fs\")\nlocal luau = require(\"@lune/luau\")\nlocal src = fs.readFile({:?})\nlocal fn, err = luau.load(luau.compile(src, {{ optimizationLevel = 2 }}))\nassert(fn, tostring(err))\nfn()\nprint('release suite complete')\n",
        rel_file.to_str().unwrap()
    );
    let output = run_lune(&rel_runner);
    assert_eq!(
        output.lines().last(),
        Some("release suite complete"),
        "{name}"
    );
    luau_rel
}

pub fn fn_body<'a>(code: &'a str, name: &str) -> &'a str {
    let rest = code
        .split_once(&format!("local function f_{name}("))
        .or_else(|| code.split_once(&format!("function functions.f_{name}(")))
        .unwrap_or_else(|| panic!("function {name} not found in:\n{code}"))
        .1;
    let end_local = rest.find("\nlocal function ").unwrap_or(rest.len());
    let end_pub = rest.find("\nfunction functions.").unwrap_or(rest.len());
    &rest[..end_local.min(end_pub)]
}
