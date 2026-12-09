#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitOptions, EmitTarget};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn run_lune(script: &str) -> String {
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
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
    String::from_utf8(out.stdout).unwrap()
}

fn run_both_backends(name: &str, source: &str) -> String {
    let module = compile(source).unwrap_or_else(|e| {
        let snippet = source.get(e.span.start..e.span.end).unwrap_or("");
        panic!("{name} compile failed ({}) at {:?} ({snippet:?}): {}", e.code, e.span, e.message)
    });
    module
        .run_tests()
        .unwrap_or_else(|e| panic!("{name} reference tests failed ({}): {}", e.code, e.message));

    let luau_mod = module.emit(EmitTarget::Module, None).expect("emit module");
    luau_analyze::check(&format!("{name}-mod"), &luau_mod);

    let luau_rel = module
        .emit_with_options(
            EmitTarget::Module,
            EmitOptions {
                optimize: Some(2),
                release: true,
                mangle: false,
                ..Default::default()
            },
        )
        .expect("emit release module");
    luau_analyze::check(&format!("{name}-rel"), &luau_rel);

    let luau_mangled = module
        .emit_with_options(
            EmitTarget::Module,
            EmitOptions {
                optimize: Some(2),
                release: true,
                mangle: true,
                ..Default::default()
            },
        )
        .expect("emit mangled release module");
    luau_analyze::check(&format!("{name}-mangled"), &luau_mangled);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("{name}.pr"));
    fs::write(&file, source).unwrap();
    for level in ["0", "2"] {
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["test", file.to_str().unwrap(), "--backend", "lune", "--optimize", level])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name} lune -O{level} failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    luau_rel
}

fn fn_body<'a>(code: &'a str, name: &str) -> &'a str {
    let rest = code
        .split_once(&format!("local function f_{name}("))
        .or_else(|| code.split_once(&format!("function functions.f_{name}(")))
        .unwrap_or_else(|| panic!("function {name} not found in:\n{code}"))
        .1;
    let end_local = rest.find("\nlocal function ").unwrap_or(rest.len());
    let end_pub = rest.find("\nfunction functions.").unwrap_or(rest.len());
    &rest[..end_local.min(end_pub)]
}

