#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::placement::{link_realms, LinkOutput};
use pristine::project::compile_input;
use pristine::{compile, EmitTarget, ModelInstance, Value};
use std::fs;
use std::path::Path;

#[test]
fn create_destroy_attributes_tags_and_tweens_work_in_reference_and_strict_luau() {
    let source = r#"
pub fn run_world(root: Folder) -> bool uses reads, writes {
    let created = Engine.create("Part", root)
    let part = match created {
        Some(h) => h,
        None => Engine.asInstance(root),
    }
    if Engine.className(part) != "Part" {
        false
    } else {
        Engine.setAttrString(part, "role", "hazard")
        Engine.setAttrNumber(part, "damage", 25.5)
        Engine.setAttrBool(part, "active", true)
        let ok_str = match Engine.getAttrString(part, "role") { Some(s) => s == "hazard", None => false }
        let ok_num = match Engine.getAttrNumber(part, "damage") { Some(n) => n == 25.5, None => false }
        let ok_bool = match Engine.getAttrBool(part, "active") { Some(b) => b, None => false }
        Engine.clearAttr(part, "active")
        let cleared = match Engine.getAttrBool(part, "active") { Some(_) => false, None => true }

        Engine.addTag(part, "Hazard")
        let tagged = Engine.hasTag(part, "Hazard") && Engine.getTagged("Hazard").len() == 1
        Engine.removeTag(part, "Hazard")
        let untagged = !Engine.hasTag(part, "Hazard") && Engine.getTagged("Hazard").len() == 0

        Engine.tweenNumber(part, "Transparency", 0.5, 0.25, Enum.EasingStyle.Quad, Enum.EasingDirection.Out)
        Engine.tweenColor(part, "Color", Engine.rgb(255, 0, 0), 0.25, Enum.EasingStyle.Linear, Enum.EasingDirection.InOut)
        Engine.tweenVector3(part, "Position", Engine.vector(1.0, 2.0, 3.0), 0.5, Enum.EasingStyle.Sine, Enum.EasingDirection.In)
        Engine.tweenCFrame(part, "CFrame", Engine.pose(Engine.vector(0.0, 5.0, 0.0), 0.0, 0.0, 0.0), 0.5, Enum.EasingStyle.Linear, Enum.EasingDirection.Out)
        Engine.destroy(part)

        let bad = Engine.create("Script", root)
        let rejected = match bad { Some(_) => false, None => true }
        ok_str && ok_num && ok_bool && cleared && tagged && untagged && rejected
    }
}
"#;
    let module = compile(source).expect("compile world ops");
    let root = ModelInstance::new("Folder", "Arena", vec![], false, true);
    module.set_model_scene(root.clone());
    let out = module
        .run("run_world", &[Value::Engine(root)])
        .expect("run reference world ops");
    assert_eq!(out, Value::Bool(true));

    let luau = module.emit(EmitTarget::Module, None).expect("emit world ops");
    luau_analyze::check("engine-services-world", &luau);
}

#[test]
fn tween_rejects_readonly_or_wrong_type_properties() {
    let readonly = r#"
pub fn bad(f: Folder) uses writes {
    Engine.tweenNumber(f, "ClassName", 1.0, 0.2, Enum.EasingStyle.Linear, Enum.EasingDirection.In)
}
"#;
    assert_eq!(compile(readonly).err().unwrap().code, "E0231");

    let wrong_ty = r#"
pub fn bad(f: Folder) uses writes {
    Engine.tweenNumber(f, "Name", 1.0, 0.2, Enum.EasingStyle.Linear, Enum.EasingDirection.In)
}
"#;
    assert_eq!(compile(wrong_ty).err().unwrap().code, "E0201");
}

