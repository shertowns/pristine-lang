#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, ModelInstance, Value};
use std::path::Path;
use std::process::Command;

const SOURCE: &str = include_str!("fixtures/bindings/handles.pr");

#[test]
fn source_calls_check_catalog_and_ownership() {
    for (source, message) in [
        ("fn f(h: Folder) -> Option<Instance> uses reads in no_yield { Engine.waitForChild(h, \"x\", 1) }", "yields"),
        ("fn f(h: Folder) -> Option<Instance> uses reads, yields { Engine.waitForChild(h, \"x\", 0) }", "positive"),
        ("fn f(h: Folder) -> Option<Instance> uses reads, yields { Engine.waitForChild(h, \"x\") }", "argument"),
        ("fn f(h: AudioPlayer) uses writes { h.setIsPlaying(true) }", "read-only"),
        ("fn f(h: Folder) uses writes { h.setClassName(\"DataStore\") }", "read-only"),
        ("fn f(h: Instance) uses reads, writes { let ignored = Engine.clone(h) }", "dispose"),
        ("fn f(h: Instance) -> bool uses reads, writes { match Engine.clone(h) { Some(o) => true, None => false } }", "disposal"),
        ("fn f(h: Folder) -> Instance uses reads, writes { match Engine.clone(h) { Some(o) => { let first = parent_to(o, h) parent_to(o, h) }, None => Engine.asInstance(h) } }", "consumed once"),
        ("fn f(h: Folder) -> Instance uses reads, writes { parent_to(h, h) }", "owned clone"),
        ("fn f(h: Folder, p: Player) -> Instance uses reads, writes { match Engine.clone(h) { Some(o) => parent_to(o, p), None => Engine.asInstance(h) } }", "ordinary parent"),
        ("fn f(h: Folder) -> Instance uses reads { match Engine.clone(h) { Some(o) => parent_to(o, h), None => Engine.asInstance(h) } }", "writes"),
        ("fn f(h: Instance) -> bool uses reads { h.IsPlaying }", "unknown Roblox property"),
        ("fn f(h: Instance) -> string { h.Name }", "reads"),
        ("fn f(h: DataStore) -> string uses reads { h.Name }", "unknown type"),
        ("fn f() -> Instance { Engine.asInstance(1) }", "nominal engine handle"),
    ] {
        let err = compile(source).err().expect(source);
        assert!(err.message.contains(message), "{source}: {}", err.message);
    }
    compile("fn f(h: Instance) -> bool uses reads { match Engine.asAudioPlayer(h) { Some(a) => a.IsPlaying, None => false } }").unwrap();
}

