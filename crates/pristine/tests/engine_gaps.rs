#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::placement::{link_realms, LinkOutput};
use pristine::project::compile_input;
use pristine::spatial;
use pristine::{compile, ModelInstance, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

fn lune_bin() -> std::path::PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::env::var_os("PRISTINE_LUNE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("../../tools/.bin/lune"))
}

#[test]
fn callbacks_allow_non_yielding_io_and_charge_crate_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shared = root.join("shared");
    let server = root.join("server");
    let client = root.join("client");
    fs::create_dir_all(shared.join("src")).unwrap();
    fs::create_dir_all(server.join("src")).unwrap();
    fs::create_dir_all(client.join("src")).unwrap();

    fs::write(
        shared.join("pristine.toml"),
        "[crate]\nname = \"proto\"\nversion = \"0.1.0\"\nrealm = \"shared\"\ncapabilities = [\"remotes\"]\n",
    )
    .unwrap();
    fs::write(
        shared.join("src/lib.pr"),
        r#"
pub remote Buy {
    request: { item: int },
    limits: { depth: 4, elements: 16, bytes: 256, rate: 10 per 1 s }
}
"#,
    )
    .unwrap();

    fs::write(
        server.join("pristine.toml"),
        "[crate]\nname = \"srv\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\", \"writes\", \"yields\", \"remotes\", \"analytics\", \"marketplace\", \"datastore\", \"entropy\"]\n[dependencies]\nproto = { path = \"../shared\" }\n",
    )
    .unwrap();
    fs::write(
        server.join("src/lib.pr"),
        r#"
use proto::Buy;

pub fn init(app: AppScope) uses reads, writes, io(remotes), io(analytics), io(marketplace), io(entropy) authority(reads, writes, yields, io(remotes), io(analytics), io(marketplace), io(datastore), io(entropy)) {
    let sub = Buy.onServer(|p, req| {
        Engine.logCustomEvent(p, "buy", to_number(req.item))
        Buy.sendTo(p, req)
    })
    app.own(sub)

    Engine.playerAdded(app, |p| {
        Buy.sendTo(p, Buy.Request { item: 1 })
        Engine.logCustomEvent(p, "join", 1.0)
        match spawn(app) {
            let _ = Engine.datastoreSet("Players", int_text(Engine.userId(p)), "joined")
        } {
            Ok(_) => (),
            Err(w) => dispose(w),
        }
    })

    for inst in Engine.getTagged("ShopPrompt") {
        match Engine.asProximityPrompt(inst) {
            Some(prompt) => Engine.onPromptTriggered(app, prompt, |p| {
                Engine.promptProductPurchase(p, 42)
                Buy.sendTo(p, Buy.Request { item: 42 })
            }),
            None => (),
        }
        match Engine.asBasePart(inst) {
            Some(part) => Engine.onTouched(app, part, |_other| {
                let _ = Engine.gameplaySeed()
            }),
            None => (),
        }
    }
}
"#,
    )
    .unwrap();

    fs::write(
        client.join("pristine.toml"),
        "[crate]\nname = \"cli\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\", \"remotes\"]\n[dependencies]\nproto = { path = \"../shared\" }\n",
    )
    .unwrap();
    fs::write(
        client.join("src/lib.pr"),
        r#"
use proto::Buy;

record Hud { item: int }

fn render(s: Hud) -> UiView in no_yield authority(reads, writes, io(remotes)) {
    UiCore.button(int_text(s.item)).on_click(|| {
        Buy.send(Buy.Request { item: s.item })
    })
}

pub fn init(app: AppScope) uses reads, writes, io(remotes) {
    let st = atom(Hud { item: 7 })
    let surf = UiCore.surface_named("Shop")
    let ui = surf.mount_state(st, |s| render(s))
    app.own(ui)
    let keys = Engine.onInputBegan(|_, key, processed| {
        if !processed && key == "E" {
            Buy.send(Buy.Request { item: 9 })
        }
    })
    app.own(keys)
    Engine.renderStep(app, 10, |_dt| {
        let _ = st.get()
    })
}
"#,
    )
    .unwrap();

    let rojo = root.join("game.project.json");
    fs::write(
        &rojo,
        r#"{
  "name": "CallbacksGame",
  "tree": {
    "$className": "DataModel",
    "ReplicatedStorage": {
      "$className": "ReplicatedStorage",
      "ProtoSrv": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module server/proto" } },
      "Remotes": { "$className": "Folder", "Buy": { "$className": "RemoteEvent" } }
    },
    "ServerScriptService": {
      "$className": "ServerScriptService",
      "Srv": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module server/srv" } },
      "Boot": { "$className": "Script", "$properties": { "Source": "-- pristine:bootstrap server" } }
    },
    "ReplicatedFirst": {
      "$className": "ReplicatedFirst",
      "ProtoCli": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module client/proto" } },
      "Cli": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module client/cli" } },
      "Boot": { "$className": "LocalScript", "$properties": { "Source": "-- pristine:bootstrap client" } }
    }
  }
}"#,
    )
    .unwrap();

    let place = root.join("place.rbxlx");
    if let Err(err) = link_realms(&server, Some(&client), &rojo, LinkOutput::Place(&place), None) {
        panic!("link failed: {:?}", match err {
            pristine::project::InputError::Source(d) => format!("{}: {}", d.code, d.message),
            pristine::project::InputError::Verification(r) => format!("{}: {}", r.diagnostic.code, r.diagnostic.message),
            pristine::project::InputError::Load(m) => m,
        });
    }
    let xml = fs::read_to_string(&place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for (idx, node) in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
        .enumerate()
    {
        let src = node.text().unwrap_or("");
        if src.starts_with("--!strict\n") {
            luau_analyze::check_roblox(&format!("callbacks_place_{idx}"), src);
        }
    }

    // Dropping "remotes" from client capabilities must still fail.
    fs::write(
        client.join("pristine.toml"),
        "[crate]\nname = \"cli\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n[dependencies]\nproto = { path = \"../shared\" }\n",
    )
    .unwrap();
    let missing_cap = compile_input(&client);
    assert!(missing_cap.is_err(), "expected missing remotes capability error");

    // Yielding inside a UI click handler must still fail.
    let bad_yield = root.join("bad_yield");
    fs::create_dir_all(bad_yield.join("src")).unwrap();
    fs::write(
        bad_yield.join("pristine.toml"),
        "[crate]\nname = \"by\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\", \"yields\"]\n",
    )
    .unwrap();
    fs::write(
        bad_yield.join("src/lib.pr"),
        "pub fn bad() -> UiView { UiCore.button(\"x\").on_click(|| { sleep(0.1) }) }\n",
    )
    .unwrap();
    assert!(compile_input(&bad_yield).is_err(), "yielding inside on_click must be rejected");
}

