mod support;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn cli(cache: &Path, path: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg("test")
        .arg(path)
        .arg("--json=v1")
        .args(args)
        .env("PRISTINE_TEST_CACHE", cache)
        .env("PRISTINE_LUNE", support::lune_bin());
    cmd
}

fn report(cmd: &mut Command, expected: &str) -> Value {
    let output = cmd.output().unwrap();
    let r: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"));
    assert_eq!(r["outcome"], expected, "{cmd:?} {r}");
    assert_eq!(output.status.success(), expected == "ok", "{cmd:?} {r}");
    r
}

fn affected(cache: &Path, path: &Path, args: &[&str], expected: &str) -> Value {
    report(cli(cache, path, args).arg("--affected"), expected)
}

fn replay(r: &Value) -> Command {
    let args = r["result"]["replay"]["argv"].as_array().unwrap();
    assert_eq!(args[0], "pristine");
    assert!(!args.iter().any(|a| a == "--affected"));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.args(args.iter().skip(1).map(|a| a.as_str().unwrap()))
        .env("PRISTINE_LUNE", support::lune_bin());
    cmd
}

fn indices(r: &Value) -> Vec<usize> {
    let s = &r["result"];
    let rows = s["tests"].as_array().unwrap();
    assert_eq!(s["selected"], rows.len(), "{r}");
    if let Some(a) = s.get("affected") {
        assert_eq!(
            a["eligible"],
            rows.len() as u64 + a["skipped"].as_u64().unwrap(),
            "{r}"
        );
    }
    rows.iter()
        .map(|t| t["index"].as_u64().unwrap() as usize)
        .collect()
}

fn entry(cache: &Path) -> PathBuf {
    let entries = fs::read_dir(cache)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 1);
    entries[0].clone()
}

const BASIC: &str = r#"
fn value(x:int)->int { x + 5 }
fn nested(x:int)->int { value(x)*2 }
fn unrelated()->int { 42 }
test "uses value" { assert nested(3)==16 }
test "independent" { assert unrelated()==42 }
test "direct value" { assert value(1)==6 }
property "generated"(n:int) { assert nested(0) == 10 }
"#;

