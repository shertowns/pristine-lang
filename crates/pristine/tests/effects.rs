#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn cli(path: &Path, command: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn rejected(output: Output, file: &Path, source: &str, token: &str, code: &str, message: &str) {
    assert!(!output.status.success());
    let json: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(json["file"], file.canonicalize().unwrap().to_str().unwrap());
    assert_eq!(json["code"], code);
    assert_eq!(json["message"], message);
    let at = source.rfind(token).unwrap();
    assert_eq!(json["span"]["start"], at);
    assert_eq!(json["span"]["end"], at + token.len());
}

#[test]
fn contracts_reject_at_the_source_token() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().canonicalize().unwrap().join("input.pr");
    for (source, token, code, message) in [
        (
            "fn read()->int uses reads {1} fn x()->int {read()}",
            "read",
            "E0222",
            "call requires undeclared effect 'reads'",
        ),
        (
            "fn read()->int uses io(http) {1} fn x()->int uses reads {read()}",
            "read",
            "E0222",
            "call requires undeclared effect 'io(http)'",
        ),
        (
            "fn f()->int uses yields in frame {0}",
            "frame",
            "E0221",
            "frame context cannot suspend",
        ),
        (
            "fn f()->int uses awaits in no_yield {0}",
            "no_yield",
            "E0221",
            "no_yield context cannot suspend",
        ),
        (
            "fn work()->int in serial {1} fn x()->int in no_yield {work()}",
            "work",
            "E0222",
            "no_yield context cannot call a function guaranteed only for serial",
        ),
        (
            "fn work()->int in no_yield {1} fn x()->int in frame {work()}",
            "work",
            "E0222",
            "frame context cannot call a function guaranteed only for no_yield",
        ),
        (
            "fn work()->int uses writes {1} fn x()->int uses writes, fails {work()}",
            "work",
            "E0222",
            "effect 'writes' is forbidden in a failure context",
        ),
        (
            "fn work()->bool uses reads {true} fn x()->int uses reads requires work() {0}",
            "work",
            "E0222",
            "call requires undeclared effect 'reads'",
        ),
        (
            "fn f()->int uses io(unknown) {1}",
            "unknown",
            "E0220",
            "unknown io group",
        ),
        (
            "fn f()->int uses reads, reads {1}",
            "reads",
            "E0220",
            "duplicate effect 'reads'",
        ),
        (
            "fn f()->int {native()}",
            "native",
            "E0204",
            "unknown function 'native'",
        ),
    ] {
        fs::write(&file, source).unwrap();
        rejected(
            cli(&file, "check", &["--json"]),
            &file,
            source,
            token,
            code,
            message,
        );
    }
}

fn package(path: &Path, name: &str, caps: &str, deps: &str, source: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(
        path.join("pristine.toml"),
        format!("[crate]\nname='{name}'\nversion='1.0.0'\n{caps}\n[dependencies]\n{deps}"),
    )
    .unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
}

#[test]
fn path_packages_keep_invocation_and_transitive_authority_separate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let leaf = root.join("leaf");
    let middle = root.join("middle");
    package(&leaf, "leaf", "capabilities=['reads','fails','datastore']", "",
        "fn ratio(x:int)->int uses fails {div_floor[12,x]} pub fn fetch<T>(x:T)->T uses reads, io(datastore) in frame {x} pub fn safe()->int {ratio[2] ?? 0}");
    package(&middle, "middle", "capabilities=['reads','fails','datastore']", "leaf={path='../leaf'}",
        "use leaf::fetch; use leaf::safe; pub fn middle()->int uses reads, io(datastore) in frame {fetch<int>(safe())}");
    let src = "use middle::middle; pub fn entry()->int uses reads, io(datastore) in no_yield {middle()} test \"run\" {assert entry()==6}";
    let write_root = |caps| package(root, "consumer", caps, "middle={path='middle'}", src);
    for (caps, missing) in [
        ("capabilities=['reads','fails']", "datastore"),
        ("capabilities=['reads','datastore']", "fails"),
    ] {
        write_root(caps);
        let file = root.join("src/lib.pr");
        let out = cli(root, "check", &["--json"]);
        // Only the declaration is named in this fixture's failure diagnostic.
        let declaration_only = src.split(" test").next().unwrap();
        rejected(
            out,
            &file,
            declaration_only,
            "entry",
            "E0223",
            &format!("crate lacks capability '{missing}'"),
        );
    }
    write_root("capabilities=['reads','datastore','fails']");
    success(cli(root, "check", &[]));
    assert_eq!(success(cli(root, "run", &["entry"])), "6\n");
    assert_eq!(success(cli(root, "test", &[])), "1 tests passed\n");
    luau_analyze::check("effects", &success(cli(root, "emit", &[])));
    assert_eq!(
        success(cli(root, "run", &["entry", "--backend", "lune"])),
        "6\n"
    );
}

#[test]
fn unused_import_grants_no_authority_and_legacy_packages_can_handle_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    package(
        &root.join("dep"),
        "dep",
        "capabilities=['http']",
        "",
        "pub fn request()->int uses io(http) {1}",
    );
    package(root, "root", "", "dep={path='dep'}",
        "use dep::request; fn quotient()->int uses fails {div_floor[12,2]} pub fn entry()->int {quotient[] ?? 0}");
    assert_eq!(success(cli(root, "run", &["entry"])), "6\n");
}

#[test]
fn test_calls_charge_authority_and_awaits_needs_a_shutdown_entry() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    package(
        &root.join("dep"),
        "dep",
        "capabilities=['http']",
        "",
        "pub fn request()->int uses io(http) {1}",
    );
    let test_source = "use dep::request; test \"remote\" {assert request()==1}";
    package(
        root,
        "root",
        "capabilities=[]",
        "dep={path='dep'}",
        test_source,
    );
    rejected(
        cli(root, "check", &["--json"]),
        &root.join("src/lib.pr"),
        test_source,
        "\"remote\"",
        "E0223",
        "crate lacks capability 'http'",
    );

    let source = "pub fn wait()->int uses awaits {1}";
    package(root, "root", "capabilities=['awaits']", "", source);
    success(cli(root, "check", &[]));
    for backend in ["reference", "lune"] {
        let out = cli(root, "run", &["wait", "--backend", backend]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("awaits requires a BindToClose handler")
        );
    }
}
