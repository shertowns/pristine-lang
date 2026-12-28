use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

fn lint(path: &Path, args: &[&str], outcome: &str) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("lint")
        .arg(path)
        .arg("--json=v1")
        .args(args)
        .output()
        .unwrap();
    let data: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"));
    assert_eq!(data["outcome"], outcome, "{data}");
    assert_eq!(data["command"], "lint");
    assert_eq!(data["schema_version"], 1);
    assert_eq!(output.status.success(), outcome == "ok");
    data
}

const SOURCE: &str = r#"// if while for &&

pub
fn scan(
    items: Array<int>,
    flag: bool
) -> int {
    // && if
    let label = "for // while && match {}"
    var n = 0
    for v in items {
        if flag && v > 0 { n = n + 1 }
    }
    let head: Option<int> = items.get(0)
    match head { Some(x) => x, None => n }
}
test "if &&" { assert scan([], false) == 0 }"#;

#[test]
fn syntax_drives_metrics_and_inclusive_limits_locate_each_violation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.pr");
    let source = SOURCE.replace('\n', "\r\n");
    fs::write(&path, &source).unwrap();
    let result = &lint(
        &path,
        &[
            "--max-cc",
            "5",
            "--max-loc",
            "13",
            "--max-nesting",
            "2",
            "--max-params",
            "2",
            "--max-file-loc",
            "14",
        ],
        "ok",
    )["result"];
    assert_eq!(
        result["summary"],
        json!({"files":1,"loc":14,"functions":1,"max_cc":5,"issues":0})
    );
    let file = &result["files"][0];
    assert_eq!(file["comments"], 2);
    assert_eq!(file["blank"], 1);
    assert_eq!(file["lines"], 17);
    let routine = &file["functions"][0];
    let start = source.find("scan").unwrap();
    assert_eq!(
        routine,
        &json!({
            "name":"scan", "kind":"fn", "params":2, "loc":13, "start_line":3, "end_line":16,
            "cc":5, "nesting":2,"span":{"start":start,"end":start+4,"line":4,"column":4}
        })
    );
    let report = lint(
        &path,
        &[
            "--max-cc",
            "4",
            "--max-loc",
            "12",
            "--max-nesting",
            "1",
            "--max-params",
            "1",
            "--max-file-loc",
            "13",
        ],
        "failed",
    );
    for (i, d) in report["diagnostics"].as_array().unwrap().iter().enumerate() {
        assert_eq!(d["code"], format!("L000{}", i + 1));
        assert_eq!(d["file"], "main.pr");
        if i > 0 {
            assert_eq!(d["span"], routine["span"]);
        }
        assert_eq!(
            d["facts"]["actual"].as_u64().unwrap(),
            d["facts"]["limit"].as_u64().unwrap() + 1
        );
    }
    assert_eq!(report["result"]["summary"]["issues"], 5);
    let tests = lint(&path, &["--metrics-only", "--include-tests"], "ok");
    assert_eq!(tests["result"]["files"][0]["functions"][1]["kind"], "test");
    assert_eq!(tests["result"]["files"][0]["functions"][1]["cc"], 1);
    assert!(tests["result"]["limits"].is_null());
}

#[test]
fn lint_sees_original_modules_generics_and_no_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nseq={std='arrays'}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"use seq::reverse;
mod child;
mod empty;
pub fn ok() -> bool { wrap(5) == Some(5) && wrap(true) == Some(true) && reverse([0]) == [0] }
property "prop" (x: bool) { assert x || !x }
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/child.pr"),
        "// 雪\nfn wrap<T>(x:T) -> Option<T> { Some(x) }\nfn unused<T>(x:T) -> (T,T) { (x,x) }",
    )
    .unwrap();
    fs::write(root.join("src/empty.pr"), "").unwrap();
    fs::write(root.join("src/unlinked.pr"), "not part of this package").unwrap();
    let data = lint(root, &["--include-tests", "--max-cc", "2"], "failed");
    let files = data["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(files[0]["file"], "src/child.pr");
    assert_eq!(files[0]["functions"].as_array().unwrap().len(), 2);
    assert_eq!(files[0]["functions"][0]["name"], "wrap");
    assert_eq!(
        files[0]["functions"][0]["span"]["start"],
        "// 雪\nfn ".len()
    );
    assert_eq!(files[0]["functions"][1]["name"], "unused");
    assert_eq!(files[1]["lines"], 0);
    assert_eq!(files[2]["loc"], 5);
    assert_eq!(files[2]["functions"][1]["kind"], "property");
    assert_eq!(data["diagnostics"][0]["span"]["line"], 4);
    assert_eq!(data["diagnostics"][0]["file"], "src/lib.pr");
    assert_eq!(data["diagnostics"].as_array().unwrap().len(), 1);
}

