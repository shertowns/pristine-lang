mod support;

use serde_json::{json, Value};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;
use support::{assert_ok, cli_in, luau_analyze, run_lune_in, write_package};

const PROJECT: &str = "default.project.json";
const WIDTH: usize = 32;
const GROUPS: usize = 32;

// With 1,024 leaves the unsplit App reaches Solver V2's complexity limit in
// both profiles. Keep every leaf reachable without exporting a huge table or
// making any one expression deep enough to hit the solver's recursion limit.
fn program(groups: usize) -> String {
    let mut source = String::from(
        r#"use math::tick;
pub const BASE: int = 17
fn init(app: AppScope) uses reads, writes { assert tick() == 2 }
pub fn start() uses reads, writes { assert tick() == 3 }
pub fn counter() -> atom<int> uses writes { atom(BASE) }
pub fn current(count: atom<int>) -> int uses reads { count.get() }
"#,
    );
    for i in 0..groups * WIDTH {
        writeln!(
            source,
            "fn leaf{i}(count:atom<int>, x:int) -> int uses writes {{"
        )
        .unwrap();
        source.push_str("    count.update(|v| v + 1)\n");
        for j in 0..4 {
            writeln!(source, "    if x == {j} {{ return x + {} }}", i + j).unwrap();
        }
        writeln!(source, "    x - {i}\n}}").unwrap();
    }
    for group in 0..groups {
        let calls = (group * WIDTH..(group + 1) * WIDTH)
            .map(|i| format!("leaf{i}(count,x)"))
            .collect::<Vec<_>>()
            .join(" + ");
        writeln!(
            source,
            "fn group{group}(count:atom<int>, x:int) -> int uses writes {{ {calls} }}"
        )
        .unwrap();
    }
    source.push_str("pub fn run(count:atom<int>, x:int) -> int uses reads, writes { tick()");
    for group in 0..groups {
        write!(source, " + group{group}(count,x)").unwrap();
    }
    source.push_str(" }\n");
    source
}

fn fixture(groups: usize) -> tempfile::TempDir {
    project(
        &program(groups),
        include_str!("fixtures/realm/dependency.pr"),
    )
}

fn project(app: &str, math: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_package(
        root,
        "[crate]\nname='app'\nversion='0.1.0'\nrealm='client'\ncapabilities=['reads','writes','yields']\n[dependencies]\nmath={path='math'}\n",
        app,
    );
    // The dependency installs a signal listener in init and consumes tick 1.
    write_package(
        &root.join("math"),
        "[crate]\nname='math'\nversion='0.1.0'\ncapabilities=['reads','writes','yields']\n",
        math,
    );
    fs::create_dir(root.join("slots")).unwrap();
    fs::write(
        root.join("slots/boot.client.luau"),
        "-- pristine:bootstrap\n",
    )
    .unwrap();
    fs::write(root.join("slots/app.luau"), "-- pristine:module app\n").unwrap();
    fs::write(root.join("slots/math.luau"), "-- pristine:module math\n").unwrap();
    let project = json!({"name":"App", "tree":{
        "$className":"DataModel",
        "ReplicatedFirst":{
            "Boot":{"$path":"slots/boot.client.luau"},
            "App":{"$path":"slots/app.luau"},
            "Math":{"$path":"slots/math.luau"}
        }
    }});
    fs::write(root.join(PROJECT), project.to_string()).unwrap();
    dir
}

fn run_place(root: &Path, checks: &str, args: &[&str]) {
    let loader = r#"
local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
local function wrap(inst)
    return {
        instance = inst,
        GetService = function(_, name) return wrap(inst:GetService(name)) end,
        WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name), name)) end,
    }
end
local cache = {}
local env = {game = wrap(tree), task = require("@lune/task")}
local function load(inst)
    return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
end
env.require = function(target)
    local inst = target.instance
    assert(inst:IsA("ModuleScript"))
    if not cache[inst] then cache[inst] = load(inst) end
    return cache[inst]
end
local folder = tree.ReplicatedFirst
load(folder.Boot)
load(folder.Boot)
local app = folder.App
local api = assert(cache[app])
"#;
    fs::write(
        root.join("run.luau"),
        [loader, checks, "print('complete')"].concat(),
    )
    .unwrap();
    let out = run_lune_in(root, "run.luau", args);
    assert_eq!(out.trim(), "complete");
}

