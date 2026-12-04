#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const PROVIDER: &str = include_str!("fixtures/installer/provider.pr");
const MIDDLE: &str = include_str!("fixtures/installer/middle.pr");
const CONSUMER: &str = include_str!("fixtures/installer/consumer.pr");

fn cli(root: &Path, command: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}
fn success(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn package(path: &Path, name: &str, source: &str, caps: &str, deps: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
    fs::write(path.join("pristine.toml"), format!("[crate]\nname='{name}'\nversion='1.0.0'\nrealm='server'\ncapabilities=[{caps}]\n[dependencies]\n{deps}")).unwrap();
}
fn root(path: &Path, source: &str, caps: &str) {
    package(
        path,
        "app",
        source,
        caps,
        "provider={path='provider'}\nmiddle={path='middle'}",
    );
}
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    package(
        &dir.path().join("provider"),
        "provider",
        PROVIDER,
        "'writes','datastore'",
        "",
    );
    package(
        &dir.path().join("middle"),
        "middle",
        MIDDLE,
        "'writes','datastore'",
        "provider={path='../provider'}",
    );
    root(dir.path(), CONSUMER, "'writes','datastore'");
    dir
}
fn rejection(path: &Path, source: &str, token: &str, code: &str, why: &str) {
    let out = cli(path, "check", &["--json"]);
    assert!(!out.status.success(), "unexpected success: {source}");
    let d: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(d["code"], code, "{d}");
    assert_eq!(d["message"], why, "{d}");
    let at = source.rfind(token).unwrap();
    assert_eq!(d["span"]["start"], at, "{d}");
    assert_eq!(d["span"]["end"], at + token.len(), "{d}");
}
#[test]
fn installer_delivers_once_per_registration_on_every_dispatch_route() {
    let dir = fixture();
    let path = dir.path();
    for backend in ["reference", "lune"] {
        assert_eq!(
            success(cli(path, "run", &["entry", "--backend", backend])),
            "4\n"
        );
    }
    luau_analyze::check("installer", &success(cli(path, "emit", &[])));
    let source = "use provider::make; use provider::emit; pub fn probe() uses writes, io(datastore) {let (tx,rx)=channel<int>() let id = make()() emit(0,tx) dispose(id) let unused=rx.finish()}";
    root(path, source, "'writes','datastore'");
    for backend in ["reference", "lune"] {
        let out = cli(path, "run", &["probe", "--backend", backend]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("R0002"),
            "{:?}",
            out
        );
    }
}
#[test]
fn copying_and_forwarding_preserve_authority_without_charging_it() {
    let dir = fixture();
    let path = dir.path();
    root(path, "use provider::Installer; use middle::forward; pub fn copy()->Installer {let f=forward() var g:Installer=f g=f g}", "");
    assert_eq!(success(cli(path, "run", &["copy"])), "<function>\n");
    assert_eq!(
        success(cli(path, "run", &["copy", "--backend", "lune"])),
        "<function>\n"
    );
    for (imports, expr) in [
        ("use provider::install;", "install()"),
        ("use middle::forward;", "forward()()"),
        (
            "use middle::invoke; use middle::forward;",
            "invoke(forward())",
        ),
        ("use middle::object;", "object().install()"),
    ] {
        let source = format!("{imports} pub fn entry()->Connection uses writes {{{expr}}}");
        root(path, &source, "'writes'");
        rejection(
            path,
            &source,
            "entry",
            "E0223",
            "crate lacks capability 'datastore'",
        );
    }
}
#[test]
fn narrowing_callable_assignment_generic_bound_and_trait_slot_fails() {
    let dir = fixture();
    let path = dir.path();
    let prefix = "use provider::make; type Narrow=fn()->Connection uses writes; ";
    for (program, token) in [
        ("pub fn bad()->Narrow {make()}", "make()"),
        ("pub fn bad(f0:Narrow)->Narrow {var f:Narrow=f0 f=make() f}", "make()"),
        ("trait Bad {fn install()->Connection uses writes;} pub fn bad()->dyn Bad {impl Bad {install=make()}}", "make()"),
        ("fn invoke<F:Narrow>(f:F)->Connection uses writes {f()} pub fn bad()->Connection uses writes {invoke(make())}", "make()"),
    ] {
        let source = format!("{prefix}{program}");
        root(path,&source,"'writes','datastore'");
        rejection(path,&source, token, "E0224","callable bound omits authority 'io(datastore)'");
    }
}
#[test]
fn connection_capture_preserves_cleanup_contract_across_packages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(
        path,
        "app",
        "use provider::install;
         fn stop(c: Connection) uses writes in no_yield { dispose(c) }
         pub fn entry() -> int uses reads, writes, yields in serial { let c = install() stop(c) 1 }",
        "'reads','writes','yields'",
        "provider={path='provider'}",
    );
    for (cleanup, accepted) in [
        ("deinit in serial", false),
        ("deinit uses reads in no_yield", false),
        ("async close", false),
        ("deinit uses writes in no_yield", true),
        ("deinit in frame", true),
    ] {
        let source = format!(
            "resource Token {{ {cleanup} {{}} }}
             signal event: fn(int) in no_yield;
             pub fn install() -> Connection uses reads, writes, yields in serial {{
                 let token = Token.new()
                 event.connect(|n| {{}}, token)
             }}"
        );
        package(
            &path.join("provider"),
            "provider",
            &source,
            "'reads','writes','yields'",
            "",
        );
        if accepted {
            for backend in ["reference", "lune"] {
                assert_eq!(
                    success(cli(path, "run", &["entry", "--backend", backend])),
                    "1\n"
                );
            }
        } else {
            rejection(
                path,
                &source,
                "token",
                "E0232",
                "capture cleanup exceeds Connection bound",
            );
        }
    }
}