#[test]
fn sparse_replay_is_guarded_and_failures_never_advance_the_cache() {
    for flags in [
        &[][..],
        &["--backend", "lune", "--optimize", "0"],
        &["--release"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("award.pr");
        let cache = dir.path().join("green");
        fs::write(&path, BASIC).unwrap();
        let run = |expected| affected(&cache, &path, flags, expected);
        let all = run("ok");
        assert_eq!(indices(&all), [0, 1, 2, 3]);
        assert_eq!(all["result"]["affected"]["reason"], "missing");
        let repeated = run("ok");
        assert!(indices(&repeated).is_empty());
        assert_eq!(repeated["result"]["affected"]["cache"], "hit");
        assert!(indices(&report(&mut replay(&repeated), "ok")).is_empty());
        let file = entry(&cache);
        let before = fs::read(&file).unwrap();
        fs::write(&path, BASIC.replace("x + 5", "x + 6")).unwrap();
        let failure = run("failed");
        assert_eq!(indices(&failure), [0, 2, 3], "{failure}");
        assert_eq!(failure["result"]["failed"], 3);
        assert!(failure["result"]["tests"][2]["inputs"]["n"].is_object());
        assert_eq!(failure["result"]["affected"]["cache"], "unchanged");
        assert_eq!(indices(&run("failed")), [0, 2, 3]);
        assert_eq!(fs::read(&file).unwrap(), before);
        let repeated = report(&mut replay(&failure), "failed");
        assert_eq!(repeated["result"]["tests"], failure["result"]["tests"]);
        fs::write(&path, BASIC.replace("x + 5", "(x + 5)")).unwrap();
        let stale = report(&mut replay(&failure), "invalid_input");
        assert_eq!(stale["diagnostics"][0]["facts"]["issue"], "stale_replay");
        assert_eq!(indices(&run("ok")), [0, 2, 3]);
        fs::write(
            &path,
            BASIC
                .replace("x + 5", "(x + 5)")
                .replace("unrelated()==42", "unrelated() > 0"),
        )
        .unwrap();
        assert_eq!(indices(&run("ok")), [1]);
        assert!(indices(&run("ok")).is_empty());
    }
}

#[test]
fn transitive_packages_modules_and_global_inputs_are_in_the_checked_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let base = dir.path().join("currency");
    let lib = dir.path().join("rewards");
    let app = dir.path().join("island");
    let source = r#"
pub record Score { coins:int }
pub const BONUS:int = 5
pub const MAX:int = 9
pub fn coins()->int { BONUS }
test "payout" { assert coins() == 5 }
"#;
    support::write_package(&base, "[crate]\nname='currency'\nversion='1.0.0'\n", source);
    support::write_package(
        &lib,
        "[crate]\nname='rewards'\nversion='1.0.0'\n[dependencies]\nmoney={path='../currency'}\n",
        r#"
use money::coins;
pub fn payout()->int { coins() * 2 }
test "payout" {assert payout()==10}
"#,
    );
    let game = r#"use gift::payout;
mod hud;
remote Award {
    request: { seq: int, value: int }
    limits: { depth: 1, elements: 2, bytes: 16, rate: 10 per 1 s }
}
test "claimed" { assert payout() == 10 }
test "level" { assert true }
"#;
    support::write_package(
        &app,
        "[crate]\nname='island'\nversion='1.0.0'\n[dependencies]\ngift={path='../rewards'}\n",
        game,
    );
    let hud = r#"fn printed()->int { 5 }
test "display" { assert printed()==5 }"#;
    fs::write(app.join("src/hud.pr"), hud).unwrap();
    let run = |args: &[&str], outcome| affected(&cache, &app, args, outcome);
    for args in [&[][..], &["--root-only", "--fail-empty"]] {
        let all = run(args, "ok");
        assert_eq!(
            all["result"]["selected"],
            if args.is_empty() { 5 } else { 3 }
        );
        assert!(indices(&run(args, "ok")).is_empty());
    }
    fs::write(
        base.join("src/lib.pr"),
        source.replace("{ BONUS }", "{ BONUS + 1 }"),
    )
    .unwrap();
    assert_eq!(indices(&run(&[], "failed")), [0, 1, 3]);
    assert_eq!(
        indices(&run(&["--root-only", "--fail-empty"], "failed")),
        [3]
    );
    fs::write(base.join("src/lib.pr"), source).unwrap();
    fs::write(app.join("src/hud.pr"), hud.replace("{ 5 }", "{ 4 + 1 }")).unwrap();
    assert_eq!(indices(&run(&[], "ok")), [2]);
    let invalidated = || {
        let all = run(&[], "ok");
        assert_eq!(indices(&all), [0, 1, 2, 3, 4], "{all}");
        assert_eq!(all["result"]["affected"]["reason"], "invalidated");
        assert!(indices(&run(&[], "ok")).is_empty());
    };
    fs::write(
        base.join("src/lib.pr"),
        source.replace("coins:int", "coins:int, badge:bool"),
    )
    .unwrap();
    invalidated();
    fs::write(
        base.join("src/lib.pr"),
        source
            .replace("coins:int", "coins:int, badge:bool")
            .replace("MAX:int = 9", "MAX:int = 8"),
    )
    .unwrap();
    invalidated();
    for path in [
        base.join("pristine.toml"),
        app.join("pristine.toml"),
        app.join("pristine.lock"),
    ] {
        let old = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{old}\n# edit\n")).unwrap();
        invalidated();
    }
    fs::write(app.join("assets.json"), "[]").unwrap();
    invalidated();
    fs::write(app.join("assets.json"), "[ ]").unwrap();
    invalidated();
    fs::write(app.join("src/lib.pr"), game.replace("rate: 10", "rate: 15")).unwrap();
    invalidated();
    fs::rename(app.join("src/hud.pr"), app.join("src/menu.pr")).unwrap();
    fs::write(
        app.join("src/lib.pr"),
        game.replace("mod hud", "mod menu")
            .replace("rate: 10", "rate: 15"),
    )
    .unwrap();
    invalidated();
    fs::write(
        base.join("src/lib.pr"),
        source.replace("BONUS:int = 5", "BONUS:int = 6"),
    )
    .unwrap();
    let changed = run(&[], "failed");
    assert_eq!(indices(&changed), [0, 1, 2, 3, 4]);
    assert_eq!(changed["result"]["failed"], 3);
}

