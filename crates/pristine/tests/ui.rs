#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn cli(root: &Path, action: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([action, "."])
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

#[test]
fn client_factory_links_by_alias_across_portable_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let library = root.join("vendor/widgets");
    fs::create_dir_all(library.join("src")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("pristine.toml"), "[crate]\nname='app'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]\n[dependencies]\nscore_widgets={path='vendor/widgets'}\n").unwrap();
    fs::write(root.join("src/lib.pr"), "use score_widgets::builder; pub fn label()->UiView { builder().text(\"score\") }").unwrap();

    fs::copy(repo().join("std/ui/pristine.toml"), library.join("pristine.toml")).unwrap();
    let factory = fs::read_to_string(repo().join("std/ui/src/lib.pr")).unwrap();
    fs::write(library.join("src/lib.pr"), format!("// Portable UI factory\n\n{factory}")).unwrap();
    success(cli(root, "check", &[]));
    luau_analyze::check("relocated_ui", &success(cli(root, "emit", &[])));

    fs::write(library.join("pristine.toml"), "[crate]\nname='ui_helpers'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]\n").unwrap();
    fs::write(library.join("src/lib.pr"), factory).unwrap();
    success(cli(root, "check", &[]));
}

#[test]
fn inferred_builder_marks_the_module_as_client_ui() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/lib.pr"), "pub fn make() { let b = UiCore }").unwrap();
    for realm in ["client", "server", "shared"] {
        fs::write(root.join("pristine.toml"), format!("[crate]\nname='ordinary'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[]\n")).unwrap();
        let out = cli(root, "check", &[]);
        if realm == "client" {
            success(out);
            luau_analyze::check("inferred_ui", &success(cli(root, "emit", &[])));
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success() && err.contains("E0231"), "{realm}: {err}");
        }
    }
}