fn exercise(root: &Path, groups: usize, chunks: usize) {
    let checks = r#"
local args = require("@lune/process").args
local n = tonumber(args[1])
assert(cache[folder.Math] and #folder.Math:GetChildren() == 0)
local children = app:GetChildren()
assert(#children == tonumber(args[2]))
for i = 1, #children do
    local name = string.format("__Pristine_%03d", i)
    local child = assert(app:FindFirstChild(name), name)
    assert(child:IsA("ModuleScript") and cache[child], name)
    assert(string.find(app.Source, ':WaitForChild("' .. name .. '")', 1, true), name)
end
assert(api.BASE == 17 and api["$realm"].app and type(api.start) == "function")
assert(api.leaf0 == nil and api.group0 == nil and api.init == nil)
local count = api.counter()
local sum = n * (n - 1) / 2
assert(api.current(count) == 17)
assert(api.run(count, 2) == 4 + sum + 4 * n)
assert(api.current(count) == 17 + n)
assert(api.run(count, -1) == 5 - sum - n)
assert(api.current(count) == 17 + 2 * n)
"#;
    run_place(
        root,
        checks,
        &[&(groups * WIDTH).to_string(), &chunks.to_string()],
    );
}

fn build(root: &Path, release: bool) -> Vec<String> {
    let mut args = vec!["build", ".", "--rojo", PROJECT, "-o", "output.rbxlx"];
    if release {
        args.push("--release");
    }
    assert_ok(cli_in(root, &args));
    luau_analyze::rbxlx_sources(&root.join("output.rbxlx"))
}

#[test]
fn large_linked_module_passes_strict_v2_and_shares_state_across_children() {
    let dir = fixture(1);
    let root = dir.path();
    let small = build(root, false);
    assert_eq!(small.len(), 3);
    exercise(root, 1, 0);

    fs::write(root.join("src/lib.pr"), program(GROUPS)).unwrap();
    for release in [false, true] {
        let sources = build(root, release);
        assert!(
            sources.len() >= 5,
            "expected Boot, App, Math and split children"
        );
        for marker in [
            "local task_runtime = (function()",
            "task_runtime.host(task_enqueue",
        ] {
            let count = sources
                .iter()
                .map(|s| s.matches(marker).count())
                .sum::<usize>();
            assert_eq!(count, 1, "expected one {marker}");
        }
        for (i, code) in sources.iter().enumerate() {
            for suppression in ["--!nocheck", "--!nonstrict", "--!nolint"] {
                assert!(!code.contains(suppression), "script {i} uses {suppression}");
            }
            luau_analyze::check_roblox(&format!("split_{i}"), code);
        }
        exercise(root, GROUPS, sources.len() - 3);
        if !release {
            assert!(build(root, false) == sources, "unstable split output");
            // Only App changes. Boot and the small dependency stay byte-identical.
            assert_eq!(small.iter().filter(|s| sources.contains(s)).count(), 2);
        }
    }
}

#[test]
fn dense_dependency_shares_signals_singletons_and_workers_across_installers() {
    let mut math = String::from("enum Choice { Left, Right }\npub type Side = Choice\n");
    math.push_str(include_str!("fixtures/realm/dependency.pr"));
    math.push_str("pub fn first() -> Side { Choice.Left }\n");
    math.push_str(
        "pub fn left() -> Array<int> uses yields in serial { Parallel.range(2, |i| i + 2) }\n",
    );
    // This many short branches can exceed V2's limit well below 128 KiB.
    for i in 0..144 {
        writeln!(math, "pub fn dense{i}(x:int) -> int {{").unwrap();
        for j in 0..4 {
            writeln!(math, "if x == {j} {{ return x + {} }}", i + j).unwrap();
        }
        writeln!(math, "x - {i}\n}}").unwrap();
    }
    math.push_str("pub fn last() -> Side { Choice.Left }\n");
    math.push_str(
        "pub fn right() -> Array<int> uses yields in serial { Parallel.range(2, |i| i + 4) }\n",
    );
    math.push_str("pub fn fire(out: atom<int>) uses reads,writes { observed.emit(out) }\n");
    let app = r#"use math::{Side,first,last,left,right,tick,fire};
fn init(app: AppScope) uses reads,writes { assert tick() == 2 }
pub fn start() uses reads,writes {
    let out = atom(0)
    fire(out)
    assert out.get() == 3
}
pub fn a() -> Side { first() }
pub fn b() -> Side { last() }
pub fn x() -> Array<int> uses yields in serial { left() }
pub fn y() -> Array<int> uses yields in serial { right() }
"#;
    let dir = project(app, &math);
    for release in [false, true] {
        let sources = build(dir.path(), release);
        for (i, code) in sources.iter().enumerate() {
            luau_analyze::check_roblox(&format!("dependency_{i}"), code);
            // Studio can infer an error union here even when the pinned CLI passes.
            if code.contains("local function signal_emit") {
                assert!(code.contains("local handler: SignalHandler?"));
            }
        }
        assert!(
            sources == build(project(app, &math).path(), release),
            "checkout-dependent worker IDs"
        );
        run_place(
            dir.path(),
            r#"
local children = folder.Math:GetChildren()
assert(#app:GetChildren() == 0 and #children >= 2)
local emitOnly = folder.Math.__Pristine_002.Source
assert(emitOnly:find("local function signal_emit", 1, true))
assert(not emitOnly:find("local function signal_connect", 1, true))
local bytes = 0
for _, child in children do bytes += #child.Source end
assert(bytes < 128 * 1024, bytes)
assert(api.a() == api.b(), "lost singleton identity")
assert(api.x()[2] == 3 and api.y()[2] == 5, "parallel worker collision")
"#,
            &[],
        );
    }
}

#[test]
fn live_chunks_regenerate_without_overwriting_edits_and_retire_on_shrink() {
    let dir = fixture(GROUPS);
    let root = dir.path();
    let emit = || cli_in(root, &["emit-tree", ".", "--rojo", PROJECT]);
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let original = read(PROJECT);
    let mut collision: Value = serde_json::from_str(&original).unwrap();
    collision["tree"]["ReplicatedFirst"]["App"]["__Pristine_001"] =
        json!({"$path":"authored.luau"});
    fs::write(root.join("authored.luau"), "return 42\n").unwrap();
    fs::write(root.join(PROJECT), collision.to_string()).unwrap();
    let slots = || {
        [
            PROJECT,
            "slots/app.luau",
            "slots/boot.client.luau",
            "slots/math.luau",
            "authored.luau",
        ]
        .map(read)
    };
    let before = slots();
    assert!(!emit().status.success());
    assert!(slots() == before, "overwrote a slot on a name collision");
    fs::write(root.join(PROJECT), &original).unwrap();

    assert_ok(emit());
    let published = slots();
    let layout: Value = serde_json::from_str(&published[0]).unwrap();
    let app = &layout["tree"]["ReplicatedFirst"]["App"];
    assert_eq!(app["$path"], "slots/app.luau");
    let children: Vec<_> = app
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, _)| name.starts_with("__Pristine_"))
        .map(|(_, node)| {
            let path = node["$path"]["optional"].as_str().unwrap();
            assert!(Path::new(path).is_relative());
            (path, read(path))
        })
        .collect();
    assert!(children.len() >= 2);
    // Test the live files as Rojo sees them, without another compiler pass.
    assert_ok(
        Command::new(std::env::var_os("PRISTINE_ROJO").unwrap_or_else(|| "rojo".into()))
            .current_dir(root)
            .args(["build", PROJECT, "-o", "output.rbxlx"])
            .output()
            .unwrap(),
    );
    exercise(root, GROUPS, children.len());

    for fresh_checkout in [false, true] {
        if fresh_checkout {
            for (file, _) in &children {
                fs::remove_file(root.join(file)).unwrap();
            }
        }
        assert_ok(emit());
        assert!(slots() == published, "project or parent slots changed");
        for (file, source) in &children {
            assert!(read(file) == *source, "inconsistent child {file}");
        }
    }

    // An edited child must also be protected when it would be removed.
    let (first, source) = &children[0];
    let edited = format!("{source}\n-- local edit\n");
    fs::write(root.join(first), &edited).unwrap();
    fs::write(root.join("src/lib.pr"), program(1)).unwrap();
    assert!(!emit().status.success());
    assert!(slots() == published);
    assert!(read(first) == edited);
    for (file, source) in &children[1..] {
        assert!(read(file) == *source, "lost {file} during failed cleanup");
    }

    fs::write(root.join(first), source).unwrap();
    // Building from the published tree must also drop stale children in the
    // place, leaving the live sources alone until emit-tree runs.
    assert_eq!(build(root, false).len(), 3);
    exercise(root, 1, 0);
    assert!(slots() == published);
    assert_ok(emit());
    assert_eq!(read(PROJECT), original);
    assert!(!read("slots/app.luau").contains("__Pristine_"));
    for (file, _) in &children {
        assert!(!root.join(file).exists(), "left stale child {file}");
    }

    // A file can collide on disk even when no instance maps to it yet.
    fs::write(root.join(first), "return 99\n").unwrap();
    fs::write(root.join("src/lib.pr"), program(GROUPS)).unwrap();
    let before = slots();
    assert!(!emit().status.success());
    assert_eq!(read(first), "return 99\n");
    assert!(slots() == before);
}
