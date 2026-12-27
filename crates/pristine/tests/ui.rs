mod support;

use std::fs;
use std::path::Path;
use std::process::Output;
use support::{assert_ok as success, luau_analyze, repo};

fn cli(root: &Path, action: &str, args: &[&str]) -> Output {
    let mut full = vec![action, "."];
    full.extend_from_slice(args);
    support::cli_in(root, &full)
}

#[test]
fn standalone_ui_runtime_follows_surviving_reads_and_type_guards() {
    let manifest =
        "[crate]\nname='views'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes']\n";
    for (entry, needs_ui, needs_atoms) in [
        (r#"pub fn label() -> string { "ui_runtime" }"#, false, false),
        (
            "pub fn value() -> int uses reads,writes { atom(9).get() }",
            false,
            true,
        ),
        ("pub fn display() -> UiView { board() }", true, true),
        ("pub fn guard(view:UiView) -> UiView { view }", true, true),
    ] {
        let project = support::temp_project(
            manifest,
            &format!("fn board() -> UiView {{ UiCore.text(\"Ready\") }}\n{entry}"),
        );
        for flags in [&[][..], &["--release"]] {
            let code = success(cli(project.path(), "emit", flags));
            luau_analyze::check_clean("standalone_ui", &code);
            assert_eq!(code.contains("local ui_runtime ="), needs_ui, "{entry}");
            assert_eq!(code.contains("local atom_values ="), needs_atoms, "{entry}");
        }
    }
}

#[test]
fn client_factory_links_by_alias_across_portable_packages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let library = root.join("vendor/widgets");
    fs::create_dir_all(library.join("src")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("pristine.toml"), "[crate]\nname='app'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]\n[dependencies]\nscore_widgets={path='vendor/widgets'}\n").unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "use score_widgets::builder; pub fn label()->UiView { builder().text(\"score\") }",
    )
    .unwrap();

    fs::write(
        library.join("pristine.toml"),
        "[crate]\nname='ui'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]\n",
    )
    .unwrap();
    let factory = "pub fn builder() -> UiBuilder { UiCore }\n";
    fs::write(
        library.join("src/lib.pr"),
        format!("// Portable UI factory\n\n{factory}"),
    )
    .unwrap();
    success(cli(root, "check", &[]));
    luau_analyze::check("relocated_ui", &success(cli(root, "emit", &[])));

    fs::write(
        library.join("pristine.toml"),
        "[crate]\nname='ui_helpers'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]\n",
    )
    .unwrap();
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
        fs::write(
            root.join("pristine.toml"),
            format!(
                "[crate]\nname='ordinary'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[]\n"
            ),
        )
        .unwrap();
        let out = cli(root, "check", &[]);
        if realm == "client" {
            success(out);
            luau_analyze::check("inferred_ui", &success(cli(root, "emit", &[])));
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && err.contains("E0231"),
                "{realm}: {err}"
            );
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
    assert_eq!(luau_analyze::check_rbxlx("ui_place", &place), 2);

    fs::write(
        dir.path().join("startup.luau"),
        include_str!("fixtures/ui/startup.luau"),
    )
    .unwrap();
    support::run_lune_in(dir.path(), "startup.luau", &[]);

    let module = success(cli(&example, "emit", &[]));
    luau_analyze::check("ui_module", &module);
    fs::write(dir.path().join("compiled.luau"), module).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("test.luau"),
        include_str!("fixtures/ui/reconcile.luau"),
    )
    .unwrap();
    support::run_lune_in(dir.path(), "test.luau", &[]);
}

#[test]
fn native_hud_builds_checks_and_reconciles_statefully() {
    let dir = tempfile::tempdir().unwrap();
    let example = repo().join("examples/native-ui");
    let place = dir.path().join("hud.rbxlx");
    success(cli(
        &example,
        "build",
        &["--rojo", "hud.project.json", "-o", place.to_str().unwrap()],
    ));
    assert_eq!(luau_analyze::check_rbxlx("native_hud_place", &place), 2);

    fs::write(
        dir.path().join("native_roblox.luau"),
        include_str!("fixtures/ui/native_roblox.luau"),
    )
    .unwrap();
    support::run_lune_in(dir.path(), "native_roblox.luau", &[]);

    let module = success(cli(&example, "emit", &[]));
    luau_analyze::check("native_hud_module", &module);
    fs::write(dir.path().join("compiled.luau"), module).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("native_reconcile.luau"),
        include_str!("fixtures/ui/native_reconcile.luau"),
    )
    .unwrap();
    support::run_lune_in(dir.path(), "native_reconcile.luau", &[]);
}