#[test]
fn keyed_client_builds_checks_and_reconciles() {
    let dir = tempfile::tempdir().unwrap();
    let example = repo().join("examples/keyed-ui");
    let place = dir.path().join("scores.rbxlx");
    success(cli(
        &example,
        "build",
        &[
            "--rojo",
            "scores.project.json",
            "-o",
            place.to_str().unwrap(),
        ],
    ));
    let xml = fs::read_to_string(place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut scripts = 0;
    for node in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        luau_analyze::check_roblox(&format!("ui_place_{scripts}"), node.text().unwrap());
        scripts += 1;
    }
    assert_eq!(scripts, 3);

    fs::write(
        dir.path().join("startup.luau"),
        include_str!("fixtures/ui/startup.luau"),
    )
    .unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(dir.path())
            .args(["run", "startup.luau"])
            .output()
            .unwrap(),
    );

    let module = success(cli(&example, "emit", &[]));
    luau_analyze::check("ui_module", &module);
    fs::write(dir.path().join("compiled.luau"), module).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("test.luau"),
        include_str!("fixtures/ui/reconcile.luau"),
    )
    .unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(dir.path())
            .args(["run", "test.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn native_hud_builds_checks_and_reconciles_statefully() {
    let dir = tempfile::tempdir().unwrap();
    let example = repo().join("examples/native-ui");
    let place = dir.path().join("hud.rbxlx");
    success(cli(
        &example,
        "build",
        &[
            "--rojo",
            "hud.project.json",
            "-o",
            place.to_str().unwrap(),
        ],
    ));
    let xml = fs::read_to_string(place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut scripts = 0;
    for node in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        luau_analyze::check_roblox(&format!("native_hud_place_{scripts}"), node.text().unwrap());
        scripts += 1;
    }
    assert_eq!(scripts, 3);

    fs::write(
        dir.path().join("native_roblox.luau"),
        include_str!("fixtures/ui/native_roblox.luau"),
    )
    .unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(dir.path())
            .args(["run", "native_roblox.luau"])
            .output()
            .unwrap(),
    );

    let module = success(cli(&example, "emit", &[]));
    luau_analyze::check("native_hud_module", &module);
    fs::write(dir.path().join("compiled.luau"), module).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("native_reconcile.luau"),
        include_str!("fixtures/ui/native_reconcile.luau"),
    )
    .unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(dir.path())
            .args(["run", "native_reconcile.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn ui_dynamic_surface_config_property_removal_and_transact() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        format!(
            "[crate]\nname='dynamic_ui'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes']\n[dependencies]\nui={{path='{}'}}\n",
            repo().join("std/ui").display()
        ),
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
use ui::anchor;
use ui::builder;
use ui::button;
use ui::font;
use ui::px;
use ui::radius;
use ui::rgb;
use ui::rim;
use ui::udim2;

record State { styled: bool, count: int }

fn bump(s: inout State, delta: int) -> Result<int, string> {
    if delta < 0 {
        Err("negative")
    } else {
        s.count = s.count + delta
        Ok(s.count)
    }
}

fn render(state: atom<State>, s: State) -> UiView in no_yield authority(reads, writes) {
    let base = button(if s.styled { "Styled" } else { "Plain" }).name("Action")
    if s.styled {
        rim(
            base
                .size(px(120, 40))
                .position(udim2(0.5, 0, 0.5, 0))
                .anchor(anchor(0.5, 0.5))
                .z_index(7)
                .clips(true)
                .padding_edges(2, 4, 6, 8)
                .background(rgb(10, 20, 30), 0.2)
                .corner(radius(6))
                .text_color(rgb(255, 255, 255))
                .text_size(18)
                .font(font("rbxasset://fonts/families/GothamSSm.json", Enum.FontWeight.Bold, Enum.FontStyle.Normal))
                .text_align(Enum.TextXAlignment.Left)
                .text_wrapped(true)
                .text_transparency(0.1)
                .on_click(|| { state.set(State { styled: false, count: 99 }) })
                .on_hover(|_over| { () }),
            "Border",
            rgb(255, 255, 255),
            2.0,
            0.0
        )
    } else {
        base
    }
}

pub fn make_surface() -> UiSurface uses writes {
    builder().surface_named("Dynamic").display_order(5).reset_on_spawn(true)
}
pub fn retarget(s: UiSurface) -> UiSurface uses writes {
    s.display_order(42).reset_on_spawn(false)
}
pub fn make_state() -> atom<State> uses writes { atom(State { styled: true, count: 0 }) }
pub fn mount(s: UiSurface, a: atom<State>) -> Connection uses reads, writes {
    s.mount_state(a, |v| render(a, v))
}
pub fn apply(a: atom<State>, delta: int) -> bool uses reads, writes {
    match a.transact(bump, delta) { Ok(_) => true, Err(_) => false }
}
pub fn count(a: atom<State>) -> int uses reads { a.get().count }
"#,
    )
    .unwrap();
    let module = success(cli(root, "emit", &[]));
    luau_analyze::check("dynamic_ui_module", &module);
    fs::write(root.join("compiled.luau"), module).unwrap();
    fs::write(root.join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        root.join("driver.luau"),
        r#"
local api = require("./compiled")
local tasks = require("./tasks")
local runtime = tasks.host(function() error("unexpected wait") end)
api["$setTaskHost"](runtime)
local host = api["$uiHost"]
local stats = host.stats
local function byName(name)
    for _, node in host.live do if node.name == name then return node end end
    error("missing " .. name)
end

local s = api.make_surface()
local a = api.make_state()
runtime.withPayload(api.mount(s, a), function(owner)
    local screen = byName("Dynamic")
    assert(screen.displayOrder == 5 and screen.resetOnSpawn == true)
    api.retarget(s)
    assert(screen.displayOrder == 42 and screen.resetOnSpawn == false)

    local btn = byName("Action")
    assert(btn.text == "Styled" and btn.stroke and btn.corner and btn.click and btn.hover)
    assert(stats.connected == 2 and stats.disconnected == 0)

    -- Failing transact leaves state and UI untouched.
    assert(not api.apply(a, -1))
    assert(api.count(a) == 0 and btn.text == "Styled")
    assert(api.apply(a, 5))
    assert(api.count(a) == 5)

    -- Clicking switches to Plain, removing stroke/corner/handlers in place on the same node.
    btn.click()
    assert(api.count(a) == 99)
    assert(byName("Action") == btn)
    assert(btn.text == "Plain" and not btn.stroke and not btn.corner)
    assert(not btn.click and not btn.hover)
    assert(stats.connected == 2 and stats.disconnected == 2)
    owner.take()()
end)
assert(not next(host.live) and stats.created == stats.destroyed and stats.connected == stats.disconnected)
"#,
    )
    .unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(root)
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );

    // Also exercise Roblox property reset and UIPadding/UICorner/UIStroke destruction on real @lune/roblox instances.
    fs::write(
        root.join("dynamic.project.json"),
        r#"{
  "name": "DynamicUI",
  "tree": {
    "$className": "DataModel",
    "ReplicatedFirst": {
      "DynamicUI": {"$className": "ModuleScript", "$properties": {"Source": "-- pristine:module dynamic_ui"}},
      "UI": {"$className": "ModuleScript", "$properties": {"Source": "-- pristine:module ui"}},
      "Boot": {"$className": "LocalScript", "$properties": {"Source": "-- pristine:bootstrap"}}
    }
  }
}"#,
    )
    .unwrap();
    let place = root.join("dynamic.rbxlx");
    success(cli(
        root,
        "build",
        &[
            "--rojo",
            "dynamic.project.json",
            "-o",
            place.to_str().unwrap(),
        ],
    ));
    fs::write(
        root.join("roblox_reset.luau"),
        r#"
local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local place = rbx.deserializePlace(fs.readFile("dynamic.rbxlx"))
local gui = rbx.Instance.new("Folder")
local wrappers, realByWrap, cache = {}, {}, {}
local function makeSig()
    local s = {h = {}}
    function s:Connect(fn)
        local t = {}
        self.h[t] = fn
        return {Disconnect = function() assert(s.h[t]); s.h[t] = nil end}
    end
    function s:fire(...)
        for _, fn in self.h do fn(...) end
    end
    return s
end
local function newProxy(class)
    local real = rbx.Instance.new(class)
    local sigs = {}
    for _, n in {"Activated", "MouseEnter", "MouseLeave", "MouseButton1Down", "MouseButton1Up", "InputBegan", "InputEnded"} do
        sigs[n] = makeSig()
    end
    local st = {real = real, class = class, destroyed = false, sigs = sigs}
    local proxy = {}
    realByWrap[proxy] = st
    table.insert(wrappers, proxy)
    setmetatable(proxy, {
        __index = function(_, k)
            if sigs[k] then return sigs[k] end
            if k == "ClassName" then return class end
            if k == "IsA" then return function(_, name) return real:IsA(name) end end
            if k == "Destroy" then return function() st.destroyed = true; real:Destroy() end end
            return real[k]
        end,
        __newindex = function(_, k, v)
            if k == "Parent" and realByWrap[v] then real.Parent = realByWrap[v].real return end
            real[k] = v
        end,
    })
    return proxy
end
local function wrapPlace(inst)
    return {inst = inst, WaitForChild = function(_, n) return wrapPlace(assert(inst:FindFirstChild(n))) end}
end
local env = {
    game = {GetService = function(_, s)
        if s == "Players" then return {LocalPlayer = {FindFirstChildOfClass = function() return gui end}} end
        return wrapPlace(place:GetService(s))
    end},
    Instance = {new = newProxy}, Color3 = rbx.Color3, Vector2 = rbx.Vector2,
    UDim = rbx.UDim, UDim2 = rbx.UDim2, Font = rbx.Font, Enum = rbx.Enum,
    task = {defer = function(f) f() end, delay = function() return {} end, cancel = function() end},
    warn = function(...) error(table.concat({...}, " ")) end,
}
local function load(inst)
    return luau.load(luau.compile(inst.Source), {environment = env, injectGlobals = true})()
end
env.require = function(t)
    if not cache[t.inst] then cache[t.inst] = load(t.inst) end
    return cache[t.inst]
end
local api = load(place.ReplicatedFirst.DynamicUI)
local s = api.make_surface()
local a = api.make_state()
local conn = api.mount(s, a)
api.retarget(s)
local function find(cls, name)
    for _, w in wrappers do
        local st = realByWrap[w]
        if not st.destroyed and st.class == cls and (not name or st.real.Name == name) then return st end
    end
end
local screen = assert(find("ScreenGui", "Dynamic"))
assert(screen.real.DisplayOrder == 42 and screen.real.ResetOnSpawn == false)
local btn = assert(find("TextButton", "Action"))
local pad = assert(find("UIPadding"))
local corner = assert(find("UICorner"))
local stroke = assert(find("UIStroke", "Border"))
assert(btn.real.Text == "Styled" and btn.real.ZIndex == 7 and btn.real.ClipsDescendants == true)
-- Click transitions to Plain, resetting all optional properties and destroying decorators.
btn.sigs.Activated:fire()
assert(btn.real.Text == "Plain" and btn.real.ZIndex == 1 and btn.real.ClipsDescendants == false)
assert(btn.real.BackgroundTransparency == 1 and btn.real.TextSize == 14 and btn.real.TextWrapped == false)
assert(pad.destroyed and corner.destroyed and stroke.destroyed)
assert(conn ~= nil)
"#,
    )
    .unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(root)
            .args(["run", "roblox_reset.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn ui_rejects_bad_callbacks_raw_gui_realm_effect_and_affine_misuse() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    let package = |realm, deps: bool| {
        let dep = if deps {
            format!(
                "[dependencies]\nui={{path='{}'}}\n",
                repo().join("std/ui").display()
            )
        } else {
            String::new()
        };
        fs::write(root.join("pristine.toml"), format!("[crate]\nname='app'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n{dep}")).unwrap();
    };
    package("client", true);
    for (body, reason) in [
        ("fn k(x:int)->bool in no_yield {true} fn v(x:int)->UiView in no_yield {builder().row()} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, v)}", "key must"),
        ("fn k(x:string)->int in no_yield {1} fn v(x:int)->UiView in no_yield {builder().row()} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, v)}", "array element"),
        ("fn k(x:int)->int in no_yield {x} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, k)}", "expected"),
        ("fn k(x:int)->int uses reads in no_yield {x} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, k)}", "invocation effect"),
        ("fn bad()->UiView { builder().button(\"x\").on_click(|extra| { () }) }", "parameter count"),
        ("fn bad()->UiView { builder().button(\"x\").on_hover(|| { () }) }", "event parameter"),
        ("fn bad()->UiView { builder().button(\"x\").on_press(|| { () }) }", "event parameter"),
        ("fn bad()->UiView { builder().button(\"x\").on_click(|| { sleep(0.1) }) }", "yield"),
        ("fn bad()->UiView { var n = 0\n builder().button(\"x\").on_click(|| { n = 1 }) }", "mutable place"),
        ("fn bad(s:UiSurface)->Connection uses reads, writes { s.mount_state(123, |x| builder().text(\"a\")) }", "atom"),
        ("fn bad(s:UiSurface, a:atom<int>) uses reads, writes { let c = s.mount_state(a, |x| builder().text(\"a\")) }", "consume"),
        ("fn bad(s:UiSurface, a:atom<int>)->Connection uses reads, writes { s.mount_state(a, |x| { a.set(x); builder().text(\"a\") }) }", "effect"),
        ("fn bad(s:UiSurface)->bool { s.is_mounted() }", "reads"),
        ("fn bad(s:UiSurface)->UiSurface { s.display_order(5) }", "writes"),
        ("fn bad(s:UiSurface)->UiSurface { s.reset_on_spawn(true) }", "writes"),
        ("fn bad(s:UiSurface)->Connection {s.mount()}", "writes"),
        ("fn bad(s:UiSurface) uses writes {let c=s.mount() dispose(c) dispose(c)}", "consumed"),
        ("fn bad(s:UiSurface) uses writes {let c=s.mount()}", "consume"),
        ("fn bad(v:UiView)->string uses reads {Engine.name(v)}", "nominal engine handle"),
        ("fn bad()->ScreenGui {ScreenGui.new()}", "type"),
        ("fn bad()->UiView {Instance.new(\"Frame\")}", "Instance"),
        ("fn bad()->UiView {game.GetService(\"Players\")}", "game"),
        ("fn bad(v:UiView) {v.InputBegan()}", "unknown UI"),
    ] {
        fs::write(root.join("src/lib.pr"), format!("use ui::builder;\n{body}")).unwrap();
        let out = cli(root, "check", &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.to_lowercase().contains(&reason.to_lowercase()), "{body}: {err}");
    }
    package("server", true);
    assert!(String::from_utf8_lossy(&cli(root, "check", &[]).stderr)
        .contains("invalid realm dependency"));
    package("server", false);
    fs::write(
        root.join("src/lib.pr"),
        "fn bad(s:UiSurface) -> Connection uses writes {s.mount()}",
    )
    .unwrap();
    assert!(
        String::from_utf8_lossy(&cli(root, "check", &[]).stderr).contains("UI requires a client")
    );
}

