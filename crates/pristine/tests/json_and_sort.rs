mod support;

use pristine::{compile, EmitOptions, EmitTarget};
use support::{luau_analyze, run_lune_opt as run_lune};

#[test]
fn json_codec_round_trips_and_validates_in_reference_and_lune() {
    let source = r#"
type Health = number where 0 <= self && self <= 100;

enum Action {
    Idle,
    Attack(target: string, damage: int),
}

record Profile {
    name: string,
    score: int,
    hp: Health,
    active: bool,
    nick: Option<string>,
    tags: Array<string>,
    meta: Map<string, Option<int>>,
    action: Action,
}

test "json round trip complex record" {
    var meta: Map<string, Option<int>> = Map.new()
    meta["z"] = Some(9)
    meta["a"] = None
    let p = Profile {
        name: "Ada \"L\"\nLine2",
        score: 42,
        hp: Health[87.5] ?? 0.0,
        active: true,
        nick: None,
        tags: ["vip", "beta"],
        meta: meta,
        action: Action.Attack("Boss", 15),
    }
    let encoded = json_encode(p)
    let decoded = match json_decode<Profile>(encoded) {
        Ok(v) => v,
        Err(msg) => {
            assert false
            p
        },
    }
    assert decoded.name == "Ada \"L\"\nLine2"
    assert decoded.score == 42
    assert decoded.hp == 87.5
    assert decoded.active
    assert decoded.nick == None
    assert decoded.tags.len() == 2 && (decoded.tags[0] ?? "") == "vip"
    assert decoded.meta.contains("a") && decoded.meta.contains("z")
    assert match decoded.meta["a"] ?? Some(1) { None => true, Some(_) => false }
    assert match decoded.meta["z"] ?? None { Some(n) => n == 9, None => false }
    assert match decoded.action {
        Action.Attack(t, d) => t == "Boss" && d == 15,
        Action.Idle => false,
    }
    assert decoded.meta == meta
    assert decoded == p
}

test "json unit enum, optional missing field, extra keys, and escapes" {
    let raw = "{\"name\":\"Bob\\u0021\",\"score\":7,\"hp\":50,\"active\":false,\"tags\":[],\"meta\":{},\"action\":{\"tag\":\"Idle\"},\"extra\":123}"
    let ok = match json_decode<Profile>(raw) {
        Ok(p) => p.name == "Bob!" && p.score == 7 && p.nick == None && p.tags.len() == 0 && p.meta.len() == 0 && match p.action { Action.Idle => true, Action.Attack(_, _) => false },
        Err(_) => false,
    }
    assert ok
}

test "json validation errors" {
    assert match json_decode<int>("3.5") { Ok(_) => false, Err(_) => true }
    assert match json_decode<Health>("150.0") { Ok(_) => false, Err(_) => true }
    assert match json_decode<Array<int>>("{}") { Ok(_) => false, Err(_) => true }
    assert match json_decode<Map<string, int>>("[]") { Ok(_) => false, Err(_) => true }
    assert match json_decode<int>("123 trailing") { Ok(_) => false, Err(_) => true }
    let missing_req = "{\"score\":1,\"hp\":1,\"active\":true,\"tags\":[],\"meta\":{},\"action\":{\"tag\":\"Idle\"}}"
    assert match json_decode<Profile>(missing_req) { Ok(_) => false, Err(_) => true }
}

test "scalar only json_encode" {
    assert json_encode(42) == "42"
    assert json_encode(true) == "true"
    assert json_encode("hi") == "\"hi\""
}
"#;
    let module = compile(source).expect("compile json tests");
    module.run_tests().expect("reference json tests");

    let luau_mod = module
        .emit(EmitTarget::Module, None)
        .expect("emit json module");
    luau_analyze::check("json-codec-mod", &luau_mod);

    let luau_tests_strict = module
        .emit(EmitTarget::Tests, None)
        .expect("emit json tests");
    luau_analyze::check("json-codec-tests", &luau_tests_strict);
    run_lune(&luau_tests_strict, 0);
    run_lune(&luau_tests_strict, 2);
}

#[test]
fn empty_records_validate_unknown_fields_without_unused_key_bindings() {
    let source = r#"
record Empty {}
pub fn accepts(s:string) -> bool {
    match json_decode<Empty>(s) {
        Ok(v) => v == Empty {} && json_encode(v) == "{}",
        Err(_) => false,
    }
}
test "ignored fields must still be valid JSON" {
    assert accepts("{}") && accepts("{\"ignored\":[true,null,{\"n\":0}]}")
    assert !accepts("[]") && !accepts("{\"bad\":[1,]}")
}
"#;
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for mode in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check_clean("empty-record", &code);
        luau_analyze::check_v2("empty-record", &code, false);
        let host = format!(
            r#"local api = (function()
{code}
end)()
assert(api.accepts('{{}}') and api.accepts('{{"ignored":[true,null,{{"n":0}}]}}'))
assert(not api.accepts('[]') and not api.accepts('{{"bad":[1,]}}'))
assert(api.accepts(string.rep('{{"k":',64)..'0'..string.rep('}}',64)))
assert(not api.accepts(string.rep('{{"k":',65)..'0'..string.rep('}}',65)))
print('ok')"#
        );
        for level in 0..=2 {
            assert_eq!(run_lune(&host, level).trim(), "ok");
        }
    }
}

