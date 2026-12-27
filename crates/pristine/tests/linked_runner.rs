mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use support::{assert_ok, luau_analyze, lune_bin, repo, run_linked_scenario};

const PURCHASE: &str = include_str!("fixtures/transactions/purchase.pr");
const ADAPTER: &str = include_str!("fixtures/transactions/linked/server/src/lib.pr");

fn fixture() -> PathBuf {
    repo().join("crates/pristine/tests/fixtures/transactions/linked")
}

fn prepare(root: &Path) {
    for name in ["server", "client", "protocol"] {
        let path = fixture().join(name);
        let source = if name == "server" {
            format!("{ADAPTER}\n{PURCHASE}")
        } else {
            fs::read_to_string(path.join("src/lib.pr")).unwrap()
        };
        support::write_package(
            &root.join(name),
            &fs::read_to_string(path.join("pristine.toml")).unwrap(),
            &source,
        );
    }
}

fn link(root: &Path, command: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args([command, "server", "--client", "client", "--rojo"])
        .arg(fixture().join("shop.project.json"))
        .args(options)
        .output()
        .unwrap()
}

#[test]
fn local_studio_play_fixture_builds_without_studio_or_published_data() {
    let dir = tempfile::tempdir().unwrap();
    for dev in [false, true] {
        let place = dir.path().join(if dev {
            "dev place.rbxlx"
        } else {
            "release place.rbxlx"
        });
        let mut build = Command::new("python3");
        build
            .arg(repo().join("tools/studio/prepare-play.py"))
            .arg(env!("CARGO_BIN_EXE_pristine"))
            .arg("-o")
            .arg(&place)
            .current_dir(dir.path());
        if dev {
            build.arg("--dev");
        }
        assert_ok(build.output().unwrap());
        let original = fs::read(&place).unwrap();
        assert!(!build.output().unwrap().status.success());
        assert_eq!(fs::read(&place).unwrap(), original);
        assert_eq!(luau_analyze::check_rbxlx("play", &place), 8);
        let sources = luau_analyze::rbxlx_sources(&place);
        for side in ["client", "server"] {
            let host =
                fs::read_to_string(repo().join(format!("tools/studio/play/Host.{side}.luau")))
                    .unwrap();
            assert!(
                host.contains(":IsStudio()")
                    && host.contains("game.GameId ~= 0")
                    && host.contains("game.PlaceId ~= 0")
            );
            assert!(sources.iter().any(|s| s.trim() == host.trim()));
        }
        for level in ["0", "1", "2"] {
            let report = run_linked_scenario(&place, level, &fixture().join("place.luau"));
            assert_eq!(
                report["result"],
                json!({"balance": 2, "purchased": 2, "otherBalance": 20})
            );
        }
    }
}

fn run_failure(place: &Path, scenario: &Path) -> Value {
    let output = Command::new(support::lune_bin())
        .arg("run")
        .arg(repo().join("tools/linked-runner.luau"))
        .arg(place)
        .arg("1")
        .arg(scenario)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let row: Value =
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
    assert_eq!(row["schema_version"], 1);
    assert_eq!(row["completed"], false);
    assert!(row["error"]["message"].is_string());
    row
}

