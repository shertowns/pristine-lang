#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const NET: &str = include_str!("fixtures/adapters/net.pr");
const NATIVE: &str = include_str!("fixtures/adapters/net.luau");
const ELIGIBLE: &str = "local check = require(\"./check\")\nreturn check";
const CHECK: &str = "return function(item: number, id: number) return item == 7 and id == -1 end";
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn success(out: Output) {
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
fn reject(root: &Path, reason: &str) {
    let out = cli(root, &["check", "."]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains(reason),
        "{err} (expected {reason})"
    );
}
fn package(root: &Path, name: &str, realm: &str, caps: &str, deps: &str, source: &str) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.pr"), source).unwrap();
    fs::write(root.join("pristine.toml"), format!("[crate]\nname='{name}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[{caps}]\n{deps}")).unwrap();
}
fn digest(body: &str) -> String {
    format!("{:x}", Sha256::digest(body))
}
fn review(source: &str, body: &str) -> Value {
    let modules = json!([
        {"path":"check.luau","sha256":digest(CHECK),"imports":{},"init_authority":[]},
        {"path":"eligible.luau","sha256":digest(ELIGIBLE),"imports":{"./check":"check.luau"},"init_authority":[]},
        {"path":"net.luau","sha256":digest(body),"imports":{"./eligible":"eligible.luau"},"init_authority":[]}
    ]);
    json!({".":{"interface_sha256":digest(source),"net_modules_sha256":digest(&modules.to_string()),"modules":modules}})
}
fn build_run(root: &Path, driver: &str, place: &str) {
    success(cli(
        root,
        &["build", ".", "--rojo", "place.project.json", "-o", place],
    ));
    let xml = fs::read_to_string(root.join(place)).unwrap();
    for node in roxmltree::Document::parse(&xml)
        .unwrap()
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        let code = node.text().unwrap().replacen(
            "--!strict\n",
            "--!strict\nlocal game:any, task:any, warn:any, require:any = nil,nil,nil,nil\n",
            1,
        );
        luau_analyze::check("stage4_adapter", &code);
    }
    fs::write(root.join("driver.luau"), driver).unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(root)
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );
}
#[test]
fn reviewed_client_native_requests_typed_send() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    package(
        &root.join("schema"),
        "schema",
        "shared",
        "",
        "",
        include_str!("fixtures/remotes/schema.pr"),
    );
    package(
        root,
        "game",
        "client",
        "'remotes'",
        "[dependencies]\nschema={path='schema'}",
        NET,
    );
    fs::write(root.join("net.luau"), NATIVE).unwrap();
    fs::write(root.join("eligible.luau"), ELIGIBLE).unwrap();
    fs::write(root.join("check.luau"), CHECK).unwrap();
    let manifest = root.join("native-review.json");
    let original = review(NET, NATIVE);
    let mut mixed = original.clone();
    mixed["."]["host_library"] = json!({"name":"Wire","realm":"client","capability":"remotes"});
    fs::write(&manifest, mixed.to_string()).unwrap();
    reject(root, "host library cannot be combined with native net");
    fs::write(&manifest, original.to_string()).unwrap();
    let mut place: Value =
        serde_json::from_str(include_str!("fixtures/placement/custom.project.json")).unwrap();
    place["tree"]["ReplicatedStorage"]["Remotes"] =
        json!({"$className":"Folder","BuyItem":{"$className":"RemoteEvent"}});
    fs::create_dir(root.join("slots")).unwrap();
    for (name, marker) in [
        ("boot.client", "bootstrap"),
        ("app", "module game"),
        ("math", "module schema"),
    ] {
        fs::write(
            root.join(format!("slots/{name}.luau")),
            format!("-- pristine:{marker}\n"),
        )
        .unwrap();
    }
    fs::write(root.join("place.project.json"), place.to_string()).unwrap();
    build_run(
        root,
        include_str!("fixtures/remotes/place.luau"),
        "client.rbxlx",
    );
    success(cli(root, &["emit-tree", ".", "--rojo", "place.project.json"]));
    success(
        Command::new(std::env::var_os("PRISTINE_ROJO").unwrap_or_else(|| "rojo".into()))
            .current_dir(root)
            .args(["build", "place.project.json", "-o", "client.rbxlx"])
            .output()
            .unwrap(),
    );
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(root)
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );

    for (path, body, why) in [
        ("net.luau", NATIVE, "native digest"),
        ("check.luau", CHECK, "native digest"),
        ("src/lib.pr", NET, "interface digest"),
    ] {
        fs::write(root.join(path), format!("{body}\n")).unwrap();
        reject(root, why);
        fs::write(root.join(path), body).unwrap();
    }
    for key in ["imports", "init_authority"] {
        let mut changed = original.clone();
        changed["."]["modules"][2][key] = if key == "imports" {
            json!({"./eligible":"check.luau"})
        } else {
            json!(["remotes"])
        };
        fs::write(&manifest, changed.to_string()).unwrap();
        reject(root, "graph digest mismatch");
    }
    let mut unreviewed = original.clone();
    unreviewed["."]["modules"][2]["imports"]["./eligible"] = json!("unreviewed.luau");
    unreviewed["."]["net_modules_sha256"] = digest(&unreviewed["."]["modules"].to_string()).into();
    fs::write(&manifest, unreviewed.to_string()).unwrap();
    reject(root, "native dependency missing or cyclic");

    fs::write(&manifest, original.to_string()).unwrap();
    let config = root.join("pristine.toml");
    let authorized = fs::read_to_string(&config).unwrap();
    fs::write(&config, authorized.replace("'remotes'", "")).unwrap();
    reject(root, "lacks capability 'remotes'");
    fs::write(config, authorized).unwrap();
    for (source, reason) in [
        (
            NET.replace("uses io(remotes);", ";"),
            "matching scalar request fields",
        ),
        (
            NET.replace("item: u32", "item: int"),
            "matching scalar request fields",
        ),
    ] {
        fs::write(root.join("src/lib.pr"), &source).unwrap();
        fs::write(&manifest, review(&source, NATIVE).to_string()).unwrap();
        reject(root, reason);
    }
}
#[test]
fn ordinary_scalar_extern_has_no_raw_transport_or_engine_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let source = "native fn transmit(x:int) uses io(remotes);";
    package(
        root,
        "app",
        "server",
        "'remotes'",
        "[dependencies]\nordinary={path='ordinary'}",
        "",
    );
    package(
        &root.join("ordinary"),
        "ordinary",
        "server",
        "'remotes'",
        "",
        source,
    );
    reject(root, "missing root native review");
    for body in [
        "return {transmit=function(x) game.ReplicatedStorage.Remote:FireServer(x) end}",
        "game.ReplicatedStorage.Remote:FireServer(1)\nreturn {}",
        "return {transmit=function(x) Instance.new('ScreenGui') end}",
        "return {transmit=function(x) game:GetService('DataStoreService') end}",
    ] {
        fs::write(root.join("ordinary/net.luau"), body).unwrap();
        let manifest = json!({"ordinary":{"interface_sha256":digest(source),"modules":[{"path":"ordinary/net.luau","sha256":digest(body),"imports":{},"init_authority":[]}]}});
        fs::write(root.join("native-review.json"), manifest.to_string()).unwrap();
        reject(root, "unsupported native global");
    }
}
#[test]
fn game_emits_once_after_a_retried_confirmation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let example = repo().join("examples/durable-purchase");
    let std = repo().join("std/analytics");
    let package_dir = root.join("analytics");
    fs::create_dir_all(package_dir.join("src")).unwrap();
    for p in ["pristine.toml", "src/lib.pr"] {
        fs::copy(std.join(p), package_dir.join(p)).unwrap();
    }
    let game = fs::read_to_string(example.join("src/lib.pr"))
        .unwrap()
        .replace(
            "record Request { id: string, item: string }",
            "record Request { id: string, item: string, player: Player }",
        )
        .replace(
            "request(id: string, item: string)",
            "request(id: string, item: string, player: Player)",
        )
        .replace("Request { id, item }", "Request { id, item, player }");
    let source = format!(
        "use analytics::emit;\n{game}\n{}",
        include_str!("fixtures/adapters/event.pr")
    );
    package(root,"durable-purchase","server","'datastore','yields','analytics'","[dependencies]\nanalytics={path='analytics'}\n[store]\nschema='accounts.json'\nlock='schema.lock.json'\nfixtures=['wallet-v1.json']",&source);
    for p in ["accounts.json", "schema.lock.json", "wallet-v1.json"] {
        fs::copy(example.join(p), root.join(p)).unwrap();
    }
    let mut place: Value =
        serde_json::from_slice(&fs::read(example.join("purchase.project.json")).unwrap()).unwrap();
    place["tree"]["ServerStorage"]["Analytics"] = json!({"$className":"ModuleScript","$properties":{"Source":"-- pristine:module analytics"}});
    fs::write(root.join("place.project.json"), place.to_string()).unwrap();
    fs::write(
        root.join("offline.luau"),
        include_str!("fixtures/store/offline.luau"),
    )
    .unwrap();
    build_run(
        root,
        include_str!("fixtures/adapters/analytics.luau"),
        "place.rbxlx",
    );
    let impure = source.replace(
        "    if let receipt",
        "    report(PurchaseConfirmed {player: req.player, quantity: 1.0})\n    if let receipt",
    );
    fs::write(root.join("src/lib.pr"), &impure).unwrap();
    reject(root, "undeclared effect 'io(analytics)'");
    let declared = impure.replace(
        "-> (Option<Account>, Outcome) {",
        "-> (Option<Account>, Outcome) uses io(analytics) {",
    );
    fs::write(root.join("src/lib.pr"), declared).unwrap();
    reject(root, "store callback purchase must be a pure");
    fs::write(root.join("src/lib.pr"), source).unwrap();
    let file = root.join("pristine.toml");
    let manifest = fs::read_to_string(&file).unwrap();
    fs::write(file, manifest.replace(",'analytics'", "")).unwrap();
    reject(root, "lacks capability 'analytics'");
    let client = tmp.path().join("client");
    package(
        &client,
        "client",
        "client",
        "'analytics'",
        "",
        include_str!("../../../std/analytics/src/lib.pr"),
    );
    reject(&client, "analytics emission requires a server crate");
}

