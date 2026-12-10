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

    // Also emit and execute `EmitTarget::Tests` in release mode at -O2 so SROA,
    // dual direct_inout, flat concat, and AOT JSON `_je`/`_jd` all execute at runtime!
    let luau_tests_rel = module
        .emit_with_options(EmitTarget::Tests, EmitOptions::release())
        .expect("emit release tests");
    let rel_file = dir.path().join(format!("{name}_rel_tests.luau"));
    fs::write(&rel_file, &luau_tests_rel).unwrap();
    let rel_runner = format!(
        r#"local fs = require("@lune/fs")
local luau = require("@lune/luau")
local src = fs.readFile({:?})
local fn, err = luau.load(luau.compile(src, {{ optimizationLevel = 2 }}))
assert(fn, tostring(err))
fn()
"#,
        rel_file.to_str().unwrap()
    );
    run_lune(&rel_runner);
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
    assert!(
        hot.contains("sp_dist(") || hot.contains("math.sqrt("),
        "magnitude(delta(a,b)) not fused:\n{hot}"
    );
    assert!(!hot.contains("sp_delta("), "delta still allocated:\n{hot}");
    assert!(!hot.contains("sp_scale("), "scale still allocated:\n{hot}");
    assert!(!hot.contains("sp_add("), "add still allocated:\n{hot}");
    assert!(!hot.contains("sp_pt_world("), "pointToWorld still allocated:\n{hot}");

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

#[test]
fn phase4_string_concat_flatten_and_fast_int_text() {
    let source = r#"
pub fn fmt_label(prefix: string, a: int, b: int, suffix: string) -> string {
    concat(prefix, concat("|", concat(int_text(a), concat(":", concat(int_text(b), suffix)))))
}

test "flat concat and int_text edge values" {
    assert fmt_label("k", 0, -0, "!") == "k|0:0!"
    assert fmt_label("k", 42, -99, "!") == "k|42:-99!"
    assert fmt_label("m", 9999999999999, -9999999999999, "") == "m|9999999999999:-9999999999999"
    assert fmt_label("b", 10000000000000, -10000000000000, "") == "b|10000000000000:-10000000000000"
    assert fmt_label("x", 9007199254740991, -9007199254740991, "") == "x|9007199254740991:-9007199254740991"
}
"#;
    let luau = run_both_backends("phase4_flat_concat", source);
    let body = fn_body(&luau, "fmt_label");
    assert!(body.contains("n_int_text("), "int_text should lower to local n_int_text:\n{body}");
    assert!(!body.contains("text_ops.int_text"), "int_text should not call text_ops.int_text:\n{body}");
    assert!(!body.contains(".. ("), "nested concat was not flattened:\n{body}");
}