#[test]
fn emitted_source_uses_opaque_handles_and_matches_reference() {
    let m = compile(SOURCE).unwrap();
    let audio = ModelInstance::new("AudioPlayer", "music", vec![], true, true);
    let protected = ModelInstance::new("DataStore", "private", vec![], false, false);
    let root = Value::Engine(ModelInstance::new(
        "Folder",
        "root",
        vec![audio.clone(), protected.clone()],
        false,
        false,
    ));
    let lookup = |child: &str, seconds| {
        m.run(
            "lookup",
            &[
                root.clone(),
                Value::String(child.into()),
                Value::Number(seconds),
            ],
        )
    };
    assert_eq!(
        lookup("music", 1.0).unwrap().to_string(),
        "Some(<Instance>)"
    );
    assert_eq!(lookup("private", 1.0).unwrap().to_string(), "None");
    assert_eq!(lookup("missing", 1.0).unwrap().to_string(), "None");
    assert!(lookup("music", 0.0).is_err());
    let h = Value::Engine(audio.clone());
    assert_eq!(
        m.run("rebound", &[h.clone(), root.clone()]).unwrap(),
        Value::Bool(false)
    );
    let descendant = |ancestor: &Value| {
        m.run(
            "renameDescendant",
            &[h.clone(), ancestor.clone(), Value::String("music".into())],
        )
        .unwrap()
    };
    let nested = ModelInstance::new("Folder", "nested", vec![audio.clone()], false, false);
    assert_eq!(descendant(&root), Value::Bool(false));
    let Value::Engine(root_node) = &root else {
        unreachable!()
    };
    nested.set_parent(Some(root_node));
    assert_eq!(descendant(&root), Value::Bool(true));
    audio.set_parent(None);
    assert_eq!(descendant(&root), Value::Bool(false));
    assert_eq!(m.run("playing", std::slice::from_ref(&h)).unwrap(), Value::Bool(true));
    assert_eq!(
        m.run("cloneAndDispose", std::slice::from_ref(&h)).unwrap(),
        Value::Bool(true)
    );
    m.run("rename", &[h.clone(), Value::String("renamed".into())])
        .unwrap();
    assert_eq!(
        m.run("title", &[h]).unwrap(),
        Value::String("renamed".into())
    );
    assert!(m.run("title", &[Value::Engine(protected)]).is_err());
    let template = Value::Engine(ModelInstance::new("Folder", "copy", vec![], false, true));
    let copied = m.run("cloneTo", &[template.clone(), root.clone()]).unwrap();
    assert_ne!(copied, template);
    assert_eq!(
        m.run("title", std::slice::from_ref(&copied)).unwrap(),
        Value::String("copy".into())
    );
    assert_eq!(
        m.run("cloneTo", &[root.clone(), root.clone()]).unwrap(),
        root
    );
    let found = m
        .run(
            "lookupOrRoot",
            &[root.clone(), Value::String("copy".into())],
        )
        .unwrap();
    assert_eq!(found, copied);
    let counts = m.resource_counts()["OwnedInstance"];
    assert_eq!(
        (counts.acquired, counts.released, counts.transferred),
        (2, 1, 1)
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("handles.luau");
    let emitted = m.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("handles", &emitted);
    std::fs::write(&file, emitted).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("../../tools/.bin/lune"));
    let out = Command::new(lune)
        .arg("run")
        .arg(root.join("tests/fixtures/bindings/handles.luau"))
        .arg(file)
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
fn caller_needs_transitive_engine_capability() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir_all(root.join("provider/src")).unwrap();
    fs::write(
        root.join("provider/pristine.toml"),
        "[crate]\nname='provider'\nversion='0.1.0'\ncapabilities=['reads']\n",
    )
    .unwrap();
    fs::write(
        root.join("provider/src/lib.pr"),
        "pub fn title(h: Instance) -> string uses reads { h.Name }",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "use provider::title; pub fn run(h: Instance) -> string uses reads { title(h) }",
    )
    .unwrap();
    for (caps, allowed) in [("", false), ("'reads'", true)] {
        fs::write(root.join("pristine.toml"), format!("[crate]\nname='consumer'\nversion='0.1.0'\nrealm='client'\ncapabilities=[{caps}]\n[dependencies]\nprovider={{path='provider'}}\n")).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("check")
            .arg(root)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            allowed,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if !allowed {
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("crate lacks capability 'reads'"),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn generated_place_checks_cancellation_when_imported_engine_call_returns() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for path in ["src", "provider/src"] {
        fs::create_dir_all(root.join(path)).unwrap();
    }
    let manifest = "[crate]\nversion='0.1.0'\ncapabilities=['reads','writes','yields']\n";
    fs::write(
        root.join("pristine.toml"),
        format!(
            "{manifest}name='game'\nrealm='server'\n[dependencies]\nprovider={{path='provider'}}\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("provider/pristine.toml"),
        format!("{manifest}name='provider'\n"),
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        include_str!("fixtures/bindings/engine_task.pr"),
    )
    .unwrap();
    fs::write(
        root.join("provider/src/lib.pr"),
        include_str!("fixtures/bindings/engine_provider.pr"),
    )
    .unwrap();
    fs::write(root.join("scene.project.json"), r#"{"name":"Engine cancellation","tree":{
        "$className":"DataModel",
        "ServerScriptService":{"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}},
        "ServerStorage":{"App":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module game"}}},
        "ReplicatedStorage":{"Provider":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module provider"}}}
    }}"#).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([
            "build",
            ".",
            "--rojo",
            "scene.project.json",
            "-o",
            "output.rbxlx",
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    fs::write(
        root.join("run.luau"),
        include_str!("fixtures/bindings/engine_task.luau"),
    )
    .unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    let out = Command::new(lune)
        .current_dir(root)
        .args(["run", "run.luau"])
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
fn typed_narrowing_allows_audio_properties_after_yields() {
    compile("fn f(h: Instance) -> bool uses reads, writes, yields { match Engine.asAudioPlayer(h) { Some(a) => { a.setName(\"same class\") let child = Engine.waitForChild(a, \"x\", 1) a.IsPlaying } None => false } }").unwrap();
}

#[test]
fn engine_handle_dump_driven_properties() {
    for (source, expected) in [
        ("fn f(h: AudioPlayer) uses writes { h.setIsPlaying(true) }", "read-only"),
        ("fn f(h: Folder) uses writes { h.setClassName(\"X\") }", "read-only"),
        ("fn f(h: Folder) -> string uses reads { h.NotARealProp }", "unknown Roblox property"),
        ("fn f(h: Folder) uses writes { var x = h; x.Name = \"X\" }", "setName"),
        ("fn f(h: Folder) -> string { h.Name }", "reads"),
        ("fn f(h: Folder) uses reads { h.setName(\"X\") }", "writes"),
        ("fn f(h: Instance) -> bool uses reads { h.IsPlaying }", "unknown Roblox property"),
    ] {
        let err = compile(source).err().expect(source);
        assert!(err.message.contains(expected), "{source}: {}", err.message);
    }

    let source = r#"
pub fn folderName(f: Folder) -> string uses reads { f.Name }
pub fn folderClass(f: Folder) -> string uses reads { f.ClassName }
pub fn renameFolder(f: Folder, name: string) uses writes { f.setName(name) }
pub fn audioPlaying(a: AudioPlayer) -> bool uses reads { a.IsPlaying }
pub fn audioVolume(a: AudioPlayer) -> number uses reads { a.Volume }
pub fn setAudioVolume(a: AudioPlayer, vol: number) uses writes { a.setVolume(vol) }
pub fn modelName(m: Model) -> string uses reads { m.Name }
pub fn narrowedPlaying(i: Instance) -> bool uses reads {
    match Engine.asAudioPlayer(i) { Some(a) => a.IsPlaying, None => false }
}
"#;
    let m = compile(source).unwrap();
    let luau = m.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("engine_dump_props", &luau);

    let folder = Value::Engine(ModelInstance::new("Folder", "Lobby", vec![], false, true));
    let audio = Value::Engine(ModelInstance::new("AudioPlayer", "Theme", vec![], true, true));
    let model = Value::Engine(ModelInstance::new("Model", "Rig", vec![], false, true));

    assert_eq!(m.run("folderName", std::slice::from_ref(&folder)).unwrap(), Value::String("Lobby".into()));
    assert_eq!(m.run("folderClass", std::slice::from_ref(&folder)).unwrap(), Value::String("Folder".into()));
    m.run("renameFolder", &[folder.clone(), Value::String("Arena".into())]).unwrap();
    assert_eq!(m.run("folderName", std::slice::from_ref(&folder)).unwrap(), Value::String("Arena".into()));
    assert_eq!(m.run("audioPlaying", std::slice::from_ref(&audio)).unwrap(), Value::Bool(true));
    assert_eq!(m.run("modelName", std::slice::from_ref(&model)).unwrap(), Value::String("Rig".into()));
    assert_eq!(m.run("narrowedPlaying", std::slice::from_ref(&audio)).unwrap(), Value::Bool(true));
    assert_eq!(m.run("narrowedPlaying", std::slice::from_ref(&folder)).unwrap(), Value::Bool(false));
    // Dump-driven properties default cleanly and round-trip in the reference property bag.
    assert_eq!(m.run("audioVolume", std::slice::from_ref(&audio)).unwrap(), Value::Number(0.0));
    m.run("setAudioVolume", &[audio.clone(), Value::Number(0.75)]).unwrap();
    assert_eq!(m.run("audioVolume", std::slice::from_ref(&audio)).unwrap(), Value::Number(0.75));

    // Run emitted Luau under Lune with real @lune/roblox instances!
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("props.luau"), &luau).unwrap();
    let harness = r#"
local roblox = require("@lune/roblox")
local mod = require("./props")
local wrap = mod["$engineHandle"]
local folder = roblox.Instance.new("Folder")
folder.Name = "Lobby"
local fh = assert(wrap(folder))
assert(mod.folderName(fh) == "Lobby")
assert(mod.folderClass(fh) == "Folder")
mod.renameFolder(fh, "Arena")
assert(folder.Name == "Arena" and mod.folderName(fh) == "Arena")

local model = roblox.Instance.new("Model")
model.Name = "Rig"
local mh = assert(wrap(model))
assert(mod.modelName(mh) == "Rig")
"#;
    std::fs::write(dir.path().join("run.luau"), harness).unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let out = Command::new(&lune)
        .arg("run")
        .arg(dir.path().join("run.luau"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "lune failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