#[test]
fn optional_package_records_typed_events_offline() {
    use pristine::{ModelInstance, Value};
    let root = repo().join("std/analytics");
    // Run from a temporary package so lockfile generation never touches std.
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("src")).unwrap();
    for path in ["pristine.toml", "src/lib.pr"] {
        fs::copy(root.join(path), tmp.path().join(path)).unwrap();
    }
    let module = pristine::project::compile_input(tmp.path()).ok().unwrap();
    let player = Value::Engine(ModelInstance::player("Ada", 17));
    module
        .run(
            "emit",
            &[
                player.clone(),
                Value::String("TutorialCompleted".into()),
                Value::Number(1.0),
            ],
        )
        .unwrap();
    module
        .run("emit_unit", &[player.clone(), Value::String("RoundWon".into())])
        .unwrap();
    module
        .run(
            "emit_count",
            &[
                player.clone(),
                Value::String("CoinsEarned".into()),
                Value::Int(42),
            ],
        )
        .unwrap();
    module
        .run(
            "emit_flag",
            &[
                player.clone(),
                Value::String("FirstTry".into()),
                Value::Bool(true),
            ],
        )
        .unwrap();
    module
        .run(
            "emit_flag",
            &[
                player.clone(),
                Value::String("Retry".into()),
                Value::Bool(false),
            ],
        )
        .unwrap();
    module
        .run(
            "emit_if",
            &[
                Value::Bool(false),
                player.clone(),
                Value::String("Skipped".into()),
                Value::Number(9.0),
            ],
        )
        .unwrap();
    module
        .run(
            "emit_if",
            &[
                Value::Bool(true),
                player,
                Value::String("Bonus".into()),
                Value::Number(2.5),
            ],
        )
        .unwrap();
    assert_eq!(
        module.recorded_analytics(),
        [
            (17, "TutorialCompleted".into(), 1.0),
            (17, "RoundWon".into(), 1.0),
            (17, "CoinsEarned".into(), 42.0),
            (17, "FirstTry".into(), 1.0),
            (17, "Retry".into(), 0.0),
            (17, "Bonus".into(), 2.5),
        ]
    );
    let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("analytics_recorder", &code);
    fs::write(tmp.path().join("analytics.luau"), code).unwrap();
    fs::write(tmp.path().join("driver.luau"),r#"
local player = require("@lune/roblox").Instance.new("Player")
player.UserId = 17
local api = require("./analytics")
local handle = api["$engineHandle"](player)
api.emit(handle, "TutorialCompleted", 1)
api.emit_unit(handle, "RoundWon")
api.emit_count(handle, "CoinsEarned", 42)
api.emit_flag(handle, "FirstTry", true)
api.emit_flag(handle, "Retry", false)
api.emit_if(false, handle, "Skipped", 9)
api.emit_if(true, handle, "Bonus", 2.5)
local events = api["$analyticsEvents"]()
assert(#events == 6)
assert(events[1].user == 17 and events[1].name == "TutorialCompleted" and events[1].value == 1)
assert(events[2].name == "RoundWon" and events[2].value == 1)
assert(events[3].name == "CoinsEarned" and events[3].value == 42)
assert(events[4].name == "FirstTry" and events[4].value == 1)
assert(events[5].name == "Retry" and events[5].value == 0)
assert(events[6].name == "Bonus" and events[6].value == 2.5)
table.clear(events)
assert(#api["$analyticsEvents"]() == 6)
"#).unwrap();
    success(
        Command::new(repo().join("tools/.bin/lune"))
            .current_dir(tmp.path())
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );
}

#[test]
fn injected_native_checks_realm_effects_and_callback_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let dep = root.join("adapter");
    let source = "native fn sample(cb: fn() -> bool uses reads in no_yield authority(writes), done: fn() in no_yield) -> bool uses reads in no_yield authority(writes);
        pub fn probe(cb: fn() -> bool uses reads in no_yield authority(writes), done: fn() in no_yield) -> bool uses reads in no_yield { sample(cb, done) }";
    let consumer = "use adapter::probe; fn yes() -> bool {true} fn done() {} pub fn entry() -> bool uses reads in no_yield {probe(yes, done)}";
    let body = "return {sample=function(lib, cb, done) done(); return lib.read() and cb() end}";
    let host = json!({"name":"Metrics_2","realm":"server","capability":"reads"});
    let file = root.join("native-review.json");
    let write = |src: &str, host: &Value| {
        fs::write(dep.join("src/lib.pr"), src).unwrap();
        let review = json!({"adapter":{"interface_sha256":digest(src),"host_library":host,
            "modules":[{"path":"adapter/read.luau","sha256":digest(body),"imports":{},"init_authority":[]}]}});
        fs::write(&file, review.to_string()).unwrap();
    };
    for realm in ["server", "client"] {
        package(root, "consumer", realm, "'reads','writes'", "[dependencies]\nadapter={path='adapter'}", consumer);
        package(&dep, "adapter", realm, "'reads','writes'", "", source);
        fs::write(dep.join("read.luau"), body).unwrap();
        let mut host = host.clone();
        host["realm"] = realm.into();
        write(source, &host);
        success(cli(root, &["check", "."]));
    }
    package(root, "consumer", "server", "'reads'", "[dependencies]\nadapter={path='adapter'}", consumer);
    package(&dep, "adapter", "server", "'reads','writes'", "", source);
    write(source, &host);
    reject(root, "lacks capability 'writes'");
    for (before, after) in [
        ("fn() -> bool", "fn(int) -> bool"),
        ("fn() -> bool", "fn() -> int"),
        ("authority(writes),", "authority(fails),"),
        ("authority(writes),", "authority(awaits),"),
        ("uses reads in no_yield authority(writes),", "uses reads in serial authority(writes),"),
        ("-> bool uses reads in no_yield authority(writes);", "-> bool uses reads in no_yield;"),
    ] {
        write(&source.replacen(before, after, 1), &host);
        reject(root, "invalid native callback");
    }
    write("native fn no_access() in no_yield authority(reads);", &host);
    reject(root, "requires host library capability");
    write(source, &Value::Null);
    reject(root, "native callbacks require a reviewed host library");
    for (field, value, reason) in [
        ("realm", "shared", "matching server or client realm"),
        ("realm", "client", "matching server or client realm"),
        ("name", "9Store", "invalid host library name"),
        ("name", "métrics", "invalid host library name"),
        ("capability", "yields", "invalid host library capability"),
    ] {
        let mut changed = host.clone();
        changed[field] = value.into();
        write(source, &changed);
        reject(root, reason);
    }
    write(source, &host);
    let mut review: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    review["adapter"]["modules"][0]["init_authority"] = json!(["reads"]);
    fs::write(&file, review.to_string()).unwrap();
    reject(root, "effectful native initialization is unsupported");
}


#[test]
fn catalog_packages_allow_external_paths_and_reject_host_injection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("app");
    let source = include_str!("../../../std/client/src/lib.pr");
    package(&dir.path().join("catalog"), "catalog", "client", "'reads','writes'", "", source);
    package(&root, "app", "client", "", "[dependencies]\ncatalog={path='../catalog'}", "");
    success(cli(&root, &["check", "."]));

    package(&root, "app", "client", "'reads','writes'", "", source);
    let review = json!({".":{"interface_sha256":digest(source),"modules":[],
        "host_library":{"name":"Gui","realm":"client","capability":"reads"}}});
    fs::write(root.join("native-review.json"), review.to_string()).unwrap();
    reject(&root, "only catalog externs");
}

