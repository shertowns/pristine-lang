#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{bindings, project::compile_input, ModelInstance, ModelPlayerEvent, Value, MAX_INT};
use std::fs;
use std::path::Path;
use std::process::Command;

const SOURCE: &str = include_str!("fixtures/bindings/players.pr");

fn project(realm: &str, source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/lib.pr"), source).unwrap();
    fs::write(dir.path().join("pristine.toml"), format!("[crate]\nname='game'\nversion='0.1.0'\nrealm='{realm}'\ncapabilities=['reads','writes','yields']\n")).unwrap();
    dir
}

#[test]
fn metadata_and_checker_enforce_the_server_adapter_boundary() {
    let row = bindings::lookup("Players", "PlayerRemoving", "connect").unwrap();
    assert_eq!(
        row.engine_parameters
            .iter()
            .map(|p| (p.name.as_str(), p.ty.name.as_str()))
            .collect::<Vec<_>>(),
        [("player", "Player"), ("reason", "PlayerExitReason")]
    );
    assert_eq!(row.callback.as_ref().unwrap().arguments, ["Player"]);
    for (realm,source,message) in [
        ("server","fn f(a: AppScope, h: Folder) uses writes { Engine.playerAdded(a, |p| { let child = Engine.waitForChild(h, \"x\", 1) }) }","yields"),
        ("server","fn f(a: AppScope, h: Instance) uses reads, writes { if Engine.isAudioPlayer(h) { Engine.playerAdded(a, |p| { assert Engine.isPlaying(h) }) } else { () } }","no reviewed binding"),
        ("server","fn f(a: AppScope) uses reads, writes { var n = 1 Engine.playerAdded(a, |p| { assert n == Engine.userId(p) }) }","mutable place"),
        ("client", "fn f(p: Player) -> Option<Model> uses reads { Engine.character(p) }", "server crate"),
        ("server", "fn f(h: Model) -> Instance { Engine.asInstance(h) }", "reviewed character operation"),
        ("server", "fn f(h: Instance, p: Player) -> bool uses reads { Engine.under(h, p) }", "ordinary ancestor"),
        ("server", "fn f(h: Instance, root: Instance) uses reads, writes { if Engine.under(h, root) { for p in Engine.getPlayers() { Engine.renameUnder(h, root, \"loop\") } } else { () } }", "fresh Engine.under"),
        ("client", "fn f() -> Array<Player> uses reads { Engine.getPlayers() }", "server crate"),
        ("shared", "fn f(p: Player) -> int uses reads { Engine.userId(p) }", "server crate"),
        ("server", "fn f(p: Player) { Engine.kick(p, \"x\") }", "writes"),
        ("server", "fn f(p: Player) -> Instance { Engine.asInstance(p) }", "reviewed Player"),
        ("server", "fn h(p: Player) uses yields {} fn f(a: AppScope) uses writes { Engine.playerAdded(a, h) }", "yields"),
        ("server", "fn h(p: Player) in no_yield {} fn f() uses reads, writes { let a = Scope.new() dispose(a) Engine.playerAdded(a,h) }", "consumed"),
    ] {
        let dir = project(realm,source);
        let out = Command::new(env!("CARGO_BIN_EXE_pristine")).arg("check").arg(dir.path()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(message), "{source}: {err}");
    }
}

#[test]
fn reference_snapshot_identity_ancestry_and_kick() {
    let dir = project("server", SOURCE);
    let module = compile_input(dir.path()).ok().unwrap();
    let p = ModelInstance::player("one", MAX_INT);
    let h = Value::Engine(p.clone());
    let old = ModelInstance::new("Model", "avatar", vec![], false, false);
    let next = ModelInstance::new("Model", "avatar", vec![], false, false);
    p.set_character(Some(old.clone()));
    let rename = |candidate| module.run("renameAvatar", &[h.clone(), Value::Engine(candidate), Value::String("current".into())]).unwrap();
    assert_eq!(rename(old.clone()), Value::Bool(true));
    p.set_character(Some(next.clone()));
    assert_eq!(rename(old), Value::Bool(false));
    assert_eq!(rename(next), Value::Bool(true));
    module.set_model_players(vec![
        p.clone(),
        ModelInstance::new("DataStore", "secret", vec![], false, false),
    ]);
    assert_eq!(
        module.run("roster", &[]).unwrap(),
        Value::Array(vec![h.clone()])
    );
    assert_eq!(module.run("id", std::slice::from_ref(&h)).unwrap(), Value::Int(MAX_INT));
    assert_eq!(
        module.run("present", std::slice::from_ref(&h)).unwrap(),
        Value::Bool(true)
    );
    module.run("scoped", &[]).unwrap();
    module.queue_model_player_at_snapshot(ModelPlayerEvent::Added, p.clone());
    module.run("roster", &[]).unwrap();
    assert_eq!(p.kick_messages(), ["joined"]);
    let joined = ModelInstance::player("overlap", 42);
    module.set_model_players(vec![joined.clone()]);
    module.queue_model_player_at_snapshot(ModelPlayerEvent::Added, joined);
    assert_eq!(module.run("queued_joins", &[]).unwrap(), Value::Int(84));
    module.set_model_players(vec![]);
    assert_eq!(module.run("present", &[h]).unwrap(), Value::Bool(false));
    assert!(module
        .run(
            "id",
            &[Value::Engine(ModelInstance::player("bad", MAX_INT + 1))]
        )
        .is_err());
}

