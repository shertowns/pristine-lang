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

record Coord { x: int, y: int }

pub fn map_and_set_in_frame(m: Map<string, Option<int>>, s: Set<int>) -> int in frame {
    let from_map = match m.get("a") {
        Some(inner) => match inner {
            Some(v) => v * 10,
            None => 1,
        },
        None => 0,
    }
    var sum = from_map + s.len()
    for n in s {
        if n == 20 { continue }
        sum = sum + n
        if n >= 30 { break }
    }
    sum
}

test "map get handles plain values, composite keys, and nested Option values" {
    var m: Map<string, Option<int>> = Map.new()
    m["a"] = Some(5)
    m["b"] = None
    assert match m.get("a") {
        Some(inner) => match inner { Some(v) => v == 5, None => false },
        None => false,
    }
    assert match m.get("b") {
        Some(inner) => match inner { Some(_) => false, None => true },
        None => false,
    }
    assert match m.get("c") { Some(_) => false, None => true }

    var plain: Map<string, int> = Map.new()
    plain["hp"] = 100
    assert match plain.get("hp") { Some(v) => v == 100, None => false }
    assert match plain.get("mp") { Some(_) => false, None => true }
    assert (plain.get("hp")[] ?? 0) == 100
    assert (plain.get("mp")[] ?? -1) == -1
    assert if let v = plain.get("hp")[] { v == 100 } else { false }

    var comp: Map<(int, string), int> = Map.new()
    comp[(1, "x")] = 42
    assert match comp.get((1, "x")) { Some(v) => v == 42, None => false }
    assert match comp.get((1, "y")) { None => true, Some(_) => false }
}

test "set len and deterministic for-in iteration on scalar and composite sets" {
    let empty_ints: Set<int> = Set.new()
    assert empty_ints.len() == 0

    let ints = empty_ints.insert(30).insert(10).insert(40).insert(20).insert(10)
    assert ints.len() == 4
    var ordered: Array<int> = []
    for x in ints {
        ordered = ordered.push(x)
    }
    assert ordered == [10, 20, 30, 40]

    // Inline set expression + break/continue
    var clipped: Array<int> = []
    for x in ints.insert(5) {
        if x == 10 { continue }
        if x > 25 { break }
        clipped = clipped.push(x)
    }
    assert clipped == [5, 20]

    let words: Set<string> = Set.new().insert("charlie").insert("alpha").insert("bravo")
    assert words.len() == 3
    var word_order: Array<string> = []
    for w in words {
        word_order = word_order.push(w)
    }
    assert word_order == ["alpha", "bravo", "charlie"]

    let bools: Set<bool> = Set.new().insert(true).insert(false)
    assert bools.len() == 2
    var bool_order: Array<bool> = []
    for b in bools {
        bool_order = bool_order.push(b)
    }
    assert bool_order == [false, true]

    let coords: Set<Coord> = Set.new()
        .insert(Coord { x: 2, y: 1 })
        .insert(Coord { x: 1, y: 5 })
        .insert(Coord { x: 1, y: 2 })
        .insert(Coord { x: 1, y: 2 })
    assert coords.len() == 3
    var coord_order: Array<int> = []
    for c in coords {
        coord_order = coord_order.push(c.x * 10 + c.y)
    }
    assert coord_order == [12, 15, 21]

    let pairs: Set<(int, string)> = Set.new()
        .insert((2, "a"))
        .insert((1, "z"))
        .insert((1, "a"))
    assert pairs.len() == 3
    var pair_order: Array<string> = []
    for p in pairs {
        let (n, s) = p
        pair_order = pair_order.push(s)
        assert n >= 1
    }
    assert pair_order == ["a", "z", "a"]

    let slots: Set<Slot> = Set.new().insert(Slot.Head).insert(Slot.Boots).insert(Slot.Chest)
    assert slots.len() == 3
    var slot_count = 0
    for sl in slots {
        match sl {
            Slot.Boots => { slot_count = slot_count + 1 }
            Slot.Chest => { slot_count = slot_count + 10 }
            Slot.Head => { slot_count = slot_count + 100 }
        }
    }
    assert slot_count == 111

    var m: Map<string, Option<int>> = Map.new()
    m["a"] = Some(5)
    assert map_and_set_in_frame(m, ints) == 50 + 4 + 10 + 30
    m["a"] = None
    assert map_and_set_in_frame(m, ints) == 1 + 4 + 10 + 30
    m.remove("a")
    assert map_and_set_in_frame(m, ints) == 0 + 4 + 10 + 30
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