#[test]
fn phase4_vector3_sroa_dual_inout_and_r0001_parity() {
    let source = r#"
pub record Counter {
    val: int,
}

fn abs_vec(v: Vector3) -> Vector3 {
    Engine.vector(abs(Engine.x(v)), abs(Engine.y(v)), abs(Engine.z(v)))
}

pub fn rot_box(size: Vector3, cf: CFrame) -> Vector3 {
    let r = Engine.scale(abs_vec(Engine.rightVector(cf)), Engine.x(size))
    let u = Engine.scale(abs_vec(Engine.upVector(cf)), Engine.y(size))
    let l = Engine.scale(abs_vec(Engine.lookVector(cf)), Engine.z(size))
    Engine.add(Engine.add(r, u), l)
}

fn sat_axis(axis: Vector3, delta: Vector3, h0: Vector3) -> bool {
    if Engine.magnitude(axis) < 0.000001 { return false }
    let bound = abs(Engine.dot(axis, h0)) * 1.0 + abs(Engine.x(axis)) * 1.0
    abs(Engine.dot(delta, axis)) > bound
}

pub fn check_sat(cf: CFrame, center: Vector3) -> bool {
    let h0 = Engine.rightVector(cf)
    let w0 = Engine.vector(1.0, 0.0, 0.0)
    let delta = Engine.delta(center, Engine.position(cf))
    if sat_axis(Engine.cross(h0, w0), delta, h0) { return false }
    true
}

pub fn bump_counter(c: inout Counter, step: int) -> int {
    c = Counter { val: c.val + step }
    if step < 0 {
        assert false
    }
    c.val
}

pub fn gather_points(origin: Vector3, count: int, c: inout Counter) -> Array<Vector3> {
    var pts: Array<Vector3> = []
    for i in range(0, count) {
        var best = origin
        for j in range(0, 3) {
            let n = bump_counter(inout c, 1)
            let cand = Engine.add(origin, Engine.vector(to_number(n), to_number(j), to_number(i)))
            var min_d = 1e300
            for other in pts {
                min_d = min(min_d, Engine.magnitude(Engine.delta(cand, other)))
            }
            if min_d > 0.0 {
                best = cand
            }
        }
        pts = pts.push(best)
    }
    pts
}

pub fn drive_internal(origin: Vector3, cf: CFrame) -> number {
    var c = Counter { val: 0 }
    let pts = gather_points(origin, 3, inout c)
    let rb = rot_box(origin, cf)
    let ok = check_sat(cf, rb)
    let mut_bonus = if ok { 1.0 } else { 0.0 }
    to_number(pts.len() + c.val) + Engine.x(rb) + mut_bonus
}

pub fn overflow_unused_y(a: Vector3, b: Vector3) -> number {
    let sum = Engine.add(a, b)
    Engine.x(sum)
}

pub fn reassign_vec3(flag: bool) -> number {
    var v = Engine.vector(1.0, 2.0, 3.0)
    if flag {
        v = Engine.add(v, Engine.vector(10.0, 20.0, 30.0))
    }
    Engine.x(v) + Engine.y(v) + Engine.z(v)
}

test "sroa geometry, var reassignment, and dual direct_inout parity" {
    let cf = Engine.pose(Engine.vector(1.0, 2.0, 3.0), 0.1, 0.2, 0.3)
    let rb = rot_box(Engine.vector(2.0, 3.0, 4.0), cf)
    assert Engine.x(rb) > 0.0 && Engine.y(rb) > 0.0 && Engine.z(rb) > 0.0
    let d = drive_internal(Engine.vector(2.0, 3.0, 4.0), cf)
    assert d > 10.0
    assert abs(reassign_vec3(true) - 66.0) < 1e-12
    assert abs(reassign_vec3(false) - 6.0) < 1e-12
}
"#;
    let luau = run_both_backends("phase4_vector3_sroa", source);

    // `rot_box` local body must have zero spatial table allocations (`sp_add`/`sp_scale`/`sp_right`/`sp_vec`).
    let rot = fn_body(&luau, "rot_box");
    assert!(!rot.contains("sp_right("), "rot_box still allocates rightVector:\n{rot}");
    assert!(!rot.contains("sp_scale("), "rot_box still allocates scale:\n{rot}");
    assert!(!rot.contains("sp_add("), "rot_box still allocates add:\n{rot}");
    assert!(!rot.contains("sp_vec("), "rot_box still allocates vec:\n{rot}");

    // `check_sat` local body must pass cross product as 3 scalar registers with zero `sp_cross`.
    let sat = fn_body(&luau, "check_sat");
    assert!(!sat.contains("sp_cross("), "check_sat still allocates sp_cross:\n{sat}");
    assert!(!sat.contains("sp_pos("), "check_sat still allocates sp_pos:\n{sat}");

    // `gather_points` local body must use direct_inout (no `.get()`/`.set()`), no `snapshot(`, no `arr_push_local(`.
    let gather = fn_body(&luau, "gather_points");
    assert!(!gather.contains(".get()"), "gather_points local lost direct_inout:\n{gather}");
    assert!(!gather.contains("snapshot("), "gather_points snapshotted immutable Vector3:\n{gather}");
    assert!(!gather.contains("arr_push_local("), "gather_points froze read-only ForArray target:\n{gather}");
    assert!(gather.contains("table.insert("), "gather_points should push in-place:\n{gather}");

    // Verify shadowing and unused overflowed component in Vector3 SROA traps R0001 in BOTH Reference and Lune,
    // and external pub fn inout wrapper preserves eager write-back on panic (B3.4).
    let driver = format!(
        r#"
local luau = require("@lune/luau")
local src = [==[{luau}]==]
local m = luau.load(luau.compile(src, {{ optimizationLevel = 2 }}))()
assert(math.abs(m.reassign_vec3(true) - 66) < 1e-12)
assert(math.abs(m.reassign_vec3(false) - 6) < 1e-12)
"#
    );
    run_lune(&driver);

    // Verify unused overflowed component in Vector3 SROA traps R0001 in BOTH Reference and Lune!
    let overflow_src = r#"
pub fn trigger_overflow() -> number {
    let a = Engine.vector(1.0, 1e308, 0.0)
    let b = Engine.vector(2.0, 1e308, 0.0)
    let c = Engine.add(a, b)
    Engine.x(c)
}

pub fn pub_inout_panic(x: inout int) -> int {
    x = x + 5
    assert false
    x
}

pub fn call_internal_inout() -> int {
    var v = 10
    if false {
        let _ = pub_inout_panic(inout v)
    }
    v
}
"#;
    let checked = compile(overflow_src).expect("check overflow_src");
    let ref_err = checked.run("trigger_overflow", &[]);
    assert!(ref_err.is_err(), "reference must trap on unused Vector3 y overflow");
    let rel_luau = checked
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .expect("emit release");
    let driver3 = format!(
        r#"
local luau = require("@lune/luau")
local src = [==[{rel_luau}]==]
local m = luau.load(luau.compile(src, {{ optimizationLevel = 2 }}))()
local ok, err = pcall(m.trigger_overflow)
assert(not ok and string.find(tostring(err), "R0001", 1, true), "SROA must trap R0001 on unused y overflow, got: " .. tostring(err))

local seen = 10
local cell = {{
    get = function() return seen end,
    set = function(v) seen = v end,
}}
local ok2, _ = pcall(m.pub_inout_panic, cell)
assert(not ok2, "pub_inout_panic must panic on assert false")
assert(seen == 15, "external pub fn inout wrapper must preserve eager write-back on panic, got: " .. tostring(seen))
"#
    );
    run_lune(&driver3);
}

