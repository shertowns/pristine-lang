#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn success(out: Output) {
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn server_analytics_records_typed_events_offline() {
    use pristine::{ModelInstance, Value};
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("src")).unwrap();
    fs::write(
        tmp.path().join("pristine.toml"),
        "[crate]\nname = \"analytics_test\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"analytics\"]\n",
    )
    .unwrap();
    fs::write(
        tmp.path().join("src/lib.pr"),
        r#"
pub fn emit(player: Player, name: string, value: number) uses io(analytics) in no_yield {
    Engine.logCustomEvent(player, name, value)
}
pub fn emit_unit(player: Player, name: string) uses io(analytics) in no_yield {
    Engine.logCustomEvent(player, name, 1.0)
}
pub fn emit_count(player: Player, name: string, count: int) uses io(analytics) in no_yield {
    Engine.logCustomEvent(player, name, count / 1)
}
pub fn emit_flag(player: Player, name: string, flag: bool) uses io(analytics) in no_yield {
    Engine.logCustomEvent(player, name, if flag { 1.0 } else { 0.0 })
}
pub fn emit_if(condition: bool, player: Player, name: string, value: number) uses io(analytics) in no_yield {
    if condition { Engine.logCustomEvent(player, name, value) } else { () }
}
"#,
    )
    .unwrap();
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