#[test]
fn lint_rejects_bad_options_and_propagates_check_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invalid.pr");
    fs::write(&path, "fn wrong() -> int { false }").unwrap();
    assert_eq!(
        lint(&path, &[], "failed")["diagnostics"][0]["code"],
        "E0201"
    );
    for args in [
        &["--max-cc", "-1"][..],
        &["--max-loc"],
        &["--max-params", "0", "--max-params", "1"],
        &["--metrics-only", "--max-nesting", "3"],
        &["--include-tests", "--include-tests"],
        &["--invalid"],
    ] {
        lint(&path, args, "invalid_input");
    }
}

#[test]
fn quality_commands_do_not_publish_or_rewrite_project_locks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nseq={std='arrays'}\n",
    )
    .unwrap();
    fs::write(
        src.join("lib.pr"),
        r#"use seq::reverse;
property "involution" (n: int) { assert reverse(reverse([n, 2])) == [n, 2] }
"#,
    )
    .unwrap();
    let lock = root.join("pristine.lock");
    for existing in [false, true] {
        let stale = "format = 2\n[git]\n[packages]\n";
        if existing {
            fs::write(&lock, stale).unwrap();
        }
        for cmd in ["lint", "fuzz"] {
            let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
                .args([cmd, ".", "--json=v1"])
                .current_dir(root)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            if existing {
                assert_eq!(fs::read_to_string(&lock).unwrap(), stale, "{cmd}");
            } else {
                assert!(!lock.exists(), "{cmd} created a lockfile");
            }
            assert!(!root.join(".pristine").exists(), "{cmd} created a cache");
        }
    }
}

#[test]
fn standard_library_and_usage_examples_meet_the_default_limits() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for package in pristine::packages::STANDARD_LIBRARY {
        lint(&root.join("std").join(package.name), &[], "ok");
    }
    for example in [
        "expense-report",
        "daily-rewards",
        "reef-patrol",
        "harbor-ferry",
        "treasure-haul",
    ] {
        lint(&root.join("examples").join(example), &[], "ok");
    }
}

#[test]
fn quality_commands_explain_their_modes_and_format_aliases() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/daily-rewards");
    for name in ["fuzz", "lint", "std"] {
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args([name, "--help"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains(&format!("pristine {name} ")));
    }
    for name in ["fuzz", "lint"] {
        let invoke = |format: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
                .arg(name)
                .arg(&path)
                .arg(format)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        assert_eq!(invoke("--json"), invoke("--json=v1"));
    }
}

#[test]
fn else_if_counts_each_decision_at_the_same_level_in_statement_and_expression_forms() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chain.pr");
    fs::write(
        &path,
        r#"
fn choose(n:int) -> int {
    if n == 1 { 1 } else if n == 2 { 2 } else if n == 3 { 3 }
    else if n == 4 { 4 } else if n == 5 { 5 } else { 6 }
}
fn update(n:int, v:Option<int>) -> int {
    var x = 0
    if n == 1 { x = 1 } else // chain with comments
    if let y = v[] { x = y } else if n == 3 { x = 3 } else { x = 4 }
    x
}
fn explicit(n:int) -> int {
    if n == 1 { 1 } else { if n == 2 { 2 } else { 3 } }
}
fn branch(n:int) -> int {
    var x = 3
    if n == 1 { x = 1 } else { if n == 2 { x = 2 } }
    x
}
fn unbraced(r:Result<int,int>, ok:bool) -> int {
    match r { Ok(x) => if ok { x } else { 0 }, Err(e) => e }
}
fn identifiers(r:Result<int,int>) -> int {
    match r { Ok(if_a) => if_a, Err(if_b) => if_b }
}
fn braced(r:Result<int,int>, ok:bool) -> int {
    match r { Ok(x) => { if ok { x } else { 0 } }, Err(e) => e }
}
"#,
    )
    .unwrap();
    let report = lint(&path, &["--max-nesting", "1"], "failed");
    let routines = report["result"]["files"][0]["functions"]
        .as_array()
        .unwrap();
    let expected = [(6, 1), (4, 1), (3, 2), (3, 2), (3, 2), (2, 1), (3, 2)];
    assert_eq!(routines.len(), expected.len());
    for (routine, (cc, nesting)) in routines.iter().zip(expected) {
        assert_eq!(routine["cc"], cc, "{routine}");
        assert_eq!(routine["nesting"], nesting, "{routine}");
    }
    assert_eq!(report["result"]["summary"]["issues"], 4);
}