#[test]
fn shared_departure_marks_preserve_identity_and_prior_snapshots() {
    let dir = project("server", SOURCE);
    let module = compile_input(dir.path()).ok().unwrap();
    let first = ModelInstance::player("old", 17);
    let next = ModelInstance::player("new", 17);
    module.set_model_players(vec![next.clone()]);
    let d = module.run("marks", &[]).unwrap();
    module.queue_model_player_at_snapshot(ModelPlayerEvent::Removing, first.clone());
    let saved = module.run("observed", std::slice::from_ref(&d)).unwrap();
    module.queue_model_player_at_snapshot(ModelPlayerEvent::Removing, next.clone());
    module.run("observed", std::slice::from_ref(&d)).unwrap();
    module.run("prune", std::slice::from_ref(&d)).unwrap();
    let (a, b) = (Value::Engine(first), Value::Engine(next));
    for (name, args, expected) in [
        ("member", [saved.clone(), a.clone()], true),
        ("member", [saved, b.clone()], false),
        ("marked", [d.clone(), a], false),
        ("marked", [d, b], true),
    ] {
        assert_eq!(module.run(name, &args).unwrap(), Value::Bool(expected));
    }
    let counter = module.run("counter", &[]).unwrap();
    module.run("increment_task", std::slice::from_ref(&counter)).unwrap();
    assert_eq!(
        module.run("count", std::slice::from_ref(&counter)).unwrap(),
        Value::Int(8)
    );
    module
        .run("reset", &[counter.clone(), Value::Int(MAX_INT)])
        .unwrap();
    assert!(module.run("increment", std::slice::from_ref(&counter)).is_err());
    assert!(module.run("rollback", std::slice::from_ref(&counter)).is_err());
    assert_eq!(
        module.run("count", &[counter]).unwrap(),
        Value::Int(MAX_INT)
    );
}