#[test]
fn shared_store_users_are_rerun_together_and_providers_stay_independent() {
    let source = r#"
test "deposit" {
    assert Engine.datastoreSet("wallets","User_1","10")==Ok(())
}
test "reads preceding deposit" {
    assert Engine.datastoreGet("wallets","User_1")==Ok(Some("10"))
}
test "isolated player" {
    provide { DataStore.simulated() } {
        assert Engine.datastoreGet("wallets","User_1")==Ok(None)
    }
}
test "unrelated" { assert true }
"#;
    for args in [&[][..], &["--release"]] {
        let dir=support::temp_project("[crate]\nname='app'\nversion='1.0.0'\nrealm='server'\ncapabilities=['datastore','yields']",source);
        let cache = dir.path().join("cache");
        let file = dir.path().join("src/lib.pr");
        let run = |expected| affected(&cache, dir.path(), args, expected);
        let all = run("ok");
        assert_eq!(all["result"]["affected"]["shared"], 2);
        assert!(indices(&run("ok")).is_empty());
        fs::write(&file, source.replace("==Ok(Some", " == Ok(Some")).unwrap();
        assert_eq!(indices(&run("ok")), [0, 1]);
        fs::write(
            &file,
            source
                .replace("==Ok(Some", " == Ok(Some")
                .replace("==Ok(None)", " == Ok(None)"),
        )
        .unwrap();
        assert_eq!(indices(&run("ok")), [2]);
        // Removing the producer's only service call must also invalidate
        // the unchanged consumer. Its current graph has no edge to deposit.
        fs::write(
            &file,
            source
                .replace("==Ok(Some", " == Ok(Some")
                .replace("==Ok(None)", " == Ok(None)")
                .replace(
                    "Engine.datastoreSet(\"wallets\",\"User_1\",\"10\")==Ok(())",
                    "true",
                ),
        )
        .unwrap();
        let bad = run("failed");
        assert_eq!(indices(&bad), [0, 1]);
        assert_eq!(bad["diagnostics"][0]["facts"]["test_index"], 1);
    }
}

#[test]
fn checked_calls_generics_transforms_handlers_and_implicit_cleanup_invalidate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph.pr");
    let cache = dir.path().join("cache");
    let source = r#"
signal changed: fn(int) in no_yield;
fn check_value(n:int) in no_yield { assert n == 7 }
fn adjust(n:inout int) { n=n+1 }
fn compare(x:int,y:int)->int { x-y }
fn pick<T>(v:T)->T { v }
fn cleanup() { assert true }
resource Ticket { deinit { cleanup() } }
test "row" { assert pick<int>(7)==7 }
test "name" { assert pick<string>("x")=="x" }
test "order" { assert [2,1].sort_by(compare)==[1,2] }
test "balance" { let n=atom(0) n.update(adjust) assert n.get()==1 }
test "signal" { let c=changed.connect(check_value) changed.emit(7) dispose(c) }
test "owned" { let t=Ticket.new() dispose(t) }
test "no dependencies" { assert true }
"#;
    fs::write(&path, source).unwrap();
    let run = |expected| affected(&cache, &path, &[], expected);
    assert_eq!(indices(&run("ok")), [0, 1, 2, 3, 4, 5, 6]);
    for (before, after, want) in [
        ("{ v }", "{ let y=v y }", &[0, 1][..]),
        ("{ x-y }", "{ y-x }", &[2]),
        ("n=n+1", "n=n+2", &[3]),
        ("n == 7", "n == 8", &[4]),
        (
            "cleanup() { assert true",
            "cleanup() { assert false",
            &[0, 1, 2, 3, 4, 5, 6],
        ),
    ] {
        let mutated = source.replace(before, after);
        assert_ne!(source, mutated);
        fs::write(&path, mutated).unwrap();
        let ok = before == "{ v }";
        let result = run(if ok { "ok" } else { "failed" });
        assert_eq!(indices(&result), want, "{before} {result}");
        fs::write(&path, source).unwrap();
        let restored = run("ok");
        if ok {
            assert_eq!(indices(&restored), want);
        } else {
            assert!(indices(&restored).is_empty());
        }
    }
}