#[test]
fn subscriptions_check_static_receivers_and_client_ref_error() {
    // Bug #6: onTouched requires BasePart, onPromptTriggered requires ProximityPrompt.
    let bad_touch = r#"
fn h(_other: Instance) uses reads in no_yield {}
pub fn bad(s: AppScope, f: Folder) uses writes { Engine.onTouched(s, f, h) }
"#;
    assert_eq!(compile(bad_touch).err().unwrap().code, "E0201");

    let dir = tempfile::tempdir().unwrap();
    let srv = dir.path().join("srv");
    fs::create_dir_all(srv.join("src")).unwrap();
    fs::write(
        srv.join("pristine.toml"),
        "[crate]\nname = \"srv\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\", \"writes\"]\n",
    )
    .unwrap();
    fs::write(
        srv.join("src/lib.pr"),
        "fn h(_p: Player) uses reads in no_yield {}\npub fn bad(a: AppScope, p: Part) uses writes { Engine.onPromptTriggered(a, p, h) }\n",
    )
    .unwrap();
    let err = match compile_input(&srv) {
        Err(pristine::project::InputError::Source(d)) => d,
        _ => panic!("expected E0201 for non-ProximityPrompt"),
    };
    assert_eq!(err.code, "E0201");

    // Bug #4: client subscription in reference interpreter returns clean client-runtime E0301.
    let cli = dir.path().join("cli");
    fs::create_dir_all(cli.join("src")).unwrap();
    fs::write(
        cli.join("pristine.toml"),
        "[crate]\nname = \"cli\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n",
    )
    .unwrap();
    fs::write(
        cli.join("src/lib.pr"),
        "pub fn watch() -> Connection uses reads, writes in no_yield { Engine.onInputBegan(|_, _, _| {}) }\n",
    )
    .unwrap();
    let m = compile_input(&cli).ok().unwrap();
    let run_err = m.run("watch", &[]).err().unwrap();
    assert_eq!(run_err.code, "E0301");
    assert!(
        run_err.message.contains("Engine.onInputBegan requires the Luau client runtime"),
        "unexpected error: {}",
        run_err.message
    );
}