#[test]
fn phase4_spatial_inline_freeze_and_isolation() {
    let source = r#"
pub record BoxPose {
    center: Vector3,
    cf: CFrame,
}

fn hot_math(cf: CFrame, a: Vector3, b: Vector3) -> number {
    let px = Engine.x(Engine.position(cf))
    let rx = Engine.x(Engine.rightVector(cf))
    let uy = Engine.y(Engine.upVector(cf))
    let lz = Engine.z(Engine.lookVector(cf))
    let d = Engine.magnitude(Engine.delta(a, b))
    let w = Engine.pointToWorld(cf, Engine.add(a, Engine.scale(b, 0.5)))
    px + rx + uy + lz + d + Engine.x(w) + Engine.y(w) + Engine.z(w)
}

pub fn make_vec(x: number, y: number, z: number) -> Vector3 {
    Engine.add(Engine.vector(x, y, z), Engine.vector(1.0, 2.0, 3.0))
}

pub fn make_pose(x: number, y: number, z: number) -> CFrame {
    let p1 = Engine.pose(Engine.vector(x, y, z), 0.3, 0.7, 0.1)
    let p2 = Engine.pose(Engine.vector(1.0, -2.0, 0.5), 0.2, -0.4, 0.25)
    Engine.toWorld(p1, p2)
}

pub fn make_box(x: number, y: number, z: number) -> BoxPose {
    BoxPose {
        center: make_vec(x, y, z),
        cf: make_pose(x, y, z),
    }
}

pub fn make_vecs(n: int) -> Array<Vector3> {
    var out: Array<Vector3> = []
    for i in range(0, n) {
        out = out.push(Engine.vector(to_number(i), to_number(i) * 2.0, -1.0))
    }
    out
}

pub fn accept_vec(v: Vector3) -> number {
    Engine.x(v) + Engine.y(v) + Engine.z(v)
}

pub fn eval_hot(cf: CFrame, a: Vector3, b: Vector3) -> number {
    hot_math(cf, a, b)
}

pub fn parallel_vecs(n: int) -> Array<Vector3> uses yields in serial {
    Parallel.range(n, |i| {
        let f = to_number(i)
        Engine.add(Engine.vector(f, f * 2.0, 1.0), Engine.vector(0.5, 0.5, 0.5))
    })
}

test "phase 4.1 spatial math and parallel vector return" {
    let v = make_vec(1.25, -0.5, 3.0)
    assert abs(Engine.x(v) - 2.25) < 1e-12
    assert abs(Engine.y(v) - 1.5) < 1e-12
    assert abs(Engine.z(v) - 6.0) < 1e-12
    let p = make_pose(2.0, 3.0, 4.0)
    let val = eval_hot(p, v, Engine.vector(0.5, 1.0, -2.0))
    assert val == val
    let pv = parallel_vecs(4)
    assert pv.len() == 4
    assert abs(Engine.x(pv[3] ?? Engine.vector(0.0, 0.0, 0.0)) - 3.5) < 1e-12
}
"#;
    let luau = run_both_backends("phase4_spatial", source);

    let hot = fn_body(&luau, "hot_math");
    assert!(!hot.contains("engine.spatial.x("), "Engine.x not inlined:\n{hot}");
    assert!(!hot.contains("engine.spatial.position("), "Engine.position not folded:\n{hot}");
    assert!(!hot.contains("sp_pos("), "Engine.x(Engine.position(cf)) still allocated:\n{hot}");
    assert!(!hot.contains("sp_right("), "Engine.x(Engine.rightVector(cf)) still allocated:\n{hot}");
    assert!(!hot.contains("sp_up("), "Engine.y(Engine.upVector(cf)) still allocated:\n{hot}");
    assert!(!hot.contains("sp_look("), "Engine.z(Engine.lookVector(cf)) still allocated:\n{hot}");
    assert!(hot.contains("sp_dist("), "magnitude(delta(a,b)) not fused to sp_dist:\n{hot}");

    // Verify pub fn returns are frozen and cross-module / raw tables are rejected.
    let driver = format!(
        r#"
local luau = require("@lune/luau")
local src = [==[{luau}]==]
local m1 = luau.load(luau.compile(src, {{ optimizationLevel = 2 }}))()
local m2 = luau.load(luau.compile(src, {{ optimizationLevel = 2 }}))()

local v1 = m1.make_vec(1, 2, 3)
assert(table.isfrozen(v1), "pub fn Vector3 return must be frozen")
assert(m1.accept_vec(v1) == 12)

local p1 = m1.make_pose(1, 2, 3)
assert(table.isfrozen(p1), "pub fn CFrame return must be frozen")

local b1 = m1.make_box(1, 2, 3)
assert(table.isfrozen(b1.f_center), "nested Vector3 in record must be frozen")
assert(table.isfrozen(b1.f_cf), "nested CFrame in record must be frozen")

local vs = m1.make_vecs(3)
assert(table.isfrozen(vs), "pub fn Array<Vector3> must be frozen")
for i = 1, 3 do
    assert(table.isfrozen(vs[i]), "element Vector3 in pub fn Array must be frozen")
end

-- Raw table rejected
local okRaw, errRaw = pcall(m1.accept_vec, {{1, 2, 3}})
assert(not okRaw and string.find(tostring(errRaw), "E0301", 1, true), "raw table must be rejected")

-- Foreign module Vector3 rejected (cross-module isolation)
local v2 = m2.make_vec(1, 2, 3)
local okForeign, errForeign = pcall(m1.accept_vec, v2)
assert(not okForeign and string.find(tostring(errForeign), "E0301", 1, true), "foreign Vector3 must be rejected")
"#
    );
    run_lune(&driver);
}

