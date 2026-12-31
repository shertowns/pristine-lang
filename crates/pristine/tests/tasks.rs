mod support;

use std::{fs, path::Path, process::Command};

#[test]
fn task_runtime_is_strict_under_both_solvers() {
    support::luau_analyze::check_clean("tasks", pristine::tasks::LUAU);
    support::luau_analyze::check_v2("tasks", pristine::tasks::LUAU, false);
}

#[test]
fn structured_concurrency_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = include_str!("fixtures/tasks/schedules.luau");
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(dir.path().join("schedules.luau"), fixture).unwrap();
    let module = pristine::compile(include_str!("fixtures/tasks/control.pr")).unwrap();
    let compiled = module.emit(pristine::EmitTarget::Module, None).unwrap();
    fs::write(dir.path().join("compiled.luau"), compiled).unwrap();
    support::run_schedule(dir.path(), "schedules.luau", "schedules.luau");
}

#[test]
#[should_panic(expected = "incomplete schedule")]
fn successful_lune_exit_cannot_hide_a_suspended_schedule() {
    let dir = tempfile::tempdir().unwrap();
    for module in ["tasks.luau", "compiled.luau"] {
        fs::write(dir.path().join(module), "--!strict\nreturn {}\n").unwrap();
    }
    fs::write(
        dir.path().join("blocked.luau"),
        "--!strict\ncoroutine.yield()\n",
    )
    .unwrap();
    support::run_schedule(dir.path(), "blocked.luau", "blocked.luau");
}

#[test]
fn reference_tasks_and_unit() {
    use pristine::Value;
    let module = pristine::compile(include_str!("fixtures/tasks/control.pr")).unwrap();
    assert_eq!(module.run("joined", &[Value::Int(7)]).unwrap(), Value::Unit);
    for entry in ["cancelled", "cancelled_writeback"] {
        assert_eq!(module.run(entry, &[]).unwrap(), Value::Unit);
    }
    assert_eq!(module.run("helper_value", &[]).unwrap(), Value::Int(21));
    assert_eq!(
        module.run("propagated_unwind", &[]).unwrap().to_string(),
        "Err(false)"
    );
    let count = module.run("counter", &[]).unwrap();
    for (name, assertion) in PANICS {
        let args = if uses_counter(name) {
            std::slice::from_ref(&count)
        } else {
            &[]
        };
        let diagnostic = module.run(name, args).unwrap_err();
        let start = CONTROL.find(assertion).unwrap();
        assert_eq!(
            (diagnostic.code, diagnostic.span.start, diagnostic.span.end),
            ("R0002", start, start + assertion.len()),
            "{name}"
        );
    }
    let seal = module.run("sealed_submission", &[]).unwrap_err();
    let pos = CONTROL.find("spawn(owner) { assert 52").unwrap() + "spawn(".len();
    assert_eq!(
        (
            seal.code,
            seal.message.as_str(),
            seal.span.start,
            seal.span.end
        ),
        ("R0002", "TaskScope sealed", pos, pos + "owner".len())
    );
    // Each panic path runs a nested child and its cancelled parent's defer.
    assert_eq!(module.run("total", &[count]).unwrap(), Value::Int(4));
}

#[test]
fn cli_scheduler_parity() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tasks/control.pr");
    let lune = support::lune_bin();
    for backend in ["reference", "lune"] {
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .env("PRISTINE_LUNE", &lune)
            .arg("run")
            .arg(&source)
            .args(["joined", "7", "--backend", backend])
            .output()
            .unwrap();
        assert_eq!(support::assert_ok(output).trim(), "()");
    }
}

const CONTROL: &str = include_str!("fixtures/tasks/control.pr");
fn uses_counter(name: &str) -> bool {
    matches!(name, "drain_after_panic" | "unwind_started_worker")
}
const PANICS: &[(&str, &str)] = &[
    ("cancel_during_join", "10 == 11"),
    ("cleanup_order", "2 == 3"),
    ("unwound", "8 == 9"),
    ("peer_runs_before_resume", "22 == 23"),
    ("submission_from_branch", "30 == 31"),
    ("drain_after_panic", "42 == 43"),
    ("unwind_started_worker", "70 == 71"),
];

