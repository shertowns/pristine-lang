#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{project::compile_input, EmitTarget};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/client_adapter/consumer.pr");
const CATALOG: &str = include_str!("../../../std/client/src/lib.pr");

fn project(realm: &str, consumer: &str, catalog: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir_all(root.join("client/src")).unwrap();
    fs::write(
        root.join("client/pristine.toml"),
        include_str!("../../../std/client/pristine.toml"),
    )
    .unwrap();
    fs::write(root.join("client/src/lib.pr"), catalog).unwrap();
    fs::write(root.join("src/lib.pr"), consumer).unwrap();
    fs::write(root.join("pristine.toml"), format!("[crate]\nname='consumer'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes']\n[dependencies]\nclient={{path='client'}}\n")).unwrap();
    dir
}

#[test]
fn rejects_unreviewed_operations_and_incompatible_consumers() {
    for (realm, source, catalog, expected) in [
        ("server", SOURCE.into(), CATALOG.into(), "realm"),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace("workspaceRoot()", "readService()"),
            "E0240",
        ),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace(
                "workspaceRoot() -> ClientNode uses reads",
                "workspaceRoot() -> ClientNode uses writes",
            ),
            "E0240",
        ),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace(
                "camera: Camera, subject: CameraSubject",
                "subject: Camera, subject: CameraSubject",
            ),
            "E0240",
        ),
        (
            "client",
            SOURCE.into(),
            CATALOG.replace("opaque record BasePartHandle", "record BasePartHandle"),
            "E0240",
        ),
        (
            "client",
            SOURCE.replace("partSubject(part)", "partSubject(workspaceRoot())"),
            CATALOG.into(),
            "E0201",
        ),
        (
            "client",
            SOURCE.replace(
                "lookup(name: string) -> Option<BasePart> uses reads",
                "lookup(name: string) -> Option<BasePart>",
            ),
            CATALOG.into(),
            "reads",
        ),
    ] {
        let dir = project(realm, &source, &catalog);
        let result = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["check", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && err.contains(expected),
            "expected {expected}: {err}"
        );
    }
}

fn strict(name: &str, source: &str) {
    luau_analyze::check(name, &source.replacen("--!strict\n", "--!strict\nlocal game, task, require, warn: any = nil :: any, nil :: any, nil :: any, nil :: any\n", 1));
}

#[test]
fn exercises_standalone_and_linked_client_bindings() {
    let dir = project("client", SOURCE, CATALOG);
    let root = dir.path();
    let module = compile_input(root).unwrap_or_else(|e| match e {
        pristine::project::InputError::Source(d) => panic!("{}", d.message),
        pristine::project::InputError::Load(s) => panic!("{s}"),
        _ => panic!("verification failed"),
    });
    let standalone = module.emit(EmitTarget::Module, None).unwrap();
    strict("standalone", &standalone);
    fs::write(root.join("standalone.luau"), standalone).unwrap();
    fs::write(root.join("client.project.json"), r#"{"name":"Client","tree":{"$className":"DataModel","ReplicatedFirst":{
        "Consumer":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module consumer"}},
        "Client":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module client"}},
        "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "build",
            ".",
            "--rojo",
            "client.project.json",
            "-o",
            "client.rbxlx",
        ])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let xml = fs::read_to_string(root.join("client.rbxlx")).unwrap();
    for script in roxmltree::Document::parse(&xml)
        .unwrap()
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        luau_analyze::check_roblox("linked", script.text().unwrap());
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let run = Command::new(repo.join("../../tools/.bin/lune"))
        .arg("run")
        .arg(repo.join("tests/fixtures/client_adapter/driver.luau"))
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn dump_driven_properties_enforce_readonly_types_effects_and_isolation() {
    for (body, expected) in [
        (
            "use client::ClientNode; pub fn bad(n: ClientNode) uses writes { n.setClassName(\"X\") }",
            "read-only",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) uses writes { h.setFloorMaterial(Enum.Material.Neon) }",
            "read-only",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) uses writes { h.setMoveDirection(Engine.vector(0.0, 0.0, 0.0)) }",
            "read-only",
        ),
        (
            "use client::Camera; pub fn bad(c: Camera) uses writes { c.setViewportSize(Engine.vector2(1.0, 1.0)) }",
            "read-only",
        ),
        (
            "use client::TextLabel; pub fn bad(l: TextLabel) uses writes { l.setTextBounds(Engine.vector2(1.0, 1.0)) }",
            "read-only",
        ),
        (
            "use client::ClientNode; pub fn bad(n: ClientNode) -> bool uses reads { n.Sandboxed }",
            "unknown Roblox property",
        ),
        (
            "use client::GuiObject; pub fn bad(g: GuiObject) -> string uses reads { g.Text }",
            "unknown Roblox property",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) -> number uses reads { h.NotARealProp }",
            "unknown Roblox property",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) uses writes { h.setHealth(\"100\") }",
            "E0201",
        ),
        (
            "use client::BasePart; pub fn bad(p: BasePart) uses writes { p.setMaterial(Enum.TextXAlignment.Left) }",
            "E0201",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) -> number { h.Health }",
            "reads",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) uses reads { h.setHealth(50.0) }",
            "writes",
        ),
        (
            "use client::Humanoid; pub fn bad(h: Humanoid) uses writes { var m = h\n m.Health = 50.0 }",
            "setHealth",
        ),
        (
            "opaque record HumanoidHandle {} pub fn bad(h: HumanoidHandle) -> number uses reads { h.Health }",
            "unknown field",
        ),
    ] {
        let dir = project("client", body, CATALOG);
        let result = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["check", "."])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && err.contains(expected),
            "{body}\nexpected {expected}, got: {err}"
        );
    }
}