#[test]
fn linked_purchase_isolated_recipients_denial_and_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    let mut baseline = None;
    for release in [false, true] {
        for level in ["0", "1", "2"] {
            let mut opts = vec!["-o", "shop.rbxlx", "--optimize", level];
            if release {
                opts.push("--release");
            }
            assert_ok(link(root, "build", &opts));
            let place = root.join("shop.rbxlx");
            assert_eq!(luau_analyze::check_rbxlx("purchase", &place), 6);
            let report = run_linked_scenario(&place, level, &fixture().join("place.luau"));
            assert_eq!(report["name"], "purchase");
            assert_eq!(report["requests"], 10);
            assert_eq!(report["responses"], 8);
            assert_eq!(report["omitted"], 0);
            assert_eq!(
                report["result"],
                json!({"balance": 2, "purchased": 2, "otherBalance": 20})
            );
            let events = report["events"].as_array().unwrap();
            assert_eq!(events.len(), 18);
            let exchanges = events[..16].as_chunks::<2>().0;
            for ([request, response], buyer) in exchanges.iter().zip([1, 1, 2, 1, 1, 1, 1, 2]) {
                assert_eq!(request["direction"], "to_server");
                assert_eq!(request["remote"], "BuyItem");
                assert_eq!(request["player"], buyer);
                assert_eq!(response["direction"], "to_client");
                assert_eq!(response["remote"], "Receipt");
                assert_eq!(response["player"], buyer);
            }
            assert_eq!(events[16]["bytes"], 1);
            assert_eq!(events[17]["after_shutdown"], true);
            assert!(report.get("schedule").is_none());

            // Fresh processes must agree on every event, payload and recipient,
            // even across compiler profiles. Keep the synchronous case above.
            for _ in 0..2 {
                let queued = run_linked_scenario(&place, level, &fixture().join("queued.luau"));
                assert_eq!(queued["requests"], 4);
                assert_eq!(queued["responses"], 4);
                assert_eq!(
                    queued["result"],
                    json!({"balance":6,"purchased":1,"otherBalance":20})
                );
                let schedule = &queued["schedule"];
                assert_eq!(schedule["pending"], 0);
                assert_eq!(schedule["tick"], 12);
                assert_eq!(schedule["digest"].as_str().unwrap().len(), 64);
                let actions = schedule["actions"].as_array().unwrap();
                let delivered = actions
                    .iter()
                    .filter(|a| a["action"] == "deliver")
                    .map(|a| a["id"].as_u64().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(delivered, [1, 4, 5, 2, 7, 8, 3, 9, 10, 11]);
                assert!(actions
                    .iter()
                    .any(|a| a["action"] == "drop" && a["id"] == 6));
                for (id, generation) in [(3, 1), (8, 2)] {
                    let event = actions
                        .iter()
                        .find(|a| a["action"] == "queue" && a["id"] == id)
                        .unwrap();
                    assert_eq!(event["player"], 1);
                    assert_eq!(event["generation"], generation);
                    assert_eq!(event["remote"], "Receipt");
                }
                let expected = baseline.get_or_insert_with(|| schedule.clone());
                assert_eq!(schedule, expected);
            }
        }
    }
}

#[test]
fn purchase_callback_rejects_yields_and_reports_cross_realm_faults() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    let server = root.join("server/src/lib.pr");
    let source = fs::read_to_string(&server).unwrap();
    let manifest = root.join("server/pristine.toml");
    let allowed = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        allowed.replace("\"remotes\"", "\"remotes\", \"yields\""),
    )
    .unwrap();
    fs::write(
        &server,
        source.replace(
            "{ process(shop, player, request) }",
            "{ sleep(0.1); process(shop, player, request) }",
        ),
    )
    .unwrap();
    let rejected = link(root, "check", &[]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("E0222"),
        "{rejected:?}"
    );

    fs::write(&manifest, allowed).unwrap();
    fs::write(
        &server,
        source.replace(
            "let buyer = Engine.userId(player)",
            "assert request.item != 10\n    let buyer = Engine.userId(player)",
        ),
    )
    .unwrap();
    for opts in [
        vec!["-o", "bad.rbxlx"],
        vec!["-o", "bad.rbxlx", "--release"],
    ] {
        assert_ok(link(root, "build", &opts));
        let report = run_failure(&root.join("bad.rbxlx"), &fixture().join("place.luau"));
        assert_eq!(report["outcome"], "failed");
        assert_eq!(report["error"]["realm"], "server");
        assert_eq!(report["error"]["script"], "ServerScriptService.Shop");
        assert_eq!(report["error"]["precision"], "generated_luau");
        assert!(report["error"]["line"].as_u64().unwrap() > 0);
        assert!(report["error"]["message"]
            .as_str()
            .unwrap()
            .contains("R0002"));
    }
}