#[test]
fn ui_dynamic_surface_config_property_removal_and_transact() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='dynamic_ui'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes']\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        r#"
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
    let base = UiCore.button(if s.styled { "Styled" } else { "Plain" }).name("Action")
    if s.styled {
        base
            .size(Engine.px(120, 40))
            .position(Engine.udim2(0.5, 0, 0.5, 0))
            .anchor(Engine.vector2(0.5, 0.5))
            .z_index(7)
            .clips(true)
            .padding_edges(2, 4, 6, 8)
            .background(Engine.rgb(10, 20, 30), 0.2)
            .corner(Engine.radius(6))
            .text_color(Engine.rgb(255, 255, 255))
            .text_size(18)
            .font(Engine.font("rbxasset://fonts/families/GothamSSm.json", Enum.FontWeight.Bold, Enum.FontStyle.Normal))
            .text_align(Enum.TextXAlignment.Left)
            .text_wrapped(true)
            .text_transparency(0.1)
            .on_click(|| { state.set(State { styled: false, count: 99 }) })
            .on_hover(|_over| { () })
            .rim("Border", Engine.rgb(255, 255, 255), 2.0, 0.0)
    } else {
        base
    }
}

pub fn make_surface() -> UiSurface uses writes {
    UiCore.surface_named("Dynamic").display_order(5).reset_on_spawn(true)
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
    support::run_lune_in(root, "driver.luau", &[]);

    // Also exercise Roblox property reset and UIPadding/UICorner/UIStroke destruction on real @lune/roblox instances.
    fs::write(
        root.join("dynamic.project.json"),
        r#"{
  "name": "DynamicUI",
  "tree": {
    "$className": "DataModel",
    "ReplicatedFirst": {
      "DynamicUI": {"$className": "ModuleScript", "$properties": {"Source": "-- pristine:module dynamic_ui"}},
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
local players = {
    GetPropertyChangedSignal = makeSig,
    LocalPlayer = {
        FindFirstChildOfClass = function() return gui end,
        ChildAdded = makeSig(), ChildRemoved = makeSig(), DescendantRemoving = makeSig(),
    },
}
local env = {
    game = {GetService = function(_, s)
        if s == "Players" then return players end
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
    support::run_lune_in(root, "roblox_reset.luau", &[]);
}

#[test]
fn ui_rejects_bad_callbacks_raw_gui_realm_effect_and_affine_misuse() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    let package = |realm| {
        fs::write(root.join("pristine.toml"), format!("[crate]\nname='app'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n")).unwrap();
    };
    package("client");
    for (body, reason) in [
        ("fn k(x:int)->bool in no_yield {true} fn v(x:int)->UiView in no_yield {UiCore.row()} fn f()->UiView in no_yield {UiCore.column().keyed_rows([1], k, v)}", "key must"),
        ("fn k(x:string)->int in no_yield {1} fn v(x:int)->UiView in no_yield {UiCore.row()} fn f()->UiView in no_yield {UiCore.column().keyed_rows([1], k, v)}", "array element"),
        ("fn k(x:int)->int in no_yield {x} fn f()->UiView in no_yield {UiCore.column().keyed_rows([1], k, k)}", "expected"),
        ("fn k(x:int)->int uses reads in no_yield {x} fn f()->UiView in no_yield {UiCore.column().keyed_rows([1], k, k)}", "invocation effect"),
        ("fn bad()->UiView { UiCore.button(\"x\").on_click(|extra| { () }) }", "parameter count"),
        ("fn bad()->UiView { UiCore.button(\"x\").on_hover(|| { () }) }", "event parameter"),
        ("fn bad()->UiView { UiCore.button(\"x\").on_press(|| { () }) }", "event parameter"),
        ("fn bad()->UiView { UiCore.button(\"x\").on_click(|| { sleep(0.1) }) }", "yield"),
        ("fn bad()->UiView { var n = 0\n UiCore.button(\"x\").on_click(|| { n = 1 }) }", "mutable place"),
        ("fn bad(s:UiSurface)->Connection uses reads, writes { s.mount_state(123, |x| UiCore.text(\"a\")) }", "atom"),
        ("fn bad(s:UiSurface, a:atom<int>) uses reads, writes { let c = s.mount_state(a, |x| UiCore.text(\"a\")) }", "consume"),
        ("fn bad(s:UiSurface, a:atom<int>)->Connection uses reads, writes { s.mount_state(a, |x| { a.set(x); UiCore.text(\"a\") }) }", "effect"),
        ("fn bad(s:UiSurface)->UiView uses writes {UiCore.column().keyed_rows([1],|n| n,|n| { let _ = s.display_order(n) UiCore.button(\"x\").on_click(|| {}) })}", "effect"),
        ("fn bad(s:UiSurface)->UiSurface { s.full_bleed(true) }", "writes"),
        ("fn bad(s:UiSurface, a:atom<int>)->Connection uses reads,writes { s.mount_sized(a,|n,w| UiCore.box()) }", "3 parameter"),
        ("fn draw(n:int)->UiView in no_yield { UiCore.box() } fn bad(s:UiSurface,a:atom<int>)->Connection uses reads,writes { s.mount_sized(a,draw) }", "width and height"),
        ("fn bad(s:UiSurface,a:atom<int>)->Connection uses reads,writes { s.mount_sized(a,|n,w,h| { a.set(n); UiCore.box() }) }", "effect"),
        ("fn bad(s:UiSurface,a:atom<int>) uses reads,writes { let link=s.mount_sized(a,|n,w,h| UiCore.box()) }", "consume"),
        ("fn bad(s:UiSurface)->bool { s.is_mounted() }", "reads"),
        ("fn bad(s:UiSurface)->UiSurface { s.display_order(5) }", "writes"),
        ("fn bad(s:UiSurface)->UiSurface { s.reset_on_spawn(true) }", "writes"),
        ("fn bad(s:UiSurface)->Connection {s.mount()}", "writes"),
        ("fn bad(s:UiSurface) uses writes {let c=s.mount() dispose(c) dispose(c)}", "consumed"),
        ("fn bad(s:UiSurface) uses writes {let c=s.mount()}", "consume"),
        ("fn bad(v:UiView)->Instance {Engine.asInstance(v)}", "nominal engine handle"),
        ("fn bad()->FakeGui {FakeGui.new()}", "type"),
        ("fn bad()->UiView {Instance.new(\"Frame\")}", "Instance"),
        ("fn bad()->UiView {game.GetService(\"Players\")}", "game"),
        ("fn bad(v:UiView) {v.InputBegan()}", "unknown UI"),
    ] {
        fs::write(root.join("src/lib.pr"), body).unwrap();
        let out = cli(root, "check", &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.to_lowercase().contains(&reason.to_lowercase()), "{body}: {err}");
    }
    package("server");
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
        "[crate]\nname = \"widgets\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n",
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
asset icon: ImageAsset = "icon";

record Form { draft: string, submitted: bool, taps: int }

pub fn render_form(state: atom<Form>, s: Form) -> UiView in no_yield authority(reads, writes) {
    UiCore.canvas()
        .name("FormCanvas")
        .size(Engine.px(320, 240))
        .group_transparency(0.1)
        .child(
            UiCore.column()
                .name("Stack")
                .align_h(Enum.HorizontalAlignment.Center)
                .align_v(Enum.VerticalAlignment.Center)
                .gap(8)
                .child(
                    UiCore.text("Enter name")
                        .text_y_align(Enum.TextYAlignment.Center)
                        .text_scaled(true)
                )
                .child(
                    UiCore.image(icon())
                        .name("Badge")
                        .size(Engine.px(48, 48))
                        .image_color(Engine.rgb(255, 220, 180))
                        .image_transparency(0.2)
                        .scale_type(Enum.ScaleType.Fit)
                )
                .child(UiCore.image_url("rbxassetid://999").size(Engine.px(24, 24)))
                .child(
                    UiCore.image_button(icon())
                        .name("TapBtn")
                        .size(Engine.px(32, 32))
                        .on_click(|| { state.update(|cur| Form { ..cur, taps: cur.taps + 1 }) })
                )
                .child(
                    UiCore.text_input("Type here...")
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
    let surface = UiCore.surface_named("FormHud")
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
    assert!(
        emitted.status.success(),
        "{}",
        String::from_utf8_lossy(&emitted.stderr)
    );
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
    support::run_lune_file(&driver, &[]);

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
      "Widgets": { "$className": "ModuleScript", "$properties": { "Source": "-- pristine:module widgets" } },
      "Boot": { "$className": "LocalScript", "$properties": { "Source": "-- pristine:bootstrap" } }
    }
  }
}"#,
    )
    .unwrap();
    let place = root.join("widgets.rbxlx");
    success(cli(
        root,
        "build",
        &[
            "--rojo",
            rojo.to_str().unwrap(),
            "-o",
            place.to_str().unwrap(),
        ],
    ));
    assert!(luau_analyze::check_rbxlx("ui-widgets-linked", &place) > 0);
}

#[test]
fn canvas_fades_are_bounded_reversible_and_owned_by_the_surface() {
    let dir = support::temp_project(
        "[crate]\nname='fades'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes']\n",
        r#"
pub fn screen() -> UiSurface uses writes { UiCore.surface_named("Crew") }
pub fn data() -> atom<Array<int>> uses writes {
    let empty: Array<int> = []
    atom(empty)
}
fn connect<T: data, F: fn(T) -> UiView in no_yield>(s:UiSurface,a:atom<T>,render:F)
    -> Connection uses reads,writes in no_yield {
    s.mount_state(a,render)
}
fn rows<T, K:fn(T) -> int in no_yield, V:fn(T) -> UiView in no_yield>(
    items:Array<T>, key:K, view:V) -> UiView in no_yield {
    UiCore.column().keyed_rows(items,key,view)
}
pub fn watch(s:UiSurface, a:atom<Array<int>>) -> Connection uses reads,writes {
    connect(s,a,|items| rows(items,|n| n,|_n| UiCore.canvas().fade(1.0).group_transparency(0.2)))
}
pub fn set(a:atom<Array<int>>, rows:Array<int>) uses writes { a.set(rows) }
pub fn current(s:UiSurface) -> bool uses reads { s.is_current() }
pub fn invalid(s:UiSurface) -> bool uses writes { s.update(UiCore.text("invalid").fade(1.0)) }
pub fn adaptive(s:UiSurface,a:atom<Array<int>>) -> Connection uses reads,writes {
    let layer = s.full_bleed(true)
    layer.mount_sized(a,|items,w,h| {
        let name = if w > h { "wide" } else { "tall" }
        UiCore.text(int_text(w+h+items.len())).name(name)
    })
}
pub fn layout(s:UiSurface, ratio:number, width:int, lo:int, hi:int) -> bool uses writes {
    s.update(UiCore.text("Dock").text_scaled(true).aspect_ratio(ratio).max_size(width,250).text_limits(lo,hi))
}
pub fn invalid_limits(s:UiSurface, plain:bool) -> bool uses writes {
    if plain { s.update(UiCore.button("Dive").text_limits(1,18)) }
    else { s.update(UiCore.box().text_scaled(true).text_limits(1,18)) }
}
pub fn tree(s:UiSurface, depth:int) -> bool uses writes {
    var view = UiCore.canvas()
    for _i in range(1,depth) { view = UiCore.box().child(view) }
    s.update(view)
}
pub fn large_row(s:UiSurface, values:Array<int>) -> bool uses writes {
    s.update(UiCore.column().keyed_rows([1],|n| n,
        |_n| UiCore.canvas().fade(100.0).keyed_rows(values,|v| v,|_v| UiCore.box())))
}
"#,
    );
    let root = dir.path();
    let module = success(cli(root, "emit", &[]));
    luau_analyze::check("fades", &module);
    fs::write(root.join("compiled.luau"), module).unwrap();
    fs::write(root.join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        root.join("driver.luau"),
        include_str!("fixtures/ui/fades.luau"),
    )
    .unwrap();
    support::run_lune_in(root, "driver.luau", &[]);
}