#[test]
fn exercises_real_roblox_instances_for_dump_driven_properties() {
    let consumer = r#"
use client::BasePart;
use client::Camera;
use client::Humanoid;
use client::TextLabel;

pub fn roundtrip_part(p: BasePart) -> bool uses reads, writes {
    let cf = Engine.pose(Engine.vector(1.0, 2.0, 3.0), 0.0, 0.0, 0.0)
    p.setAnchored(true)
    p.setTransparency(0.5)
    p.setRootPriority(3)
    p.setColor(Engine.rgb(32, 128, 224))
    p.setMaterial(Enum.Material.Metal)
    p.setSize(Engine.vector(4.0, 2.0, 6.0))
    p.setCFrame(cf)
    p.Anchored
        && p.Transparency == 0.5
        && p.RootPriority == 3
        && p.Color == Engine.rgb(32, 128, 224)
        && p.Material == Enum.Material.Metal
        && p.Size == Engine.vector(4.0, 2.0, 6.0)
        && p.CFrame == cf
        && p.ClassName == "Part"
}

pub fn roundtrip_humanoid(h: Humanoid) -> bool uses reads, writes {
    h.setMaxHealth(200.0)
    h.setHealth(125.0)
    h.setWalkSpeed(22.0)
    h.setSit(true)
    h.MaxHealth == 200.0 && h.Health == 125.0 && h.WalkSpeed == 22.0 && h.Sit
}

pub fn roundtrip_camera(c: Camera) -> bool uses reads, writes {
    c.setFieldOfView(88.0)
    c.FieldOfView == 88.0 && c.ClassName == "Camera"
}

pub fn roundtrip_label(l: TextLabel) -> bool uses reads, writes {
    let f = Engine.font("rbxasset://fonts/families/GothamSSm.json", Enum.FontWeight.Bold, Enum.FontStyle.Italic)
    l.setText("Score: 99")
    l.setTextSize(18.0)
    l.setTextColor3(Engine.rgb(240, 240, 255))
    l.setTextXAlignment(Enum.TextXAlignment.Right)
    l.setTextWrapped(true)
    l.setFontFace(f)
    l.setSize(Engine.udim2(0.0, 180, 0.0, 32))
    l.setAnchorPoint(Engine.vector2(0.5, 0.5))
    l.setZIndex(4)
    l.Text == "Score: 99"
        && l.TextSize == 18.0
        && l.TextColor3 == Engine.rgb(240, 240, 255)
        && l.TextXAlignment == Enum.TextXAlignment.Right
        && l.TextWrapped
        && l.FontFace == f
        && l.Size == Engine.udim2(0.0, 180, 0.0, 32)
        && l.AnchorPoint == Engine.vector2(0.5, 0.5)
        && l.ZIndex == 4
}
"#;
    let dir = project("client", consumer, CATALOG);
    let root = dir.path();
    let module = compile_input(root).unwrap_or_else(|e| match e {
        pristine::project::InputError::Source(d) => panic!("{}", d.message),
        pristine::project::InputError::Load(s) => panic!("{s}"),
        _ => panic!("verification failed"),
    });
    let standalone = module.emit(EmitTarget::Module, None).unwrap();
    strict("real_roblox_props", &standalone);
    fs::write(root.join("standalone.luau"), standalone).unwrap();
    fs::write(
        root.join("driver.luau"),
        r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local rbx = require("@lune/roblox")
local task = require("@lune/task")

local world = rbx.Instance.new("Workspace")
local part = rbx.Instance.new("Part")
part.Parent = world
local model = rbx.Instance.new("Model")
model.Parent = world
local humanoid = rbx.Instance.new("Humanoid")
humanoid.Parent = model
local camera = rbx.Instance.new("Camera")
camera.Parent = world
local player = rbx.Instance.new("Player")
local playerGui = rbx.Instance.new("PlayerGui")
playerGui.Parent = player
local screen = rbx.Instance.new("ScreenGui")
screen.Parent = playerGui
local label = rbx.Instance.new("TextLabel")
label.Parent = screen

local services = {
    Workspace = world,
    RunService = {IsClient = function() return true end},
    Players = {LocalPlayer = player},
}
local env = {
    game = {GetService = function(_, name)
        return assert(services[name], name)
    end},
    task = task, warn = error,
    Enum = rbx.Enum, Color3 = rbx.Color3, Vector2 = rbx.Vector2, Vector3 = rbx.Vector3,
    CFrame = rbx.CFrame, UDim = rbx.UDim, UDim2 = rbx.UDim2, Font = rbx.Font,
}
world.CurrentCamera = camera
local api = luau.load(luau.compile(fs.readFile("standalone.luau"), {optimizationLevel = 2}), {
    environment = env, injectGlobals = true, debugName = "real_props",
})()
local wrap = api["$clientHandle"]
assert(api.roundtrip_part(assert(wrap("BasePart", part))))
assert(api.roundtrip_humanoid(assert(wrap("Humanoid", humanoid))))
assert(api.roundtrip_camera(assert(wrap("Camera", camera))))
assert(api.roundtrip_label(assert(wrap("TextLabel", label))))
assert(part.Anchored == true and part.Material == rbx.Enum.Material.Metal)
assert(humanoid.Health == 125 and humanoid.WalkSpeed == 22)
assert(camera.FieldOfView == 88)
assert(label.Text == "Score: 99" and label.TextXAlignment == rbx.Enum.TextXAlignment.Right)
-- Detaching an instance blocks subsequent property reads and writes.
part.Parent = nil
assert(not pcall(api.roundtrip_part, wrap("BasePart", part)))
"#,
    )
    .unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let run = Command::new(repo.join("../../tools/.bin/lune"))
        .args(["run", "driver.luau"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
