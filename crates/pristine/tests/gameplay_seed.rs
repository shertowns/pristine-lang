#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use pristine::{project::compile_input, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = r#"
use random::seed_v1;
use random::next_v1;
pub fn draw() -> int uses io(entropy) {
    var stream = seed_v1(Engine.gameplaySeed())
    next_v1(inout stream)
}
"#;
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rng = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std/random");
    fs::create_dir_all(root.join("random/src")).unwrap();
    for file in ["pristine.toml", "src/lib.pr"] {
        fs::copy(rng.join(file), root.join("random").join(file)).unwrap();
    }
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("pristine.toml"),"[crate]\nname='islands'\nversion='1.0.0'\nrealm='server'\ncapabilities=['entropy']\n[dependencies]\nrandom={path='random'}\n").unwrap();
    fs::write(root.join("src/lib.pr"), SOURCE).unwrap();
    dir
}

#[test]
fn host_entropy_is_explicit_and_reference_draws_replay() {
    let dir = fixture();
    let module = compile_input(dir.path()).ok().unwrap();
    assert!(module.run("draw", &[]).is_err());
    assert!(module.queue_model_gameplay_seed(0).is_err());
    for seed in [1, 2, 1] {
        module.queue_model_gameplay_seed(seed).unwrap();
    }
    for expected in [48271, 96542, 48271] {
        assert_eq!(module.run("draw", &[]).unwrap(), Value::Int(expected));
    }
    assert!(module.run("draw", &[]).is_err());
    for (source, cap, reason) in [
        (SOURCE.replace(" uses io(entropy)", ""), true, "io(entropy)"),
        (SOURCE.into(), false, "entropy"),
        (
            SOURCE.replace("gameplaySeed()", "gameplaySeed(1)"),
            true,
            "argument",
        ),
    ] {
        let dir = fixture();
        let p = dir.path().join("pristine.toml");
        if !cap {
            fs::write(&p, fs::read_to_string(&p).unwrap().replace("'entropy'", "")).unwrap();
        }
        fs::write(dir.path().join("src/lib.pr"), source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("check")
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(reason),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
#[test]
fn built_server_uses_unseeded_random_and_checks_host_results() {
    let dir = fixture();
    let root = dir.path();
    fs::write(root.join("world.project.json"),r#"{"name":"Seed","tree":{"$className":"DataModel","ServerStorage":{"Islands":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module islands"}}},"ReplicatedStorage":{"RandomLib":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module random"}}},"ServerScriptService":{"Boot":{"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}}}}"#).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([
            "build",
            ".",
            "--rojo",
            "world.project.json",
            "-o",
            "world.rbxlx",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = fs::read_to_string(root.join("world.rbxlx")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for n in doc
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
    {
        luau_analyze::check(
            "entropy",
            &n.text().unwrap().replacen(
                "--!strict\n",
                "--!strict\nlocal game:any,task:any,require:any,warn:any=nil,nil,nil,nil\n",
                1,
            ),
        );
    }
    fs::write(
        root.join("seed.luau"),
        include_str!("fixtures/spatial/seed.luau"),
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let out = Command::new(lune)
        .current_dir(root)
        .args(["run", "seed.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