#[test]
fn json_rejects_unsupported_types_at_compile_time() {
    assert_eq!(
        compile("pub fn f(b: bytes) -> string { json_encode(b) }")
            .err()
            .unwrap()
            .code,
        "E0201"
    );
    assert_eq!(
        compile("pub fn f(s: string) -> Result<Map<int, string>, string> { json_decode<Map<int, string>>(s) }")
            .err()
            .unwrap()
            .code,
        "E0201"
    );
    assert_eq!(
        compile("pub fn f(s: string) -> Result<Option<Option<int>>, string> { json_decode<Option<Option<int>>>(s) }")
            .err()
            .unwrap()
            .code,
        "E0201"
    );
}

#[test]
fn array_set_index_assign_sort_and_sort_by_work_identically_in_reference_and_lune() {
    let source = r#"
record Entry { name: string, score: int, order: int }

fn by_score_desc(a: Entry, b: Entry) -> int {
    b.score - a.score
}

fn mutate_first(xs: inout Array<int>, v: int) {
    xs[0] = v
}

test "array set and index assign preserve snapshot semantics" {
    var xs = [10, 20, 30]
    let snap = xs
    xs[1] = 99
    assert (snap[1] ?? 0) == 20
    assert (xs[1] ?? 0) == 99

    mutate_first(inout xs, 5)
    assert (xs[0] ?? 0) == 5

    let updated = xs.set(2, 77)
    assert match updated {
        Some(ys) => (ys[2] ?? 0) == 77 && (xs[2] ?? 0) == 30,
        None => false,
    }
    assert match xs.set(5, 1) { Some(_) => false, None => true }
    assert match xs.set(-1, 1) { Some(_) => false, None => true }
}

test "array sort on scalars" {
    let nums = [5, 1, 4, 2, 8, 2].sort()
    assert nums == [1, 2, 2, 4, 5, 8]

    let floats = [3.5, -1.0, 0.0, 2.25].sort()
    assert floats == [-1.0, 0.0, 2.25, 3.5]

    let words = ["pear", "apple", "banana", "apple"].sort()
    assert words == ["apple", "apple", "banana", "pear"]

    let flags = [true, false, true, false].sort()
    assert flags == [false, false, true, true]

    let empty: Array<int> = []
    assert empty.sort().len() == 0
}

test "array sort_by is stable across ties" {
    let board = [
        Entry { name: "a", score: 10, order: 1 },
        Entry { name: "b", score: 30, order: 2 },
        Entry { name: "c", score: 20, order: 3 },
        Entry { name: "d", score: 30, order: 4 },
        Entry { name: "e", score: 20, order: 5 },
    ]
    let ranked = board.sort_by(by_score_desc)
    assert (ranked[0] ?? Entry { name: "", score: 0, order: 0 }).name == "b"
    assert (ranked[1] ?? Entry { name: "", score: 0, order: 0 }).name == "d"
    assert (ranked[2] ?? Entry { name: "", score: 0, order: 0 }).name == "c"
    assert (ranked[3] ?? Entry { name: "", score: 0, order: 0 }).name == "e"
    assert (ranked[4] ?? Entry { name: "", score: 0, order: 0 }).name == "a"
}
"#;
    let module = compile(source).expect("compile array tests");
    module.run_tests().expect("reference array tests");

    let luau_mod = module
        .emit(EmitTarget::Module, None)
        .expect("emit array module");
    luau_analyze::check("array-sort-mod", &luau_mod);

    let luau_tests_strict = module
        .emit(EmitTarget::Tests, None)
        .expect("emit array tests");
    luau_analyze::check("array-sort-tests", &luau_tests_strict);
    run_lune(&luau_tests_strict, 0);
    run_lune(&luau_tests_strict, 2);

    // Out-of-bounds array index assignment traps with R0001.
    let oob = compile("pub fn boom() { var xs = [1, 2]; xs[5] = 9 }").unwrap();
    assert_eq!(oob.run("boom", &[]).err().unwrap().code, "R0001");

    // Records cannot use bare .sort() — must use .sort_by().
    let bad_sort = "record R { x: int }\npub fn f(xs: Array<R>) -> Array<R> { xs.sort() }";
    assert_eq!(compile(bad_sort).err().unwrap().code, "E0201");

    // Impure (writes) comparator rejected by .sort_by().
    let bad_cmp = r#"
fn impure(a: int, b: int) -> int uses writes { a - b }
pub fn f(xs: Array<int>) -> Array<int> uses writes { xs.sort_by(impure) }
"#;
    assert_eq!(compile(bad_cmp).err().unwrap().code, "E0224");
}

#[test]
fn specialized_encoders_only_include_the_decimal_formatter_when_reachable() {
    for (field, needs_decimal) in [
        ("int", false),
        ("Array<Option<string>>", false),
        ("Array<Option<number>>", true),
        ("Map<string, Health>", true),
    ] {
        let data = format!(
            "type Health = number where 0 <= self && self <= 100;\n\
             record Payload {{ data: {field} }}\n\
             pub fn encode(p:Payload) -> string {{ json_encode(p) }}"
        );
        let m = compile(&data).unwrap();
        let code = m
            .emit_with_options(EmitTarget::Module, EmitOptions::release())
            .unwrap();
        assert_eq!(
            code.contains("local function json_number("),
            needs_decimal,
            "{field}"
        );
        luau_analyze::check_clean("encoder_helpers", &code);
        luau_analyze::check_v2("encoder_helpers", &code, false);
    }
}
