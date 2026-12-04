#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::{fs, path::Path, process::Command};

const ATOM: &str = include_str!("fixtures/serve/atom.pr");
const DURABLE: &str = include_str!("fixtures/serve/durable.pr");
const SCHEMA: &str = "remote BuyItem { request: { id: string, item: int } limits: { depth: 1, elements: 2, bytes: 64, rate: 100 per 10 s } }";

fn package(path: &Path, name: &str, realm: &str, caps: &str, extra: &str, source: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
    fs::write(path.join("pristine.toml"), format!("[crate]\nname='{name}'\nversion='1.0.0'\nrealm='{realm}'\ncapabilities=[{caps}]\n{extra}")).unwrap();
}

fn fixture(dir: &Path, source: &str, realm: &str, caps: &str) {
    package(&dir.join("schema"), "schema", "shared", "", "", SCHEMA);
    let deps = "[dependencies]\nschema={path='schema'}";
    let store = if source.contains("store: accounts") {
        "\n[store]\nschema='accounts.json'"
    } else {
        ""
    };
    package(
        dir,
        "server",
        realm,
        caps,
        &format!("{deps}{store}"),
        source,
    );
    fs::write(dir.join("accounts.json"), r#"{
        "schema":"accounts","version":1,"initial":"initial","transition":"purchase","migrations":{},
        "ids":{"Account.coins":1,"Account.count":2,"Account.receipts":3,"Receipt.item":1,"Receipt.outcome":2}
    }"#).unwrap();
    fs::write(dir.join("place.project.json"), r#"{"name":"Shop","tree":{"$className":"DataModel",
        "ServerScriptService":{"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}},
            "Shop":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module server"}}},
        "ReplicatedStorage":{"Schema":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module schema"}},
            "Remotes":{"$className":"Folder","BuyItem":{"$className":"RemoteEvent"}}}}}"#).unwrap();
}

fn rejected(dir: &Path) -> String {
    use pristine::project::{compile_input, InputError};
    match compile_input(dir) {
        Err(InputError::Source(e)) => e.message,
        Err(InputError::Load(e)) => e,
        _ => panic!("expected rejection"),
    }
}

#[test]
fn rejects_unauthorized_or_mistyped_bindings() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for (realm, caps, source, expected) in [
        ("client", "'writes','remotes'", ATOM.into(), "server root"),
        ("client", "'remotes'", "use schema::BuyItem; pub fn send(req: BuyItem.Request) uses io(remotes) { BuyItem.send(req, 12) }".into(), ")"),
        ("server", "'writes'", ATOM.into(), "remotes"),
        (
            "server",
            "'writes','remotes'",
            ATOM.replace(
                "fn commit(p: Purchase, s: inout Shop) {",
                "fn commit(p: Purchase, s: inout Shop) uses writes {",
            ),
            "effect",
        ),
        (
            "server",
            "'writes','remotes'",
            ATOM.replace("req: BuyItem.Request", "req: Purchase"),
            "expected authorize",
        ),
        (
            "server",
            "'writes','remotes'",
            ATOM.replace(
                "coins: Map<int,int>,",
                "saved: Option<Purchase>, coins: Map<int,int>,",
            )
            .replace("Shop { coins: Map()", "Shop { saved: None, coins: Map()"),
            "serve grant",
        ),
        ("server", "'remotes','yields','datastore'", DURABLE.replace("sender.user_id", "req.id"), "sender"),
        ("server", "'remotes','yields'", DURABLE.to_owned(), "datastore"),
        (
            "server",
            "'remotes','yields','datastore'",
            format!("{}\npub fn different(a: Account, req: BuyItem.Request) -> (Option<Account>, int) {{ purchase(a, req) }}", DURABLE.replace("transition: purchase", "transition: different")),
            "match schema",
        ),
    ] {
        fixture(dir, &source, realm, caps);
        let err = rejected(dir);
        assert!(err.contains(expected), "{err}: expected {expected}");
    }
}