#[test]
fn linked_logs_report_overflow_once_even_after_an_exact_fill() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    assert_ok(link(root, "build", &["-o", "shop.rbxlx"]));
    let scenario = root.join("log.luau");
    let notice = "[linked runner log truncated]\n";
    for (message, extra, truncated) in [
        ("string.rep('x', 65535)", "", false),
        (
            "string.rep('x', 65535)",
            "print('overflow'); print('discarded')",
            true,
        ),
        ("string.rep('雪', 21846)", "warn('discarded')", true),
    ] {
        fs::write(
            &scenario,
            format!(
                r#"
return {{name="large_log",run=function(ctx)
    print({message})
    {extra}
    ctx:shutdown()
    return {{ok=true}}
end}}"#
            ),
        )
        .unwrap();
        let out = Command::new(lune_bin())
            .arg("run")
            .arg(repo().join("tools/linked-runner.luau"))
            .arg(root.join("shop.rbxlx"))
            .arg("1")
            .arg(&scenario)
            .output()
            .unwrap();
        assert!(out.status.success());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["outcome"], "passed");
        let text = std::str::from_utf8(&out.stderr).unwrap();
        assert_eq!(text.matches(notice).count(), usize::from(truncated));
        assert!(text.len() <= 65536 && !text.contains("discarded"));
        if truncated {
            assert!(text.ends_with(notice));
        } else {
            assert_eq!(text.len(), 65536);
        }
    }
}

#[test]
fn partial_or_suspended_scenarios_cannot_pass() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    let place = root.join("shop.rbxlx");
    assert_ok(link(root, "build", &["-o", "shop.rbxlx"]));
    let scenario = root.join("probe.luau");
    fs::write(
        &scenario,
        r#"
return {name="logging",virtualTime=true,run=function(ctx)
    print("scenario entered")
    assert(not pcall(function() ctx:wait(0) end))
    local marker, count = ctx:runTask(function()
        warn("inside timer")
        assert(not pcall(function() ctx:advance(1) end))
        assert(not pcall(function() ctx:runTask(function() end) end))
        for _, invalid in {-1, math.huge, 0/0} do
            assert(not pcall(function() ctx:wait(invalid) end))
        end
        ctx:wait(0.25)
        assert(ctx:clock() == 0.25)
        ctx:wait(0)
        ctx:wait(0.5)
        return "awake", 3
    end)
    assert(ctx:clock() == 0.75 and marker == "awake" and count == 3)
    ctx:shutdown()
    return {logged=true}
end}"#,
    )
    .unwrap();
    let output = Command::new(lune_bin())
        .arg("run")
        .arg(repo().join("tools/linked-runner.luau"))
        .arg(&place)
        .arg("1")
        .arg(&scenario)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let row: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["completed"], true);
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostics.contains("scenario entered") && diagnostics.contains("inside timer"));
    for body in [
        "coroutine.yield()",
        "return {skipped = true}",
        "ctx:shutdown()",
    ] {
        fs::write(
            &scenario,
            format!("return {{name='probe', run=function(ctx) {body} end}}"),
        )
        .unwrap();
        let report = run_failure(&place, &scenario);
        assert_eq!(report["outcome"], "incomplete");
    }
    let suspended = "return {name='stalled',virtualTime=true,run=function(ctx) ctx:runTask(function() coroutine.yield() end); ctx:shutdown(); return {unexpected=true} end}";
    fs::write(&scenario, suspended).unwrap();
    let report = run_failure(&place, &scenario);
    assert_eq!(report["outcome"], "incomplete");
    assert!(report["error"]["message"]
        .as_str()
        .unwrap()
        .contains("suspended"));
    let deadline = suspended.replace("coroutine.yield()", "ctx:wait(31)");
    fs::write(&scenario, deadline).unwrap();
    let report = run_failure(&place, &scenario);
    assert_eq!(report["outcome"], "incomplete");
    assert!(report["error"]["message"]
        .as_str()
        .unwrap()
        .contains("30 seconds"));
    for index in [1, 2] {
        let body = format!("ctx.clients[{index}].submit(1, 'bad id')");
        fs::write(
            &scenario,
            format!("return {{name='probe', run=function(ctx) {body} end}}"),
        )
        .unwrap();
        let report = run_failure(&place, &scenario);
        assert_eq!(report["error"]["realm"], "client");
        assert_eq!(report["error"]["script"], "ReplicatedFirst.Shop");
        assert_eq!(report["error"]["player"], index);
    }
}

