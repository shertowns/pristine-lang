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
        let code = node.text().unwrap().replacen("--!strict\n",
            "--!strict\nlocal game: any, task: any, warn: any, require: any = nil, nil, nil, nil\nlocal Instance: any, UDim: any, UDim2: any, Enum: any = nil, nil, nil, nil\n", 1);
        luau_analyze::check(&format!("ui_place_{scripts}"), &code);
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
        fs::write(root.join("pristine.toml"), format!("[crate]\nname='app'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=['reads','writes']\n{dep}")).unwrap();
    };
    package("client", true);
    for (body, reason) in [
        ("fn k(x:int)->bool in no_yield {true} fn v(x:int)->UiView in no_yield {builder().row()} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, v)}", "key must"),
        ("fn k(x:string)->int in no_yield {1} fn v(x:int)->UiView in no_yield {builder().row()} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, v)}", "array element"),
        ("fn k(x:int)->int in no_yield {x} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, k)}", "expected"),
        ("fn k(x:int)->int uses reads in no_yield {x} fn f()->UiView in no_yield {builder().column().keyed_rows([1], k, k)}", "invocation effect"),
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