#[test]
fn grants_and_reserved_callbacks_cannot_escape_the_atom_transition() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let escapes = [
        ("pub type Saved = Purchase;", "serve grant"),
        ("record Envelope { saved: Option<Purchase> }", "serve grant"),
        ("signal leaked:fn(Purchase) in no_yield; fn listen()->Connection uses writes { leaked.connect(|unused| {}) }", "serve grant"),
        ("pub fn reserve(sender:int, req:BuyItem.Request, s:Shop) -> Result<Purchase,Deny> { authorize(sender,req,s) }\n          pub fn apply_later(p:Purchase,s:inout Shop) { commit(p,inout s) }", "serve grant"),
        ("pub fn apply_later(p:Purchase,s:inout Shop) { commit(p,inout s) }", "serve grant"),
        ("record Envelope { saved: Option<Array<Purchase>> }\n          fn unwrap(later: Envelope) -> bool { true }", "serve grant"),
        ("type Later = fn(Purchase) -> int; fn keep(f: Later) -> Later { f }", "serve grant"),
        ("fn fake() -> int { let p = Purchase { buyer: 11, item: 1, id: \"x\" }; p.item }", "serve grant"),
        ("fn get_auth() -> int { let saved = authorize; 1 }", "only by the generated receiver"),
        ("fn wrap(sender:int, req:BuyItem.Request, s:Shop) -> bool { let result = authorize(sender,req,s); true }", "only by the generated receiver"),
        ("pub fn keep_commit() -> int { let saved = commit; 1 }", "only by the generated receiver"),
    ];
    for (extra, expected) in escapes {
        fixture(
            dir,
            &format!("{ATOM}\n{extra}"),
            "server",
            "'writes','remotes'",
        );
        let err = rejected(dir);
        assert!(err.contains(expected), "{extra}: {err}");
    }
    fixture(
        dir,
        &ATOM.replace("record Purchase", "pub record Purchase"),
        "server",
        "'writes','remotes'",
    );
    assert!(rejected(dir).contains("serve grant"));
    for name in ["authorize", "commit"] {
        fixture(
            dir,
            &ATOM.replace(&format!("fn {name}("), &format!("pub fn {name}(")),
            "server",
            "'writes','remotes'",
        );
        assert!(rejected(dir).contains("must be private"));
    }
}

#[test]
fn rejects_missing_or_wrong_class_event_in_checked_place() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fixture(dir, ATOM, "server", "'writes','remotes'");
    let project = dir.join("place.project.json");
    let place = fs::read_to_string(&project).unwrap();
    for invalid in [
        place.replace("RemoteEvent", "Folder"),
        place.replace("BuyItem", "OtherItem"),
    ] {
        fs::write(&project, invalid).unwrap();
        let err = pristine::placement::build(dir, &project, None);
        assert!(
            matches!(err, Err(pristine::project::InputError::Load(s)) if s.contains("serve BuyItem"))
        );
    }
}