#[test]
fn hit_instance_parent_children_workspace_and_imperative_ops_reference_and_lune() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"world_gaps\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\", \"writes\", \"yields\", \"datastore\", \"messaging\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
fn bump_score(cur: Option<string>) -> Option<string> {
    match cur {
        Some(s) => Some(concat(s, "!")),
        None => Some("1"),
    }
}

pub fn test_world_and_datastore() -> bool uses reads, writes, yields, io(datastore) {
    let ws = Engine.workspace()
    let ws_no_parent = match Engine.parent(ws) { Some(_) => false, None => true }
    let folder = match Engine.create("Folder", ws) {
        Some(f) => f,
        None => ws,
    }
    folder.setName("Arena")
    let part_inst = match Engine.create("Part", folder) {
        Some(p) => p,
        None => ws,
    }
    let part_ok = match Engine.asPart(part_inst) {
        Some(p) => {
            Engine.applyImpulse(p, Engine.vector(0.0, 50.0, 0.0))
            true
        },
        None => false,
    }
    let parent_ok = match Engine.parent(part_inst) {
        Some(p) => p.Name == "Arena",
        None => false,
    }
    let children_ok = Engine.getChildren(folder).len() == 1 && Engine.getChildren(ws).len() >= 1

    let snd_ok = match Engine.create("Sound", folder) {
        Some(inst) => match Engine.asSound(inst) {
            Some(s) => {
                Engine.playSound(s)
                let on = s.Playing
                Engine.stopSound(s)
                on && !s.Playing
            },
            None => false,
        },
        None => false,
    }
    let emit_ok = match Engine.create("ParticleEmitter", folder) {
        Some(inst) => match Engine.asParticleEmitter(inst) {
            Some(e) => {
                Engine.emitParticles(e, 12)
                true
            },
            None => false,
        },
        None => false,
    }
    let hum_ok = match Engine.create("Humanoid", folder) {
        Some(inst) => match Engine.asHumanoid(inst) {
            Some(h) => {
                h.setHealth(100.0)
                Engine.takeDamage(h, 35.0)
                let after = h.Health == 65.0
                Engine.takeDamage(h, 200.0)
                let clamped = h.Health == 0.0
                Engine.moveTo(h, Engine.vector(10.0, 0.0, 5.0))
                after && clamped
            },
            None => false,
        },
        None => false,
    }

    let ds1 = match Engine.datastoreUpdate("Scores", "p1", bump_score) {
        Ok(opt) => match opt { Some(v) => v == "1", None => false },
        Err(_) => false,
    }
    let ds2 = match Engine.datastoreUpdate("Scores", "p1", |cur| match cur {
        Some(v) => Some(concat(v, "_2")),
        None => None,
    }) {
        Ok(opt) => match opt { Some(v) => v == "1_2", None => false },
        Err(_) => false,
    }
    let ds_cancel = match Engine.datastoreUpdate("Scores", "p1", |_cur| None) {
        Ok(opt) => match opt { None => true, Some(_) => false },
        Err(_) => false,
    }
    let ds_kept = match Engine.datastoreGet("Scores", "p1") {
        Ok(opt) => match opt { Some(v) => v == "1_2", None => false },
        Err(_) => false,
    }
    ws_no_parent && part_ok && parent_ok && children_ok && snd_ok && emit_ok && hum_ok && ds1 && ds2 && ds_cancel && ds_kept
}

pub fn check_hit(exclude: Model) -> string uses reads {
    match Engine.blockcast(Engine.pose(Engine.vector(0.0, 0.0, 0.0), 0.0, 0.0, 0.0), Engine.vector(1.0, 1.0, 1.0), Engine.vector(0.0, 0.0, 10.0), exclude) {
        Some(hit) => match Engine.hitInstance(hit) {
            Some(inst) => inst.Name,
            None => "none",
        },
        None => "miss",
    }
}

