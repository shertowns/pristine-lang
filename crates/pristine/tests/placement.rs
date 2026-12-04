use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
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
assert(not string.find(app.Source, "return 41", 1, true))
assert(not string.find(math.Source, "functions.f_start", 1, true))
assert(string.find(app.Source, ".host(task.defer)", 1, true))
assert(string.find(math.Source, "state.task_state", 1, true))
luau.load(tree.ReplicatedFirst["Loading UI"].Boot.Source, {environment = env, injectGlobals = true})()
assert(cache[app].start() == 42 and cache[math])
assert(cache[app]["$realm"].bindToClose(function() end).tag == "Err")
"#;
    fs::write(fixture.path("runner.luau"), runner).unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    let out = Command::new(lune)
        .current_dir(fixture.0.path())
        .args(["run", "runner.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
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

#[test]
fn server_bootstrap_coordinates_shutdown_on_the_linked_task_runtime() {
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
    let build = f.cli("build");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    fs::write(
        f.path("shutdown.luau"),
        include_str!("fixtures/realm/shutdown.luau"),
    )
    .unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    let out = Command::new(lune)
        .current_dir(f.0.path())
        .args(["run", "shutdown.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
}