#[test]
fn generated_server_receivers() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for (mode, source, caps) in [
        ("atom", ATOM, "'writes','remotes'"),
        ("durable", DURABLE, "'remotes','datastore','yields'"),
    ] {
        fixture(dir, source, "server", caps);
        let path = dir.join(format!("{mode}.rbxlx"));
        pristine::placement::build(dir, &dir.join("place.project.json"), Some(&path))
            .unwrap_or_else(|e| match e {
                pristine::project::InputError::Load(s) => panic!("{s}"),
                pristine::project::InputError::Source(d) => panic!("{d:?}"),
                _ => panic!("verification error"),
            });
        let xml = fs::read_to_string(path).unwrap();
        let tree = roxmltree::Document::parse(&xml).unwrap();
        for n in tree
            .descendants()
            .filter(|n| n.attribute("name") == Some("Source"))
        {
            let code = n.text().unwrap().replacen(
                "--!strict\n",
                "--!strict\nlocal game:any, task:any, warn:any, require:any = nil,nil,nil,nil\n",
                1,
            );
            luau_analyze::check(mode, &code);
        }
    }
    package(&dir.join("client"),"client","client","'remotes'","[dependencies]\nschema={path='../schema'}",
        "use schema::BuyItem; pub fn send(id:string,item:int) uses io(remotes) { BuyItem.send(BuyItem.Request {id,item}) }");
    let module = pristine::project::compile_input(&dir.join("client"))
        .ok()
        .unwrap();
    fs::write(
        dir.join("client.luau"),
        module.emit(pristine::EmitTarget::Module, None).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.join("runner.luau"),
        include_str!("fixtures/serve/place.luau"),
    )
    .unwrap();
    let run = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir)
        .args(["run", "runner.luau"])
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
fn cli_certifies_only_the_linked_transition() {
    fn cli(command: &str, paths: &[&Path]) -> (bool, serde_json::Value) {
        let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg(command)
            .args(paths)
            .arg("--json")
            .env("PRISTINE_PROOF_CACHE", "off")
            .output()
            .unwrap();
        let data = if run.status.success() {
            &run.stdout
        } else {
            &run.stderr
        };
        (
            run.status.success(),
            serde_json::from_slice(data)
                .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(data))),
        )
    }
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    let a = old.path();
    let b = new.path();
    fixture(a, ATOM, "server", "'remotes','writes'");
    let (ok, reports) = cli("verify", &[a]);
    assert!(ok, "{reports:#}");
    let proof = &reports[0]["endpoint"];
    assert_eq!(proof["transition_status"], "proved");
    assert_eq!(proof["ensures"].as_array().unwrap().len(), 4);
    assert_eq!(proof["schema"]["source"]["file"], "schema/src/lib.pr");
    assert_eq!(proof["clause_helpers"].as_object().unwrap().len(), 2);
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transactions/purchase.pr");
    assert!(cli("verify", &[&sample]).0);
    assert_eq!(
        cli("guarantees", &[&sample]).1["endpoints"],
        serde_json::json!({})
    );
    let summary = cli("guarantees", &[a]).1;
    assert_eq!(&summary["endpoints"]["BuyItem"], proof);
    for clause in proof["ensures"].as_array().unwrap() {
        let source = &clause["source"];
        let text = &ATOM
            [source["start"].as_u64().unwrap() as usize..source["end"].as_u64().unwrap() as usize];
        assert!(!text.is_empty() && text.contains("=="));
    }
    fixture(b, &format!("\n\n{ATOM}"), "server", "'remotes','writes'");
    assert_eq!(
        cli("guarantee-diff", &[a, b]).1["changes"],
        serde_json::json!([])
    );
    fixture(
        b,
        &ATOM
            .replace("authorize: authorize", "authorize: state")
            .replace("fn authorize(", "fn state(")
            .replace("commit: commit", "commit: grant")
            .replace("fn commit(", "fn grant("),
        "server",
        "'remotes','writes'",
    );
    assert!(cli("verify", &[b]).0);
    for body in [
        ATOM.replace("req.item > 2", "req.item >= 2"),
        ATOM.replace("coins >= 4", "coins > 4"),
        ATOM.replace("s.coins[p.buyer] ?? 0) - 4", "s.coins[p.buyer] ?? 0) - 3"),
    ] {
        fixture(b, &body, "server", "'remotes','writes'");
        let (ok, reports) = cli("verify", &[b]);
        assert!(
            !ok && reports[0]["endpoint"]["transition_status"] == "refuted",
            "{reports}"
        );
        let diff = cli("guarantee-diff", &[a, b]).1;
        assert_eq!(
            diff["compatibility"]["serve BuyItem"]["status"],
            "unestablished"
        );
    }
    fixture(
        b,
        &ATOM.replace("next.set(key, value)", "next.set(key, value + 0)"),
        "server",
        "'remotes','writes'",
    );
    let diff = cli("guarantee-diff", &[a, b]).1;
    assert_eq!(
        diff["compatibility"]["serve BuyItem"]["status"],
        "unestablished"
    );
    let plain = ATOM
        .lines()
        .filter(|l| !matches!(l.split_whitespace().next(), Some("requires" | "ensures")))
        .collect::<Vec<_>>()
        .join("\n");
    fixture(b, &plain, "server", "'remotes','writes'");
    assert_eq!(cli("verify", &[b]).1[0]["status"], "unestablished");
    let plain_summary = cli("guarantees", &[b]).1;
    assert_eq!(
        plain_summary["endpoints"]["BuyItem"]["ensures"],
        serde_json::json!([])
    );
    fixture(b, DURABLE, "server", "'remotes','yields','datastore'");
    let durable = cli("guarantees", &[b]).1;
    let endpoint = &durable["endpoints"]["BuyItem"];
    assert_eq!(endpoint["transition_status"], "unestablished");
    assert!(endpoint["publication"]
        .as_str()
        .unwrap()
        .contains("Confirmed"));
}