pub fn messaging_scope_guard() -> int uses reads, writes, yields, io(messaging) {
    let count = atom(0)
    let s = Scope.new()
    let _ = Engine.messagingSubscribe(s, "chan", |_msg| {
        count.update(|n| n + 1)
    })
    let _ = Engine.messagingPublish("chan", "one")
    dispose(s)
    let _ = Engine.messagingPublish("chan", "two")
    count.get()
}

test "world, imperative ops, and datastoreUpdate" {
    assert test_world_and_datastore()
}

test "messagingSubscribe disconnects on scope dispose" {
    let _ = messaging_scope_guard()
}
"#,
    )
    .unwrap();

    let module = compile_input(root).ok().unwrap();
    // 1. Reference interpreter check.
    assert_eq!(module.run("test_world_and_datastore", &[]).unwrap(), Value::Bool(true));

    // Check Engine.hitInstance in reference interpreter (both valid Part and protected DataStore).
    let wall = ModelInstance::new("Part", "BrickWall", vec![], false, true);
    let wall_ref = wall.clone();
    let exclude = ModelInstance::new("Model", "Hero", vec![], false, true);
    module.set_model_blockcast(move |_, _, _, _| {
        Ok(Some(spatial::Hit {
            distance: 4.0,
            position: [0.0, 0.0, 4.0],
            normal: [0.0, 0.0, -1.0],
            instance: Some(wall_ref.clone()),
        }))
    });
    assert_eq!(
        module.run("check_hit", &[Value::Engine(exclude.clone())]).unwrap(),
        Value::String("BrickWall".into())
    );
    let secret = ModelInstance::new("DataStore", "Hidden", vec![], false, false);
    module.set_model_blockcast(move |_, _, _, _| {
        Ok(Some(spatial::Hit {
            distance: 4.0,
            position: [0.0, 0.0, 4.0],
            normal: [0.0, 0.0, -1.0],
            instance: Some(secret.clone()),
        }))
    });
    assert_eq!(
        module.run("check_hit", &[Value::Engine(exclude)]).unwrap(),
        Value::String("none".into())
    );

    // 2. Lune execution check (exercises @lune/roblox Workspace, Instance.new, Sound, Humanoid,
    //    ParticleEmitter, datastoreUpdate, and messagingSubscribe task_state.subscribe guard).
    let cli_test = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args(["test", root.to_str().unwrap(), "--backend", "lune"])
        .output()
        .unwrap();
    assert!(
        cli_test.status.success(),
        "lune test failed:\n{}\n{}",
        String::from_utf8_lossy(&cli_test.stdout),
        String::from_utf8_lossy(&cli_test.stderr)
    );

    // Verify messaging_scope_guard returns exactly 1 on Lune (2nd publish ignored after dispose).
    let cli_run = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args(["run", root.to_str().unwrap(), "messaging_scope_guard", "--backend", "lune"])
        .output()
        .unwrap();
    assert!(
        cli_run.status.success(),
        "lune run failed:\n{}\n{}",
        String::from_utf8_lossy(&cli_run.stdout),
        String::from_utf8_lossy(&cli_run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&cli_run.stdout).trim(), "1");

    // Reject effectful transform in datastoreUpdate.
    let bad_ds = dir.path().join("bad_ds");
    fs::create_dir_all(bad_ds.join("src")).unwrap();
    fs::write(
        bad_ds.join("pristine.toml"),
        "[crate]\nname = \"bds\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\", \"yields\", \"datastore\"]\n",
    )
    .unwrap();
    fs::write(
        bad_ds.join("src/lib.pr"),
        "pub fn bad() -> Result<Option<string>, string> uses reads, yields, io(datastore) { Engine.datastoreUpdate(\"S\", \"k\", |cur| { let _ = Engine.getPlayers(); cur }) }\n",
    )
    .unwrap();
    assert!(compile_input(&bad_ds).is_err(), "effectful datastoreUpdate transform must be rejected");
}

