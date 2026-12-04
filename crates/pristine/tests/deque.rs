#[path = "support/luau_analyze.rs"]
mod analyzer;

use pristine::{EmitTarget, Value};
use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/deque.pr");

#[test]
fn guarded_reference_handles() {
    let a = pristine::compile(SOURCE).unwrap();
    let b = pristine::compile(SOURCE).unwrap();
    let q = a.run("new_queue", &[]).unwrap();
    let wrong = a.run("flag_queue", &[]).unwrap();
    let foreign = b.run("new_queue", &[]).unwrap();
    for invalid in [Value::Array(vec![]), wrong, foreign] {
        assert_eq!(a.run("size", &[invalid]).unwrap_err().code, "E0301");
    }
    assert_eq!(
        a.run("push", &[q.clone(), Value::Bool(true)])
            .unwrap_err()
            .code,
        "E0301"
    );
    assert_eq!(a.run("size", &[q]).unwrap(), Value::Int(0));
}

#[test]
fn records_preserve_borrowed_player_identity() {
    let source = "
        record Hit { who: Player, points: int }
        fn queued(p: Player) -> Player uses reads, writes {
            let hits: Deque<Hit> = Deque.new()
            hits.append(Hit { who: p, points: 2 })
            match hits.popFront() { Some(hit) => hit.who, None => p }
        }";
    let module = pristine::compile(source).unwrap();
    let player = Value::Engine(pristine::ModelInstance::player("Ada", 12));
    assert_eq!(
        module.run("queued", std::slice::from_ref(&player)).unwrap(),
        player
    );
}

#[test]
fn deque_effects_and_payloads_are_checked() {
    for (source, code) in [
        ("fn f() -> Deque<int> { Deque.new() }", "E0222"),
        ("fn f() uses writes { let q = Deque.new() }", "E0201"),
        ("fn f(q: Deque<int>) -> int { q.len() }", "E0222"),
        ("fn f(q: Deque<int>) -> Option<int> { q.get(1) }", "E0222"),
        ("fn f(q: Deque<int>) -> Array<int> { q.toArray() }", "E0222"),
        ("fn f(q: Deque<Option<int>>) uses reads { let xs = q.toArray() }", "E0214"),
        ("fn f(q: Deque<int>) uses reads { q.append(0) }", "E0222"),
        (
            "fn f(q: Deque<int>) -> Option<int> uses reads { q.popFront() }",
            "E0222",
        ),
        (
            "fn f(q: Deque<int>) -> bool uses reads { q.replace(1, 0) }",
            "E0222",
        ),
        (
            "fn f(q: Deque<int>) uses writes { q.append(false) }",
            "E0201",
        ),
        (
            "fn f(q: Deque<int>) -> Option<int> uses reads { q.get(1.5) }",
            "E0201",
        ),
        (
            "fn f(q: Deque<int>) -> bool uses writes { q.replace(1, false) }",
            "E0201",
        ),
        (
            "fn f(q: Deque<int>, a: atom<bool>) uses writes { a.update(|v| q.replace(1, 3)) }",
            "E0222",
        ),
        (
            "record Bad { state: atom<int> } fn f(q: Deque<Bad>) {}",
            "E0232",
        ),
        (
            "record Bad { state: Deque<int> } fn f(q: atom<Bad>) {}",
            "E0232",
        ),
        ("fn f(q: Deque<Deque<int>>) {}", "E0232"),
        ("fn f(q: Deque<Connection>) {}", "E0232"),
        ("fn f(q: Deque<fn(int) -> int>) {}", "E0232"),
        ("fn f<T>(q: Deque<T>) {}", "E0232"),
    ] {
        let diagnostic = pristine::compile(source).err().expect(source);
        assert_eq!(diagnostic.code, code, "{source}: {diagnostic:?}");
    }
}

#[test]
fn guarded_luau_handles() {
    let module = pristine::compile(SOURCE).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    analyzer::check("deque", &code);
    let dir = tempfile::tempdir().unwrap();
    for file in ["a.luau", "b.luau"] {
        fs::write(dir.path().join(file), &code).unwrap();
    }
    fs::write(
        dir.path().join("check.luau"),
        r#"
local a, b = require("./a"), require("./b")
local q = a.new_queue()
for _, fake in {{}, table.clone(q), a.flag_queue(), b.new_queue()} do
    assert(not pcall(a.size, fake))
end
assert(not pcall(a.push, q, false))
assert(not pcall(a.get, q, 1.5))
assert(a.size(q) == 0)
a.push(q, 9)
local items = a.snapshot(q)
assert(items[1] == 9 and table.isfrozen(items))
assert(not pcall(function() items[1] = 10 end))
assert(a.get(q, 1) == 9)
"#,
    )
    .unwrap();
    let run = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path())
        .args(["run", "check.luau"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn file_and_package_entry_points() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src/lib.pr");
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(&source, SOURCE).unwrap();
    fs::write(
        dir.path().join("pristine.toml"),
        "[crate]\nname='deques'\nversion='1.0.0'\ncapabilities=['reads','writes']\n",
    )
    .unwrap();
    for (path, backend) in [(source.as_path(), "reference"), (dir.path(), "lune")] {
        let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("test")
            .arg(path)
            .args(["--backend", backend])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(String::from_utf8_lossy(&run.stdout).contains("2 tests passed"));
    }
}
