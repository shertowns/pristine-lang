#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/decoders/daily.pr");

#[test]
fn legacy_luau_data_becomes_checked_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cli = env!("CARGO_BIN_EXE_pristine");
    for package in [false, true] {
        let input = if package {
            fs::create_dir(dir.path().join("src")).unwrap();
            fs::write(dir.path().join("src/lib.pr"), SOURCE).unwrap();
            fs::write(
                dir.path().join("pristine.toml"),
                "[crate]\nname='daily'\nversion='1.0.0'\nrealm='shared'\ncapabilities=[]\n",
            )
            .unwrap();
            "."
        } else {
            fs::write(dir.path().join("daily.pr"), SOURCE).unwrap();
            "daily.pr"
        };
        let emitted = Command::new(cli)
            .args(["emit", input, "-o", "module.luau"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            emitted.status.success(),
            "{}",
            String::from_utf8_lossy(&emitted.stderr)
        );
        luau_analyze::check(
            "host-decoder",
            &fs::read_to_string(dir.path().join("module.luau")).unwrap(),
        );
        fs::write(
            dir.path().join("test.luau"),
            include_str!("fixtures/decoders/daily.luau"),
        )
        .unwrap();
        let run = Command::new(root.join("tools/.bin/lune"))
            .args(["run", "test.luau"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }
}

#[test]
fn host_decoders_are_explicit_data_only_exports() {
    for source in [
        "record Tree { children: Array<Tree> } pub decoder tree: Tree;",
        "opaque record Secret {} pub decoder decode: Secret;",
        "record Outer { secret: Connection } pub decoder decode: Array<Outer>;",
        "pub decoder decode: AppScope;",
        "pub decoder decode: Map<int,int>;",
        "pub decoder decode: Map<string,Connection>;",
        "record Tree { children: Map<string,Tree> } pub decoder tree: Tree;",
        "pub decoder decode: int max_entries 3;",
        "pub decoder decode: Map<string,int> max_entries -1;",
        "pub decoder decode: Map<string,int> max_entries 4294967296;",
        "pub decoder decode: int; pub fn decode() -> int { 1 }",
        "pub decoder decode: int; pub decoder decode: bool;",
        "pub const x: int = 1; pub decoder x: int;",
        "decoder decode: int;",
    ] {
        assert!(pristine::compile(source).is_err(), "{source}");
    }
}
