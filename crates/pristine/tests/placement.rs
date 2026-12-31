mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use support::luau_analyze;
use tempfile::TempDir;

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let out = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &out);
        } else {
            fs::copy(entry.path(), out).unwrap();
        }
    }
}

struct Fixture(TempDir);

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/placement")
                .as_path(),
            dir.path(),
        );
        Self(dir)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn rojo(&self, edit: impl FnOnce(&mut Value)) {
        let file = self.path("custom.project.json");
        let mut v = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        edit(&mut v);
        fs::write(file, serde_json::to_vec(&v).unwrap()).unwrap();
    }
    fn cli(&self, cmd: &str) -> Output {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_pristine"));
        cli.current_dir(self.0.path())
            .args([cmd, ".", "--rojo", "custom.project.json"]);
        if cmd == "build" {
            cli.args(["-o", "output.rbxlx"]);
        }
        cli.output().unwrap()
    }
    fn reject(&self, expected: &str) {
        fs::write(self.path("output.rbxlx"), "previous build").unwrap();
        for cmd in ["check", "build"] {
            let out = self.cli(cmd);
            assert!(!out.status.success());
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains(expected), "{err}");
        }
        assert_eq!(
            fs::read_to_string(self.path("output.rbxlx")).unwrap(),
            "previous build"
        );
    }
}

#[test]
fn only_rendering_packages_bind_the_shared_ui_runtime() {
    let fixture = Fixture::new();
    fs::write(
        fixture.path("math/pristine.toml"),
        "[crate]\nname='math'\nversion='0.1.0'\nrealm='client'\ncapabilities=[]\n",
    )
    .unwrap();
    for (body, draw, renders) in [
        (
            "pub fn title()->string { \"ui_runtime\" }",
            "UiCore.text(title())",
            false,
        ),
        (
            "pub fn title()->UiView { UiCore.text(\"A pearl\") }",
            "title()",
            true,
        ),
    ] {
        fs::write(fixture.path("math/src/lib.pr"), body).unwrap();
        fs::write(
            fixture.path("src/lib.pr"),
            format!("use math::title; pub fn draw()->UiView {{ {draw} }}"),
        )
        .unwrap();
        for release in [false, true] {
            let mut args = vec![
                "build",
                ".",
                "--rojo",
                "custom.project.json",
                "-o",
                "ui.rbxlx",
            ];
            if release {
                args.push("--release");
            }
            support::assert_ok(support::cli_in(fixture.0.path(), &args));
            let sources = luau_analyze::rbxlx_sources(&fixture.path("ui.rbxlx"));
            let child = sources
                .iter()
                .find(|s| s.contains("state.loaded[\"math\"] = true"))
                .unwrap();
            assert_eq!(child.contains("local ui_runtime = state.ui"), renders);
            luau_analyze::check_clean("ui_child", child);
        }
    }
}