#[test]
fn lint_points_to_the_write_and_suspension_without_changing_metrics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("late.pr");
    let source = r#"fn pause() uses yields { sleep(1) }
fn update(part: Part) uses reads, writes, yields {
    pause()
    let label = "雪" part.setName(label)
}"#;
    fs::write(&path, source).unwrap();
    let report = lint(&path, &[], "failed");
    assert_eq!(report["result"]["summary"]["issues"], 1);
    let issue = &report["diagnostics"][0];
    assert_eq!(issue["code"], "L0006");
    assert_eq!(issue["file"], "late.pr");
    let start = source.find("part.setName").unwrap();
    let column = source[..start].lines().last().unwrap().chars().count() + 1;
    assert_eq!(
        issue["span"],
        json!({
            "start":start, "end":start + 4, "line":4, "column":column
        })
    );
    let pause = source.rfind("pause()").unwrap();
    assert_eq!(
        issue["facts"],
        json!({
            "kind":"stale_handle", "binding":"part", "guard":"Engine.inDataModel(part)",
            "suspension":{"start":pause, "end":pause + 7, "line":3, "column":5}
        })
    );
    let plain = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("lint")
        .arg(&path)
        .output()
        .unwrap();
    assert!(!plain.status.success());
    let stderr = String::from_utf8_lossy(&plain.stderr);
    assert!(
        stderr.contains(&format!("late.pr:4:{column}: L0006: ")),
        "{stderr}"
    );
    assert!(stderr.contains("Engine.inDataModel(part)"));
    let metrics = lint(&path, &["--metrics-only"], "ok");
    assert_eq!(metrics["result"]["files"], report["result"]["files"]);
    assert_eq!(metrics["diagnostics"], json!([]));
}

fn stale_sites(source: &str, args: &[&str]) -> Vec<(String, u64, u64)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.pr");
    fs::write(&path, source).unwrap();
    let report = lint(&path, args, "failed");
    report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            assert_eq!(d["code"], "L0006", "{d}");
            (
                d["facts"]["binding"].as_str().unwrap().to_owned(),
                d["span"]["line"].as_u64().unwrap(),
                d["facts"]["suspension"]["line"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn liveness_guards_respect_copies_early_returns_and_fresh_assignments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("guarded.pr");
    fs::write(
        &path,
        r#"fn safe(a: Part, b: Part, ok: bool) uses reads, writes, yields {
    let copy = a
    sleep(1)
    if !Engine.inDataModel(a) || !ok { return }
    copy.setName("current")
    if Engine.inDataModel(b) && ok { b.setName("alive") }
    if ok { sleep(1) return }
    a.setName("still current")
    assert Engine.inDataModel(b)
    b.setName("also good")
}
fn replaced(prior: Roblox.Part) uses reads, writes, yields, io(roblox) {
    var next = prior
    sleep(1)
    next = Roblox.new("Part")
    next.setName("fresh")
}
fn handles(life: Lifetime, native: Roblox.Part) uses reads, writes, yields, io(roblox) {
    sleep(1)
    let name = native.Name
    if native.IsDescendantOf(Roblox.game()) { native.setName("active") }
    if Engine.alive(life) {
        let fresh = Roblox.newIn(life, "Folder")
        fresh.setName(name)
    }
}
fn still_here(p: Roblox.Part) uses reads, writes, yields, io(roblox) {
    sleep(1)
    if p.Parent == None { return }
    p.setName("active")
}
fn teardown(life: Lifetime) uses reads, writes, yields {
    sleep(1)
    Engine.endLifetime(life)
}"#,
    )
    .unwrap();
    lint(&path, &[], "ok");
    let source = r#"fn paths(a: Part, b: Part, ok: bool) uses reads, writes, yields {
    if ok { sleep(1) }
    if Engine.inDataModel(a) { b.setName("unchecked") }
    if Engine.inDataModel(a) || ok { a.setName("unchecked") }
    if ok { assert Engine.inDataModel(a) }
    a.setName("unchecked")
    assert Engine.inDataModel(a)
    sleep(2)
    let copy = a
    copy.setName("stale again")
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [
            ("b".into(), 3, 2),
            ("a".into(), 4, 2),
            ("a".into(), 6, 2),
            ("copy".into(), 10, 8)
        ]
    );
}

