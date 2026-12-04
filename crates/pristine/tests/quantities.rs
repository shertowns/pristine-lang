#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli(path: &Path, cmd: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(cmd)
        .arg(path)
        .args(args)
        .output()
        .unwrap()
}

fn good(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn lune(path: &Path, driver: &str) {
    fs::write(path.join("driver.luau"), driver).unwrap();
    let bin = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    good(
        Command::new(bin)
            .current_dir(path)
            .args(["run", "driver.luau"])
            .output()
            .unwrap(),
    );
}

fn package(path: &Path, manifest: &str, source: &str) {
    fs::create_dir_all(path.join("src")).unwrap();
    fs::write(path.join("pristine.toml"), manifest).unwrap();
    fs::write(path.join("src/lib.pr"), source).unwrap();
}

#[test]
fn separate_crates_casts_units_and_exported_callables() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    package(
        &root.join("physics"),
        "[crate]\nname='physics'\nversion='1.0.0'\n",
        include_str!("fixtures/quantities/physics.pr"),
    );
    package(
        &root.join("verified"),
        "[crate]\nname='verified'\nversion='1.0.0'\nverify=true\n[dependencies]\nphysics={path='../physics'}\n",
        "use physics::Health; pub fn checked(x:Health)->Health ensures result == x { x }",
    );
    package(
        root,
        "[crate]\nname='app'\nversion='1.0.0'\n[dependencies]\nphysics={path='physics'}\nverified={path='verified'}\n",
        include_str!("fixtures/quantities/app.pr"),
    );
    good(cli(root, "check", &[]));
    good(cli(root, "test", &[]));
    for level in ["0", "1", "2"] {
        good(cli(
            root,
            "test",
            &["--backend", "lune", "--optimize", level],
        ));
    }
    for value in ["-5e-324", "1000.0000000000001", "NaN", "inf"] {
        let out = cli(root, "run", &["bounded", value]);
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("E0301"), "{err}");
    }
    let overflow = cli(root, "run", &["velocity", "1.7976931348623157e308", "0.5"]);
    assert!(!overflow.status.success());
    assert!(String::from_utf8_lossy(&overflow.stderr).contains("R0001"));
    let source = good(cli(root, "emit", &[]));
    luau_analyze::check("quantities", &source);
    assert!(!source.contains("number<") && !source.contains("where 0"));
    fs::write(root.join("api.luau"), source).unwrap();
    lune(root, include_str!("fixtures/quantities/boundaries.luau"));

    // Type erasure in the provider's Luau ABI must never affect its imported signature.
    let path = root.join("src/lib.pr");
    for (reject, control, token, code) in [
        ("use physics::distance; use physics::Time; fn bad(t:Time) { let d = distance((t), t) }",
         "use physics::distance; use physics::Time; fn bad(t:Time) { let d = distance(1, t) }",
         "(t)", "E0201"),
        ("use physics::callback; fn bad()->fn(number)->number { callback() }",
         "use physics::Health; use physics::callback; fn bad()->fn(Health)->Health { callback() }",
         "callback()", "E0224"),
    ] {
        fs::write(&path, reject).unwrap();
        let out = cli(root, "check", &["--json"]);
        assert!(!out.status.success());
        let d: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        let start = reject.rfind(token).unwrap();
        assert_eq!(d["code"], code);
        assert_eq!(d["file"], path.canonicalize().unwrap().to_str().unwrap());
        assert_eq!(d["span"]["start"], start);
        assert_eq!(d["span"]["end"], start + token.len());
        fs::write(&path, control).unwrap();
        good(cli(root, "check", &[]));
    }
}

#[test]
fn checked_dimension_exponents() {
    let unit = std::iter::repeat_n("studs", 127)
        .collect::<Vec<_>>()
        .join("*");
    let source = format!(
        "type Huge=number<{unit}>\nfn overflow(a:Huge,b:number<studs>)->number {{ a * b }}"
    );
    let diagnostic = pristine::compile(&source).err().unwrap();
    assert_eq!(diagnostic.code, "E0201");
    assert_eq!(&source[diagnostic.span.start..diagnostic.span.end], "a * b");
    let control = source.replace("b:number<studs>)->number", "b:number)->Huge");
    pristine::compile(&control).unwrap();
}

#[test]
fn reviewed_native_result_checked_at_the_return() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let source = "type Health=number where 0 <= self && self <= 1000\n\
        type HP=Health\nnative fn read(code:int)->HP;\n\
        pub fn probe(code:int)->bool { let h = read(code) true }";
    package(
        root,
        "[crate]\nname='quantities'\nversion='1.0.0'\nrealm='server'\n",
        source,
    );
    let native = "return {read=function(code: number): any return if code == 6 then '5' else ({1000, -5e-324, 1000.0000000000001, math.huge, 0/0})[code] end}";
    fs::write(root.join("bridge.luau"), native).unwrap();
    let digest = |text: &str| format!("{:x}", Sha256::digest(text));
    let review = json!({".":{
        "interface_sha256": digest(source),
        "modules":[{"path":"bridge.luau","sha256":digest(native),"init_authority":[],"imports":{}}]
    }});
    fs::write(root.join("native-review.json"), review.to_string()).unwrap();
    let project = include_str!("../../../examples/player-sessions/sessions.project.json")
        .replace("pristine:module sessions", "pristine:module quantities");
    let reference = cli(root, "run", &["probe", "1"]);
    assert!(!reference.status.success());
    assert!(String::from_utf8_lossy(&reference.stderr).contains("E0240"));
    let rojo = root.join("quantities.project.json");
    fs::write(&rojo, project).unwrap();
    let place = root.join("quantities.rbxlx");
    good(cli(
        root,
        "build",
        &[
            "--rojo",
            rojo.to_str().unwrap(),
            "-o",
            place.to_str().unwrap(),
        ],
    ));
    let xml = fs::read_to_string(place).unwrap();
    let document = roxmltree::Document::parse(&xml).unwrap();
    let code = document
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
        .filter_map(|n| n.text())
        .find(|s| s.contains("native_factories"))
        .unwrap();
    luau_analyze::check(
        "native_quantity",
        &code.replacen(
            "--!strict\n",
            "--!strict\nlocal game:any,task:any,require:any,warn:any=nil,nil,nil,nil\n",
            1,
        ),
    );
    fs::write(root.join("api.luau"), code).unwrap();
    lune(
        root,
        r#"
local fs = require('@lune/fs')
local luau = require('@lune/luau')
local env = {game={BindToClose=function() end}, task={defer=function() end}, warn=print}
for level = 0, 2 do
    local code = luau.compile(fs.readFile('api.luau'), {optimizationLevel=level})
    local api = luau.load(code, {environment=env, injectGlobals=true})()
    assert(api.probe(1))
    for i=2,7 do
        local ok, err=pcall(api.probe, i)
        assert(not ok and string.find(tostring(err), 'invalid native result', 1, true), tostring(err))
    end
end
"#,
    );
}

#[test]
fn nested_refinements_are_checked_before_cli_execution() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bounds.pr");
    fs::write(&file, "type Percent = number where 0 <= self && self <= 100
        pub fn show(p: Result<Option<Percent>,Percent>) -> bool { true }").unwrap();
    for backend in ["reference", "lune"] {
        for arg in ["Ok(Some(100))", "Ok(None)", "Err(0)"] {
            assert_eq!(good(cli(&file, "run", &["show", arg, "--backend", backend])).trim(), "true");
        }
        for arg in ["Ok(Some(101))", "Err(-1)"] {
            let out = cli(&file, "run", &["show", arg, "--backend", backend]);
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains("E0301"));
        }
    }
}
