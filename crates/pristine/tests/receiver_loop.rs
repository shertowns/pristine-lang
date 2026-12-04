#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/tasks/receiver_loop.pr");

#[test]
fn reference_ownership_and_schedule() {
    let m = compile(SOURCE).unwrap();
    assert_eq!(m.run("cycle", &[]).unwrap(), Value::Int(121));
    for (extra, expected) in [(false, 0), (true, 1)] {
        assert_eq!(
            m.run("handoff", &[Value::Bool(extra)]).unwrap(),
            Value::Int(expected)
        );
    }
    for (count, expected) in [(63, 0), (64, 1)] {
        assert_eq!(
            m.run("self_feed", &[Value::Int(count)]).unwrap(),
            Value::Int(expected)
        );
    }
    m.run("cancel_record", &[]).unwrap();
    m.run("cancel_parked", &[]).unwrap();
    assert_eq!(m.run("panic_record", &[]).unwrap_err().code, "R0002");
    assert_eq!(m.run("cancel_sender", &[]).unwrap(), Value::Bool(true));
    m.run("residual", &[]).unwrap();
    m.run("iteration_edges", &[]).unwrap();
    let lease = m.resource_counts()["__release_Lease"];
    assert_eq!((lease.acquired, lease.released), (11, 11));
}

#[test]
fn optimized_luau_ownership_and_schedule() {
    let code = compile(SOURCE)
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    luau_analyze::check("receiver_loop", &code);
    luau_analyze::check("tasks", pristine::tasks::LUAU);
    let driver = format!(
        r#"
local luau = require('@lune/luau')
for level = 0, 2 do
    local config = {{optimizationLevel = level}}
    local tasks = luau.load(luau.compile([==[{}]==], config))()
    local module = luau.load(luau.compile([==[{}]==], config))()
    local acquired, released = 0, 0
    local turns = {{}}
    module['$setTaskHost'](tasks.host(function(f) table.insert(turns, f) end, function(_, phase)
        if phase == 'released' then released += 1 else acquired += 1 end
    end))
    local main = coroutine.create(function()
        assert(module.cycle() == 121)
        assert(module.handoff(false) == 0 and module.handoff(true) == 1)
        assert(module.self_feed(63) == 0 and module.self_feed(64) == 1)
        module.cancel_record()
        local ok, err = pcall(module.cancel_parked)
        if not ok then error(if type(err) == "table" then tostring(err.cause) .. tostring(err.traceback) else tostring(err)) end
        assert(not pcall(module.panic_record))
        assert(module.cancel_sender())
        module.residual()
        module.iteration_edges()
    end)
    assert(coroutine.resume(main))
    while #turns > 0 do table.remove(turns, 1)() end
    assert(coroutine.status(main) == 'dead')
    assert(acquired == 11 and released == 11, `acquired {{acquired}}, released {{released}}`)
end
"#,
        pristine::tasks::LUAU,
        code
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("driver.luau");
    fs::write(&path, driver).unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .arg("run")
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn rejects_illegal_transfers_and_loop_exits() {
    // Brackets delimit the exact source span that must receive the diagnostic.
    for (marked, code, message) in [
        ("let (tx, rx) = channel<int>()\nfor n in rx { let (a,b) = channel<int>(); let q = b.finish(); for v in q { [break] } }", "E0230", "loop exit requires an array, range or receiver loop"),
        ("[break]", "E0230", "loop exit requires an array, range or receiver loop"),
        ("let tasks = TaskScope.new()\nspawn(tasks) { close([tasks]) }\njoin(tasks)", "E0230", "task cannot capture a resource owner"),
        ("let tasks = TaskScope.new()\nlet s = ready()\nspawn(tasks) { saver(s) }\nsaver([s]);\njoin(tasks)", "E0232", "expected an available local owner"),
        ("let tasks = TaskScope.new()\nlet s = ready()\nspawn(tasks) { saver(s); saver([s]) }\njoin(tasks)", "E0232", "expected an available local owner"),
        ("let tasks = TaskScope.new()\nvar [s] = ready()\nspawn(tasks) { saver(s) }\njoin(tasks)", "E0230", "task cannot capture a mutable place"),
        ("let (tx, rx) = channel<int>()\nfor n in rx { let s = ready(); if n == 0 { [continue] } saver(s); }", "E0230", "consume iteration owners"),
        ("let (tx, rx) = channel<int>()\nfor n in rx { break }\nlet rest = [rx].finish()", "E0230", "already consumed"),
        ("let tasks = TaskScope.new()\nlet (tx,rx) = oneshot<Lease>()\nloader(tx);\nlet s = Session { tasks, lease: rx }\nspawn([tasks]) { saver(s) }", "E0230", "resource already consumed"),
        ("let tasks = TaskScope.new()\nlet (tx,rx) = oneshot<Lease>()\nspawn(tasks) { loader(tx) }\nspawn(tasks) { loader([tx]) }\nclose(tasks)\nmatch rx.finish() { Some(v) => close(v), None => {} };", "E0230", "matching available owner"),
    ] {
        let prefix = format!("{SOURCE}\nfn invalid() uses writes, yields {{ ");
        let start = prefix.len() + marked.find('[').unwrap();
        let end = prefix.len() + marked.find(']').unwrap() - 1;
        let body = marked.replace(['[', ']'], "");
        let source = format!("{prefix}{body} }}");
        let err = compile(&source).err().expect(marked);
        assert!(err.code == code && err.message.contains(message), "{body}: {err:?}");
        assert_eq!((err.span.start, err.span.end), (start, end), "{marked}");
    }
}
