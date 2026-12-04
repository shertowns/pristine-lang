#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{project, EmitTarget, ResourceCounts, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/resources")
}

fn load(path: &Path) -> pristine::Module {
    project::compile_input(path).unwrap_or_else(|e| match e {
        project::InputError::Load(reason) => panic!("{reason}"),
        project::InputError::Source(d) => panic!("{d:?}"),
        project::InputError::Verification(_) => panic!("unexpected verification failure"),
    })
}

#[test]
fn reference_drains_all_tokens_after_a_panic_and_an_empty_join() {
    let m = load(&fixture());
    for name in ["empty_join", "direct", "sync", "pass_token"] {
        assert_eq!(m.run(name, &[]).unwrap(), Value::Unit);
    }
    assert_eq!(m.run("propagated", &[]).unwrap().to_string(), "Err(false)");
    assert_eq!(m.run("cancelled", &[]).unwrap(), Value::Unit);
    let failure = m.run("exceptional", &[]).unwrap_err();
    let source = include_str!("fixtures/resources/src/lib.pr");
    assert_eq!(failure.span.start, source.find("201 == 202").unwrap());
    let cleanup = &failure.attached[0];
    assert_eq!(cleanup.span.start, source.find("101 == 102").unwrap());
    assert_eq!(cleanup.attached.len(), 1);
    assert_eq!(cleanup.attached[0].span, cleanup.span);
    for (name, count) in [("Token", 3), ("Lease", 4), ("Fault", 2)] {
        assert_eq!(
            m.resource_counts()[&format!("__release_{name}")],
            ResourceCounts {
                acquired: count,
                released: count,
                transferred: 0
            }
        );
    }
}

#[test]
fn luau_drains_in_reverse_order_at_all_optimization_levels() {
    let m = load(&fixture());
    let compiled = m.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("resources", &compiled);
    luau_analyze::check("tasks", pristine::tasks::LUAU);
    let driver = format!(
        r#"
local luau = require('@lune/luau')
for level = 0, 2 do
    local config = {{optimizationLevel = level}}
    local tasks = luau.load(luau.compile([==[{}]==], config))()
    local module = luau.load(luau.compile([==[{compiled}]==], config))()
    local acquired, released = {{}}, {{}}
    module['$setTaskHost'](tasks.host(function() error('empty scope scheduled a task') end, function(name, phase)
        table.insert(if phase == 'released' then released else acquired, name)
    end))
    module.empty_join()
    module.direct()
    module.sync()
    local ok, panic = pcall(module.exceptional)
    assert(not ok and #panic.attached == 1 and #panic.attached[1].attached == 1)
    assert(string.match(panic.cause, 'byte {}$'))
    assert(string.match(panic.attached[1].cause, 'byte {}$'))
    assert(table.concat(acquired, ',') == '__release_Lease,__release_Lease,__release_Token,__release_Token,__release_Fault,__release_Fault')
    assert(table.concat(released, ',') == '__release_Lease,__release_Lease,__release_Token,__release_Fault,__release_Fault,__release_Token')
    module.pass_token()
    local ready = {{}}
    local releases = 0
    module['$setTaskHost'](tasks.host(function(step) table.insert(ready,step) end, function(_,phase)
        if phase == "released" then releases += 1 end
    end))
    assert(module.propagated().tag == 'Err')
    local worker = coroutine.create(module.cancelled)
    assert(coroutine.resume(worker))
    while #ready > 0 do table.remove(ready,1)() end
    assert(coroutine.status(worker) == 'dead' and releases == 2)

end
"#,
        pristine::tasks::LUAU,
        include_str!("fixtures/resources/src/lib.pr")
            .find("201 == 202")
            .unwrap(),
        include_str!("fixtures/resources/src/lib.pr")
            .find("101 == 102")
            .unwrap()
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("driver.luau");
    fs::write(&file, driver).unwrap();
    let output = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .arg("run")
        .arg(file)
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
fn helper_bound_charges_both_drains_across_package_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in [
        "pristine.toml",
        "src/lib.pr",
        "closer/pristine.toml",
        "closer/src/lib.pr",
    ] {
        let target = root.join(file);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(fixture().join(file), target).unwrap();
    }
    for drain in ["close", "join"] {
        let helper = format!(
            "pub fn settle(tasks: TaskScope<io(datastore)>) uses yields {{ {drain}(tasks) }}"
        );
        let file = root.join("closer/src/lib.pr");
        fs::write(&file, &helper).unwrap();
        let Err(project::InputError::Source(d)) = project::compile_input(root) else {
            panic!("expected effect rejection")
        };
        let at = helper.find("tasks").unwrap();
        assert_eq!((d.code, d.span.start, d.span.end), ("E0222", at, at + 5));
        assert_eq!(d.source.unwrap().path, file.canonicalize().unwrap());
        assert_eq!(d.message, "call requires undeclared effect 'io(datastore)'");
    }
}

#[test]
fn populated_scope_crosses_generated_module_scripts() {
    let root = fixture();
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("build")
        .arg(&root)
        .arg("--rojo")
        .arg(root.join("resources.project.json"))
        .arg("-o")
        .arg(dir.path().join("resource.rbxlx"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(
        dir.path().join("split.luau"),
        include_str!("fixtures/resources/split.luau"),
    )
    .unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path())
        .args(["run", "split.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
