mod support;

use pristine::{project::compile_input, Value};
use std::fs;
use support::luau_analyze;

const SOURCE: &str = r#"
use random::seed;
use random::next;
pub fn draw() -> int uses io(entropy) {
    var stream = seed(Engine.gameplaySeed())
    next(inout stream)
}
"#;
fn fixture() -> tempfile::TempDir {
    let dir = support::temp_project(
        "[crate]\nname='islands'\nversion='1.0.0'\nrealm='server'\ncapabilities=['entropy']\n[dependencies]\nrandom={path='random'}\n",
        SOURCE,
    );
    let root = dir.path();
    let rng = support::repo().join("std/random");
    fs::create_dir_all(root.join("random/src")).unwrap();
    for file in ["pristine.toml", "src/lib.pr"] {
        fs::copy(rng.join(file), root.join("random").join(file)).unwrap();
    }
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
        let out = support::cli("check", dir.path(), &[]);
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
    support::assert_ok(support::cli_in(
        root,
        &[
            "build",
            ".",
            "--rojo",
            "world.project.json",
            "-o",
            "world.rbxlx",
        ],
    ));
    assert_eq!(
        luau_analyze::check_rbxlx("entropy", &root.join("world.rbxlx")),
        3
    );
    fs::write(
        root.join("seed.luau"),
        include_str!("fixtures/spatial/seed.luau"),
    )
    .unwrap();
    support::run_lune_in(root, "seed.luau", &[]);
}