#[test]
fn phase4_aot_json_codec_canonical_and_edge_cases() {
    let source = r#"
pub enum Mode {
    Off,
    On(level: u32, tag: string),
}

pub record Item {
    name: string,
    qty: int,
    delta: i32,
    note: Option<string>,
    mode: Mode,
}

pub record Bag {
    items: Map<string, Item>,
    tags: Array<string>,
    scores: Map<string, int>,
    limit: u32,
    active: bool,
}

pub fn enc_bag(b: Bag) -> string { json_encode(b) }
pub fn dec_bag(s: string) -> Result<Bag, string> { json_decode<Bag>(s) }

test "aot json codec roundtrip, canonical and non-canonical edge cases" {
    var items: Map<string, Item> = Map.new()
    items["k_b"] = Item { name: "plain", qty: 0, delta: -42, note: None, mode: Mode.Off }
    items["k_a"] = Item { name: "esc\"\\\n\t", qty: 9007199254740991, delta: 2147483647, note: Some("hi😀"), mode: Mode.On(7, "fast") }
    var scores: Map<string, int> = Map.new()
    scores["z"] = -9007199254740991
    scores["a"] = 123
    let bag = Bag { items: items, tags: ["x", "y\"z"], scores: scores, limit: 4294967295, active: true }
    let encoded = enc_bag(bag)
    match dec_bag(encoded) {
        Ok(d) => { assert d == bag },
        Err(_) => { assert false },
    }
    // Non-canonical key order + whitespace + extra unknown key + duplicate key overriding invalid earlier value
    let messy = " { \"extra\": [1, 2], \"active\": true, \"limit\": 5, \"scores\": { \"a\": \"bad\", \"a\": 9 }, \"tags\": [\"t\"], \"items\": {} } "
    match dec_bag(messy) {
        Ok(d) => {
            assert d.limit == 5 && d.active && d.tags == ["t"] && (d.scores["a"] ?? 0) == 9
        },
        Err(_) => { assert false },
    }
    // Leading zero must be rejected!
    match dec_bag("{\"items\":{},\"tags\":[],\"scores\":{},\"limit\":01,\"active\":true}") {
        Ok(_) => { assert false },
        Err(_) => { assert true },
    }
    // Out-of-range u32 must be rejected!
    match dec_bag("{\"items\":{},\"tags\":[],\"scores\":{},\"limit\":-1,\"active\":true}") {
        Ok(_) => { assert false },
        Err(_) => { assert true },
    }
    // Trailing garbage must be rejected!
    match dec_bag("{\"items\":{},\"tags\":[],\"scores\":{},\"limit\":1,\"active\":true} trailing") {
        Ok(_) => { assert false },
        Err(_) => { assert true },
    }
}
"#;
    let luau = run_both_backends("phase4_aot_json", source);
    assert!(luau.contains("_je.r0("), "release json_encode must use AOT _je.r0");
    assert!(luau.contains("_jd.r0("), "release json_decode must use AOT _jd.r0");
    assert!(luau.contains("buffer.readu32("), "AOT json_decode must emit buffer.readu32 fast path");
}