#[test]
fn ordinary_instance_lookup_filters_gui_classes() {
    use pristine::{compile, ModelInstance, Value};
    let module = compile("pub fn find(h: Folder, name: string) -> Option<Instance> uses reads, yields { Engine.waitForChild(h, name, 1) }").unwrap();
    let classes = ["PlayerGui", "ScreenGui", "Frame", "TextLabel"];
    let children = classes
        .iter()
        .map(|class| ModelInstance::new(class, class, vec![], false, false))
        .collect();
    let folder = Value::Engine(ModelInstance::new("Folder", "root", children, false, false));
    for name in classes {
        let found = module
            .run("find", &[folder.clone(), Value::String(name.into())])
            .unwrap();
        assert_eq!(found.to_string(), "None", "{name}");
    }
}

#[test]
fn image_textbox_canvas_and_layout_alignment_widgets_work_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        format!(
            "[crate]\nname = \"widgets\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n\n[dependencies]\nui = {{ path = {:?} }}\n",
            repo().join("std/ui")
        ),
    )
    .unwrap();
    fs::write(
        root.join("assets.json"),
        "[{\"name\":\"icon\",\"kind\":\"ImageAsset\",\"id\":\"123456\"}]\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
use ui::builder;
use ui::canvas;
use ui::column;
use ui::image;
use ui::image_button;
use ui::image_url;
use ui::px;
use ui::rgb;
use ui::text;
use ui::text_input;

asset icon: ImageAsset = "icon";

record Form { draft: string, submitted: bool, taps: int }

pub fn render_form(state: atom<Form>, s: Form) -> UiView in no_yield authority(reads, writes) {
    canvas()
        .name("FormCanvas")
        .size(px(320, 240))
        .group_transparency(0.1)
        .child(
            column()
                .name("Stack")
                .align_h(Enum.HorizontalAlignment.Center)
                .align_v(Enum.VerticalAlignment.Center)
                .gap(8)
                .child(
                    text("Enter name")
                        .text_y_align(Enum.TextYAlignment.Center)
                        .text_scaled(true)
                )
                .child(
                    image(icon())
                        .name("Badge")
                        .size(px(48, 48))
                        .image_color(rgb(255, 220, 180))
                        .image_transparency(0.2)
                        .scale_type(Enum.ScaleType.Fit)
                )
                .child(image_url("rbxassetid://999").size(px(24, 24)))
                .child(
                    image_button(icon())
                        .name("TapBtn")
                        .size(px(32, 32))
                        .on_click(|| { state.update(|cur| Form { ..cur, taps: cur.taps + 1 }) })
                )
                .child(
                    text_input("Type here...")
                        .name("DraftBox")
                        .value(s.draft)
                        .clear_on_focus(false)
                        .on_text_change(|val| { state.update(|cur| Form { ..cur, draft: val }) })
                        .on_submit(|enter| { state.update(|cur| Form { ..cur, submitted: enter }) })
                )
        )
}

pub fn make_state() -> atom<Form> uses writes {
    atom(Form { draft: "init", submitted: false, taps: 0 })
}

pub fn mount_form(state: atom<Form>) -> Connection uses reads, writes {
    let surface = builder().surface_named("FormHud")
    surface.mount_state(state, |s| render_form(state, s))
}

pub fn read_form(state: atom<Form>) -> (string, bool, int) uses reads {
    let snap = state.get();
    (snap.draft, snap.submitted, snap.taps)
}
"#,
    )
    .unwrap();

    // Check standalone module + Lune fake host execution + strict luau-analyze.
    let emitted = cli(root, "emit", &[]);
    assert!(emitted.status.success(), "{}", String::from_utf8_lossy(&emitted.stderr));
    let luau = String::from_utf8(emitted.stdout).unwrap();
    luau_analyze::check("ui-widgets-standalone", &luau);

    let driver = dir.path().join("driver.luau");
    fs::write(dir.path().join("mod.luau"), &luau).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        &driver,
        r#"
