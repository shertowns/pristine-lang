mod support;

use pristine::{compile, EmitTarget, ModelInstance, Value};
use std::{fs, process::Command};
use support::luau_analyze;

const SOURCE: &str = include_str!("fixtures/tasks/structured.pr");

#[test]
fn reference_groups() {
    let module = compile(SOURCE).unwrap();
    assert_eq!(module.run("order", &[]).unwrap(), Value::Int(123));
    assert_eq!(
        module.run("tuple_and_captures", &[]).unwrap(),
        Value::Int(18)
    );
    assert_eq!(module.run("delayed_first", &[]).unwrap(), Value::Int(2));
    module.run("branch_lifetime", &[]).unwrap();
    module.run("branch_cleanup", &[]).unwrap();
    let failure = module.run("aborted_winner", &[]).unwrap_err();
    assert_eq!(failure.span.start, SOURCE.find("91 == 92").unwrap());
    assert_eq!(failure.attached.len(), 1);
    let counts = module.resource_counts()["__release_Bad"];
    assert_eq!((counts.acquired, counts.released), (2, 2));
    for (name, panic, count) in [
        ("transfer", false, 2),
        ("sibling_panic", true, 3),
        ("cleanup_panic", true, 4),
        ("branch_exit", false, 5),
        ("cancelled_delivery", false, 6),
        ("records", false, 8),
    ] {
        assert_eq!(module.run(name, &[]).is_err(), panic, "{name}");
        let counts = module.resource_counts()["__release_Lease"];
        assert_eq!((counts.acquired, counts.released), (count, count), "{name}");
    }
    for empty in [true, false] {
        module.run("optional", &[Value::Bool(empty)]).unwrap();
    }
    let counts = module.resource_counts()["__release_Lease"];
    assert_eq!((counts.acquired, counts.released), (10, 10));
    let folder = Value::Engine(ModelInstance::new("Folder", "root", vec![], false, false));
    assert_eq!(
        module.run("engine_probe", &[folder]).unwrap(),
        Value::Bool(true)
    );
    let counts = module.resource_counts()["__release_Lease"];
    assert_eq!((counts.acquired, counts.released), (12, 12));
}

#[test]
fn luau_groups() {
    let code = compile(SOURCE)
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    luau_analyze::check("structured", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("compiled.luau"), code).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("groups.luau"),
        include_str!("fixtures/tasks/groups.luau"),
    )
    .unwrap();
    fs::write(dir.path().join("run.luau"), r#"
local fs, luau = require("@lune/fs"), require("@lune/luau")
for level = 0, 2 do
    local function loadFile(path, env)
        local chunk = luau.compile(fs.readFile(path), {optimizationLevel = level})
        return luau.load(chunk, {environment = env, injectGlobals = true})()
    end
    local modules = {["./compiled"] = loadFile("compiled.luau", {typeof = function(v) return if type(v) == "table" and v.mockFolder then "Instance" else typeof(v) end}), ["./tasks"] = loadFile("tasks.luau", {})}
    loadFile("groups.luau", {require = function(name) return assert(modules[name]) end})
end
"#).unwrap();
    let bin = support::repo().join("tools/.bin");
    for (name, args) in [
        ("luau-analyze", &["tasks.luau", "groups.luau"][..]),
        ("lune", &["run", "run.luau"][..]),
    ] {
        support::assert_ok(
            Command::new(bin.join(name))
                .args(args)
                .current_dir(dir.path())
                .output()
                .unwrap(),
        );
    }
}

#[test]
fn rejects_aliases_effects_and_unhandled_results() {
    for (body, expected) in [
        (
            "let a = Lease.new(); let won = race { a } { a }; close(won)",
            "capture",
        ),
        (
            "let a = Lease.new(); let b = move a; let won = race { b } { a }; close(won)",
            "capture",
        ),
        (
            "var n = 1; let result = race { n } { n = 2; 1 }",
            "mutable place",
        ),
        ("let result = race { observe(); 1 } { 2 }", "awaits"),
        ("let (a,b) = sync { observe(); 1 } { 2 }", "awaits"),
        ("branch { observe() }", "awaits"),
        ("branch { 42 }", "Unit"),
        ("let x = race { 42 } { false }", "expected"),
        (
            "let won = race { let a = Lease.new(); a } { let b = Lease.new(); b }",
            "consumed",
        ),
    ] {
        let source = format!(
            "{SOURCE}\nfn observe() uses awaits {{}}\nfn bad() uses yields, awaits {{ {body} }}"
        );
        let d = compile(&source).err().expect(body);
        assert!(d.message.contains(expected), "{body}: {d:?}");
    }
}

#[test]
fn race_waves_agree_at_each_optimization_level() {
    let module = compile(include_str!("fixtures/tasks/waves.pr")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut expected = Vec::new();
    for (name, value) in [
        ("waves", 22),
        ("reversed_waves", 11),
        ("reversed_tie", 11),
        ("immediate_tie", 11),
        ("nested_waves", 22),
    ] {
        let actual = module.run(name, &[]).unwrap();
        assert_eq!(actual, Value::Int(value), "{name}");
        expected.push((name, value));
    }
    fs::write(
        dir.path().join("waves.luau"),
        module.emit(EmitTarget::Module, None).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("waves_mock.luau"),
        include_str!("fixtures/tasks/waves_mock.luau"),
    )
    .unwrap();
    fs::write(dir.path().join("run.luau"), r#"
local fs, luau = require("@lune/fs"), require("@lune/luau")
for level = 0, 2 do
    local function loadFile(path, env)
        local chunk = luau.compile(fs.readFile(path), {optimizationLevel = level})
        return luau.load(chunk, {environment = env, injectGlobals = true})()
    end
    loadFile("waves_mock.luau", {level = level, mod = loadFile("waves.luau", {}), tasks = loadFile("tasks.luau", {})})
end
"#).unwrap();
    let stdout = support::run_lune_in(dir.path(), "run.luau", &[]);
    let records: Vec<_> = stdout.split_whitespace().collect();
    let expected: Vec<_> = (0..=2)
        .flat_map(|level| {
            expected.iter().flat_map(move |(name, value)| {
                [level.to_string(), name.to_string(), value.to_string()]
            })
        })
        .collect();
    assert_eq!(records, expected);
}

#[test]
fn scoped_completion_outcomes() {
    let source = include_str!("fixtures/tasks/typed_completion.pr");
    let module = compile(source).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("typed_completion", &code);
    let done = module.run("snapshot", &[]).unwrap();
    let args = std::slice::from_ref(&done);
    assert_eq!(module.run("pass", args).unwrap(), done);
    assert_eq!(module.run("expect_count", args).unwrap_err().code, "E0301");
    assert_eq!(
        compile(source).unwrap().run("pass", args).unwrap_err().code,
        "E0301"
    );
    assert_eq!(module.run("owned", &[]).unwrap_err().code, "E0222");
}