#[test]
fn phase4_single_pass_json_codec() {
    let source = r#"
pub enum Status {
    Idle,
    Active(code: int, label: string),
}

pub record Entry {
    id: string,
    count: int,
    ratio: number,
    note: Option<string>,
    status: Status,
    tags: Array<Option<string>>,
}

pub record SaveFile {
    version: int,
    big: int,
    neg_big: int,
    entries: Map<string, Entry>,
}

pub fn roundtrip(save: SaveFile) -> Result<SaveFile, string> {
    let encoded = json_encode(save)
    json_decode<SaveFile>(encoded)
}

pub fn decode_entry(raw: string) -> Result<Entry, string> {
    json_decode<Entry>(raw)
}

test "phase 4.2 single-pass json codec roundtrip and edge cases" {
    var entries: Map<string, Entry> = Map.new()
    entries.set("alpha", Entry {
        id: "a\"b\\c\n\t",
        count: 42,
        ratio: 3.25,
        note: Some("hello é雪"),
        status: Status.Active(7, "ok"),
        tags: [Some("x"), None, Some("y")],
    })
    entries.set("beta", Entry {
        id: "plain_ascii",
        count: 0,
        ratio: -0.5,
        note: None,
        status: Status.Idle,
        tags: [None, None],
    })
    let save = SaveFile {
        version: 3,
        big: 9007199254740991,
        neg_big: -9007199254740991,
        entries: entries,
    }
    match roundtrip(save) {
        Ok(decoded) => { assert decoded == save },
        Err(_) => { assert false },
    }

    // Enum with "fields" appearing before "tag" + extra unknown keys in record + unicode escape
    let raw = "{\"extra\": [1, {\"nested\": true}], \"id\": \"\\u0041\\uD83D\\uDE00\", \"count\": 9, \"ratio\": 1.5, \"note\": null, \"status\": {\"fields\": {\"code\": 12, \"label\": \"go\"}, \"tag\": \"Active\"}, \"tags\": [\"k\", null]}"
    match decode_entry(raw) {
        Ok(e) => {
            assert e.id == "A😀"
            assert e.count == 9
            assert e.note == None
            assert e.status == Status.Active(12, "go")
            assert e.tags == [Some("k"), None]
        },
        Err(_) => { assert false },
    }

    // Duplicate key follows JSON last-value-wins parity with reference interpreter
    let dup = "{\"id\": \"a\", \"id\": \"b\", \"count\": 1, \"ratio\": 1.0, \"note\": null, \"status\": {\"tag\": \"Idle\"}, \"tags\": []}"
    match decode_entry(dup) {
        Ok(e) => { assert e.id == "b" },
        Err(_) => { assert false },
    }

    // Missing required field rejected
    let missing = "{\"id\": \"a\", \"count\": 1, \"ratio\": 1.0, \"note\": null, \"tags\": []}"
    match decode_entry(missing) {
        Ok(_) => { assert false },
        Err(_) => { assert true },
    }
}
"#;
    let _luau = run_both_backends("phase4_json", source);
}

#[test]
fn phase4_ascii_case_trim_and_unit_enum_singletons() {
    let source = r#"
pub enum FilterMode {
    All,
    Favorite,
    Locked,
}

enum PrivateKind {
    A,
    B,
    WithVal(v: int),
}

fn classify_loop(n: int) -> int {
    var acc = 0
    for i in range(0, n) {
        let k = if (mod[i, 2] ?? 0) == 0 { PrivateKind.A } else { PrivateKind.B }
        let m = if (mod[i, 3] ?? 0) == 0 { FilterMode.Favorite } else { FilterMode.All }
        let dk = match k {
            PrivateKind.A => 1,
            PrivateKind.B => 2,
            PrivateKind.WithVal(v) => v,
        }
        let dm = match m {
            FilterMode.Favorite => 10,
            _ => 1,
        }
        acc = acc + dk + dm
    }
    acc
}

pub fn make_mode(flag: bool) -> FilterMode {
    if flag { FilterMode.Locked } else { FilterMode.All }
}

pub fn normalize(s: string) -> string {
    let t = str_trim(s)
    concat(concat(ascii_lower(t), "|"), ascii_upper(t))
}

pub fn run_classify(n: int) -> int {
    classify_loop(n)
}

test "phase 4.3 ascii case, trim fast path, and unit enum singletons" {
    assert normalize("  AbC-123 éß雪 \t\r\n") == "abc-123 éß雪|ABC-123 éß雪"
    assert normalize("already_clean") == "already_clean|ALREADY_CLEAN"
    assert normalize("") == "|"
    assert normalize("   \t\n  ") == "|"
    assert str_trim("\0mid\0") == "\0mid\0"
    assert make_mode(true) == FilterMode.Locked
    assert make_mode(false) == FilterMode.All
    assert run_classify(6) == 3 * (1 + 2) + 2 * 10 + 4 * 1
}
"#;
    let luau = run_both_backends("phase4_strings_enums", source);

    let norm = fn_body(&luau, "normalize");
    assert!(norm.contains("string.lower("), "ascii_lower not lowered to string.lower:\n{norm}");
    assert!(norm.contains("string.upper("), "ascii_upper not lowered to string.upper:\n{norm}");
    assert!(!luau.contains("byte_ops.lower"), "byte_ops.lower should be removed");
    assert!(!luau.contains("text_ops.ascii_upper"), "text_ops.ascii_upper should be removed");

    let loop_fn = fn_body(&luau, "classify_loop");
    assert!(!loop_fn.contains("seal("), "unit enum in loop still calls seal():\n{loop_fn}");
    assert!(loop_fn.contains("UE_"), "unit enum not hoisted to UE_* singleton:\n{loop_fn}");
    assert!(luau.contains("local UE_"), "missing hoisted UE_* declaration");
}

