#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};
use std::io::Write;
use std::process::{Command, Stdio};

fn run_lune(script: &str) {
    let lune = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/.bin/lune");
    let mut child = Command::new(&lune)
        .args(["run", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lune");
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "Lune failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn array_and_map_operations_match_between_reference_and_lune() {
    let source = r#"
enum Slot { Head, Chest, Boots }
record Bag { scores: Map<string, int> }

fn drop_key(m: inout Map<int, string>, k: int) {
    m.remove(k)
}

test "array len get index push concat slice" {
    let a = [10, 20, 30]
    assert a.len() == 3
    assert match a.get(0) { Some(v) => v == 10, None => false }
    assert match a.get(2) { Some(v) => v == 30, None => false }
    assert match a.get(-1) { Some(_) => false, None => true }
    assert match a.get(3) { Some(_) => false, None => true }
    assert (a[1] ?? -1) == 20
    assert (a[9] ?? -1) == -1
    assert (a[-1] ?? -1) == -1

    let b = a.push(40)
    assert a.len() == 3
    assert b.len() == 4
    assert (b[3] ?? 0) == 40

    let c = b.concat([50, 60])
    assert c.len() == 6
    assert (c[5] ?? 0) == 60

    let s1 = c.slice(1, 4)
    assert s1.len() == 3
    assert (s1[0] ?? 0) == 20 && (s1[2] ?? 0) == 40
    let s2 = c.slice(-5, 2)
    assert s2.len() == 2 && (s2[0] ?? 0) == 10 && (s2[1] ?? 0) == 20
    let s3 = c.slice(4, 2)
    assert s3.len() == 0
    let s4 = c.slice(4, 99)
    assert s4.len() == 2 && (s4[1] ?? 0) == 60

    let units: Array<()> = [(), ()]
    assert units.len() == 2
    assert match units.get(1) { Some(_) => true, None => false }
    assert match units.get(2) { Some(_) => false, None => true }
}

test "map len contains remove and snapshot isolation" {
    var m: Map<string, Option<int>> = Map.new()
    assert m.len() == 0
    assert !m.contains("a")

    m["a"] = Some(5)
    m["b"] = None
    assert m.len() == 2
    assert m.contains("a")
    assert m.contains("b")

    let snap = m
    m.remove("b")
    m.remove("missing")
    assert m.len() == 1
    assert !m.contains("b")
    assert snap.len() == 2
    assert snap.contains("b")

    var bag = Bag { scores: Map.new() }
    bag.scores["alice"] = 10
    bag.scores["bob"] = 20
    assert bag.scores.len() == 2
    bag.scores.remove("alice")
    assert bag.scores.len() == 1
    assert !bag.scores.contains("alice")
    assert bag.scores.contains("bob")

    var by_id: Map<int, string> = Map.new()
    by_id[1] = "one"
    by_id[2] = "two"
    drop_key(inout by_id, 1)
    assert by_id.len() == 1
    assert !by_id.contains(1)
    assert by_id.contains(2)

    var comp: Map<(int, string), int> = Map.new()
    comp[(1, "x")] = 10
    comp[(1, "y")] = 20
    comp[(2, "x")] = 30
    assert comp.len() == 3
    assert comp.contains((1, "x"))
    comp.remove((1, "x"))
    assert comp.len() == 2
    assert !comp.contains((1, "x"))
    assert comp.contains((1, "y"))
    comp.remove((1, "y"))
    assert comp.len() == 1
    assert comp.contains((2, "x"))
}

test "for map supports int u32 i32 bool and enum keys" {
    var ints: Map<int, int> = Map.new()
    ints[1] = 10
    ints[2] = 20
    ints[3] = 30
    ints.remove(2)
    var ksum = 0
    var vsum = 0
    for (k, v) in ints {
        ksum = ksum + k
        vsum = vsum + v
    }
    assert ksum == 4 && vsum == 40

    var flags: Map<bool, int> = Map.new()
    flags[true] = 7
    flags[false] = 3
    var bsum = 0
    for (k, v) in flags {
        if k { bsum = bsum + v * 10 } else { bsum = bsum + v }
    }
    assert bsum == 73

    var gear: Map<Slot, int> = Map.new()
    gear[Slot.Head] = 5
    gear[Slot.Boots] = 9
    var gsum = 0
    var saw_head = false
    for (slot, armor) in gear {
        gsum = gsum + armor
        if slot == Slot.Head { saw_head = true }
    }
    assert gsum == 14 && saw_head
}
"#;

    let module = compile(source).expect("compile containers");
    module.run_tests().expect("reference tests");

    let luau_module = module.emit(EmitTarget::Module, None).expect("emit module");
    luau_analyze::check("containers-module", &luau_module);

    let luau_tests = module.emit(EmitTarget::Tests, None).expect("emit tests");
    luau_analyze::check("containers-tests", &luau_tests);
    run_lune(&luau_tests);
}

#[test]
fn array_and_map_errors_are_rejected() {
    let err = compile("pub fn f(m: Map<string, int>) { m.remove(\"a\") }")
        .err()
        .expect("expected error");
    assert_eq!(err.code, "E0211");

    let err = compile("pub fn f(a: Array<int>) -> int { a[0] }")
        .err()
        .expect("expected error");
    assert_eq!(err.code, "E0209");

    let err = compile(
        "pub fn f(m: Map<(int, int), int>) -> int { var n = 0 for (k, v) in m { n = n + v } n }",
    )
    .err()
    .expect("expected error");
    assert_eq!(err.code, "E0201");
}
