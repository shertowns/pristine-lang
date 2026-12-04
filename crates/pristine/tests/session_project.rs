#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const MOCK: &str = "../../crates/pristine/tests/fixtures/sessions/mock.luau";
const SOURCE: &str = include_str!("../../../examples/player-sessions/src/lib.pr");
const CANCEL: &str = include_str!("fixtures/sessions/cancel.pr");

fn catalog() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/player-sessions")
}

fn fixture(dir: &Path) -> PathBuf {
    let source = catalog();
    let path = dir.join("examples/player-sessions");
    fs::create_dir_all(path.join("src")).unwrap();
    fs::create_dir_all(path.join(MOCK).parent().unwrap()).unwrap();
    for file in [
        "pristine.toml",
        "native-review.json",
        "lease.luau",
        "offline_store.luau",
        "sessions.project.json",
        "src/lib.pr",
        MOCK,
    ] {
        fs::copy(source.join(file), path.join(file)).unwrap();
    }
    path
}

fn cli(path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(path)
        .args(args)
        .output()
        .unwrap()
}

fn good(out: Output) -> String {
    let logs = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{logs}");
    logs
}

fn reject(out: Output, reason: &str) {
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains(reason), "{err}");
}

fn review_source(path: &Path, source: &str) {
    let file = path.join("native-review.json");
    let mut review: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    review["."]["interface_sha256"] = format!("{:x}", Sha256::digest(source)).into();
    fs::write(file, review.to_string()).unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
}

#[test]
fn generated_player_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path());
    good(cli(&path, &["check", "."]));
    let supervised = SOURCE.replacen("fn init(", "fn start_sessions(", 1);
    review_source(&path, &format!("{supervised}{CANCEL}"));
    good(cli(
        &path,
        &[
            "build",
            ".",
            "--rojo",
            "sessions.project.json",
            "-o",
            "sessions.rbxlx",
        ],
    ));
    let place = fs::read_to_string(path.join("sessions.rbxlx")).unwrap();
    let xml = roxmltree::Document::parse(&place).unwrap();
    for (index, node) in xml
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
        .enumerate()
    {
        let source = node.text().unwrap().replacen(
            "--!strict\n",
            "--!strict\nlocal game:any,task:any,require:any,warn:any=nil,nil,nil,nil\n",
            1,
        );
        luau_analyze::check(&format!("sessions_{index}"), &source);
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("tools/.bin/lune"));
    let logs = good(
        Command::new(lune)
            .current_dir(&root)
            .arg("run")
            .arg("crates/pristine/tests/fixtures/sessions/source_decisions.luau")
            .arg(path.join("sessions.rbxlx"))
            .arg("supervised")
            .output()
            .unwrap(),
    );
    assert!(
        logs.contains("all generated player session schedules passed"),
        "{logs}"
    );
}

#[test]
fn native_admission_and_affinity() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path());
    fs::write(path.join("src/lib.pr"), format!("{SOURCE}\n")).unwrap();
    reject(
        cli(&path, &["check", "."]),
        "native interface digest mismatch",
    );
    for (tail, reason) in [
        ("fn fake() -> Watch { Watch {} }","opaque value requires native acquisition"),
        ("fn fake(w: Watch) -> bool uses yields, io(datastore) { save(w, 17) }","matching acquired token"),
        ("fn fake(w: Watch) -> Option<int> { read(w) }","undeclared effect"),
        ("fn fake() uses yields, io(datastore) { let lease = Lease.new() close(lease) }","opaque resource"),
        ("fn fake(id:int) -> bool uses yields, io(datastore) { save(id, 17) }","matching acquired token"),
        ("opaque resource Other { async close uses io(datastore) {} } fn fake(rx: OneshotReceiver<Other>) uses writes, yields, io(datastore) { let a = rx.finish() match a { Some(t) => { let ok = save(t, 3) }, None => {} }; }","matching acquired token"),
        ("fn fake(rx: OneshotReceiver<Lease>) uses writes, yields, io(datastore) { let a = rx.finish() match a { Some(t) => { let ok = save(t, 3) let again = save(t, 4) }, None => {} }; }","matching acquired token"),
    ] {
        review_source(&path,&format!("{SOURCE}\n{tail}"));
        reject(cli(&path,&["check","."]),reason);
    }
    review_source(&path, SOURCE);
    fs::write(path.join(MOCK), "return {}").unwrap();
    reject(cli(&path, &["check", "."]), "native digest mismatch");
}

#[test]
fn closed_modules_require_root_review_of_the_entire_graph() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path());
    let file = path.join("native-review.json");
    let original: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut effects = original.clone();
    effects["."]["modules"][0]["init_authority"] = serde_json::json!(["datastore"]);
    fs::write(&file, effects.to_string()).unwrap();
    reject(
        cli(&path, &["check", "."]),
        "effectful native initialization is unsupported",
    );
    let mut missing = original.clone();
    missing["."]["modules"][2]["imports"]
        .as_object_mut()
        .unwrap()
        .remove("./lease");
    fs::write(&file, missing.to_string()).unwrap();
    reject(cli(&path, &["check", "."]), "undeclared native dependency");
    for (body, reason) in [
        ("local fn = require\nreturn fn", "dynamic native load"),
        (
            "return game:GetService('DataStoreService')",
            "unsupported native global game",
        ),
    ] {
        let mut review = original.clone();
        review["."]["modules"][0]["sha256"] = format!("{:x}", Sha256::digest(body)).into();
        fs::write(&file, review.to_string()).unwrap();
        fs::write(path.join("lease.luau"), body).unwrap();
        reject(cli(&path, &["check", "."]), reason);
    }

    // Only the top-level project selects reviews, including for path dependencies.
    let outer = path.parent().unwrap();
    fs::create_dir(outer.join("src")).unwrap();
    fs::write(outer.join("src/lib.pr"), "fn start() {}").unwrap();
    fs::write(outer.join("pristine.toml"),"[crate]\nname='root'\nversion='1.0.0'\nrealm='server'\ncapabilities=['reads','writes','yields','datastore','awaits']\n[dependencies]\nsessions={path='player-sessions'}\n").unwrap();
    reject(cli(outer, &["check", "."]), "missing root native review");
}