#[test]
fn standalone_host_exchanges_player_identity() {
    let dir = tempfile::tempdir().unwrap();
    let ledger = "record Credit { player: Player, target: Model }
        pub fn credit(player: Player, target: Model) -> Credit { Credit { player, target } }
        pub fn recipient(c: Credit) -> Player { c.player }
        pub fn matches(a: Credit, b: Credit) -> bool {
            a.player == b.player && a.target == b.target
        }";
    let record_only = "record Credit { player: Player }
        pub fn same(a: Credit, b: Credit) -> bool { a.player == b.player }";
    for (name, source) in [("ledger", ledger), ("record_only", record_only)] {
        let module = pristine::compile(source).unwrap();
        let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
        luau_analyze::check(name, &code);
        fs::write(dir.path().join(format!("{name}.luau")), code).unwrap();
    }
    fs::write(dir.path().join("run.luau"), include_str!("fixtures/bindings/ledger_host.luau")).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path()).args(["run", "run.luau"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn generated_server_place_receives_real_adapter_calls_from_fake_players() {
    let source = format!("use credit::payee;\n{SOURCE}\npub fn linkedPlayer(p: Player, m: Model) -> Player {{ payee(p, m) }}");
    let dir = project("server", &source);
    let root = dir.path();
    fs::create_dir_all(root.join("credit/src")).unwrap();
    fs::write(root.join("credit/src/lib.pr"),
        "record Credit { player: Player, target: Model }
         pub fn payee(p: Player, m: Model) -> Player {
             let hit = Credit { player: p, target: m }
             hit.player
         }").unwrap();
    fs::write(root.join("credit/pristine.toml"), "[crate]\nname='credit'\nversion='0.1.0'\nrealm='shared'\ncapabilities=[]\n").unwrap();
    let manifest = root.join("pristine.toml");
    let contents = fs::read_to_string(&manifest).unwrap();
    fs::write(manifest, format!("{contents}[dependencies]\ncredit={{path='credit'}}\n")).unwrap();
    fs::write(root.join("scene.project.json"), r#"{"name":"Players","tree":{"$className":"DataModel","ServerScriptService":{"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}},"ReplicatedStorage":{"Credit":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module credit"}}},"ServerStorage":{"App":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module game"}}}}}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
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
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = fs::read_to_string(root.join("output.rbxlx")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for (i, node) in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
        .enumerate()
    {
        let code = node.text().unwrap().replacen(
            "--!strict\n",
            "--!strict\nlocal game: any, task: any, warn: any, require: any = nil, nil, nil, nil\n",
            1,
        );
        luau_analyze::check(&format!("players_{i}"), &code);
    }
    fs::write(
        root.join("run.luau"),
        include_str!("fixtures/bindings/players.luau"),
    )
    .unwrap();
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    for level in ["0", "1", "2"] {
        let out = Command::new(&lune)
            .current_dir(root)
            .args(["run", "run.luau", level])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "optimization {level}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn shared_state_rejects_owners_and_effectful_transforms() {
    for (source, reason) in [
        ("resource Ticket { deinit {} } fn f(a: atom<Option<Ticket>>) {}", "copyable"),
        ("resource record Marker { n: int } fn f(a: atom<Marker>) {}", "copyable"),
        ("record R { state: Option<Receiver<int>> } fn f(a: atom<Array<R>>) {}", "copyable"),
        ("fn f<T>(x: T) uses writes { let a = atom(x) }", "copyable"),
        ("fn f<T>(a: atom<T>) {}", "copyable"),
        ("fn f(a: atom<fn(int) -> int>) {}", "copyable"),
        ("fn f(a: atom<int>) -> int { a.get() }", "reads"),
        ("fn f(a: atom<int>) { a.set(1) }", "writes"),
        ("fn f(a: atom<int>) uses reads, writes { a.update(|n| a.get()) }", "reads"),
        ("fn read() -> int uses yields { 1 } fn f(a: atom<int>) uses writes, yields { a.update(|n| read()) }", "yields"),
        ("fn f(a: atom<int>) uses writes { a.update(|n| { a.set(n) n }) }", "writes"),
        ("fn f(a: atom<int>) uses writes { var x = 1 a.update(|n| x) }", "mutable place"),
        ("fn f(a: atom<int>) uses writes { a.update(|n| false) }", "expected"),
    ] {
        let dir = project("server", source);
        let out = Command::new(env!("CARGO_BIN_EXE_pristine")).arg("check").arg(dir.path()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(reason), "{source}: {err}");
    }
}

#[test]
fn character_proof_requires_the_same_pair_and_a_fresh_callback_guard() {
    let signature = "fn swapP(x: inout Player, next: Player) { x = next } fn swapH(x: inout Model, next: Model) { x = next }";
    for body in [
        "p = other", "h = next", "swapP(inout p, other)", "swapH(inout h, next)",
        "Engine.kick(p, \"test\")",
    ] {
        let source = format!("{signature} fn f(player: Player, other: Player, model: Model, next: Model) uses reads, writes {{ var p = player var h = model if Engine.currentCharacter(p, h) {{ {body} Engine.renameCharacter(p, h, \"stale\") }} else {{ () }} }}");
        let dir = project("server", &source);
        let out = Command::new(env!("CARGO_BIN_EXE_pristine")).arg("check").arg(dir.path()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains("fresh Engine.currentCharacter"), "{source}: {err}");
    }
    for (body, allowed) in [
        ("Engine.renameCharacter(p, h, \"stale\")", false),
        ("if Engine.currentCharacter(p, h) { Engine.renameCharacter(p, h, \"current\") } else { () }", true),
    ] {
        let source = format!("fn f(a: AppScope, p: Player, h: Model) uses reads, writes {{ if Engine.currentCharacter(p, h) {{ Engine.playerAdded(a, |joined| {{ {body} }}) }} else {{ () }} }}");
        let dir = project("server", &source);
        let out = Command::new(env!("CARGO_BIN_EXE_pristine")).arg("check").arg(dir.path()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.success(), allowed, "{source}: {err}");
        if !allowed { assert!(err.contains("fresh Engine.currentCharacter"), "{err}"); }
    }
}