#[test]
fn client_clone_parent_to_gui_grants_and_raycast_hit_instance_in_lune() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"cli_clone\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\", \"yields\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
pub fn clone_gui(frame: Frame, screen: ScreenGui) -> Option<Frame> uses reads, writes {
    match Engine.clone(frame) {
        Some(owned) => {
            let inst = parent_to(owned, screen)
            Engine.asFrame(inst)
        },
        None => None,
    }
}

pub fn clone_part_to_ws(part: Part) -> Option<Part> uses reads, writes {
    let ws = Engine.workspace()
    match Engine.clone(part) {
        Some(owned) => {
            let inst = parent_to(owned, ws)
            Engine.asPart(inst)
        },
        None => None,
    }
}

pub fn wait_in_ws(name: string) -> Option<Instance> uses reads, yields {
    Engine.waitForChild(Engine.workspace(), name, 1.0)
}

pub fn destroy_gui(frame: Frame) uses writes {
    Engine.destroy(frame)
}

pub fn create_gui(screen: ScreenGui) -> Option<Frame> uses reads, writes {
    match Engine.create("Frame", screen) {
        Some(inst) => Engine.asFrame(inst),
        None => None,
    }
}

pub fn destroy_ws() uses reads, writes {
    Engine.destroy(Engine.workspace())
}

pub fn ray_hit_name() -> string uses reads {
    match Engine.raycastAll(Engine.vector(0.0, 0.0, 0.0), Engine.vector(0.0, 0.0, 10.0)) {
        Some(hit) => match Engine.hitInstance(hit) {
            Some(inst) => inst.Name,
            None => "protected",
        },
        None => "miss",
    }
}

pub fn read_local_uid() -> Option<int> uses reads {
    Engine.localUserId()
}

pub fn read_times() -> (number, number) uses reads in frame {
    (Engine.clock(), Engine.serverTime())
}