#[test]
fn phase4_per_function_extern_and_array_snapshot_1() {
    let source = r#"
resource Badge {
    deinit in no_yield { assert true }
}

fn bump_pair(a: inout int, b: inout int, delta: int) -> int {
    a = a + delta
    b = b + delta * 2
    a + b
}

fn pure_sum_with_spatial(xs: Array<int>, bias: Vector3) -> number {
    var total = 0
    var acc_a = 1
    var acc_b = 2
    for x in xs {
        total = total + bump_pair(inout acc_a, inout acc_b, x)
    }
    to_number(total) + Engine.x(bias)
}

pub fn run_pure(xs: Array<int>, bias: Vector3) -> number {
    pure_sum_with_spatial(xs, bias)
}

pub fn run_with_resource_in_loop(xs: Array<int>) -> int uses writes {
    var sum = 0
    for x in xs {
        let g = Badge.new()
        dispose(g)
        sum = sum + x
    }
    sum
}

pub fn run_parallel(xs: Array<int>) -> Array<int> uses yields in serial {
    Parallel.map(xs, |x| x + 1)
}

test "phase 4.4 per-function extern analysis preserves direct_inout and avoids array_snapshot" {
    let b = Engine.vector(0.5, 0.0, 0.0)
    assert abs(run_pure([1, 2, 3], b) - 39.5) < 1e-12
    assert run_with_resource_in_loop([4, 5, 6]) == 15
    assert run_parallel([10, 20]) == [11, 21]
}
"#;
    let luau = run_both_backends("phase4_extern_narrowing", source);

    // Pure `bump_pair` must use direct_inout (no `.get()` / `.set()` cell) despite Engine/Parallel/resource in module!
    let bump = fn_body(&luau, "bump_pair");
    assert!(!bump.contains(".get()"), "pure inout helper disabled direct_inout:\n{bump}");
    assert!(!bump.contains(".set("), "pure inout helper disabled direct_inout:\n{bump}");

    // Pure `for x in xs` loop must NOT call array_snapshot or array_snapshot_1!
    let pure_sum = fn_body(&luau, "pure_sum_with_spatial");
    assert!(!pure_sum.contains("array_snapshot("), "pure loop emitted recursive array_snapshot:\n{pure_sum}");
    assert!(!pure_sum.contains("array_snapshot_1("), "pure loop emitted array_snapshot_1:\n{pure_sum}");
    assert!(!pure_sum.contains("set = function("), "pure caller allocated inout closure cell:\n{pure_sum}");

    // `run_with_resource_in_loop` (which calls dispose(g) in the loop) MUST snapshot 1D array via non-recursive `array_snapshot_1`!
    let res_loop = fn_body(&luau, "run_with_resource_in_loop");
    assert!(res_loop.contains("array_snapshot_1("), "resource loop missing array_snapshot_1:\n{res_loop}");
    assert!(!luau.contains("local function array_snapshot<"), "1D-only module emitted unused recursive array_snapshot");
}
