#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let example =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/content-contracts");
        fs::create_dir(temp.path().join("src")).unwrap();
        for file in [
            "pristine.toml",
            "pristine.lock",
            "assets.json",
            "src/lib.pr",
            "content.project.json",
        ] {
            fs::copy(example.join(file), temp.path().join(file)).unwrap();
        }
        Self(temp)
    }
    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(self.0.path())
            .args(args)
            .output()
            .unwrap()
    }
    fn edit(&self, file: &str, a: &str, b: &str) {
        let path = self.0.path().join(file);
        let source = fs::read_to_string(&path).unwrap();
        assert!(source.contains(a));
        fs::write(path, source.replace(a, b)).unwrap();
    }
}

#[test]
fn rejects_source_contract_errors() {
    for (before, after, diagnostic) in [
        ("map-pin\"", "missing\"", "unknown manifest asset"),
        (
            "openSound: SoundAsset",
            "openSound: ImageAsset",
            "expected ImageAsset",
        ),
        ("{ pin() }", "{ marker() }", "expected Asset(ImageAsset)"),
        ("24 <studs>", "101 <studs>", "outside range"),
        ("24 <studs>", "24 <s>", "units differ"),
        (
            "Distance at which the map pin becomes visible.",
            " ",
            "documentation line",
        ),
        (
            "doc \"Distance at which the map pin becomes visible.\"",
            "",
            "expected doc",
        ),
        ("where 0 < self && self <= 100", "", "refinement range"),
        ("lobby: Folder", "lobby: RemoteEvent", "ordinary class"),
        (
            "Workspace/Maps/Lobby",
            "ServerStorage/Maps/Lobby",
            "inaccessible",
        ),
        ("Workspace/Maps/Lobby", "Workspace/Maps/Missing", "missing"),
        (
            "lobby: Folder",
            "lobby: AudioPlayer",
            "expected AudioPlayer",
        ),
    ] {
        let f = Fixture::new();
        f.edit("src/lib.pr", before, after);
        let out = f.cli(&["check", ".", "--rojo", "content.project.json"]);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains("lib.pr:") && error.contains(diagnostic),
            "{after}: {error}"
        );
    }
}

#[test]
fn linked_accessors_recheck_the_current_place() {
    let f = Fixture::new();
    let out = f.cli(&[
        "build",
        ".",
        "--rojo",
        "content.project.json",
        "-o",
        "map.rbxlx",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(
        f.0.path().join("run.luau"),
        r#"
local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local place = rbx.deserializePlace(fs.readFile("map.rbxlx"))
local workspace = place:GetService("Workspace")
local root = {FindService = function(_, name) assert(name == "Workspace"); return workspace end}
local module = luau.load(place.ReplicatedFirst.MapClient.Source, {
    environment = {game = root, task = require("@lune/task")}, injectGlobals = true
})()
assert(module.mapImage() == "rbxassetid://101" and module.openSound() == "rbxassetid://102")
assert(module.marker() == "rbxassetid://103" and module.mapRadius() == 24)
assert(module.keepPin(module.pin()) == module.pin())
assert(not pcall(module.keepPin, module.openSound()))
assert(module.lobbyName() == "Lobby")
local maps = workspace.Maps
local lobby = maps.Lobby
lobby.Parent = nil
assert(module.lobby() == nil)
local wrong = rbx.Instance.new("RemoteEvent")
wrong.Name = "Lobby"; wrong.Parent = maps
assert(module.lobby() == nil)
lobby.Parent = maps
assert(module.lobby() == nil)
wrong.Parent = nil
assert(module.lobbyName() == "Lobby")
"#,
    )
    .unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    let out = Command::new(lune)
        .current_dir(f.0.path())
        .args(["run", "run.luau"])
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
fn reference_scene_observes_reparenting() {
    use pristine::{ModelInstance, Value};
    let f = Fixture::new();
    let module = pristine::project::compile_input(f.0.path()).ok().unwrap();
    let lobby = ModelInstance::new("Folder", "Lobby", vec![], false, false);
    let maps = ModelInstance::new("Folder", "Maps", vec![lobby.clone()], false, false);
    let workspace = ModelInstance::new("Workspace", "Workspace", vec![maps], false, false);
    module.set_model_scene(ModelInstance::new(
        "DataModel",
        "game",
        vec![workspace],
        false,
        false,
    ));
    assert_eq!(
        module.run("lobbyName", &[]).unwrap(),
        Value::String("Lobby".into())
    );
    lobby.set_parent(None);
    assert_eq!(
        module.run("lobbyName", &[]).unwrap(),
        Value::String("unavailable".into())
    );
}

#[test]
fn emits_typed_luau_and_resolves_mounted_rojo_instances() {
    let f = Fixture::new();
    let out = f.cli(&["emit", "."]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let source = String::from_utf8(out.stdout).unwrap();
    luau_analyze::check("content_contracts", &source);
    assert!(source.contains("type ImageAsset = \"rbxassetid://101\""));
    assert!(source.contains("Distance at which the map pin becomes visible."));
    let mount = f.0.path().join("lobby.model.json");
    fs::write(&mount, r#"{"className":"Folder"}"#).unwrap();
    f.edit(
        "content.project.json",
        r#""Lobby": {"$className": "Folder"}"#,
        r#""Lobby": {"$path": "lobby.model.json"}"#,
    );
    let authored = fs::read(f.0.path().join("content.project.json")).unwrap();
    let out = f.cli(&[
        "build",
        ".",
        "--rojo",
        "content.project.json",
        "-o",
        "result.rbxlx",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let place = fs::read(f.0.path().join("result.rbxlx")).unwrap();
    fs::write(&mount, r#"{"className":"RemoteEvent"}"#).unwrap();
    let out = f.cli(&[
        "build",
        ".",
        "--rojo",
        "content.project.json",
        "-o",
        "result.rbxlx",
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("expected Folder, found RemoteEvent"));
    assert_eq!(place, fs::read(f.0.path().join("result.rbxlx")).unwrap());
    assert_eq!(
        authored,
        fs::read(f.0.path().join("content.project.json")).unwrap()
    );
}