#[test]
fn phase4_sroa_soundness_and_scoping_regressions() {
    // Generate 35 chained vector ops and 50 distinct Vector3 locals to exercise Luau's 200-local limit.
    let mut chain_stmts = String::new();
    for _ in 0..35 {
        chain_stmts.push_str("    v = Engine.add(Engine.scale(v, 0.5), Engine.cross(a, b))\n");
    }
    let mut many_lets = String::new();
    let mut many_sum = String::from("0.0");
    for i in 0..50 {
        many_lets.push_str(&format!(
            "    let vec_{i} = Engine.vector({i}.0, {}.0, {}.0)\n",
            i + 1,
            i + 2
        ));
        many_sum.push_str(&format!(" + Engine.x(vec_{i})"));
    }

    let source = format!(
        r#"
// Finding #1: return_vec3 must NOT drop y/z when body has owner-wrapped statements (defer)
fn make_vec_with_defer() -> Vector3 {{
    defer {{ assert true }}
    Engine.vector(1.0, 2.0, 3.0)
}}

fn make_vec_tail_if_defer(flag: bool) -> Vector3 {{
    if flag {{
        defer {{ assert true }}
        Engine.vector(4.0, 5.0, 6.0)
    }} else {{
        Engine.vector(7.0, 8.0, 9.0)
    }}
}}

// Finding #2: emit_inline_vec3_call must not duplicate argument side effects on fallback
fn pick_vec(flag: bool, a: Vector3, b: Vector3) -> Vector3 {{
    if flag {{ a }} else {{ b }}
}}

fn inc_and_vec(counter: atom<int>, v: Vector3) -> Vector3 uses writes {{
    let _ = counter.update(|n| n + 1)
    v
}}

fn inc_and_num(counter: atom<int>, x: number) -> number uses writes {{
    let _ = counter.update(|n| n + 1)
    x
}}

// Finding #3: vec3_pre must not escape `??` or `profile_scope`, nor reorder traps/side effects
pub fn check_attempt_escape() -> number {{
    let big = Engine.vector(1e200, 1e200, 0.0)
    (sqrt[-1.0] + Engine.dot(big, big)) ?? 42.0
}}

pub fn trap_before_side_effect(a: atom<int>) -> number uses writes {{
    let u = Engine.vector(3.0, 4.0, 0.0)
    (1e308 + 1e308) + Engine.magnitude(inc_and_vec(a, u))
}}

pub fn vec_ctor_order(a: atom<int>) -> number uses writes {{
    let big = Engine.vector(1e200, 1e200, 0.0)
    Engine.x(Engine.vector(inc_and_num(a, 1.0), Engine.dot(big, big), 0.0))
}}

fn direct_io_order(x: number, v: Vector3, c: inout int) -> number {{
    c = c + 1
    x + Engine.x(v)
}}

pub fn direct_inout_order(a: atom<int>) -> number uses writes {{
    let big = Engine.vector(1e308, 1e308, 0.0)
    var c = 0
    direct_io_order(inc_and_num(a, 1.0), Engine.add(big, big), inout c)
}}

pub fn new_atom_zero() -> atom<int> uses writes {{ atom(0) }}
pub fn read_atom(a: atom<int>) -> int uses reads {{ a.get() }}

pub fn check_profile_scope(a: Vector3, b: Vector3) -> number {{
    profile.scope("dot_scope", || Engine.dot(a, b))
}}

// Finding #4: sibling inout mutation must not clobber earlier inline Vector3/CFrame/scalar operands
fn bump_v(v: inout Vector3) -> Vector3 {{
    v = Engine.vector(100.0, 200.0, 300.0)
    Engine.vector(1.0, 1.0, 1.0)
}}

fn bump_v_scalar(v: inout Vector3) -> number {{
    v = Engine.vector(100.0, 200.0, 300.0)
    2.0
}}

fn bump_x(x: inout number) -> Vector3 {{
    x = 100.0
    Engine.vector(1.0, 2.0, 3.0)
}}

fn bump_cf(cf: inout CFrame) -> Vector3 {{
    cf = Engine.pose(Engine.vector(500.0, 600.0, 700.0), 0.0, 0.0, 0.0)
    Engine.vector(1.0, 2.0, 3.0)
}}

fn scalar_vec_consumer(s: number, v: Vector3) -> number {{
    s * 1000.0 + Engine.x(v)
}}

// Finding #7: unscoped SROA temps + >40 Vector3 locals must stay under Luau's 200-local limit
pub fn chained_vec_ops(a: Vector3, b: Vector3) -> Vector3 {{
    var v = Engine.vector(1.0, 2.0, 3.0)
{chain_stmts}    v
}}

pub fn many_vec_locals() -> number {{
{many_lets}    {many_sum}
}}

// Finding #11: scalar-returning inline helper should receive scalarized Vector3 without sp_vec_raw
fn sum_xyz(v: Vector3) -> number {{
    Engine.x(v) + Engine.y(v) + Engine.z(v)
}}

pub fn call_inline_sum(a: Vector3, b: Vector3) -> number {{
    let w = Engine.add(a, b)
    sum_xyz(w)
}}

// Multi-hop private dual_inout forwarding panic write-back (pub -> priv -> priv)
fn priv_hop2(x: inout int) -> int {{
    x = x + 7
    assert false
    x
}}

fn priv_hop1(x: inout int) -> int {{
    priv_hop2(inout x)
}}

pub fn pub_multihop_panic(x: inout int) -> int {{
    x = x + 3
    priv_hop1(inout x)
}}

// Geometry ops parity (LerpVector, Cross, PointToLocal, DirectionToLocal/World, LookVector)
pub fn geo_ops_parity(cf: CFrame, a: Vector3, b: Vector3) -> number {{
    let cr = Engine.cross(a, b)
    let lv = Engine.lerpVector(a, b, 0.25)
    let pl = Engine.pointToLocal(cf, a)
    let dl = Engine.directionToLocal(cf, b)
    let dw = Engine.directionToWorld(cf, dl)
    let lk = Engine.lookVector(cf)
    Engine.x(cr) + Engine.y(lv) + Engine.z(pl) + Engine.x(dw) + Engine.z(lk)
}}

// Shadowing a scalarized Vector3 local via direct_inout_let
fn bump_shadow(c: inout int) -> int {{
    c = c + 1
    c * 10
}}

pub fn check_shadowing() -> int {{
    var total = 0
    if true {{
        let v = Engine.vector(1.0, 2.0, 3.0)
        assert Engine.x(v) == 1.0 && Engine.y(v) == 2.0
    }}
    var c = 2
    if true {{
        let v = bump_shadow(inout c)
        total = v + c
    }}
    total
}}

test "sroa soundness, scoping, and geometry parity" {{
    // Finding #1
    let v1 = make_vec_with_defer()
    assert Engine.x(v1) == 1.0 && Engine.y(v1) == 2.0 && Engine.z(v1) == 3.0
    let v2 = make_vec_tail_if_defer(true)
    assert Engine.x(v2) == 4.0 && Engine.y(v2) == 5.0 && Engine.z(v2) == 6.0
    let v3 = make_vec_tail_if_defer(false)
    assert Engine.x(v3) == 7.0 && Engine.y(v3) == 8.0 && Engine.z(v3) == 9.0

    // Finding #2
    let ctr: atom<int> = atom(0)
    let picked = pick_vec(true, inc_and_vec(ctr, Engine.vector(9.0, 8.0, 7.0)), Engine.vector(0.0, 0.0, 0.0))
    assert Engine.x(picked) == 9.0 && Engine.y(picked) == 8.0 && Engine.z(picked) == 7.0
    assert ctr.get() == 1

    // Finding #3
    assert check_attempt_escape() == 42.0
    assert check_profile_scope(Engine.vector(1.0, 2.0, 3.0), Engine.vector(4.0, 5.0, 6.0)) == 32.0

    // Finding #4
    var va = Engine.vector(1.0, 2.0, 3.0)
    let r_add = Engine.add(va, bump_v(inout va))
    assert Engine.x(r_add) == 2.0 && Engine.y(r_add) == 3.0 && Engine.z(r_add) == 4.0
    assert Engine.x(va) == 100.0

    var vs = Engine.vector(1.0, 2.0, 3.0)
    let r_scale = Engine.scale(vs, bump_v_scalar(inout vs))
    assert Engine.x(r_scale) == 2.0 && Engine.y(r_scale) == 4.0 && Engine.z(r_scale) == 6.0

    var vd = Engine.vector(1.0, 2.0, 3.0)
    let r_dot = Engine.dot(vd, bump_v(inout vd))
    assert r_dot == 6.0

    var vdist = Engine.vector(1.0, 2.0, 3.0)
    let r_dist = Engine.distance(vdist, bump_v(inout vdist))
    assert abs(r_dist * r_dist - 5.0) < 1e-12

    var sx = 5.0
    let r_vx = Engine.add(Engine.vector(sx, 0.0, 0.0), bump_x(inout sx))
    assert Engine.x(r_vx) == 6.0 && Engine.y(r_vx) == 2.0 && Engine.z(r_vx) == 3.0

    var cf = Engine.pose(Engine.vector(10.0, 20.0, 30.0), 0.0, 0.0, 0.0)
    let r_pt = Engine.pointToWorld(cf, bump_cf(inout cf))
    assert Engine.x(r_pt) == 11.0 && Engine.y(r_pt) == 22.0 && Engine.z(r_pt) == 33.0

    var sc = 7.0
    let r_sc = scalar_vec_consumer(sc, bump_x(inout sc))
    assert r_sc == 7001.0

    // Finding #5: inout Vector3 directly inside test body under --release
    var tv = Engine.vector(1.0, 2.0, 3.0)
    let _ = bump_v(inout tv)
    assert Engine.x(tv) == 100.0 && Engine.y(tv) == 200.0 && Engine.z(tv) == 300.0

    // Finding #7
    let ch = chained_vec_ops(Engine.vector(1.0, 0.0, 0.0), Engine.vector(0.0, 1.0, 0.0))
    assert abs(Engine.z(ch) - 2.0) < 1e-9
    assert many_vec_locals() == 1225.0

    // Finding #8 & #11
    assert check_shadowing() == 33
    assert call_inline_sum(Engine.vector(1.0, 2.0, 3.0), Engine.vector(4.0, 5.0, 6.0)) == 21.0

    // Geometry ops parity
    let pcf = Engine.pose(Engine.vector(1.0, 2.0, 3.0), 0.1, 0.2, 0.3)
    let g = geo_ops_parity(pcf, Engine.vector(2.0, 3.0, 4.0), Engine.vector(5.0, 6.0, 7.0))
    assert g == g
}}
"#
    );
    let luau = run_both_backends("phase4_sroa_regressions", &source);

    // Finding #11: `call_inline_sum` should inline `sum_xyz(w)` with zero `sp_vec_raw`.
    let sum_body = fn_body(&luau, "call_inline_sum");
    assert!(
        !sum_body.contains("sp_vec_raw("),
        "emit_inline_call boxed scalarized Vector3:\n{sum_body}"
    );
    // Finding #3: `check_profile_scope` must keep the dot product inside `profile_scope`'s closure.
    let prof_body = fn_body(&luau, "check_profile_scope");
    let prof_idx = prof_body.find("profile_scope(").expect("profile_scope call");
    assert!(
        !prof_body[..prof_idx].contains("math.sqrt") && !prof_body[..prof_idx].contains("error("),
        "vec3_pre escaped before profile_scope:\n{prof_body}"
    );

    // Verify multi-hop pub -> priv -> priv panic write-back and trap/side-effect ordering in release Lune.
    let driver = format!(
        r#"
local luau = require("@lune/luau")
local m = luau.load(luau.compile([==[{luau}]==], {{ optimizationLevel = 2 }}))()
local seen = 10
local cell = {{
    get = function() return seen end,
    set = function(v) seen = v end,
}}
local ok, _ = pcall(m.pub_multihop_panic, cell)
assert(not ok, "pub_multihop_panic must trap")
assert(seen == 20, "multi-hop pub inout panic must preserve eager write-back (10+3+7=20), got: " .. tostring(seen))

local a1 = m.new_atom_zero()
local ok1, err1 = pcall(m.trap_before_side_effect, a1)
assert(not ok1 and string.find(tostring(err1), "R0001", 1, true), "trap_before_side_effect must trap R0001")
assert(m.read_atom(a1) == 0, "inc_and_vec must NOT run before 1e308+1e308 trap, got: " .. tostring(m.read_atom(a1)))

local a2 = m.new_atom_zero()
local ok2, err2 = pcall(m.vec_ctor_order, a2)
assert(not ok2 and string.find(tostring(err2), "R0001", 1, true), "vec_ctor_order must trap R0001")
assert(m.read_atom(a2) == 1, "inc_and_num must run before y dot trap, got: " .. tostring(m.read_atom(a2)))

local a3 = m.new_atom_zero()
local ok3, err3 = pcall(m.direct_inout_order, a3)
assert(not ok3 and string.find(tostring(err3), "R0001", 1, true), "direct_inout_order must trap R0001")
assert(m.read_atom(a3) == 1, "inc_and_num must run before direct_inout vec3 add trap, got: " .. tostring(m.read_atom(a3)))
"#
    );
    run_lune(&driver);
}