#[test]
fn custom_client_place_contains_and_runs_split_modules() {
    let fixture = Fixture::new();
    for cmd in ["check", "build"] {
        let result = fixture.cli(cmd);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    // Read the delivered place back using rbx-dom via Lune. Execute its actual
    // sources with lookups against these Instances and a local require cache.
    let runner = r#"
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
local game = wrap(tree)
local cache = {}
local env = {game = game, task = require("@lune/task")}
env.require = function(target)
    local inst = target.instance
    assert(inst:IsA("ModuleScript"))
    if cache[inst] == nil then
        cache[inst] = luau.load(inst.Source, {environment = env, injectGlobals = true})()
    end
    return cache[inst]
end
local app = tree.ReplicatedFirst["Loading UI"].App
local math = tree.ReplicatedStorage.Numbers
assert(string.find(app.Source, "assertion failed at client/game/src/lib.pr:", 1, true))
assert(string.find(math.Source, "assertion failed at client/game/math/src/lib.pr:", 1, true))
assert(not string.find(app.Source, "return 41", 1, true))
assert(not string.find(math.Source, "functions.f_start", 1, true))
assert(string.find(app.Source, "task_runtime.host(task_enqueue", 1, true))
assert(string.find(math.Source, "state.task_state", 1, true))
luau.load(tree.ReplicatedFirst["Loading UI"].Boot.Source, {environment = env, injectGlobals = true})()
assert(cache[app].start() == 42 and cache[math])
assert(cache[app]["$realm"].bindToClose(function() end).tag == "Err")
"#;
    fs::write(fixture.path("runner.luau"), runner).unwrap();
    support::run_lune_in(fixture.0.path(), "runner.luau", &[]);
}

#[test]
fn reject_server_source_in_replicated_storage() {
    let f = Fixture::new();
    let manifest = f.path("pristine.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)
            .unwrap()
            .replace("client", "server"),
    )
    .unwrap();
    f.rojo(|p| {
        let tree = &mut p["tree"];
        tree["ServerScriptService"]["Boot"] =
            json!({"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}});
        tree["ReplicatedStorage"]["App"] = tree["ReplicatedFirst"]["Loading UI"]["App"].take();
        tree.as_object_mut().unwrap().remove("ReplicatedFirst");
    });
    f.reject("server module game exposed");
}

#[test]
fn reject_inaccessible_target_and_wrong_bootstrap_context() {
    let f = Fixture::new();
    f.rojo(|p| {
        p["tree"]["ServerStorage"] = p["tree"]
            .as_object_mut()
            .unwrap()
            .remove("ReplicatedStorage")
            .unwrap();
    });
    f.reject("require target inaccessible");
    let f = Fixture::new();
    f.rojo(|p| {
        p["tree"]["ServerStorage"] = p["tree"]
            .as_object_mut()
            .unwrap()
            .remove("ReplicatedFirst")
            .unwrap();
    });
    f.reject("bootstrap cannot execute");
    for properties in [
        json!({"RunContext":"Server"}),
        json!({"RunContext":"Client","Disabled":true}),
    ] {
        let f = Fixture::new();
        f.rojo(|p| {
            let mut props = properties;
            props["Source"] = json!("-- pristine:bootstrap");
            p["tree"]["ReplicatedFirst"]["Loading UI"]["Boot"] =
                json!({"$className":"Script","$properties":props});
        });
        f.reject("bootstrap cannot execute");
    }
}

#[test]
fn reject_transitive_realm_violation_before_publishing() {
    let f = Fixture::new();
    fs::write(
        f.path("math/pristine.toml"),
        "[crate]\nname='math'\nversion='1.0.0'\n[dependencies]\nleaf={path='leaf'}",
    )
    .unwrap();
    fs::create_dir(f.path("math/leaf")).unwrap();
    fs::write(
        f.path("math/leaf/pristine.toml"),
        "[crate]\nname='secret'\nversion='1.0.0'\nrealm='server'",
    )
    .unwrap();
    f.reject("math (Shared) -> secret (Server)");
    assert!(!f.path("pristine.lock").exists());
}

#[test]
fn accepts_rojo_client_run_context_and_rejects_unknown_ancestry() {
    let f = Fixture::new();
    f.rojo(|p| p["emitLegacyScripts"] = json!(false));
    let out = f.cli("build");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = fs::read_to_string(f.path("output.rbxlx")).unwrap();
    assert!(xml.contains("<token name=\"RunContext\">2</token>"));

    f.rojo(|p| p["tree"]["ReplicatedFirst"]["Loading UI"]["$className"] = json!("Actor"));
    f.reject("unsupported script ancestry");
}

#[test]
fn server_implementation_stays_out_of_public_module() {
    let f = Fixture::new();
    fs::write(f.path("src/lib.pr"), "use math::answer; record PrivateServerRecord { secret:int } pub fn secret_server_calculation()->int { answer()+73 }").unwrap();
    let manifest = f.path("pristine.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)
            .unwrap()
            .replace("client", "server"),
    )
    .unwrap();
    f.rojo(|p| {
        let tree = &mut p["tree"];
        tree["ServerScriptService"]["Boot"] =
            json!({"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}});
        tree["ServerStorage"]["Private"] = tree["ReplicatedFirst"]["Loading UI"]["App"].take();
        tree.as_object_mut().unwrap().remove("ReplicatedFirst");
    });
    let out = f.cli("build");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = fs::read_to_string(f.path("output.rbxlx")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let replicated = doc
        .descendants()
        .find(|n| n.attribute("class") == Some("ReplicatedStorage"))
        .unwrap();
    let source = replicated
        .descendants()
        .find(|n| n.attribute("name") == Some("Source"))
        .unwrap()
        .text()
        .unwrap();
    assert!(source.contains("return 41"));
    for secret in [
        "secret_server_calculation",
        "PrivateServerRecord",
        "f_secret",
    ] {
        assert!(!source.contains(secret), "{secret}");
    }
}

fn shutdown_fixture() -> Fixture {
    let f = Fixture::new();
    fs::write(
        f.path("src/lib.pr"),
        "use math::answer; pub fn start()->int { answer()+1 }",
    )
    .unwrap();
    fs::write(f.path("math/src/lib.pr"), "pub fn answer()->int { 41 }").unwrap();
    let manifest = f.path("pristine.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)
            .unwrap()
            .replace("client", "server"),
    )
    .unwrap();
    f.rojo(|p| {
        let tree = &mut p["tree"];
        tree["ServerScriptService"]["Boot"] =
            json!({"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}});
        tree["ServerStorage"]["App"] = tree["ReplicatedFirst"]["Loading UI"]["App"].take();
        tree.as_object_mut().unwrap().remove("ReplicatedFirst");
    });
    f
}

#[test]
fn linked_host_adapts_roblox_callbacks_under_both_solvers() {
    let f = shutdown_fixture();
    support::assert_ok(f.cli("build"));
    let source = luau_analyze::rbxlx_sources(&f.path("output.rbxlx"))
        .into_iter()
        .find(|s| s.contains("local realm_runtime"))
        .unwrap();
    // Ambient Roblox globals are untyped in the CLI. Check the linked module
    // with the callback signatures that Studio supplies at the host boundary.
    let stubs = r#"--!strict
type CloseReason = { Name: string }
type Task = {
    defer: (() -> ()) -> thread,
    delay: (number, () -> ()) -> thread,
    cancel: (thread) -> (),
}
type Game = {
    BindToClose: (Game, (CloseReason) -> ()) -> (),
    GetService: (Game, string) -> { WaitForChild: (unknown, string) -> string },
}
return function(task: Task, game: Game, warn: (string) -> (), require: (string) -> (unknown) -> ())
"#;
    let body = source.strip_prefix("--!strict\n").unwrap();
    let typed = format!("{stubs}{body}\nend\n");
    luau_analyze::check_clean("linked_host", &typed);
    luau_analyze::check_v2("linked_host", &typed, false);
}

#[test]
fn server_bootstrap_coordinates_shutdown_on_the_linked_task_runtime() {
    let f = shutdown_fixture();
    support::assert_ok(f.cli("build"));
    fs::write(
        f.path("shutdown.luau"),
        include_str!("fixtures/realm/shutdown.luau"),
    )
    .unwrap();
    support::run_lune_in(f.0.path(), "shutdown.luau", &[]);
}

#[test]
fn source_initializers_and_shutdown_run_on_the_linked_realm() {
    let f = Fixture::new();
    fs::write(
        f.path("src/lib.pr"),
        include_str!("fixtures/realm/source.pr"),
    )
    .unwrap();
    fs::write(
        f.path("math/src/lib.pr"),
        include_str!("fixtures/realm/dependency.pr"),
    )
    .unwrap();
    for file in ["pristine.toml", "math/pristine.toml"] {
        let path = f.path(file);
        fs::write(
            &path,
            fs::read_to_string(&path)
                .unwrap()
                .replace("client", "server")
                .replace("\"fails\"", "\"reads\", \"awaits\", \"datastore\""),
        )
        .unwrap();
    }
    f.rojo(|p| {
        let tree = &mut p["tree"];
        tree["ServerScriptService"]["Boot"] =
            json!({"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}});
        tree["ServerStorage"]["App"] = tree["ReplicatedFirst"]["Loading UI"]["App"].take();
        tree.as_object_mut().unwrap().remove("ReplicatedFirst");
    });
    support::assert_ok(f.cli("build"));
    assert!(luau_analyze::check_rbxlx("realm", &f.path("output.rbxlx")) > 0);
    fs::write(
        f.path("source.luau"),
        include_str!("fixtures/realm/source.luau"),
    )
    .unwrap();
    support::run_lune_in(f.0.path(), "source.luau", &[]);
}

#[test]
fn rejects_invalid_realm_source_before_linking() {
    fn rejected(realm: &str, capabilities: &str, source: &str, want: &str) {
        let f = Fixture::new();
        fs::write(f.path("pristine.toml"), format!("[crate]\nname='game'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[{capabilities}]\n")).unwrap();
        fs::write(f.path("src/lib.pr"), source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(f.0.path())
            .args(["check", "."])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains(want),
            "{source}\n{err}"
        );
    }
    for source in [
        "fn init() {}",
        "fn init(app: inout AppScope) {}",
        "fn init(app: AppScope) -> bool { true }",
        "fn init<T>(app: AppScope) {}",
        "fn init(app: AppScope) uses awaits {}",
        "fn init(app: AppScope) uses fails {}",
    ] {
        rejected("server", "", source, "init requires");
    }

    rejected(
        "server",
        "",
        "resource Ticket { deinit {} } fn invalid(value: Completion<Option<Ticket>>) {}",
        "completion requires a copyable result",
    );
    rejected("server", "'writes'", "resource Ticket { deinit {} } fn invalid(app: AppScope) uses writes { match spawn(app) { let ticket = Ticket.new(); ticket } { Ok(_) => (), Err(work) => dispose(work) }; }", "owner");
    rejected("server", "'writes','awaits'", "fn check(done: Completion<int>) uses awaits { let outcome = done.await() } fn bad(app: AppScope) uses writes { match spawn(app) { true } { Ok(done) => check(done), Err(work) => dispose(work) }; }", "expected");
    let registration = "fn init(app: AppScope) uses writes { let r = game.bind_to_close(|| {}) }";
    for realm in ["shared", "client"] {
        rejected(realm, "'writes'", registration, "requires a server crate");
    }
    rejected("server", "", registration, "lacks capability 'writes'");
    let latent = "fn wait() uses awaits {} fn init(app: AppScope) uses writes { let r = game.bind_to_close(|| { wait() }) }";
    rejected("server", "'writes'", latent, "lacks capability 'awaits'");
    for drain in ["close", "join"] {
        rejected(
            "server",
            "",
            &format!("fn init(app: AppScope) {{ {drain}(app) }}"),
            "only the bootstrap can drain AppScope",
        );
    }
    for action in [
        "let stolen = app.root",
        "var copy = app; copy.root = TaskScope.new()",
    ] {
        rejected(
            "server",
            "'writes'",
            &format!("fn init(app: AppScope) uses writes {{ {action} }}"),
            "E0201: expected record",
        );
    }

    let submission = "fn init(app: AppScope) uses writes { let result = match spawn(app) { } { Ok(_) => (), Err(work) => () } }";
    rejected("server", "'writes'", submission, "immediate dispose(work)");
    rejected(
        "server",
        "'writes'",
        "fn init(app: AppScope) uses writes { let r = detach(app) {} }",
        "immediately match submission",
    );
    let worker = "type Observer = fn(Completion<()>) uses awaits; fn invoke<F: Observer>(f: F, c: Completion<()>) uses awaits { f(c) } fn wait(c: Completion<()>) uses awaits { let outcome = c.await() } fn bad(app: AppScope, c: Completion<()>) uses writes, awaits { match detach(app) { invoke(wait, c) } { Ok(_) => (), Err(work) => dispose(work) } }";
    rejected(
        "server",
        "'writes','awaits'",
        worker,
        "undeclared effect 'awaits'",
    );
    rejected("server", "'writes'", "fn init(app: AppScope) uses writes { var n = 1 let r = game.bind_to_close(|| { assert n == 1 }) }", "capture a mutable place");
    let capture_receiver = "fn worker(rx: Receiver<int>) uses writes { let items = rx.finish() } fn init(app: AppScope) uses writes { let (tx, rx) = channel<int>() let r = match detach(app) { worker(rx) } { Ok(_) => (), Err(work) => dispose(work) } let remaining = rx.finish() }";

    let capture_gate = "fn init(app: AppScope) uses writes { let (gate, rx) = oneshot<int>() let r = match spawn(app) { let sent = gate.send(1) } { Ok(_) => (), Err(work) => dispose(work) } dispose(gate); rx.finish(); }";
    for (source, site, name) in [
        (capture_receiver, "rx.finish()", "rx"),
        (capture_gate, "gate);", "gate"),
    ] {
        let start = source.rfind(site).unwrap();
        let end = start + name.len();
        rejected(
            "server",
            "'writes'",
            source,
            &format!("E0230: channel endpoint already consumed (bytes {start}..{end})"),
        );
    }
    let repeat = "fn init(app: AppScope) uses writes { let (gate, rx) = oneshot<int>() match detach(app) { dispose(gate); } { Ok(_) => (), Err(w) => dispose(w) }; match spawn(app) { dispose(gate); } { Ok(_) => (), Err(w) => dispose(w) }; rx.finish(); }";
    rejected(
        "server",
        "'writes'",
        repeat,
        "channel endpoint already consumed",
    );
    let branch = "fn init(app: AppScope) uses writes { let (gate, rx) = oneshot<int>() match spawn(app) { dispose(gate); } { Ok(_) => (), Err(w) => dispose(w) }; if true { let retry = gate.send(1) } else {} rx.finish(); }";
    rejected(
        "server",
        "'writes'",
        branch,
        "channel endpoint already consumed",
    );
    let borrowed = "fn init(app: AppScope) uses writes, yields { let (tx, rx) = channel<int>() match detach(app) { let read = rx.receive() } { Ok(_) => (), Err(w) => dispose(w) }; let rest = rx.finish() }";
    rejected(
        "server",
        "'writes','yields'",
        borrowed,
        "channel endpoint must be consumed",
    );
    let send = "resource T { async close uses io(datastore) {} } fn bad(app: AppScope, gate: OneshotSender<Option<T>>) uses writes, yields { match spawn(app) { let sent = gate.send(None) match sent { Ok(_) => {}, Err(back) => { match back { None => {}, Some(t) => { close(t); } }; } }; } { Ok(_) => (), Err(w) => dispose(w) } }";
    rejected(
        "server",
        "'writes','yields','datastore'",
        send,
        "undeclared effect 'io(datastore)'",
    );
    let close_only = "resource Lease { async close {} } fn init(app: AppScope) uses writes, yields { let copy = app let (tx, rx) = channel<Lease>() match detach(copy) { let items = rx.finish() for item in items { close(item); } } { Ok(_) => (), Err(w) => dispose(w) } }";
    rejected(
        "server",
        "'writes','yields'",
        close_only,
        "cannot capture a close-only endpoint",
    );
}

#[test]
fn blocked_shutdown_wait_uses_development_clock() {
    let f = shutdown_fixture();
    let manifest = f.path("pristine.toml");
    let source = fs::read_to_string(&manifest)
        .unwrap()
        .replace("\"fails\"", "\"reads\", \"fails\", \"awaits\"");
    fs::write(manifest, source).unwrap();
    fs::write(
        f.path("math/src/lib.pr"),
        include_str!("fixtures/tasks/typed_completion.pr"),
    )
    .unwrap();
    let math_manifest = f.path("math/pristine.toml");
    fs::write(
        &math_manifest,
        fs::read_to_string(&math_manifest)
            .unwrap()
            .replace("\"fails\"", "\"reads\", \"fails\", \"awaits\""),
    )
    .unwrap();
    let control = include_str!("fixtures/realm/blocked.pr");
    for (original, body, primary, code, message) in [
        (
            "close(waiter)",
            "app.own(waiter)",
            "waiter",
            "E0232",
            "root cleanup cannot await",
        ),
        (
            "let waiter = ShutdownWait.new(finished)\n        close(waiter)",
            "match detach(app) { let hidden = ShutdownWait.new(finished) } { Ok(_) => (), Err(work) => dispose(work) };",
            "hidden",
            "E0222",
            "call requires undeclared effect 'awaits'",
        ),
    ] {
        let rejected = control.replace(original, body);
        fs::write(f.path("src/lib.pr"), &rejected).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(f.0.path())
            .args(["check", ".", "--json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let diagnostic: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        let start = rejected.find(body).unwrap() + body.find(primary).unwrap();
        assert_eq!(diagnostic["code"], code, "{diagnostic}");
        assert_eq!(diagnostic["message"], message, "{diagnostic}");
        assert_eq!(diagnostic["span"]["start"], start, "{diagnostic}");
        assert_eq!(diagnostic["span"]["end"], start + primary.len(), "{diagnostic}");
    }
    fs::write(f.path("src/lib.pr"), control).unwrap();
    for dev in [false, true] {
        let mut build = Command::new(env!("CARGO_BIN_EXE_pristine"));
        build.current_dir(f.0.path()).args([
            "build",
            ".",
            "--rojo",
            "custom.project.json",
            "-o",
            "output.rbxlx",
        ]);
        if dev {
            build.args(["--dev-blocked-wait-ms", "250"]);
        }
        support::assert_ok(build.output().unwrap());
        let source = luau_analyze::rbxlx_sources(&f.path("output.rbxlx"))
            .into_iter()
            .find(|s| s.contains("local realm_runtime"))
            .unwrap();
        assert_eq!(source.contains("blockedWaitDiagnostic("), dev);
        luau_analyze::check_roblox("blocked_wait", &source);
        fs::write(
            f.path("blocked.luau"),
            include_str!("fixtures/realm/blocked.luau"),
        )
        .unwrap();
        support::run_lune_in(
            f.0.path(),
            "blocked.luau",
            &[if dev { "dev" } else { "prod" }],
        );
    }
}
