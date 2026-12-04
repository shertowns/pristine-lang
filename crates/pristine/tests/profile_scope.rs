#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

const SOURCE: &str = r#"
fn increment(n: int) -> int { n + 1 }
pub fn nested(n: int) -> int {
    profile.scope("outer", || profile.scope("scoreboard.sort", || increment(n)))
}
pub fn flag() -> bool { profile.scope("flag", || false) }
pub fn optional() -> Option<Option<bool>> { profile.scope("option", || Some(None)) }
pub fn missing() -> Option<Option<bool>> { profile.scope("option", || None) }
pub fn failed_lookup() -> int {
    let absent: Option<int> = None
    profile.scope("lookup", || absent[]) ?? 9
}
fn crash() -> int { assert 101 == 102 0 }
pub fn fail() -> int {
    profile.scope("outer", || {
        resource { deinit { profile.scope("cleanup", || ()); } }
        profile.scope("inner", || {
            resource { deinit { profile.scope("release", || ()); } }
            crash()
        })
    })
}
"#;

const BOUNDARIES: &str = r#"
fn deep_crash() -> int { assert 10 == 11 0 }
fn fallible(crash: bool) -> int uses fails {
    if crash { deep_crash() } else { div_floor[1, 0] }
}
pub fn wrapped(crash: bool) -> int { profile.scope("wrapped", || fallible[crash] ?? 99) }
fn gate(pass: bool) -> Result<int,Option<bool>> { if pass { Ok(3) } else { Err(Some(false)) } }
fn guarded(pass: bool) -> Result<int,Option<bool>> {
    let v = try gate(pass)
    Ok(deep_crash() + v)
}
pub fn through_result(pass: bool) -> Result<int,Option<bool>> {
    profile.scope("result", || guarded(pass))
}
fn absent() -> Option<bool> uses fails { None }
fn falsy() -> bool uses fails { false }
pub fn present_none() -> Option<Option<bool>> { profile.scope("none", || option { absent[] }) }
pub fn present_false() -> bool { profile.scope("false", || falsy[] ?? true) }
"#;

const LINKED_CLEANUP: &str = r#"
fn cleanup_fault() { assert 15 == 16 }
pub fn cleanup_panic() -> int {
    profile.scope("release-panic", || {
        resource { deinit { profile.scope("release", || cleanup_fault()); } }
        fallible[true] ?? 99
    })
}
fn host_throw() -> int uses fails { profile.scope("host-throw", || 0) }
pub fn host_panic() -> int { profile.scope("host-panic", || host_throw[] ?? 99) }
"#;