local m = require("./mod")
local tasks = require("./tasks")
local runtime = tasks.host(function() error("unexpected wait") end)
m["$setTaskHost"](runtime)
local host = m["$uiHost"]
local function byName(name)
    for _, node in host.live do if node.name == name then return node end end
    error("missing " .. name)
end

local state = m.make_state()
runtime.withPayload(m.mount_form(state), function()
    local canvas = byName("FormCanvas")
    assert(canvas.kind == "canvas" and canvas.groupTransparency == 0.1)
    local stack = byName("Stack")
    assert(stack.alignH ~= nil and stack.alignV ~= nil)
    local badge = byName("Badge")
    assert(badge.kind == "image" and badge.image == "rbxassetid://123456" and badge.imageTransparency == 0.2 and badge.scaleType ~= nil)
    local btn = byName("TapBtn")
    assert(btn.kind == "image_button" and btn.click ~= nil)
    local box = byName("DraftBox")
    assert(box.kind == "text_input" and box.placeholder == "Type here..." and box.value == "init" and box.clearOnFocus == false)
    assert(box.text_change ~= nil and box.submit ~= nil)

    btn.click()
    box.text_change("hello")
    box.submit(true)
    local snap = m.read_form(state)
    assert(snap.f_0 == "hello" and snap.f_1 == true and snap.f_2 == 1)
    assert(byName("DraftBox").value == "hello")
end)
assert(host.stats.destroyed == host.stats.created)
assert(host.stats.connected == 3 and host.stats.disconnected == 3)
"#,
    )
    .unwrap();
    let run = Command::new(repo().join("tools/.bin/lune"))
        .args(["run", driver.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

    // Also link against a Rojo place to verify ui_roblox.luau passes check_roblox with zero getfenv().
    let rojo = root.join("default.project.json");
    fs::write(
        &rojo,
        r#"{
  "name": "WidgetsPlace",
  "tree": {
    "$className": "DataModel",
    "ReplicatedFirst": {
      "$className": "ReplicatedFirst",
      "Ui": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module ui" } },
      "Widgets": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module widgets" } },
      "Boot": { "$className": "LocalScript", "$properties": { "Source": "-- pristine:bootstrap" } }
    }
  }
}"#,
    )
    .unwrap();
    let place = root.join("widgets.rbxlx");
    let build = cli(root, "build", &["--rojo", rojo.to_str().unwrap(), "-o", place.to_str().unwrap()]);
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let xml = fs::read_to_string(&place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for node in doc.descendants().filter(|n| n.attribute("name") == Some("Source")) {
        let src = node.text().unwrap_or("");
        if src.starts_with("--!strict\n") {
            luau_analyze::check_roblox("ui-widgets-linked", src);
        }
    }
}