#[test]
fn emitted_scheduler_matches_source_observations_at_all_levels() {
    let module = pristine::compile(CONTROL).unwrap();
    let exports = module.emit(pristine::EmitTarget::Module, None).unwrap();
    let checks: String = PANICS
        .iter()
        .map(|(name, condition)| {
            let pos = CONTROL.find(condition).unwrap();
            let call = if uses_counter(name) {
                format!("function() m.{name}(counter) end")
            } else {
                format!("m.{name}")
            };
            format!("expect_panic({call}, {pos})\n")
        })
        .collect();
    let sealed = CONTROL.find("spawn(owner) { assert 52").unwrap() + "spawn(".len();
    let driver = format!(
        r#"
local luau = require('@lune/luau')
for level = 0, 2 do
    local config = {{optimizationLevel = level}}
    local tasks = luau.load(luau.compile([==[{}]==], config))()
    local m = luau.load(luau.compile([==[{exports}]==], config))()
    local ready = {{}}
    m["$setTaskHost"](tasks.host(function(step) table.insert(ready, step) end))
    local function run(f)
        local ok, value
        local thread = coroutine.create(function() ok, value = pcall(f) end)
        assert(coroutine.resume(thread))
        while #ready > 0 do table.remove(ready, 1)() end
        assert(coroutine.status(thread) == 'dead')
        return ok, value
    end
    local function expect_panic(f, byte)
        local ok, why = run(f)
        assert(not ok)
        local cause = if type(why) == 'table' then why.cause else why
        assert(string.match(cause, 'R0002: assertion failed at byte (%d+)$') == tostring(byte), cause)
    end
    local counter = m.counter()
    {checks}
    local admitted, rejection = run(m.sealed_submission)
    assert(not admitted and string.match(rejection.cause, 'R0002: TaskScope sealed at byte (%d+)$') == '{sealed}')
    assert(m.total(counter) == 4)
    assert(run(m.cancelled_writeback))
    local ok, value = run(m.helper_value)
    assert(ok and value == 21)
    ok, value = run(m.propagated_unwind)
    assert(ok and value.tag == 'Err' and value.p_0 == false)
end
"#,
        pristine::tasks::LUAU
    );
    support::run_lune(&driver);
}

#[test]
fn suspended_helper_preserves_dependency_panic_location() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let dep = root.join("worker");
    let worker = "pub fn work() uses yields { let own = TaskScope.new() spawn(own) { assert 61 == 62 } join(own) }";
    for (path, name, deps, source) in [
        (root, "app", "worker={path='worker'}",
            "use worker::work; pub fn run() uses yields { let outer = TaskScope.new() spawn(outer) { work() } join(outer) }"),
        (dep.as_path(), "worker", "", worker)
    ] {
        fs::create_dir_all(path.join("src")).unwrap();
        fs::write(path.join("pristine.toml"), format!("[crate]\nname='{name}'\nversion='1.0.0'\ncapabilities=['yields']\n[dependencies]\n{deps}")).unwrap();
        fs::write(path.join("src/lib.pr"), source).unwrap();
    }
    let source = dep.join("src/lib.pr").canonicalize().unwrap();
    let start = worker.find("61 == 62").unwrap();
    let module = pristine::project::compile_input(root).unwrap_or_else(|e| match e {
        pristine::project::InputError::Load(reason) => panic!("{reason}"),
        pristine::project::InputError::Source(d) => panic!("{d:?}"),
        pristine::project::InputError::Verification(_) => panic!("unexpected verification failure"),
    });
    let d = module.run("run", &[]).unwrap_err();
    assert_eq!(d.source.unwrap().path, source);
    assert_eq!(
        (d.code, d.span.start, d.span.end),
        ("R0002", start, start + "61 == 62".len())
    );
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", support::lune_bin())
        .arg("run")
        .arg(root)
        .args(["run", "--backend", "lune"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "R0002: assertion failed at shared/app/worker/src/lib.pr:1:{} at byte {start}",
            start + 1
        )),
        "{stderr}"
    );
}