fn reviewed_sensor(root: &Path, source: &str) {
    let body = "return {observe=function(host: any) return host.observe() end, accepted=function(host: any) host.accepted() end}";
    package(root, "observations", "server", "'writes'", "", source);
    fs::write(root.join("sensor.luau"), body).unwrap();
    let review = json!({".":{
        "interface_sha256":digest(source),
        "host_library":{"name":"Sensor","realm":"server","capability":"writes"},
        "modules":[{"path":"sensor.luau","sha256":digest(body),"imports":{},"init_authority":[]}]
    }});
    fs::write(root.join("native-review.json"), review.to_string()).unwrap();
}

#[test]
fn reviewed_server_native_copies_plain_record_results() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    reviewed_sensor(root, include_str!("fixtures/adapters/observation.pr"));
    let place = json!({"name":"observations","tree":{"$className":"DataModel",
        "ServerScriptService":{"Bootstrap":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}},
        "ServerStorage":{"Observations":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module observations"}}}
    }});
    fs::write(root.join("place.project.json"), place.to_string()).unwrap();
    build_run(root, include_str!("fixtures/adapters/observation.luau"), "place.rbxlx");
}

#[test]
fn reviewed_native_record_results_exclude_unsupported_shapes_and_signatures() {
    let dir = tempfile::tempdir().unwrap();
    for (signature, reason) in [
        ("opaque record Secret {} native fn observe() -> Secret uses writes;", "native record result"),
        ("opaque record Secret {} record View { secret: Secret } native fn observe() -> View uses writes;", "native record result"),
        ("record View { hp: atom<number> } native fn observe() -> View uses writes;", "native record result"),
        ("record View { hps: Array<number> } native fn observe() -> View uses writes;", "native record result"),
        ("record View { hp: number } native fn observe(view: View) uses writes;", "unsupported native signature"),
        ("record View { hp: number } native fn observe() -> View uses writes, yields;", "unsupported native signature"),
    ] {
        reviewed_sensor(dir.path(), signature);
        reject(dir.path(), reason);
    }
}