#[test]
fn unknown_dispatch_observes_whole_program_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("closure.pr");
    let cache = dir.path().join("cache");
    let source = r#"
fn run(f:fn(int)->int in no_yield)->int in no_yield { f(2) }
fn scale(x:int)->int { x * 2 }
fn hidden()->int { 9 }
test "indirect" { assert run(scale)==4 }
test "independent" { assert true }
"#;
    fs::write(&path, source).unwrap();
    let run = |expected| affected(&cache, &path, &[], expected);
    assert_eq!(run("ok")["result"]["affected"]["conservative"], 1);
    assert!(indices(&run("ok")).is_empty());
    fs::write(&path, source.replace("{ 9 }", "{ 10 }")).unwrap();
    assert_eq!(indices(&run("ok")), [0]);
    fs::write(&path, source.replace("x * 2", "x * 3")).unwrap();
    assert_eq!(indices(&run("failed")), [0]);
}

#[test]
fn cache_misses_corruption_and_unusable_storage_never_hide_a_test() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("smoke.pr");
    let cache = dir.path().join("cache");
    fs::write(&path, BASIC).unwrap();
    let run = || affected(&cache, &path, &[], "ok");
    let confirm = |reason: &str| {
        let full = run();
        assert_eq!(indices(&full), [0, 1, 2, 3], "{full}");
        assert_eq!(full["result"]["affected"]["reason"], reason, "{full}");
    };
    confirm("missing");
    let file = entry(&cache);
    let mut bad: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    bad["cases"][0][1] = json!("0".repeat(64));
    fs::write(&file, bad.to_string()).unwrap();
    confirm("corrupt");
    fs::write(&file, b"{").unwrap();
    confirm("corrupt");
    fs::remove_file(&file).unwrap();
    confirm("missing");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    confirm("unavailable");
    assert!(file.is_dir());
    #[cfg(unix)]
    {
        let sentinel = dir.path().join("sentinel");
        fs::write(&sentinel, "do not replace").unwrap();
        fs::remove_dir(&file).unwrap();
        std::os::unix::fs::symlink(&sentinel, &file).unwrap();
        confirm("unavailable");
        assert_eq!(fs::read_to_string(sentinel).unwrap(), "do not replace");
        assert!(file.is_symlink());
    }
    let off = affected(Path::new("off"), &path, &[], "ok");
    assert_eq!(indices(&off), [0, 1, 2, 3]);
    assert_eq!(off["result"]["affected"]["cache"], "disabled");
}

#[test]
fn profiles_seeds_and_selection_scopes_cannot_share_a_green_result() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let path = dir.path().join("app.pr");
    fs::write(&path, BASIC).unwrap();
    for args in [
        &[][..],
        &["--seed", "18446744073709551615"],
        &["--backend", "lune"],
        &["--backend", "lune", "--optimize", "1"],
        &["--backend", "lune", "--release"],
        &["--backend", "r-engine"],
        &["--release"],
        &["--root-only"],
        &["--filter", "value", "--fail-empty"],
    ] {
        let run = || affected(&cache, &path, args, "ok");
        let all = run();
        let count = if args.contains(&"--filter") { 2 } else { 4 };
        assert_eq!(all["result"]["selected"], count, "{args:?} {all}");
        let again = run();
        assert_eq!(again["result"]["affected"]["skipped"], count);
        assert!(indices(&again).is_empty());
        assert!(indices(&report(&mut replay(&again), "ok")).is_empty());
    }
    let empty = affected(
        &cache,
        &path,
        &["--fail-empty", "--filter", "nothing"],
        "failed",
    );
    assert_eq!(empty["diagnostics"][0]["facts"]["issue"], "empty_selection");
    assert_eq!(empty["result"]["affected"]["cache"], "unchanged");
    for incompatible in [
        &["--schedule-seed", "2"][..],
        &["--schedule", "[]"],
        &["--test-indices", "1"],
        &["--replay-fingerprint", "abc"],
        &["--affected"],
    ] {
        affected(&cache, &path, incompatible, "invalid_input");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("test")
        .arg(&path)
        .arg("--affected")
        .env("PRISTINE_TEST_CACHE", &cache)
        .output()
        .unwrap();
    assert!(support::assert_ok(output).contains("4 of 4 skipped"));
    let v0 = support::cli("test", &path, &["--affected", "--json"]);
    assert!(!v0.status.success());
}