#[test]
fn ordinary_events_and_indirect_calls_enforce_context() {
    let dir = fixture();
    let path = dir.path();
    for (source, token, code, why) in [
        ("signal event:fn() uses yields;","event","E0225","signal requires a no_yield callback returning unit"),
        ("signal event:fn() uses reads in no_yield; fn cb() uses reads {} pub fn link()->Connection uses writes {event.connect(cb)}","cb","E0224","callable lacks no_yield context guarantee"),
        ("type Wait=fn()->int uses awaits; fn wait()->int uses awaits {1} pub fn plain()->int {let f:Wait=wait f()}","f()","E0222","call requires undeclared effect 'awaits'"),
        ("fn wait()->int uses awaits {1} pub fn plain()->int {wait()}","wait()","E0222","call requires undeclared effect 'awaits'"),
    ] {
        root(path,source,"'reads','writes','awaits','yields'");
        rejection(path,source,token.trim_end_matches("()"),code,why);
    }
}

#[test]
fn luau_rejects_untrusted_functions_and_underprivileged_slots() {
    let dir = fixture();
    let path = dir.path();
    let source = "use provider::Installer; use provider::make; type Narrow=fn()->Connection uses writes; pub fn factory()->Installer {make()} pub fn wide(f:Installer)->Connection uses writes {f()} pub fn narrow(f:Narrow)->Connection uses writes {f()} pub fn generic<F:Installer>(f:F)->Connection uses writes {f()}";
    root(path, source, "'writes','datastore'");
    let api = success(cli(path, "emit", &[]));
    luau_analyze::check("callable-boundary", &api);
    fs::write(path.join("api.luau"), api).unwrap();
    fs::write(path.join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(path.join("drive.luau"), r#"
local api = require('./api')
api["$setTaskHost"](require("./tasks").host(function() error("unexpected wait") end))
local installer = api.factory()
api.wide(installer).close()
api.generic(installer).close()
for _, target in {api.wide, api.generic} do
    for _, fake in {function() error("executed fake") end, {invoke = function() error("executed fake") end}} do
        local ok, err = pcall(target, fake)
        assert(not ok and string.find(tostring(err), 'invalid callable', 1, true))
    end
end
local ok, err = pcall(api.narrow, installer)
assert(not ok and string.find(tostring(err), 'invalid callable', 1, true))
"#).unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    success(
        Command::new(lune)
            .current_dir(path)
            .args(["run", "drive.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn local_forward_references_use_the_completed_summary_and_check_declared_ceiling() {
    let dir = fixture();
    let path = dir.path();
    let source = "use provider::make; fn hidden()->Connection uses writes {make()()} pub fn install()->Connection uses writes authority() {hidden()}";
    root(path, source, "'writes','datastore'");
    rejection(
        path,
        source,
        "install",
        "E0224",
        "declared authority omits 'io(datastore)'",
    );
    let source = "type F=fn()->int; fn good()->int {7} pub fn run(f:fn() -> int uses reads, n:int)->int uses reads {f()+n} trait Setter {fn set()->int;} pub fn entry()->int uses reads {let obj=impl Setter {set=good} obj.set()+run(good,1)}";
    root(path, source, "'reads'");
    assert_eq!(success(cli(path, "run", &["entry"])), "15\n");
    assert_eq!(
        success(cli(path, "run", &["entry", "--backend", "lune"])),
        "15\n"
    );
}

#[test]
fn recursive_signal_failure_releases_the_active_emission() {
    let source = "signal event:fn() uses writes in no_yield; fn again() uses writes in no_yield {event.emit()} pub fn register()->Connection uses writes {event.connect(again)} pub fn emit() uses writes {event.emit()} pub fn disconnect(id:Connection) uses writes {dispose(id)}";
    let module = pristine::compile(source).unwrap();
    let id = module.run("register", &[]).unwrap();
    assert_eq!(module.run("emit", &[]).unwrap_err().code, "R0005");
    module.run("disconnect", &[id]).unwrap();
    module.run("emit", &[]).unwrap();

    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("api.luau"),
        module.emit(pristine::EmitTarget::Module, None).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(dir.path().join("test.luau"), "local api = require('./api')\napi[\"$setTaskHost\"](require(\"./tasks\").host(function() error(\"unexpected wait\") end))\nlocal id = api.register()\nlocal ok, err = pcall(api.emit)\nassert(not ok and string.find(tostring(err), 'R0005', 1, true))\napi.disconnect(id)\napi.emit()").unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    success(
        Command::new(lune)
            .current_dir(dir.path())
            .args(["run", "test.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn verified_preconditions_still_run_on_a_returned_function_value() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    package(
        &path.join("verified"),
        "verified",
        "pub fn positive(x:int)->int requires x>0 {x}",
        "",
        "",
    );
    fs::write(
        path.join("verified/pristine.toml"),
        "[crate]\nname='verified'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    package(path, "app", "use verified::positive; type Check=fn(int)->int; fn factory()->Check {positive} pub fn run(x:int)->int {factory()(x)}", "", "verified={path='verified'}");
    for backend in ["reference", "lune"] {
        assert_eq!(
            success(cli(path, "run", &["run", "7", "--backend", backend])),
            "7\n"
        );
        let out = cli(path, "run", &["run", "0", "--backend", backend]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("R0003"),
            "{out:?}"
        );
    }
}

#[test]
fn rejects_unowned_and_integer_connections_at_the_operation() {
    let dir = fixture();
    let prefix = "signal event:fn() in no_yield; fn cb() in no_yield {} ";
    for (body, token, code, message) in [
        ("event.connect(cb);", "event.connect(cb)", "E0232", "resource value requires a consuming operation"),
        ("let unused = event.connect(cb)", "unused", "E0232", "resource must be consumed"),
        ("let c: int = event.connect(cb)", "event.connect(cb)", "E0201", "expected Int, found Owner(Connection)"),
        ("let c = event.connect(cb) dispose(c) dispose(c)", "c", "E0230", "resource already consumed"),
        ("event.disconnect(1);", "disconnect", "E0225", "unknown signal operation"),
    ] {
        let source = format!("{prefix}pub fn bad() uses writes {{{body}}}");
        root(dir.path(), &source, "'writes'");
        rejection(dir.path(), &source, token, code, message);
    }
    let control = format!("{prefix}pub fn good() uses reads, writes {{let s=Scope.new() let c=event.connect(cb) s.own(c) dispose(s)}}");
    root(dir.path(), &control, "'reads','writes'");
    success(cli(dir.path(), "check", &[]));
}

#[test]
fn entered_handler_outlives_disconnection_on_both_delivery_schedules() {
    let module = pristine::compile(include_str!("fixtures/installer/lifetime.pr")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    let api = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("connection-lifetime", &api);
    fs::write(dir.path().join("api.luau"), api).unwrap();
    fs::write(dir.path().join("drive.luau"), include_str!("fixtures/installer/lifetime.luau")).unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    success(Command::new(lune).current_dir(dir.path()).args(["run", "drive.luau"]).output().unwrap());
}