#[test]
fn longer_local_schedules_stay_bounded_even_when_a_handler_catches_the_error() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    assert_ok(link(root, "build", &["-o", "shop.rbxlx", "--release"]));
    let place = root.join("shop.rbxlx");
    let scenario = root.join("limits.luau");
    let write = |limit: &str, count: usize| {
        fs::write(
            &scenario,
            format!(
                r#"
return {{name="bounded", queued=true, scheduleLimit={limit}, run=function(ctx)
    local q = ctx.queue
    for i=1,{count} do
        local id = q:completion("test", function() end)
        pcall(function() q:drop(id) end)
    end
    ctx:shutdown()
    return {{done=true}}
end}}"#
            ),
        )
        .unwrap();
    };
    for limit in [
        "0",
        "-1",
        "1.5",
        "4097",
        "false",
        "'514'",
        "math.huge",
        "0/0",
    ] {
        write(limit, 1);
        let report = run_failure(&place, &scenario);
        assert!(
            report["error"]["message"]
                .as_str()
                .unwrap()
                .contains("invalid scheduleLimit"),
            "{limit}: {report}"
        );
    }
    write("514", 257);
    let passed = run_linked_scenario(&place, "1", &scenario);
    assert_eq!(passed["schedule"]["actions"].as_array().unwrap().len(), 514);
    assert_eq!(passed["schedule"]["pending"], 0);
    write("513", 257);
    let failed = run_failure(&place, &scenario);
    assert!(failed["error"]["message"]
        .as_str()
        .unwrap()
        .contains("exceeds 513 steps"));
    assert_eq!(failed["schedule"]["actions"].as_array().unwrap().len(), 513);
    assert_eq!(failed["schedule"]["pending"], 1);
}

#[test]
fn queued_deliveries_reject_unknown_out_of_order_misrouted_and_unfinished_work() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    assert_ok(link(root, "build", &["-o", "shop.rbxlx", "--release"]));
    let scenario = root.join("bad_schedule.luau");
    for (action, message) in [
        ("q:drop(3)", "unknown or completed event"),
        ("q:drop(1) q:drop(1)", "unknown or completed event"),
        ("q:delay(1, -1)", "invalid delay"),
        ("q:delay(1, 0.1)", "invalid delay"),
        ("q:deliver(2, 'BuyItem', 2)", "event 1 is due before 2"),
        ("q:deliver(1, 'BuyItem', 2)", "unexpected recipient"),
        ("q:deliver(1, 'Receipt', 1)", "unexpected recipient"),
        (
            "q:drop(1) ctx:shutdown() return {done=true}",
            "pending events",
        ),
        ("for i = 1, 513 do q:duplicate(1) end", "exceeds 512 steps"),
    ] {
        fs::write(
            &scenario,
            format!(
                r#"
return {{name="bad schedule", queued=true, run=function(ctx)
    local q = ctx.queue
    ctx.clients[1].submit(10, 5)
    ctx.clients[2].submit(11, 6)
    {action}
end}}"#
            ),
        )
        .unwrap();
        let report = run_failure(&root.join("shop.rbxlx"), &scenario);
        assert!(
            report["error"]["message"]
                .as_str()
                .unwrap()
                .contains(message),
            "{action}: {report}"
        );
        assert!(report["schedule"]["pending"].as_u64().unwrap() > 0);
    }
}

fn checked_delivery(argv: &[String], success: bool) -> Value {
    let output = Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
    let row: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("missing delivery report: {output:?}"));
    assert_eq!(output.status.success(), success, "{row}");
    assert_eq!(row["schema_version"], 1);
    assert_eq!(row["completed"], success);
    row
}

fn check_summary_divergence(saved: &Value, expected: usize) {
    let mut argv: Vec<String> = serde_json::from_value(saved["replay"]["argv"].clone()).unwrap();
    let trace = argv.last_mut().unwrap();
    assert_eq!(trace.split('.').count(), expected);
    trace.replace_range(trace.len() - 64.., &"0".repeat(64));
    let row = checked_delivery(&argv, false);
    assert_eq!(row["outcome"], "diverged", "{row}");
    let first = &row["replay"]["first_divergence"];
    assert_eq!(first["index"], expected);
    assert_eq!(first["operation"], "summary");
}

