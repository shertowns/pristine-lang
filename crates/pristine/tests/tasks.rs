use std::{fs, path::Path, process::Command};

#[test]
fn structured_concurrency_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = include_str!("fixtures/tasks/schedules.luau");
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(dir.path().join("schedules.luau"), fixture).unwrap();
    let module = pristine::compile(include_str!("fixtures/tasks/control.pr")).unwrap();
    let compiled = module.emit(pristine::EmitTarget::Module, None).unwrap();
    fs::write(dir.path().join("compiled.luau"), compiled).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin");
    for (tool, args) in [
        ("luau-analyze", &["tasks.luau", "schedules.luau"][..]),
        ("lune", &["run", "schedules.luau"][..]),
    ] {
        let output = Command::new(bin.join(tool))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("install {tool} using tools/setup-{tool}.sh: {e}"));
        assert!(
            output.status.success(),
            "{tool}\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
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
        let args = if uses_counter(name) { std::slice::from_ref(&count) } else { &[] };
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
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    for backend in ["reference", "lune"] {
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .env("PRISTINE_LUNE", &lune)
            .arg("run")
            .arg(&source)
            .args(["joined", "7", "--backend", backend])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "()");
    }
}

const CONTROL: &str = include_str!("fixtures/tasks/control.pr");
fn uses_counter(name: &str) -> bool { matches!(name, "drain_after_panic" | "unwind_started_worker") }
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
            let call = if uses_counter(name) { format!("function() m.{name}(counter) end") } else { format!("m.{name}") };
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
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("parity.luau"), driver).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let output = Command::new(bin)
        .current_dir(dir.path())
        .args(["run", "parity.luau"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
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
        .env(
            "PRISTINE_LUNE",
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"),
        )
        .arg("run")
        .arg(root)
        .args(["run", "--backend", "lune"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "R0002: assertion failed at shared/app/worker/src/lib.pr:1:{} at byte {start}", start + 1
        )),
        "{stderr}"
    );
}