pub fn bad_prop_vec(part: Part) uses writes {
    part.setSize(Engine.vector(1e300, 1.0, 1.0))
}
"#,
    )
    .unwrap();

    let rojo = root.join("cli.project.json");
    fs::write(
        &rojo,
        r#"{
  "name": "CliClone",
  "tree": {
    "$className": "DataModel",
    "ReplicatedFirst": {
      "$className": "ReplicatedFirst",
      "Cli": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module cli_clone" } },
      "Boot": { "$className": "LocalScript", "$properties": { "Source": "-- pristine:bootstrap" } }
    }
  }
}"#,
    )
    .unwrap();

    let place = root.join("cli.rbxlx");
    if let Err(err) = link_realms(root, None, &rojo, LinkOutput::Place(&place), None) {
        panic!("link failed: {:?}", match err {
            pristine::project::InputError::Source(d) => format!("{}: {}", d.code, d.message),
            pristine::project::InputError::Verification(r) => format!("{}: {}", r.diagnostic.code, r.diagnostic.message),
            pristine::project::InputError::Load(m) => m,
        });
    }
    let xml = fs::read_to_string(&place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut module_src = None;
    for node in doc.descendants().filter(|n| n.attribute("name") == Some("Source")) {
        let src = node.text().unwrap_or("");
        if src.starts_with("--!strict\n") {
            luau_analyze::check_roblox("cli_clone_linked", src);
            if src.contains("clone_gui") {
                module_src = Some(src.to_owned());
            }
        }
    }
    let module_path = root.join("cli_module.luau");
    fs::write(&module_path, module_src.expect("found linked client module")).unwrap();

    let driver = root.join("driver.luau");
    fs::write(
        &driver,
        r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")
local rbx = require("@lune/roblox")

local objects = {}
local function makeObj(class, name)
    local obj: any = { ClassName = class, Name = name, Parent = nil, Archivable = true, _children = {} }
    objects[obj] = true
    function obj:IsA(c)
        if self.ClassName == c or c == "Instance" or c == "Object" then return true end
        if c == "BasePart" then return self.ClassName == "Part" or self.ClassName == "MeshPart" end
        if c == "GuiObject" then return self.ClassName == "Frame" or self.ClassName == "TextLabel" or self.ClassName == "TextButton" end
        if c == "LayerCollector" then return self.ClassName == "ScreenGui" end
        return false
    end
    function obj:GetChildren() return table.clone(self._children) end
    function obj:IsDescendantOf(anc)
        local p = self.Parent
        while p ~= nil do
            if p == anc then return true end
            p = p.Parent
        end
        return false
    end
    function obj:WaitForChild(targetName, timeout)
        assert(timeout > 0 and timeout < math.huge)
        for _, c in self._children do
            if c.Name == targetName then return c end
        end
        return nil
    end
    function obj:FindFirstChildOfClass(cls)
        for _, c in self._children do
            if c.ClassName == cls then return c end
        end
        return nil
    end
    function obj:Destroy()
        if self.Parent then
            local idx = table.find(self.Parent._children, self)
            if idx then table.remove(self.Parent._children, idx) end
            self.Parent = nil
        end
    end
    function obj:Clone()
        if not self.Archivable then return nil end
        return makeObj(self.ClassName, self.Name)
    end
    return setmetatable(obj, {
        __newindex = function(t, k, v)
            if k == "Parent" then
                local old = rawget(t, "Parent")
                if old then
                    local idx = table.find(old._children, t)
                    if idx then table.remove(old._children, idx) end
                end
                rawset(t, "Parent", v)
                if v then table.insert(v._children, t) end
            else
                rawset(t, k, v)
            end
        end
    })
end

local world = makeObj("Workspace", "Workspace")
local arena = makeObj("Folder", "Arena")
arena.Parent = world
local targetPart = makeObj("Part", "TargetWall")
targetPart.Parent = world
local secretInst = makeObj("Script", "HiddenScript")
secretInst.Parent = world
local nextHit: any = {
    Distance = 5,
    Position = rbx.Vector3.new(0, 0, 5),
    Normal = rbx.Vector3.new(0, 0, -1),
    Instance = targetPart,
}
function world:Raycast(_origin, _dir)
    return nextHit
end
function world:GetServerTimeNow()
    return 1234.5
end

local playerGui = makeObj("PlayerGui", "PlayerGui")
local screen = makeObj("ScreenGui", "Hud")
screen.Parent = playerGui
local card = makeObj("Frame", "Card")
card.Parent = screen

local localPlayer: any = { UserId = 4242, FindFirstChildOfClass = function(_, cls) return if cls == "PlayerGui" then playerGui else nil end }
local playersSvc: any = { LocalPlayer = localPlayer }
local services: {[string]: any} = {
    Workspace = world,
    Players = playersSvc,
    RunService = { IsClient = function() return true end },
}
local gameMock = { GetService = function(_, name) return assert(services[name], "missing service " .. name) end }
local env = {
    game = gameMock,
    task = {
        defer = function(fn, ...) fn(...) end,
        spawn = function(fn, ...) fn(...) end,
        wait = function() return 0 end,
    },
    Instance = { new = function(cls) return makeObj(cls, cls) end },
    Vector3 = rbx.Vector3,
    CFrame = rbx.CFrame,
    Color3 = rbx.Color3,
    Enum = rbx.Enum,
    RaycastParams = rbx.RaycastParams,
    typeof = function(v) return if objects[v] then "Instance" else typeof(v) end,
}

local api = luau.load(fs.readFile(process.args[1]), { environment = env, injectGlobals = true })()
local wrap = api["$engineHandle"]

-- 1. Client Engine.clone + parent_to on Frame -> ScreenGui
local clonedGui = api.clone_gui(assert(wrap(card)), assert(wrap(screen)))
assert(clonedGui ~= nil, "client clone_gui failed")
assert(#screen._children == 2, "expected 2 frames under screen")

-- 2. Client Engine.clone + parent_to on Part -> Workspace
local clonedPart = api.clone_part_to_ws(assert(wrap(targetPart)))
assert(clonedPart ~= nil, "client clone_part_to_ws failed")

-- 3. Engine.waitForChild on Workspace
local foundArena = api.wait_in_ws("Arena")
assert(foundArena ~= nil, "waitForChild on Workspace failed")

-- 4. Engine.create and Engine.destroy on client GUI
local created = api.create_gui(assert(wrap(screen)))
assert(created ~= nil, "create_gui failed")
assert(#screen._children == 3, "expected 3 frames under screen")
api.destroy_gui(created)
assert(#screen._children == 2, "expected destroy_gui to remove frame")

-- 5. Destroying Workspace must be blocked
assert(not pcall(api.destroy_ws), "destroying Workspace must fail")

-- 6. Engine.hitInstance on raycastAll (normal Part vs protected Script)
assert(api.ray_hit_name() == "TargetWall", "expected TargetWall hitInstance")
nextHit.Instance = secretInst
assert(api.ray_hit_name() == "protected", "expected protected instance to filter to None")

-- 7. Engine.localUserId (present vs LocalPlayer == nil)
assert(api.read_local_uid() == 4242, "expected LocalPlayer.UserId 4242")
playersSvc.LocalPlayer = nil
assert(api.read_local_uid() == nil, "expected nil when LocalPlayer absent")
playersSvc.LocalPlayer = localPlayer

-- 8. Engine.clock and Engine.serverTime
local times = api.read_times()
assert(type(times.f_0) == "number" and times.f_0 >= 0, "expected finite clock")
assert(times.f_1 == 1234.5, "expected Workspace:GetServerTimeNow()")

-- 9. writeRobloxProp rejects out-of-f32-range Vector3 instead of writing nil
assert(not pcall(api.bad_prop_vec, assert(wrap(targetPart))), "out-of-range Vector3 property write must trap")
"#,
    )
    .unwrap();

    let run = Command::new(lune_bin())
        .arg("run")
        .arg(&driver)
        .arg(&module_path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "client lune driver failed:\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn clock_server_time_player_from_character_and_character_added() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"life\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\", \"writes\", \"yields\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
pub fn measure_sleep() -> (number, number) uses reads, yields {
    let t0 = Engine.clock()
    sleep(0.25)
    (Engine.clock() - t0, Engine.serverTime())
}

pub fn owner_id(char: Model) -> Option<int> uses reads {
    match Engine.playerFromCharacter(char) {
        Some(p) => Some(Engine.userId(p)),
        None => None,
    }
}

pub fn make_counter() -> atom<int> uses writes { atom(0) }
pub fn read_counter(c: atom<int>) -> int uses reads { c.get() }

pub fn watch_respawns(p: Player, counter: atom<int>) uses reads, writes {
    let s = Scope.new()
    Engine.characterAdded(s, p, |_char| {
        counter.update(|n| n + 1)
    })
    dispose(s)
}

pub fn attach_respawn(app: AppScope, p: Player, counter: atom<int>) uses writes {
    Engine.characterAdded(app, p, |_char| {
        counter.update(|n| n + 1)
    })
}
"#,
    )
    .unwrap();

    let module = compile_input(root).unwrap_or_else(|e| match e {
        pristine::project::InputError::Source(d) => panic!("{}: {}", d.code, d.message),
        pristine::project::InputError::Verification(r) => panic!("{}", r.diagnostic.message),
        pristine::project::InputError::Load(m) => panic!("{m}"),
    });
    module.set_model_clock(10.0);
    module.set_model_server_time(500.0);
    let out = module.run("measure_sleep", &[]).unwrap();
    assert_eq!(out.to_string(), "(0.25, 500)");

    let alice = ModelInstance::player("Alice", 777);
    let hero = ModelInstance::new("Model", "Alice", vec![], false, true);
    let npc = ModelInstance::new("Model", "Npc", vec![], false, true);
    alice.set_character(Some(hero.clone()));
    module.set_model_players(vec![alice.clone()]);
    assert_eq!(
        module.run("owner_id", &[Value::Engine(hero)]).unwrap().to_string(),
        "Some(777)"
    );
    assert_eq!(
        module.run("owner_id", &[Value::Engine(npc)]).unwrap().to_string(),
        "None"
    );

    // Link server place, verify strict Luau with zero CommentDirective lints, and execute in Lune.
    let rojo = root.join("srv.project.json");
    fs::write(
        &rojo,
        r#"{
  "name": "LifePlace",
  "tree": {
    "$className": "DataModel",
    "ServerScriptService": {
      "$className": "ServerScriptService",
      "Life": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module life" } },
      "Boot": { "$className": "Script", "$properties": { "Source": "-- pristine:bootstrap" } }
    }
  }
}"#,
    )
    .unwrap();
    let place = root.join("life.rbxlx");
    assert!(link_realms(root, None, &rojo, LinkOutput::Place(&place), None).is_ok());
    let xml = fs::read_to_string(&place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut mod_src = None;
    for node in doc.descendants().filter(|n| n.attribute("name") == Some("Source")) {
        let src = node.text().unwrap_or("");
        if let Some(body) = src.strip_prefix("--!strict\n") {
            assert!(
                !body.contains("\n--!strict\n"),
                "embedded runtime must not emit mid-file --!strict directives"
            );
            luau_analyze::check_roblox("life_linked", src);
            if src.contains("owner_id") {
                mod_src = Some(src.to_owned());
            }
        }
    }
    let mod_path = root.join("life_mod.luau");
    fs::write(&mod_path, mod_src.unwrap()).unwrap();
    let driver = root.join("life_driver.luau");
    fs::write(
        &driver,
        r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")

local objects = {}
local function makeSignal()
    local listeners = {}
    return {
        Connect = function(_, fn)
            table.insert(listeners, fn)
            return { Disconnect = function()
                local idx = table.find(listeners, fn)
                if idx then table.remove(listeners, idx) end
            end }
        end,
        Fire = function(_, ...)
            for _, fn in table.clone(listeners) do fn(...) end
        end,
    }
end

local charAdded = makeSignal()
local player: any = { ClassName = "Player", Name = "Alice", UserId = 777, CharacterAdded = charAdded }
local hero: any = { ClassName = "Model", Name = "Alice" }
local npc: any = { ClassName = "Model", Name = "Npc" }
local playersSvc: any = {
    ClassName = "Players",
    GetPlayerFromCharacter = function(_, m) return if m == hero then player else nil end,
}
objects[player], objects[hero], objects[npc], objects[playersSvc] = true, true, true, true

local env = {
    game = {
        GetService = function(_, name)
            if name == "Players" then return playersSvc end
            if name == "Workspace" then return { GetServerTimeNow = function() return 999.25 end } end
            error("unexpected service " .. name)
        end,
        BindToClose = function() end,
    },
    task = { defer = function(f, ...) f(...) end, spawn = function(f, ...) f(...) end, wait = function() return 0 end },
    warn = error,
    typeof = function(v) return if objects[v] then "Instance" else typeof(v) end,
}
local api = luau.load(fs.readFile(process.args[1]), { environment = env, injectGlobals = true })()
local wrap = api["$engineHandle"]
assert(api.owner_id(assert(wrap(hero))) == 777)
assert(api.owner_id(assert(wrap(npc))) == nil)
-- Verify characterAdded fires live with a Model handle and disconnects on scope dispose
local origConnect = charAdded.Connect
charAdded.Connect = function(self, fn)
    local conn = origConnect(self, fn)
    fn(hero)
    return conn
end
local counter = api.make_counter()
api.watch_respawns(assert(wrap(player)), counter)
assert(api.read_counter(counter) == 1, "expected CharacterAdded callback to run once")
charAdded:Fire(hero)
assert(api.read_counter(counter) == 1, "expected CharacterAdded callback disconnected after dispose")
"#,
    )
    .unwrap();
    let run = Command::new(lune_bin())
        .arg("run")
        .arg(&driver)
        .arg(&mod_path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "life_driver failed:\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    // Realm guards: server cannot call localUserId; client cannot call playerFromCharacter/characterAdded.
    let bad_cli = dir.path().join("bad_cli");
    fs::create_dir_all(bad_cli.join("src")).unwrap();
    fs::write(
        bad_cli.join("pristine.toml"),
        "[crate]\nname = \"bc\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n",
    )
    .unwrap();
    fs::write(
        bad_cli.join("src/lib.pr"),
        "pub fn bad(m: Model) -> Option<Player> uses reads { Engine.playerFromCharacter(m) }\n",
    )
    .unwrap();
    assert!(compile_input(&bad_cli).is_err());

    let bad_srv = dir.path().join("bad_srv");
    fs::create_dir_all(bad_srv.join("src")).unwrap();
    fs::write(
        bad_srv.join("pristine.toml"),
        "[crate]\nname = \"bs\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\"]\n",
    )
    .unwrap();
    fs::write(
        bad_srv.join("src/lib.pr"),
        "pub fn bad() -> Option<int> uses reads { Engine.localUserId() }\n",
    )
    .unwrap();
    assert!(compile_input(&bad_srv).is_err());
}