#[test]
fn headless_timers_use_fifo_virtual_deadlines_and_retract_cancelled_wakes() {
    let source = r#"
        test "one clock for nested scopes" {
            let order = atom<Array<int>>([])
            let tasks = TaskScope.new()
            spawn(tasks) {
                sleep(86400)
                order.update(|xs| xs.push(3))
                sleep(0.125)
                order.update(|xs| xs.push(4))
            }
            spawn(tasks) { sleep(1) order.update(|xs| xs.push(1)) }
            spawn(tasks) { sleep(1) order.update(|xs| xs.push(2)) }
            join(tasks)
            assert order.get() == [1,2,3,4]
        }
        test "equal deadlines in a race" {
            let first = race { sleep(1) 7 } { sleep(1) 8 }
            assert first == 7
        }
        test "cancelling the last timer" {
            let tasks = TaskScope.new()
            spawn(tasks) { sleep(999999) assert false }
            sleep(0)
            close(tasks)
            sleep(0.1)
        }
    "#;
    let module = pristine::compile(source).unwrap();
    let code = module.emit(pristine::EmitTarget::Tests, None).unwrap();
    assert!(!code.contains("@lune/task"));
    support::luau_analyze::check_clean("virtual", &code);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("timers.pr");
    fs::write(&file, source).unwrap();
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert!(support::assert_ok(support::cli("test", &file, flags)).contains("3 tests passed"));
    }
}

#[test]
fn clocks_advance_once_per_deadline_and_report_nonfinite_observations() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tasks/virtual.pr");
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        assert!(support::assert_ok(support::cli("test", &file, flags)).contains("4 tests passed"));
        let filtered = [&["--filter", "relative timers"][..], flags].concat();
        assert!(support::assert_ok(support::cli("test", &file, &filtered)).contains("1 test"));
        for (name, code) in [
            ("bad_deadline", "R0002"),
            ("overflow", "R0001"),
            ("server_overflow", "R0001"),
        ] {
            let out = support::cli("run", &file, &[&[name][..], flags].concat());
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && err.contains(code),
                "{name} {flags:?} {err}"
            );
            let line = match name {
                "bad_deadline" => 2,
                "overflow" => 8,
                _ => 14,
            };
            assert!(err.contains(&format!("virtual.pr:{line}:")), "{err}");
        }
    }
}

#[test]
fn task_faults_preserve_worker_locations_and_attached_cleanup_failures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workers.pr");
    fs::write(
        &path,
        r#"test "worker" {
    let owner = TaskScope.new()
    spawn(owner) {
        sleep(0.1)
        assert 31 == 32
    }
    join(owner)
}
test "race" {
    let _ = race {
        sleep(1)
        assert 41 == 42
        1
    } { sleep(2) 2 }
}
test "cleanup" {
    let owner = TaskScope.new()
    spawn(owner) {
        defer { assert 61 == 62 }
        assert 51 == 52
    }
    join(owner)
}
"#,
    )
    .unwrap();
    for mode in [&["--backend", "lune"][..], &["--release"]] {
        let out = support::cli("test", &path, &[&["--json=v1"][..], mode].concat());
        assert!(!out.status.success());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let diagnostics = report["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics.len(), 3, "{report}");
        for (row, line) in diagnostics.iter().zip([5, 12, 20]) {
            assert_eq!(row["code"], "R0002", "{row}");
            assert_eq!(row["span"]["line"], line, "{row}");
            assert!(!row["message"].as_str().unwrap().contains("table: 0x"));
        }
        let message = diagnostics[2]["message"].as_str().unwrap();
        assert!(
            message.contains("attached cleanup failure") && message.matches("R0002").count() >= 2,
            "{message}"
        );
    }
}

#[test]
fn test_clock_isolation_preserves_an_embedding_hosts_configured_baseline() {
    let module = pristine::compile(
        r#"
test "first" { sleep(1e308) sleep(1e308) assert false }
test "second" { assert Engine.clock()==23.0 && Engine.serverTime()==70.0 }
"#,
    )
    .unwrap();
    module.set_model_clock(23.0);
    module.set_model_server_time(70.0);
    for _ in 0..2 {
        let results = module.run_tests_filtered(1, None);
        assert!(!results[0].passed && results[1].passed);
    }
}