#[test]
#[cfg(unix)]
fn changed_luau_runner_or_interruption_cannot_use_or_advance_a_baseline() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let path = dir.path().join("app.pr");
    let runner = dir.path().join("lune");
    fs::write(&path, BASIC).unwrap();
    let script = "#!/bin/sh\nexec \"$REAL_LUNE\" \"$@\"\n";
    fs::write(&runner, script).unwrap();
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |expected| {
        report(
            cli(
                &cache,
                &path,
                &["--affected", "--backend", "lune", "--release"],
            )
            .env("PRISTINE_LUNE", &runner)
            .env("REAL_LUNE", support::lune_bin()),
            expected,
        )
    };
    let first = run("ok");
    assert_eq!(indices(&first), [0, 1, 2, 3]);
    assert!(indices(&run("ok")).is_empty());
    let file = entry(&cache);
    let prior = fs::read(&file).unwrap();
    fs::write(&runner, "#!/bin/sh\ncat >/dev/null\nexit 0\n").unwrap();
    let bad = run("incomplete");
    assert_eq!(indices(&bad), [0, 1, 2, 3]);
    assert_eq!(bad["result"]["affected"]["cache"], "unchanged");
    assert_eq!(fs::read(&file).unwrap(), prior);
    fs::write(&runner, format!("{script}# updated runner\n")).unwrap();
    let refresh = run("ok");
    assert_eq!(refresh["result"]["affected"]["reason"], "invalidated");
    assert_eq!(indices(&refresh), [0, 1, 2, 3]);
    let stale = report(
        replay(&first)
            .env("PRISTINE_LUNE", &runner)
            .env("REAL_LUNE", support::lune_bin()),
        "invalid_input",
    );
    assert_eq!(stale["diagnostics"][0]["facts"]["issue"], "stale_replay");
    fs::remove_file(&runner).unwrap();
    let unavailable = run("tool_error");
    assert_eq!(unavailable["result"]["affected"]["reason"], "unavailable");
}

#[test]
fn gameplay_mutations_never_omit_a_failure_in_the_full_suite() {
    let source = include_str!("../../../examples/treasure-haul/src/lib.pr");
    let game = support::temp_project(
        include_str!("../../../examples/treasure-haul/pristine.toml"),
        source,
    );
    let root = game.path();
    fs::write(
        root.join("src/recovery.pr"),
        include_str!("../../../examples/treasure-haul/src/recovery.pr"),
    )
    .unwrap();
    let cache = root.join("cache");
    let file = root.join("src/lib.pr");
    let failures = |r: &Value| {
        r["result"]["tests"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["status"] == "failed")
            .map(|row| row["index"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    for flags in [&[][..], &["--release"]] {
        fs::write(&file, source).unwrap();
        let full = affected(&cache, root, flags, "ok");
        let total = indices(&full).len();
        assert!(indices(&affected(&cache, root, flags, "ok")).is_empty());
        for (old, new) in [
            ("earn(inout xp, 25)", "earn(inout xp, 1)"),
            ("book.schema != 1", "book.schema != 2"),
            ("restore_bag(2, 20, p.items)", "restore_bag(1, 1, p.items)"),
        ] {
            assert_eq!(source.matches(old).count(), 1);
            fs::write(&file, source.replace(old, new)).unwrap();
            let all = report(&mut cli(&cache, root, flags), "failed");
            let sparse = affected(&cache, root, flags, "failed");
            assert!(!failures(&all).is_empty());
            assert_eq!(failures(&sparse), failures(&all), "{old} {sparse}");
            assert!(indices(&sparse).len() < total, "{old} {sparse}");
        }
    }
}