#[test]
fn scripted_delivery_checks_frozen_schedules_first_faults_and_replay_fingerprints() {
    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path();
    assert_ok(
        Command::new("python3")
            .arg(repo().join("tools/benchmarks/delivery.py"))
            .arg(env!("CARGO_BIN_EXE_pristine"))
            .arg(dest)
            .arg("--quick")
            .env("PRISTINE_LUNE", lune_bin())
            .output()
            .unwrap(),
    );
    let read =
        |file: &str| serde_json::from_slice::<Value>(&fs::read(dest.join(file)).unwrap()).unwrap();
    let summary = read("summary.json");
    assert_eq!(summary["controls"], 9);
    assert_eq!(summary["mutants"], 12);
    assert_eq!(summary["replays"], 21);
    let restored = read("control/release-2-save_ambiguous.json");
    assert_eq!(restored["responses"], 1);
    assert_eq!(restored["result"]["final"]["totals"], json!([5, 0]));
    let reused = read("control/release-2-lease_reacquire.json");
    assert_eq!(reused["result"]["final"]["worker"], 1);
    assert_eq!(reused["result"]["final"]["epoch"], 3);
    assert_eq!(reused["result"]["final"]["output"], 42);
    let place = dest.join("control/release-2.rbxlx");
    assert_eq!(luau_analyze::check_rbxlx("delivery", &place), 6);
    let saved = read("control/release-2-save.json");
    let argv: Vec<String> = serde_json::from_value(saved["replay"]["argv"].clone()).unwrap();
    let error = |args: &[String]| checked_delivery(args, false);
    let mut stale = argv.clone();
    stale[3] = "1".into();
    assert_eq!(error(&stale)["error"]["issue"], "stale_replay");
    let changed = dest.join("changed");
    fs::write(&changed, "invalid bytes").unwrap();
    let runner = argv.iter().position(|v| v == "--runner").unwrap() + 1;
    for index in [2, 4, 5, runner] {
        let mut stale = argv.clone();
        stale[index] = changed.to_str().unwrap().into();
        assert_eq!(error(&stale)["error"]["issue"], "stale_replay");
    }
    let mut wrong_trace = argv;
    wrong_trace
        .last_mut()
        .unwrap()
        .replace_range(65..129, &"0".repeat(64));
    let divergence = error(&wrong_trace);
    assert_eq!(divergence["outcome"], "diverged");
    assert_eq!(divergence["replay"]["first_divergence"]["index"], 2);
    assert_eq!(
        divergence["replay"]["first_divergence"]["operation"],
        "duplicate"
    );
    // The failed delivery is instruction 9 of 12. The next hash belongs
    // to the summary and must not be attributed to an unexecuted check.
    check_summary_divergence(&read("last_caller/release-2-drop.json"), 10);
}

#[test]
fn scripted_delivery_rejects_missing_checks_stalled_work_and_unplanned_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    prepare(root);
    assert_ok(link(root, "build", &["-o", "shop.rbxlx", "--release"]));
    let scenario = root.join("scenario.luau");
    let schedule = root.join("commands.json");
    let script = r#"