#[test]
fn suspensions_include_native_and_engine_calls_await_helpers_and_invocations() {
    let source = r#"fn stale(life: Lifetime, p: Roblox.Part) uses reads, writes, yields, io(roblox) {
    let _ = p.WaitForChild("folder", 3.0)
    p.setName("stale")
    let fresh = Roblox.newIn(life, "Part")
    let _ = Roblox.cloneIn(life, fresh)
}
fn update(root: Folder) uses reads, writes, yields {
    let _ = Engine.waitForChild(root, "thing", 1.0)
    Engine.setAttrBool(root,"active",true)
}
fn completion(done: Completion<int>, p: Part) uses writes, awaits {
    let _ = done.await()
    p.setName("done")
}
fn callback(pause: fn() uses yields, p: Part) uses writes, yields {
    pause()
    p.setName("done")
}
fn wait() -> string uses yields { sleep(1) "ready" }
fn pending(p: Part) uses writes, yields { p.setName(wait()) }
fn rename(p: Part) uses writes { p.setName("ready") }
fn update_later(p: Part) uses writes, yields { sleep(1) rename(p) }"#;
    assert_eq!(
        stale_sites(source, &[]),
        [
            ("p".into(), 3, 2),
            ("life".into(), 4, 2),
            ("life".into(), 5, 2),
            ("root".into(), 9, 8),
            ("p".into(), 13, 12),
            ("p".into(), 17, 16),
            ("p".into(), 20, 20),
            ("p".into(), 22, 22)
        ]
    );
}

#[test]
fn task_and_closure_bodies_have_their_own_flow_and_tests_are_opt_in() {
    let source = r#"fn child(p: Part) uses reads,writes,yields {
    let scope = TaskScope.new()
    spawn(scope) { sleep(1) p.setName("spawn") }
    p.setName("in caller")
    join(scope)
    p.setName("after join")
}
fn delayed(p: Part) uses reads, writes, yields {
    let callback:fn() uses writes,yields = || { sleep(1) p.setName("in callback") }
    p.setName("in caller")
}
test "test lifetime" {
    let s = Scope.new()
    let life = Engine.lifetime(s)
    sleep(1)
    Engine.onCleanup(life, || {})
    dispose(s)
}"#;
    let mut expected = vec![("p".into(), 3, 3), ("p".into(), 6, 5), ("p".into(), 9, 9)];
    assert_eq!(stale_sites(source, &[]), expected);
    expected.push(("life".into(), 16, 15));
    assert_eq!(stale_sites(source, &["--include-tests"]), expected);
}

#[test]
fn service_suspension_and_player_checks_use_submodule_locations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        r#"[crate]
name = "game"
version = "1.0.0"
realm = "server"
capabilities = ["reads","writes","yields","datastore"]
"#,
    )
    .unwrap();
    fs::write(root.join("src/lib.pr"), "mod session;").unwrap();
    fs::write(
        root.join("src/session.pr"),
        r#"fn load(player: Player) uses reads, writes, yields, io(datastore) {
    let _ = Engine.datastoreGet("profiles", "slot")
    Engine.kick(player, "late")
}
fn guarded(player: Player) uses reads, writes, yields {
    sleep(1)
    if Engine.connected(player) { Engine.kick(player, "ok") }
}
fn profile(player: Player) uses reads, yields, io(datastore) {
    let _ = Engine.datastoreGet("profiles", int_text(Engine.userId(player)))
}
fn read_only(player: Player) uses reads, yields, io(datastore) {
    sleep(1)
    profile(player)
}"#,
    )
    .unwrap();
    let report = lint(root, &[], "failed");
    let issues = report["diagnostics"].as_array().unwrap();
    assert_eq!(issues.len(), 1, "{report}");
    let d = &issues[0];
    assert_eq!(d["code"], "L0006", "{report}");
    assert_eq!(d["file"], "src/session.pr");
    assert_eq!(d["span"]["line"], 3);
    assert_eq!(d["facts"]["suspension"]["line"], 2);
    assert_eq!(d["facts"]["guard"], "Engine.connected(player)");
}