#[test]
fn phase4_concat_chunking_and_aot_json_edge_cases() {
    // Finding #9: 260-part concat chain stays under Luau's 255-register LOP_CONCAT limit.
    // Built as a balanced binary tree (depth 9) so Rust's debug parser stack stays shallow
    // while `emit_concat_chain` still flattens all 260 leaves before chunking at 32.
    fn build_concat_tree(n: usize) -> String {
        if n == 1 {
            "\"a\"".to_owned()
        } else {
            let left = n / 2;
            format!(
                "concat({}, {})",
                build_concat_tree(left),
                build_concat_tree(n - left)
            )
        }
    }
    let big_concat = build_concat_tree(260);

    // Finding #10: 210-field record stays under Luau's 200-local limit in both encoder and decoder.
    let mut wide_fields = String::new();
    let mut wide_init = String::new();
    for i in 0..210 {
        wide_fields.push_str(&format!("    k{i}: int,\n"));
        wide_init.push_str(&format!("k{i}: {i}, "));
    }

    let source = format!(
        r#"
pub enum Empty {{}}

pub record UnitRec {{}}

pub record WideRec {{
{wide_fields}}}

pub record RefinedRec {{
    unit: number where 0.0 <= self && self <= 1.0,
    flag: Option<bool>,
    zero: Option<int>,
}}

pub enum BigEnum {{
    Big(
        f0: int, f1: int, f2: int, f3: int, f4: int, f5: int, f6: int, f7: int,
        f8: int, f9: int, f10: int, f11: int, f12: int, f13: int, f14: int, f15: int,
        f16: int, f17: int
    ),
}}

pub fn big_concat_260() -> string {{
    {big_concat}
}}

pub fn enc_empty(e: Empty) -> string {{ json_encode(e) }}
pub fn dec_empty(s: string) -> Result<Empty, string> {{ json_decode<Empty>(s) }}
pub fn enc_unit(u: UnitRec) -> string {{ json_encode(u) }}
pub fn dec_unit(s: string) -> Result<UnitRec, string> {{ json_decode<UnitRec>(s) }}
pub fn enc_wide(w: WideRec) -> string {{ json_encode(w) }}
pub fn dec_wide(s: string) -> Result<WideRec, string> {{ json_decode<WideRec>(s) }}
pub fn enc_ref(r: RefinedRec) -> string {{ json_encode(r) }}
pub fn dec_ref(s: string) -> Result<RefinedRec, string> {{ json_decode<RefinedRec>(s) }}
pub fn enc_big_enum(e: BigEnum) -> string {{ json_encode(e) }}
pub fn dec_big_enum(s: string) -> Result<BigEnum, string> {{ json_decode<BigEnum>(s) }}
pub fn enc_opt_bool(v: Option<bool>) -> string {{ json_encode(v) }}
pub fn dec_opt_bool(s: string) -> Result<Option<bool>, string> {{ json_decode<Option<bool>>(s) }}
pub fn enc_opt_arr(v: Array<Option<int>>) -> string {{ json_encode(v) }}
pub fn dec_opt_arr(s: string) -> Result<Array<Option<int>>, string> {{ json_decode<Array<Option<int>>>(s) }}
pub fn enc_opt_map(v: Map<string, Option<int>>) -> string {{ json_encode(v) }}
pub fn dec_opt_map(s: string) -> Result<Map<string, Option<int>>, string> {{ json_decode<Map<string, Option<int>>>(s) }}
pub fn dec_int(s: string) -> Result<int, string> {{ json_decode<int>(s) }}
pub fn dec_i32(s: string) -> Result<i32, string> {{ json_decode<i32>(s) }}
pub fn dec_u32(s: string) -> Result<u32, string> {{ json_decode<u32>(s) }}
pub fn dec_num(s: string) -> Result<number, string> {{ json_decode<number>(s) }}
pub fn enc_str(s: string) -> string {{ json_encode(s) }}
pub fn dec_str(s: string) -> Result<string, string> {{ json_decode<string>(s) }}

test "concat 260, empty enum, wide 210-field record, and AOT JSON RFC 8259 edge cases" {{
    // Finding #9
    assert byte_len(big_concat_260()) == 260

    // Finding #6: empty enum decode rejects
    match dec_empty("{{\"tag\":\"A\"}}") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}

    // Empty record
    assert enc_unit(UnitRec {{}}) == "{{}}"
    match dec_unit("{{}}") {{
        Ok(_) => {{ assert true }},
        Err(_) => {{ assert false }},
    }}

    // Finding #10: wide 210-field record roundtrip
    let w = WideRec {{ {wide_init} }}
    let w_json = enc_wide(w)
    match dec_wide(w_json) {{
        Ok(d) => {{ assert d.k0 == 0 && d.k100 == 100 && d.k209 == 209 && d == w }},
        Err(_) => {{ assert false }},
    }}

    // Refined bounds & Option<bool> (Some(false) vs None) & Option<int> (Some(0) vs None)
    let rr = RefinedRec {{ unit: 0.5, flag: Some(false), zero: Some(0) }}
    match dec_ref(enc_ref(rr)) {{
        Ok(d) => {{ assert d == rr }},
        Err(_) => {{ assert false }},
    }}
    match dec_ref("{{\"unit\":-0.0,\"flag\":null,\"zero\":null}}") {{
        Ok(d) => {{ assert d.unit == 0.0 && d.flag == None && d.zero == None }},
        Err(_) => {{ assert false }},
    }}
    match dec_ref("{{\"unit\":1.5,\"flag\":null,\"zero\":null}}") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}

    // Root Option<bool>, Array<Option<int>>, Map<string, Option<int>> (incl. duplicate key null override)
    assert enc_opt_bool(Some(false)) == "false"
    assert enc_opt_bool(None) == "null"
    match dec_opt_bool("false") {{
        Ok(v) => {{ assert v == Some(false) }},
        Err(_) => {{ assert false }},
    }}
    match dec_opt_bool("null") {{
        Ok(v) => {{ assert v == None }},
        Err(_) => {{ assert false }},
    }}
    let oa: Array<Option<int>> = [Some(0), None, Some(-5)]
    match dec_opt_arr(enc_opt_arr(oa)) {{
        Ok(d) => {{ assert d == oa }},
        Err(_) => {{ assert false }},
    }}
    match dec_opt_map("{{\"a\":1,\"a\":null}}") {{
        Ok(m) => {{ assert m.len() == 1 && m.contains("a") }},
        Err(_) => {{ assert false }},
    }}

    // Big enum (>16 fields) + non-canonical key order
    let be = BigEnum.Big(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17)
    match dec_big_enum(enc_big_enum(be)) {{
        Ok(d) => {{ assert d == be }},
        Err(_) => {{ assert false }},
    }}

    // RFC 8259 string escapes, control chars, surrogates, and invalid escape rejections
    assert enc_str("a\"b\\c\nd\re\tf") == "\"a\\\"b\\\\c\\nd\\re\\tf\""
    match dec_str("\"\\uD83D\\uDE00\"") {{
        Ok(s) => {{ assert s == "😀" }},
        Err(_) => {{ assert false }},
    }}
    for bad_str in ["\"\\uD800\"", "\"\\uDC00\"", "\"\\u12\"", "\"\n\""] {{
        match dec_str(bad_str) {{
            Ok(_) => {{ assert false }},
            Err(_) => {{ assert true }},
        }}
    }}

    // RFC 8259 number grammar & range bounds
    match dec_int("1e2") {{
        Ok(v) => {{ assert v == 100 }},
        Err(_) => {{ assert false }},
    }}
    match dec_int("-0") {{
        Ok(v) => {{ assert v == 0 }},
        Err(_) => {{ assert false }},
    }}
    for bad_int in ["9007199254740992", "+1", ".5", "1.", "1e+", "-01", "1e309"] {{
        match dec_int(bad_int) {{
            Ok(_) => {{ assert false }},
            Err(_) => {{ assert true }},
        }}
    }}
    match dec_i32("-2147483648") {{
        Ok(v) => {{ assert i32_to_int(v) == -2147483648 }},
        Err(_) => {{ assert false }},
    }}
    match dec_i32("2147483648") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}
    match dec_u32("4294967295") {{
        Ok(v) => {{ assert u32_to_int(v) == 4294967295 }},
        Err(_) => {{ assert false }},
    }}
    match dec_u32("4294967296") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}
    match dec_num("1e309") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}

    // Duplicate key valid -> invalid must reject!
    match dec_ref("{{\"unit\":0.5,\"unit\":9.0,\"flag\":null,\"zero\":null}}") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}
    // Duplicate key valid -> null on required field must reject!
    match dec_ref("{{\"unit\":0.5,\"unit\":null,\"flag\":null,\"zero\":null}}") {{
        Ok(_) => {{ assert false }},
        Err(_) => {{ assert true }},
    }}
}}
"#
    );
    let luau = run_both_backends("phase4_concat_and_json_edges", &source);
    assert!(luau.contains("local _f: any"), "wide record encoder should reuse single _f local");
    assert!(luau.contains("local _g: {[number]: any} = {}"), "wide record decoder (>24 fields) should use _g table");
}