#[test]
fn server_services_and_expanded_client_handles_link_cleanly_without_getfenv() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let server = root.join("server");
    let client = root.join("client");
    let std_client = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../std/client")
        .canonicalize()
        .unwrap();

    fs::create_dir_all(server.join("src")).unwrap();
    fs::create_dir_all(client.join("src")).unwrap();

    fs::write(
        server.join("pristine.toml"),
        r#"[crate]
name = "srv"
version = "0.1.0"
realm = "server"
capabilities = ["reads", "writes", "yields", "http", "messaging", "datastore", "marketplace"]
"#,
    )
    .unwrap();

    fs::write(
        server.join("src/lib.pr"),
        r#"
fn on_hit(other: Instance) uses reads, writes in no_yield {
    let _ = Engine.name(other)
}

fn on_prompt(player: Player) uses reads, writes in no_yield {
    let _ = Engine.userId(player)
}

fn on_msg(body: string) uses reads, writes in no_yield {
    let _ = byte_len(body)
}

pub fn init(app: AppScope) uses reads, writes, yields, io(http), io(messaging), io(datastore), io(marketplace) {
    let _ = Engine.httpGet("https://example.com")
    let _ = Engine.httpPost("https://example.com/api", "{}", "application/json")
    let _ = Engine.messagingPublish("events", "ping")
    let _ = Engine.messagingSubscribe(app, "events", on_msg)
    let _ = Engine.datastoreGet("Profiles", "k1")
    let _ = Engine.datastoreSet("Profiles", "k1", "v1")
    let _ = Engine.datastoreRemove("Profiles", "k1")
    let _ = Engine.userOwnsGamePass(12345, 999)
    let players = Engine.getPlayers()
    for p in players {
        Engine.promptProductPurchase(p, 100)
        Engine.promptGamePassPurchase(p, 200)
    }
    for inst in Engine.getTagged("Button") {
        Engine.onTouched(app, inst, on_hit)
        Engine.onPromptTriggered(app, inst, on_prompt)
    }
}
"#,
    )
    .unwrap();

    fs::write(
        client.join("pristine.toml"),
        format!(
            r#"[crate]
name = "cli"
version = "0.1.0"
realm = "client"
capabilities = ["reads", "writes"]

[dependencies]
client = {{ path = {:?} }}
"#,
            std_client
        ),
    )
    .unwrap();

    fs::write(
        client.join("src/lib.pr"),
        r#"
use client::TextBox;
use client::ImageLabel;
use client::Highlight;
use client::ProximityPrompt;
use client::Sound;
use client::onTextChanged;
use client::onFocusLost;

fn handle_text(txt: string) uses reads, writes in no_yield {
    let _ = byte_len(txt)
}

fn handle_submit(enter: bool) uses reads, writes in no_yield {
    let _ = bool_text(enter)
}

pub fn wire_client(
    box: TextBox,
    img: ImageLabel,
    hl: Highlight,
    prompt: ProximityPrompt,
    snd: Sound
) -> (string, bool) uses reads, writes {
    let _ = box.PlaceholderText
    box.setClearTextOnFocus(false)
    img.setImageTransparency(0.25)
    img.setScaleType(Enum.ScaleType.Fit)
    hl.setFillTransparency(0.5)
    prompt.setActionText("Open")
    snd.setVolume(0.8)
    let s = Scope.new()
    let c1 = onTextChanged(box, handle_text)
    s.own(c1)
    let c2 = onFocusLost(box, handle_submit)
    s.own(c2)
    dispose(s)
    (prompt.ActionText, snd.Looped)
}
"#,
    )
    .unwrap();

    let rojo = root.join("default.project.json");
    fs::write(
        &rojo,
        r#"{
  "name": "ServicesPlace",
  "tree": {
    "$className": "DataModel",
    "ServerScriptService": {
      "$className": "ServerScriptService",
      "Srv": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module server/srv" } },
      "Boot": { "$className": "Script", "$properties": { "Source": "-- pristine:bootstrap server" } }
    },
    "ReplicatedFirst": {
      "$className": "ReplicatedFirst",
      "ClientLib": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module client/client" } },
      "Cli": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module client/cli" } },
      "Boot": { "$className": "LocalScript", "$properties": { "Source": "-- pristine:bootstrap client" } }
    }
  }
}"#,
    )
    .unwrap();

    let place = root.join("place.rbxlx");
    if let Err(err) = link_realms(&server, Some(&client), &rojo, LinkOutput::Place(&place), None) {
        panic!("link server and client services failed: {:?}", match err {
            pristine::project::InputError::Source(d) => format!("{}: {}", d.code, d.message),
            pristine::project::InputError::Verification(r) => format!("{}: {}", r.diagnostic.code, r.diagnostic.message),
            pristine::project::InputError::Load(m) => m,
        });
    }
    let xml = fs::read_to_string(&place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut checked = 0;
    for node in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        let src = node.text().unwrap_or("");
        if src.starts_with("--!strict\n") {
            checked += 1;
            luau_analyze::check_roblox(&format!("linked_{checked}"), src);
        }
    }
    assert!(checked >= 3, "expected linked strict scripts, found {checked}");

    // Verify client crate cannot call server-only services.
    let bad_client = root.join("bad_client");
    fs::create_dir_all(bad_client.join("src")).unwrap();
    fs::write(
        bad_client.join("pristine.toml"),
        "[crate]\nname = \"bad\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"http\", \"yields\"]\n",
    )
    .unwrap();
    fs::write(
        bad_client.join("src/lib.pr"),
        "pub fn f() -> Result<string, string> uses io(http), yields { Engine.httpGet(\"https://example.com\") }\n",
    )
    .unwrap();
    assert!(compile_input(&bad_client).is_err());
}