#[test]
fn lifetime_ownership_checks_cover_destructuring_and_iteration() {
    let source = r#"fn optional(opt: Option<Lifetime>) uses reads, writes, yields {
    if let life = opt[] {
        sleep(1)
        let owner = Scope.new()
        life.own(owner)
    }
}
fn matched(opt: Option<Lifetime>) uses reads, writes, yields {
    sleep(1)
    match opt {
        Some(life) => { let owner = Scope.new() life.own(owner) },
        None => (),
    }
}
fn tuple(pair: (Lifetime, int)) uses reads, writes, yields {
    let (life, _) = pair
    sleep(1)
    let owner = Scope.new()
    life.own(owner)
}
fn array(items: Array<Lifetime>) uses reads, writes, yields {
    for life in items {
        sleep(1)
        let owner = Scope.new()
        life.own(owner)
    }
}
fn guarded(opt: Option<Lifetime>) uses reads, writes, yields {
    sleep(1)
    if let life = opt[] {
        if Engine.alive(life) { let owner = Scope.new() life.own(owner) }
    }
    let root = Scope.new()
    sleep(1)
    let child = Scope.new()
    root.own(child)
    dispose(root)
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [
            ("life".into(), 5, 3),
            ("life".into(), 11, 9),
            ("life".into(), 19, 17),
            ("life".into(), 25, 23),
        ]
    );
}

#[test]
fn narrowing_and_native_casts_retain_identity_and_parent_matches_guard_one_arm() {
    let source = r#"fn narrowed(raw: Instance) uses reads, writes, yields {
    sleep(1)
    match Engine.asPart(raw) {
        Some(part) => part.setName("stale"),
        None => (),
    }
}
fn native(raw: Roblox.Instance) uses reads, writes, yields, io(roblox) {
    sleep(1)
    match Roblox.cast(raw, "Part") {
        Some(part) => part.setName("stale"),
        None => (),
    }
}
fn guarded(raw: Roblox.Part) uses reads, writes, yields, io(roblox) {
    sleep(1)
    match raw.Parent {
        Some(_) => raw.setName("still attached"),
        None => raw.setName("unchecked"),
    }
}
fn aliases(raw: Instance) uses reads, writes, yields {
    sleep(1)
    match Engine.asPart(raw) {
        Some(part) => { if Engine.inDataModel(raw) { part.setName("checked") } },
        None => (),
    }
}
fn register(d: Roblox.DragDetector, f: Roblox.Function) uses reads, writes, yields, io(roblox) {
    sleep(1)
    let c = d.AddConstraintFunction(1, f)
    dispose(c)
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [
            ("part".into(), 4, 2),
            ("part".into(), 11, 9),
            ("raw".into(), 19, 16),
            ("d".into(), 31, 30),
        ]
    );
}

#[test]
fn inout_writes_and_consuming_helpers_use_the_invocation_contract() {
    let source = r#"fn rename(p: inout Part) uses writes { p.setName("changed") }
fn pair(a: Part, b: Part) uses writes { a.setName("first") b.setName("second") }
fn consume(owner: Scope) uses reads, writes, yields { sleep(1) dispose(owner) }
fn update(part: Part) uses reads, writes, yields {
    var p = part
    let owner = Scope.new()
    consume(owner)
    rename(inout p)
    pair(p, p)
    if Engine.inDataModel(p) { rename(inout p) }
}
fn release(owner: Scope) uses reads, writes { dispose(owner) }
fn immediate(part: Part) uses reads, writes {
    let owner = Scope.new()
    release(owner)
    part.setName("safe")
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [("p".into(), 8, 7), ("p".into(), 9, 7)]
    );
}

#[test]
fn lifetime_facts_end_with_the_binding_when_an_owner_reuses_its_name() {
    let source = r#"fn pattern(opt: Option<Lifetime>) uses reads, writes, yields {
    if let s = opt[] { sleep(1) } else { return }
    let s = Scope.new()
    let child = Scope.new()
    s.own(child)
    dispose(s)
}
fn branch_local(life: Lifetime, ok: bool) uses reads, writes, yields {
    if ok { let s = life sleep(1) } else { return }
    let initial = Scope.new()
    let s = move initial
    let child = Scope.new()
    s.own(child)
    dispose(s)
}
fn matched(app: AppScope, opt: Option<Lifetime>) uses reads, writes, yields {
    match opt { Some(s) => { sleep(1) }, None => { return } }
    let s = app
    let child = Scope.new()
    s.own(child)
}
fn actually_stale(s: Lifetime, ok: bool) uses reads, writes, yields {
    if ok { sleep(1) } else { return }
    let child = Scope.new()
    s.own(child)
}"#;
    assert_eq!(stale_sites(source, &[]), [("s".into(), 25, 23)]);
}