const CHECK_BOUNDARIES: &str = r#"
local function checkBoundaries(m)
    assert(m.wrapped(false) == 99)
    local result = m.through_result(false)
    assert(result.tag == "Err" and result.p_0 == false)
    assert(type(m.present_none()) == "table" and m.present_false() == false)
    for _, caller in {m.wrapped, m.through_result} do
        local ok, report = pcall(caller, true)
        assert(not ok and string.find(report.cause, "R0002: assertion failed", 1, true))
        assert(string.find(report.traceback, "function f_deep_crash", 1, true), report.traceback)
        assert(#report.attached == 0)
    end
end
"#;

#[test]
fn standalone_boundaries_preserve_the_origin_without_a_task_host() {
    let code = compile(BOUNDARIES).unwrap().emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("profile_control", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("module.luau"), code).unwrap();
    fs::write(dir.path().join("run.luau"), format!("{CHECK_BOUNDARIES}{}", r#"
local luau = require("@lune/luau")
local source = require("@lune/fs").readFile("module.luau")
for level = 0, 2 do
    local m = luau.load(luau.compile(source, {optimizationLevel = level}))()
    checkBoundaries(m)
    assert(#m["$profileEvents"] == 12)
end"#)).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .args(["run", "run.luau"])
        .current_dir(dir.path()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn reference_returns_values_and_unwinds_in_order() {
    let m = compile(SOURCE).unwrap();
    assert_eq!(m.run("nested", &[Value::Int(41)]).unwrap(), Value::Int(42));
    assert_eq!(m.run("flag", &[]).unwrap(), Value::Bool(false));
    assert_eq!(m.run("optional", &[]).unwrap().to_string(), "Some(None)");
    assert_eq!(m.run("missing", &[]).unwrap().to_string(), "None");
    assert_eq!(m.run("failed_lookup", &[]).unwrap(), Value::Int(9));
    let err = m.run("fail", &[]).unwrap_err();
    assert_eq!(err.span.start, SOURCE.find("101 == 102").unwrap());
    assert_eq!(m.profile_calls("outer"), 2);
    assert_eq!(m.profile_calls("cleanup"), 1);
    let events = m
        .take_profile_events()
        .into_iter()
        .map(|(phase, label)| format!("{phase} {label}"))
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            "begin outer",
            "begin scoreboard.sort",
            "end scoreboard.sort",
            "end outer",
            "begin flag",
            "end flag",
            "begin option",
            "end option",
            "begin option",
            "end option",
            "begin lookup",
            "end lookup",
            "begin outer",
            "begin inner",
            "begin release",
            "end release",
            "end inner",
            "begin cleanup",
            "end cleanup",
            "end outer"
        ]
    );
}

#[test]
fn callback_contract_checks_effects_authority_and_context() {
    for (source, reason) in [
        ("fn f() uses yields {profile.scope(\"p\", || sleep(0))}", "yields"),
        ("fn work() in serial {} fn f() in serial {profile.scope(\"p\", || work())}", "no_yield"),
        ("fn f(cb: fn() in serial) in serial {profile.scope(\"p\", || cb())}", "no_yield"),
        ("fn work() uses reads in no_yield {} fn f() {profile.scope(\"p\", || work())}", "reads"),
        ("fn work() in no_yield authority(io(http)) {} fn f() in no_yield authority() {profile.scope(\"p\", || work())}", "authority"),
        ("fn f() {profile.scope(123, || false);}", "String"),
        ("signal event: fn() uses yields; fn f() uses writes {profile.scope(\"p\", || event.emit())}", "no_yield callback"),
    ] {
        let err = compile(source).err().expect(source);
        assert!(err.message.to_lowercase().contains(&reason.to_lowercase()), "{source}: {err:?}");
    }
}

#[test]
fn strict_luau_records_calls_and_preserves_the_original_stack() {
    let m = compile(SOURCE).unwrap();
    let code = m.emit(EmitTarget::Module, None).unwrap();
    assert!(!code.contains("--!optimize") && !code.contains("--!native"));
    luau_analyze::check("profile", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("profile.luau"), code).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(dir.path().join("run.luau"), r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local tasks = require("./tasks")
for level = 0, 2 do
    local m = luau.load(luau.compile(fs.readFile("profile.luau"), {optimizationLevel = level}))()
    m["$setTaskHost"](tasks.host(function() error("unexpected suspension") end))
    assert(m.nested(41) == 42 and m.flag() == false)
    assert(type(m.optional()) == "table" and m.missing() == nil)
    assert(m.failed_lookup() == 9)
    local ok, report = pcall(m.fail)
    assert(not ok and string.find(report.cause, "R0002: assertion failed", 1, true))
    assert(string.find(report.traceback, "f_crash", 1, true), report.traceback)
    assert(m["$profileCalls"]("outer") == 2 and m["$profileCalls"]("cleanup") == 1)
    local trace = {}
    for _, event in m["$profileEvents"] do table.insert(trace, table.concat(event, " ")) end
    assert(table.concat(trace, ",") == "begin outer,begin scoreboard.sort,end scoreboard.sort,end outer,begin flag,end flag,begin option,end option,begin option,end option,begin lookup,end lookup,begin outer,begin inner,begin release,end release,end inner,begin cleanup,end cleanup,end outer")
end"#).unwrap();
    let output = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .args(["run", "run.luau"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn linked_place_uses_balanced_microprofiler_hooks_in_an_ordinary_build() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/lib.pr"), format!("{SOURCE}{BOUNDARIES}{LINKED_CLEANUP}")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='scoreboard'\nversion='1.0.0'\nrealm='server'\ncapabilities=['fails']\n",
    )
    .unwrap();
    fs::write(root.join("place.project.json"), r#"{"name":"Profile","tree":{"$className":"DataModel","ServerScriptService":{"Board":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module scoreboard"}},"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([
            "build",
            ".",
            "--rojo",
            "place.project.json",
            "-o",
            "place.rbxlx",
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let xml = fs::read_to_string(root.join("place.rbxlx")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let module = doc
        .descendants()
        .find(|n| n.attribute("class") == Some("ModuleScript"))
        .unwrap();
    let code = module
        .descendants()
        .find(|n| n.attribute("name") == Some("Source"))
        .unwrap()
        .text()
        .unwrap();
    assert!(
        !code.contains("$profileEvents")
            && !code.contains("--!optimize")
            && !code.contains("--!native")
    );
    luau_analyze::check(
        "profile_place",
        &code.replacen(
            "--!strict\n",
            "--!strict\nlocal game: any, task: any, warn: any = nil, nil, nil\n",
            1,
        ),
    );
    fs::write(root.join("linked.luau"), code).unwrap();
    fs::write(root.join("run.luau"), format!("{CHECK_BOUNDARIES}{}", r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local source = fs.readFile("linked.luau")
for level = 0, 2 do
    local bytecode = luau.compile(source, {optimizationLevel = level})
    for _, enabled in {true, false} do
        local events, stack = {}, {}
        local hooks = table.clone(debug)
        local cause = {tag = "Err", traceback = "payload field"}
        local function throwFromHost() error(cause, 0) end
        hooks.profilebegin = if enabled then function(label)
            if label == "host-throw" then throwFromHost() end
            table.insert(stack, label)
            table.insert(events, "+" .. label)
        end else nil
        hooks.profileend = if enabled then function()
            table.insert(events, "-" .. assert(table.remove(stack)))
        end else nil
        local env = {debug = hooks, game = {BindToClose = function() end}, task = require("@lune/task")}
        local m = luau.load(bytecode, {environment = env, injectGlobals = true})()
        assert(m.nested(7) == 8 and m.flag() == false)
        local ok, report = pcall(m.fail)
        assert(not ok and string.find(report.cause, "R0002") and string.find(report.traceback, "f_crash"))
        checkBoundaries(m)
        local completed, primary = pcall(m.cleanup_panic)
        assert(not completed and string.find(primary.traceback, "function f_deep_crash", 1, true))
        assert(#primary.attached == 1 and string.find(primary.attached[1].traceback, "function f_cleanup_fault", 1, true))
        if enabled then
            local returned, panic = pcall(m.host_panic)
            assert(not returned and panic.cause == cause and string.find(panic.traceback, "throwFromHost", 1, true))
        end
        assert(#stack == 0)
        assert(table.concat(events, ",") == (if enabled then "+outer,+scoreboard.sort,-scoreboard.sort,-outer,+flag,-flag,+outer,+inner,+release,-release,-inner,+cleanup,-cleanup,-outer,+wrapped,-wrapped,+result,-result,+none,-none,+false,-false,+wrapped,-wrapped,+result,-result,+release-panic,+release,-release,-release-panic,+host-panic,-host-panic" else ""))
    end
end"#)).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .args(["run", "run.luau"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn registered_shutdown_callback_cannot_await_inside_a_profile_scope() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("pristine.toml"), "[crate]\nname='shutdown'\nversion='1.0.0'\nrealm='server'\ncapabilities=['writes','awaits']\n").unwrap();
    for (body, allowed) in [
        ("observe(done)", true),
        ("profile.scope(\"shutdown\", || observe(done))", false),
    ] {
        let source = format!(
            r#"
fn observe(done: Completion<()>) uses awaits {{ let outcome = done.await() }}
fn register(done: Completion<()>) uses writes {{
    let registration = game.bind_to_close(|| {{ {body} }})
}}
"#
        );
        fs::write(dir.path().join("src/lib.pr"), source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("check")
            .arg(dir.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.success(), allowed, "{err}");
        if !allowed {
            assert!(err.contains("undeclared effect 'awaits'"), "{err}");
        }
    }
}