#[test]
fn typed_server_handles_narrow_find_child_and_emulate_dump_properties() {
    let source = r#"
pub fn setup_arena(root: Folder, character: Model) -> bool uses reads, writes {
    let part_ok = match Engine.create("Part", root) {
        Some(inst) => match Engine.asPart(inst) {
            Some(part) => {
                part.setName("LaunchPad")
                part.setAnchored(true)
                part.setCanCollide(false)
                part.setTransparency(0.25)
                part.setMaterial(Enum.Material.Neon)
                part.setColor(Engine.rgb(0, 200, 255))
                part.setSize(Engine.vector(6.0, 1.0, 6.0))
                Engine.tweenNumber(part, "Transparency", 0.75, 0.5, Enum.EasingStyle.Sine, Enum.EasingDirection.Out)
                let base_ok = match Engine.asBasePart(Engine.asInstance(part)) {
                    Some(bp) => bp.Anchored && !bp.CanCollide && bp.Transparency == 0.25 && bp.Material == Enum.Material.Neon,
                    None => false,
                }
                base_ok && part.Name == "LaunchPad"
            },
            None => false,
        },
        None => false,
    }
    let prompt_ok = match Engine.create("ProximityPrompt", root) {
        Some(inst) => match Engine.asProximityPrompt(inst) {
            Some(prompt) => {
                prompt.setActionText("Interact")
                prompt.setHoldDuration(1.5)
                prompt.ActionText == "Interact" && prompt.HoldDuration == 1.5
            },
            None => false,
        },
        None => false,
    }
    let sound_ok = match Engine.create("Sound", root) {
        Some(inst) => match Engine.asSound(inst) {
            Some(snd) => {
                snd.setVolume(0.75)
                snd.setLooped(true)
                snd.Volume == 0.75 && snd.Looped
            },
            None => false,
        },
        None => false,
    }
    let hum_ok = match Engine.findChild(character, "Humanoid") {
        Some(child) => match Engine.asHumanoid(child) {
            Some(h) => {
                h.setWalkSpeed(24.0)
                h.setHealth(80.0)
                h.WalkSpeed == 24.0 && h.Health == 80.0
            },
            None => false,
        },
        None => false,
    }
    part_ok && prompt_ok && sound_ok && hum_ok
}
"#;
    let module = compile(source).expect("compile typed server handles");
    let root = ModelInstance::new("Folder", "Arena", vec![], false, true);
    let hum = ModelInstance::new("Humanoid", "Humanoid", vec![], false, true);
    let character = ModelInstance::new("Model", "Hero", vec![hum], false, true);
    module.set_model_scene(root.clone());
    let out = module
        .run("setup_arena", &[Value::Engine(root), Value::Engine(character)])
        .expect("run typed server handles");
    assert_eq!(out, Value::Bool(true));

    let luau = module.emit(EmitTarget::Module, None).expect("emit typed server handles");
    luau_analyze::check("typed-server-handles", &luau);

    // Unknown property on a typed handle fails compile-time check both directly and in tween*.
    let bad_prop = r#"
pub fn bad(p: Part) uses writes {
    p.setDoesNotExist(1.0)
}
"#;
    assert_eq!(compile(bad_prop).err().unwrap().code, "E0204");

    let bad_tween = r#"
pub fn bad(p: Part) uses writes {
    Engine.tweenNumber(p, "DoesNotExist", 1.0, 0.2, Enum.EasingStyle.Linear, Enum.EasingDirection.In)
}
"#;
    assert_eq!(compile(bad_tween).err().unwrap().code, "E0204");
}