#[test]
fn liveness_follows_repeated_iterations_and_rechecks_loop_guards() {
    let source = r#"fn repeat_write(part: Part) uses reads, writes, yields {
    for i in range(0, 3) {
        part.setName("step")
        sleep(1)
        continue
    }
}
fn stop_early(part: Part) uses reads, writes, yields {
    for i in range(0, 3) {
        part.setName("once")
        sleep(1)
        break
    }
}
fn single(part: Part) uses reads, writes, yields {
    for i in range(0, 1) { part.setName("once") sleep(1) }
}
fn guarded(part: Part) uses reads, writes, yields {
    while Engine.inDataModel(part) max(3) {
        part.setName("valid")
        sleep(1)
    }
}
fn unguarded(part: Part, active: bool) uses reads, writes, yields {
    while active max(3) {
        part.setName("before")
        sleep(1)
        part.setName("after")
    }
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [
            ("part".into(), 3, 4),
            ("part".into(), 26, 27),
            ("part".into(), 28, 27),
        ]
    );
}

#[test]
fn deferred_writes_include_early_return_break_and_continue_paths() {
    let source = r#"fn returning(part: Part, leave: bool) uses reads, writes, yields {
    defer { part.setName("done") }
    if leave { sleep(1) return }
}
fn iterating(part: Part, stop: bool) uses reads, writes, yields {
    for i in range(0, 1) {
        defer { part.setName("finish iteration") }
        sleep(1)
        if stop { break }
        continue
    }
}
fn separate(part: Part) uses reads, writes, yields {
    defer { part.setName("outer") }
    let work: fn() uses yields = || { sleep(1) return }
    let _ = work
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [("part".into(), 2, 3), ("part".into(), 7, 8)]
    );
}

#[test]
fn each_defer_sees_only_its_own_captures_with_their_exit_liveness() {
    let source = r#"resource record BoxScope { root: Scope }
fn run(life: Lifetime) uses reads, writes, yields {
    let tasks = TaskScope.new()
    spawn(tasks) {
        defer {
            let root = Scope.new()
            let item = BoxScope { root }
            let BoxScope { root: s } = item
            let child = Scope.new()
            s.own(child)
            dispose(s)
            let captured = Scope.new()
            life.own(captured)
        }
        let s = life
        defer {
            let last = Scope.new()
            s.own(last)
        }
        sleep(1)
    }
    join(tasks)
}"#;
    assert_eq!(
        stale_sites(source, &[]),
        [("life".into(), 13, 20), ("s".into(), 18, 20)]
    );
}

#[test]
fn deferred_writes_see_suspensions_after_registration() {
    let source = r#"fn deferred(part: Part) uses reads, writes, yields {
    defer { part.setName("cleanup") }
    part.setName("immediate")
    sleep(1)
}
fn guarded(part: Part) uses reads, writes, yields {
    defer { if Engine.inDataModel(part) { part.setName("checked") } }
    sleep(1)
}"#;
    assert_eq!(stale_sites(source, &[]), [("part".into(), 2, 4)]);
}

#[test]
fn client_camera_advice_uses_fresh_handles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='view'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes','yields']\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"fn stale(camera: Camera, subject: CameraSubject) uses reads, writes, yields {
    sleep(1)
    Engine.setCameraSubject(camera, subject)
}
fn fresh(part: Part) uses reads, writes, yields {
    sleep(1)
    if !Engine.inDataModel(part) { return }
    match Engine.currentCamera() {
        Some(camera) => Engine.setCameraSubject(camera, Engine.partSubject(part)),
        None => (),
    }
}"#,
    )
    .unwrap();
    let report = lint(root, &[], "failed");
    let issues = report["diagnostics"].as_array().unwrap();
    assert_eq!(issues.len(), 2, "{report}");
    for (d, binding) in issues.iter().zip(["camera", "subject"]) {
        assert_eq!(d["code"], "L0006");
        assert_eq!(d["facts"]["binding"], binding);
        assert_eq!(d["span"]["line"], 3);
        let guard = d["facts"]["guard"].as_str().unwrap();
        assert!(
            guard.contains("fresh") && !guard.contains("inDataModel"),
            "{guard}"
        );
    }
}
