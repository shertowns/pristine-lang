#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, ModelInstance, Value};
use std::{fs, path::Path, process::Command};

#[test]
fn game_ledger_retains_hit_order_and_player_identity_across_host_calls() {
    let source = format!(
        "{}\n{}",
        include_str!("../../../examples/damage-ledger.pr"),
        include_str!("fixtures/deques/ledger_scenario.pr")
    );
    let module = compile(&source).unwrap();
    let ledger = module.run("newLedger", &[]).unwrap();
    let player = Value::Engine(ModelInstance::player("Diver", 41));
    let rejoin = Value::Engine(ModelInstance::player("Diver", 41));
    module
        .run(
            "exercise",
            &[ledger.clone(), player.clone(), rejoin.clone(), player],
        )
        .unwrap();
    assert_eq!(
        module.run("damageFor", &[ledger, rejoin]).unwrap(),
        Value::Number(2.0)
    );
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("hit-ledger", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("ledger.luau"), code).unwrap();
    fs::write(
        dir.path().join("check.luau"),
        r#"
local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
for level = 0, 2 do
    local game = luau.load(luau.compile(fs.readFile("ledger.luau"), {optimizationLevel=level}))()
    local old, rejoin = rbx.Instance.new("Player"), rbx.Instance.new("Player")
    old.Name, rejoin.Name = "Diver", "Diver"
    old.UserId, rejoin.UserId = 41, 41
    local wrap = game["$engineHandle"]
    local q = game.newLedger()
    game.exercise(q, wrap(old), wrap(rejoin), wrap(old))
    assert(game.damageFor(q, wrap(rejoin)) == 2 and game.damageFor(q, wrap(old)) == 0)
    assert(game.payout(1e308, 2, 1e308, 40) == 40)
    assert(game.payout(100, 3, 8, 1000) == 37)
end
"#,
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let run = Command::new(lune)
        .args(["run", "check.luau"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