return {name="bounds", queued=true, start=function(ctx)
    local server = ctx.server
    local shop = server.open_shop()
    server.attach(server["$realm"].app, shop)
    return {
        observe=function() return {coins=server.snapshot(shop).f_coins[1]} end,
        actions={
            submit=function() ctx.clients[1].submit(10, 5) end,
            hidden=function() ctx.queue:deliver(1, "BuyItem", 1) ctx.queue:drop(2) end,
            stall=function() while true do end end,
        },
        checks={coins=function(o) return {o.coins} end},
    }
end}"#;
    fs::write(&scenario, script).unwrap();
    let args = [
        "python3".into(),
        repo().join("tools/linked.py").to_str().unwrap().into(),
        root.join("shop.rbxlx").to_str().unwrap().into(),
        "2".into(),
        scenario.to_str().unwrap().into(),
        schedule.to_str().unwrap().into(),
        "bad".into(),
        "--lune".into(),
        lune_bin().to_str().unwrap().into(),
        "--timeout".into(),
        "2".into(),
    ];
    let run = |steps: Value| {
        fs::write(&schedule, json!({"bad":{"steps":steps}}).to_string()).unwrap();
        checked_delivery(&args, false)
    };
    for (steps, message) in [
        (json!([["shutdown"]]), "no expectations"),
        (
            json!([["submit"], ["coins", "before", 10], ["shutdown"]]),
            "pending events",
        ),
        (json!([["coins", "x", 10]]), "skipped shutdown"),
        (
            json!([["coins", "x", 10], ["shutdown"], ["unknown"]]),
            "unknown instruction",
        ),
        (
            json!([["coins", "x", 10], ["shutdown", 1]]),
            "wrong instruction arity",
        ),
        (json!([["coins", "x"]]), "missing expectation"),
        (json!([["coins", "x", 9], ["shutdown"]]), "unexpected state"),
        (
            json!([["submit"], ["hidden"], ["coins", "paid", 6], ["shutdown"]]),
            "unplanned action",
        ),
        (json!([["request", 1.25]]), "invalid operand"),
        (
            json!([["delay", 9007199254740992_u64, 1]]),
            "invalid operand",
        ),
        (json!(vec![vec!["unused"]; 257]), "1 to 256 steps"),
    ] {
        let row = run(steps);
        assert!(
            row["error"]["message"].as_str().unwrap().contains(message),
            "{row}"
        );
    }
    fs::write(
        &scenario,
        script.replace("queued=true", "queued=true, scheduleLimit=4096"),
    )
    .unwrap();
    let restricted = run(json!([["coins", "x", 10], ["shutdown"]]));
    assert!(
        restricted["error"]["message"]
            .as_str()
            .unwrap()
            .contains("invalid scheduleLimit"),
        "{restricted}"
    );
    fs::write(
        &scenario,
        script.replace("queued=true", "queued=true, traceLimit=0"),
    )
    .unwrap();
    let cut = run(json!([
        ["submit"],
        ["drop", 1],
        ["coins", "x", 10],
        ["shutdown"]
    ]));
    assert_eq!(cut["omitted"], 1);
    assert_eq!(cut["outcome"], "incomplete");
    fs::write(&scenario, script).unwrap();
    let timeout = run(json!([["stall"], ["coins", "x", 10], ["shutdown"]]));
    assert_eq!(timeout["outcome"], "incomplete");
    assert_eq!(timeout["error"]["issue"], "timeout");
    check_summary_divergence(&timeout, 1);
}

#[test]
fn relay_corrects_predictions_and_rejects_old_sessions_in_all_linked_profiles() {
    let source = repo().join("examples/reef-relay");
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path().join("relay.rbxlx");
    let mut baseline = None;
    for package in ["protocol", "client", "server"] {
        let path = source.join(package);
        assert_ok(support::cli("resolve", &path, &["--offline"]));
        assert_ok(support::cli("lint", &path, &[]));
        for mode in [vec![], vec!["--release"]] {
            assert_ok(support::cli("test", &path, &mode));
        }
    }
    for release in [false, true] {
        for level in ["0", "1", "2"] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
            cmd.current_dir(&source)
                .args([
                    "build",
                    "server",
                    "--client",
                    "client",
                    "--rojo",
                    "relay.project.json",
                    "--optimize",
                    level,
                    "-o",
                ])
                .arg(&place);
            if release {
                cmd.arg("--release");
            }
            assert_ok(cmd.output().unwrap());
            assert_eq!(luau_analyze::check_rbxlx("relay", &place), 6);
            let immediate = run_linked_scenario(&place, level, &source.join("immediate.luau"));
            assert_eq!(immediate["result"], json!({"best":12,"rank":1}));
            assert_eq!(immediate["requests"], 8);
            assert_eq!(immediate["responses"], 9);
            let delayed = run_linked_scenario(&place, level, &source.join("play.luau"));
            assert_eq!(delayed["name"], "reef_relay");
            assert_eq!(delayed["requests"], 10);
            assert_eq!(delayed["responses"], 12);
            assert_eq!(delayed["omitted"], 0);
            assert_eq!(
                delayed["result"],
                json!({"corrected":4,"savedBest":6,"afterRestart":1,"other":2})
            );
            let schedule = &delayed["schedule"];
            assert_eq!(schedule["pending"], 0);
            assert_eq!(schedule, baseline.get_or_insert_with(|| schedule.clone()));
        }
    }
}
