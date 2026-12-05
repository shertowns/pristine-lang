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

fn emit(path: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("emit")
        .arg(path)
        .output()
        .unwrap()
}

fn emitted(path: &Path) -> Vec<u8> {
    let output = emit(path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn imported_decoder_limit_emits_the_same_bound_as_its_literal() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir_all(root.join("limits/src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nlimits={path='limits'}\n",
    )
    .unwrap();
    fs::write(
        root.join("limits/pristine.toml"),
        "[crate]\nname='limits'\nversion='1.0.0'\n",
    )
    .unwrap();
    let provider = root.join("limits/src/lib.pr");
    let consumer = root.join("src/lib.pr");
    let limit = "const LIMIT: u32 = 4294967295;";
    fs::write(&provider, format!("pub {limit}")).unwrap();
    let source = "use limits::LIMIT; pub decoder decode: Map<string,int> max_entries LIMIT;";
    fs::write(&consumer, source).unwrap();
    let named = emitted(root);
    fs::write(
        &consumer,
        source.replace("max_entries LIMIT", "max_entries 4294967295"),
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(named).unwrap(),
        String::from_utf8(emitted(root)).unwrap()
    );

    fs::write(&consumer, source).unwrap();
    fs::write(&provider, limit).unwrap();
    let private = emit(root);
    assert!(!private.status.success());
    let diagnostic = String::from_utf8_lossy(&private.stderr);
    assert!(
        diagnostic.contains("private") && diagnostic.contains("LIMIT"),
        "{diagnostic}"
    );
}

#[test]
fn decoder_limit_rejects_invalid_constants_and_runtime_values() {
    for (declaration, bound, code, rejected) in [
        ("const LIMIT: int = -1;", "LIMIT", "E0240", "LIMIT"),
        ("const LIMIT: int = 4294967296;", "LIMIT", "E0240", "LIMIT"),
        ("const LIMIT: number = 2.0;", "LIMIT", "E0240", "LIMIT"),
        ("const LIMIT: bool = true;", "LIMIT", "E0240", "LIMIT"),
        ("", "MISSING", "E0204", "MISSING"),
        ("fn limit() -> int { 2 }", "limit", "E0204", "limit"),
        ("fn limit() -> int { 2 }", "limit()", "E0002", "("),
    ] {
        let source =
            format!("{declaration}\npub decoder decode: Map<string,int> max_entries {bound};");
        let err = pristine::compile(&source).err().expect("invalid bound accepted");
        assert_eq!(err.code, code, "{source}");
        assert_eq!(&source[err.span.start..err.span.end], rejected, "{source}");
    }
}

#[test]
fn decoder_normalizes_negative_zero_for_integers_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = dir.path();
    fs::write(
        path.join("zeros.pr"),
        r#"
        record Zeros { i: int, s: i32, u: u32, f: number, list: Array<int> }
        pub decoder decodeZeros: Zeros;
        pub fn intDivText(z: Zeros) -> string { number_text[z.i / 1] ?? "err" }
        pub fn floatText(z: Zeros) -> string { number_text[z.f] ?? "err" }
    "#,
    )
    .unwrap();
    let emitted = emitted(&path.join("zeros.pr"));
    let code = String::from_utf8(emitted).unwrap();
    luau_analyze::check("decoder-zeros", &code);
    fs::write(path.join("zeros.luau"), code).unwrap();
    fs::write(
        path.join("driver.luau"),
        r#"
        local api = require("./zeros")
        local z = assert(api.decodeZeros({ i = -0.0, s = -0.0, u = -0.0, f = -0.0, list = { -0.0 } }))
        assert(1 / z.f_i == math.huge)
        assert(1 / z.f_s == math.huge)
        assert(1 / z.f_u == math.huge)
        assert(1 / z.f_list[1] == math.huge)
        assert(1 / z.f_f == -math.huge)
        assert(api.intDivText(z) == "0.0000000000000000e0")
        assert(api.floatText(z) == "-0.0000000000000000e0")
    "#,
    )
    .unwrap();
    let run = Command::new(root.join("tools/.bin/lune"))
        .args(["run", "driver.luau"])
        .current_dir(path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
