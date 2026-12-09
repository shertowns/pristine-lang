#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::project::compile_input;
use pristine::{compile, EmitOptions, EmitTarget, SourceMap, Value};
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

#[test]
fn noise_builtin_matches_luau_math_noise() {
    let source = r#"
pub fn sample(x: number, y: number, z: number) -> number {
    noise(x, y, z)
}

pub fn sample_bounded(x: number, y: number, z: number) -> number {
    if x >= -1000.0 && x <= 1000.0 && y >= -1000.0 && y <= 1000.0 && z >= -1000.0 && z <= 1000.0 {
        noise(x, y, z)
    } else {
        0.0
    }
}
"#;
    let module = compile(source).expect("compile noise");
    let luau = module.emit(EmitTarget::Module, None).expect("emit noise");
    assert!(luau.contains("n_noise(v_x, v_y, v_z)"), "{luau}");
    assert!(luau.contains("math.noise(v_x, v_y, v_z)"), "{luau}");
    luau_analyze::check("noise-module", &luau);

    let cases: &[(f64, f64, f64)] = &[
        (0.0, 0.0, 0.0),
        (0.5, 0.5, 0.5),
        (1.25, -2.75, 3.5),
        (-13.7, 42.125, -0.33),
        (123.456, 789.012, 345.678),
        (1000.2, -500.8, 0.0),
        (0.1, 0.2, 0.3),
        (-0.001, -0.999, 255.5),
        (1.0e40, 0.25, 0.75),
        (-1.0e308, 3.0e9, 1.0e15 + 0.5),
    ];

    let mut checks = String::new();
    for &(x, y, z) in cases {
        let Value::Number(ref_val) = module
            .run("sample", &[Value::Number(x), Value::Number(y), Value::Number(z)])
            .expect("reference noise")
        else {
            panic!("expected number");
        };
        checks.push_str(&format!(
            "do local got = m.sample({x:?}, {y:?}, {z:?}); local want = {ref_val:?}; assert(math.abs(got - want) <= 2e-6, string.format('noise(%g,%g,%g): got %.17g want %.17g', {x:?}, {y:?}, {z:?}, got, want)) end\n"
        ));
    }

    let script = format!(
        r#"
local luau = require("@lune/luau")
for level = 0, 2 do
    local m = luau.load(luau.compile([==[{luau}]==], {{ optimizationLevel = level }}))()
    {checks}
end
"#
    );
    run_lune(&script);
}

#[test]
fn release_mode_native_strip_mangle_sourcemap_and_parity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"rel_demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/helper.pr"),
        r#"
pub record Box { width: int, height: int }

fn width(b: Box) -> int {
    let secret_local = b.width * 2
    secret_local
}

fn bump(acc: inout int, delta: int) {
    acc = acc + delta
}

pub fn check_positive(secret_param: int) -> int {
    assert secret_param > 0
    var total = width(Box { width: secret_param, height: 3 })
    bump(inout total, 5)
    total
}

pub fn tag_text() -> string {
    "v_secret_param f_width"
}

pub fn oob_write(idx: int) -> Array<int> {
    var arr = Array.repeat(0, 3)
    arr[idx] = 42
    arr
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "mod helper;\n\npub fn run_all(n: int) -> int {\n    check_positive(n)\n}\n",
    )
    .unwrap();

    let rel_out = root.join("rel.luau");
    let map_out = root.join("rel.map.json");
    let status = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "emit",
            root.to_str().unwrap(),
            "--release",
            "--sourcemap",
            map_out.to_str().unwrap(),
            "-o",
            rel_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let rel_luau = fs::read_to_string(&rel_out).unwrap();
    let map_json = fs::read_to_string(&map_out).unwrap();

    // Header directives.
    assert!(
        rel_luau.starts_with("--!native\n--!optimize 2\n--!strict\n"),
        "unexpected release header:\n{}",
        &rel_luau[..rel_luau.len().min(200)]
    );
    // All non-directive comments stripped.
    assert!(
        !rel_luau
            .lines()
            .any(|l| l.trim_start().starts_with("--") && !l.trim_start().starts_with("--!")),
        "found unstripped comment in release output:\n{rel_luau}"
    );
    // No host filesystem paths or .pr locations leaked into Luau or MAP.json.
    let root_str = root.to_string_lossy();
    assert!(!rel_luau.contains(root_str.as_ref()), "leaked host dir in release Luau");
    assert!(!rel_luau.contains(".pr:"), "leaked .pr location in release Luau");
    let without_lit = rel_luau.replace("\"v_secret_param f_width\"", "");
    assert!(!without_lit.contains("secret_param"), "unmangled param in release Luau:\n{rel_luau}");
    assert!(!without_lit.contains("secret_local"), "unmangled local in release Luau:\n{rel_luau}");
    assert!(!rel_luau.contains("local function f_width"), "unmangled local fn in release Luau");
    // Preserved string literals, record fields, and public exports.
    assert!(rel_luau.contains("\"v_secret_param f_width\""), "corrupted string literal");
    assert!(rel_luau.contains(".f_width"), "corrupted record field access");
    assert!(rel_luau.contains("[\"run_all\"] = functions.f_run_all"), "corrupted export");

    // Sourcemap uses project-relative routes and still resolves mangled assert line.
    assert!(!map_json.contains(root_str.as_ref()), "leaked host dir in MAP.json:\n{map_json}");
    let smap: SourceMap = serde_json::from_str(&map_json).unwrap();
    let assert_line = rel_luau
        .lines()
        .enumerate()
        .find_map(|(i, l)| l.contains("assert(").then_some(i + 1).filter(|_| l.contains("\"R0002\"")))
        .expect("release assert line");
    let entry = smap.lookup(assert_line).expect("sourcemap entry for release assert");
    assert!(entry.file.ends_with("src/helper.pr"), "got {}", entry.file);
    assert_eq!(entry.symbol, "check_positive");

    // --no-native and --no-mangle opt-outs work as expected.
    let module = compile_input(root).ok().expect("compile crate");
    let mut opts = EmitOptions::release();
    opts.native = false;
    opts.mangle = false;
    let opt_out = module.emit_with_options(EmitTarget::Module, opts).unwrap();
    assert!(!opt_out.contains("--!native"));
    assert!(opt_out.contains("--!optimize 2\n--!strict\n"));
    assert!(opt_out.contains("v_secret_param"));
    assert!(opt_out.contains("local function f_width"));

    // Strict typechecking passes on both release and opted-out outputs.
    luau_analyze::check("release-mangled", &rel_luau);
    luau_analyze::check("release-no-native-no-mangle", &opt_out);

    // Runtime parity & stripped error codes across -O0/-O1/-O2 in Lune.
    let ref_val = module.run("run_all", &[Value::Int(7)]).unwrap();
    assert_eq!(ref_val, Value::Int(19));

    let script = format!(
        r#"
local luau = require("@lune/luau")
for level = 0, 2 do
    local m = luau.load(luau.compile([==[{rel_luau}]==], {{ optimizationLevel = level }}))()
    assert(m.run_all(7) == 19)
    assert(m.tag_text() == "v_secret_param f_width")
    local ok1, err1 = pcall(m.check_positive, 0)
    assert(not ok1 and string.find(tostring(err1), "R0002", 1, true), tostring(err1))
    assert(not string.find(tostring(err1), ".pr", 1, true), "leaked path: " .. tostring(err1))
    local ok2, err2 = pcall(m.check_positive, "bad")
    assert(not ok2 and string.find(tostring(err2), "E0301", 1, true), tostring(err2))
    assert(not string.find(tostring(err2), "secret_param", 1, true), "leaked param: " .. tostring(err2))
    local ok3, err3 = pcall(m.oob_write, 99)
    assert(not ok3 and string.find(tostring(err3), "R0001", 1, true), tostring(err3))
end
"#
    );
    run_lune(&script);
}

#[test]
fn loop_induction_and_array_bounds_elision_is_sound() {
    let source = r#"
pub fn grid_fill(n: int) -> int {
    let total = n * n
    var grid = Array.repeat(0, total)
    for j in range(0, n) {
        let row_off = j * n
        for i in range(0, n) {
            let idx = row_off + i
            grid[idx] = j + i + (n - 1 - i)
        }
    }
    var acc = 0
    for j in range(0, n - 1) {
        let r0 = j * n
        let r1 = r0 + n
        for i in range(0, n - 1) {
            let v = (grid[r0 + i] ?? 0) + (grid[r1 + i + 1] ?? 0)
            acc = acc + v
        }
    }
    acc
}

pub fn clamped_subrect(n: int, a: int, b: int) -> int {
    let total = n * n
    var grid = Array.repeat(0, total)
    let i0 = max(0, a)
    let i1 = min(n - 1, b)
    if i0 <= i1 {
        for j in range(i0, i1 + 1) {
            let row_off = j * n
            for i in range(i0, i1 + 1) {
                grid[row_off + i] = 1
            }
        }
    }
    var sum = 0
    for k in range(0, total) {
        sum = sum + (grid[k] ?? 0)
    }
    sum
}

pub fn unproved_write(n: int, k: int) -> Array<int> {
    var arr = Array.repeat(0, n)
    arr[k] = 99
    arr
}

fn shrink(a: inout Array<int>) {
    a = []
}

pub fn invalidated_after_inout(n: int) -> int {
    var arr = Array.repeat(1, n)
    shrink(inout arr)
    if n > 0 {
        arr[0] = 5
    }
    arr[0] ?? 0
}
"#;
    let module = compile(source).expect("compile bounds elision");
    let dev = module.emit(EmitTarget::Module, Some(2)).unwrap();
    let rel = module
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .unwrap();
    luau_analyze::check("bounds-dev", &dev);
    luau_analyze::check("bounds-rel", &rel);

    // Inspect grid_fill: zero arr_set_raw and only 1 chk_i on `n * n` (plus `acc + v` which sums arbitrary ints).
    let gf = dev
        .split_once("function f_grid_fill(")
        .or_else(|| dev.split_once("function functions.f_grid_fill("))
        .unwrap()
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(!gf.contains("arr_set_raw("), "grid_fill still has arr_set_raw:\n{gf}");
    assert!(gf.contains("v_grid[v_idx + 1] ="), "grid_fill missing direct write:\n{gf}");
    assert!(gf.contains("local v_row_off: number = (v_j * v_n)"), "row_off kept chk_i:\n{gf}");
    assert!(gf.contains("local v_idx: number = (v_row_off + v_i)"), "idx kept chk_i:\n{gf}");
    assert!(!gf.contains("or 0"), "grid_fill kept redundant fallback on proven reads:\n{gf}");

    // Inspect clamped_subrect: zero arr_set_raw.
    let cs = dev
        .split_once("function f_clamped_subrect(")
        .or_else(|| dev.split_once("function functions.f_clamped_subrect("))
        .unwrap()
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(!cs.contains("arr_set_raw("), "clamped_subrect still has arr_set_raw:\n{cs}");

    // Inspect unproved_write and invalidated_after_inout: MUST retain bounds checks!
    let uw = dev
        .split_once("function functions.f_unproved_write(")
        .unwrap()
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(uw.contains("arr_set_raw("), "unproved_write dropped bounds check:\n{uw}");

    // Reference vs Lune parity & sound runtime traps.
    let ref_gf = module.run("grid_fill", &[Value::Int(5)]).unwrap();
    let ref_cs = module
        .run("clamped_subrect", &[Value::Int(6), Value::Int(-3), Value::Int(2)])
        .unwrap();
    assert_eq!(ref_cs, Value::Int(9));
    assert_eq!(
        module
            .run("grid_fill", &[Value::Int(100_000_000)])
            .unwrap_err()
            .code,
        "R0001"
    );
    assert_eq!(
        module
            .run("unproved_write", &[Value::Int(3), Value::Int(5)])
            .unwrap_err()
            .code,
        "R0001"
    );
    assert_eq!(
        module
            .run("invalidated_after_inout", &[Value::Int(3)])
            .unwrap_err()
            .code,
        "R0001"
    );

    let Value::Int(expected_gf) = ref_gf else {
        panic!("expected int");
    };
    let script = format!(
        r#"
local luau = require("@lune/luau")
for _, src in {{ [==[{dev}]==], [==[{rel}]==] }} do
    for level = 0, 2 do
        local m = luau.load(luau.compile(src, {{ optimizationLevel = level }}))()
        assert(m.grid_fill(5) == {expected_gf})
        assert(m.grid_fill(0) == 0)
        assert(m.grid_fill(-4) == 0)
        assert(m.clamped_subrect(6, -3, 2) == 9)
        assert(m.clamped_subrect(6, 10, 2) == 0)
        assert(m.clamped_subrect(-2, 0, 5) == 0)
        local ok1, e1 = pcall(m.grid_fill, 100000000)
        assert(not ok1 and string.find(tostring(e1), "R0001", 1, true), tostring(e1))
        local ok2, e2 = pcall(m.unproved_write, 3, 5)
        assert(not ok2 and string.find(tostring(e2), "R0001", 1, true), tostring(e2))
        local ok3, e3 = pcall(m.invalidated_after_inout, 3)
        assert(not ok3 and string.find(tostring(e3), "R0001", 1, true), tostring(e3))
    end
end
"#
    );
    run_lune(&script);
}

#[test]
fn cow_fast_default_native_match_loops_and_coalesced_floats() {
    let source = r#"
record Boxed { items: Array<int> }
enum Tag { A, B, C }

fn boom() -> int uses fails {
    assert false
    0
}

pub fn fast_paths(xs: Array<int>, tags: Array<Tag>) -> int {
    var acc: Array<int> = []
    for i in range(0, xs.len()) {
        let v = xs[i] ?? 0
        acc = acc.push(v)
    }
    var m: Map<int, int> = Map.new()
    for i in range(0, acc.len()) {
        m[i] = acc[i] ?? 0
    }
    var total = 0
    for i in range(0, tags.len()) {
        match tags[i] ?? Tag.C {
            Tag.A => { total = total + (m[i] ?? 0) }
            Tag.B => { continue }
            Tag.C => { break }
        }
    }
    total
}

pub fn overflow_diff(x: number) -> number {
    (x * x) - (x * x)
}

pub fn overflow_zero(x: number) -> number {
    (x * x) * 0.0
}

test "cow snapshot isolation and falsy/option defaults" {
    // Array.repeat + unfrozen fast path + COW snapshot isolation
    var buf = Array.repeat(7, 4)
    assert buf == [7, 7, 7, 7]
    let empty_rep: Array<int> = Array.repeat(1, -5)
    assert empty_rep.len() == 0
    for i in range(0, 4) {
        buf[i] = i * 10
    }
    let snap_buf = buf
    buf[0] = 999
    assert snap_buf == [0, 10, 20, 30]
    assert buf == [999, 10, 20, 30]

    // Loop escape invalidates unfrozen tracking cleanly
    var esc = Array.repeat(0, 3)
    var snaps: Array<Array<int>> = []
    for i in range(0, 3) {
        esc[i] = i + 1
        snaps = snaps.push(esc)
    }
    assert (snaps[0] ?? []) == [1, 0, 0]
    assert (snaps[1] ?? []) == [1, 2, 0]
    assert (snaps[2] ?? []) == [1, 2, 3]

    // Array push + setInPlace COW isolation
    var a: Array<int> = [1, 2]
    let snap_a = a
    a = a.push(3)
    a[0] = 99
    assert snap_a == [1, 2]
    assert a == [99, 2, 3]

    // Record-field array COW isolation
    var b = Boxed { items: [10, 20] }
    let snap_b = b
    b.items = b.items.push(30)
    b.items[1] = 77
    assert snap_b.items == [10, 20]
    assert b.items == [10, 77, 30]

    // Boolean falsy values in ArrayGet ?? fb and MapGet ?? fb
    let flags = [false, true]
    assert (flags[0] ?? true) == false
    assert (flags[1] ?? false) == true
    assert (flags[2] ?? true) == true
    assert (flags[-1] ?? true) == true

    var bmap: Map<int, bool> = Map.new()
    bmap[1] = false
    bmap[2] = true
    assert (bmap[1] ?? true) == false
    assert (bmap[2] ?? false) == true
    assert (bmap[3] ?? true) == true

    // Option values in MapGet ?? fb and ExtractOption ?? fb
    var omap: Map<int, Option<int>> = Map.new()
    omap[1] = None
    omap[2] = Some(7)
    assert match omap[1] ?? Some(99) { None => true, Some(_) => false }
    assert match omap[2] ?? None { Some(v) => v == 7, None => false }
    assert match omap[3] ?? Some(99) { Some(v) => v == 99, None => false }
    let ob: Option<bool> = Some(false)
    let ob_none: Option<bool> = None
    assert (ob[] ?? true) == false
    assert (ob_none[] ?? true) == true

    // Lazy fallback: boom[] must not execute when LHS succeeds
    assert (a[0] ?? (boom[] ?? -1)) == 99
    assert (floor[3.9] ?? (boom[] ?? -1)) == 3

    // Fast loop with match + break + continue
    assert fast_paths([10, 20, 30, 40], [Tag.A, Tag.B, Tag.A, Tag.C]) == 40
}
"#;
    let module = compile(source).expect("compile perf optimizations");
    module.run_tests().expect("reference tests");

    let luau_mod = module.emit(EmitTarget::Module, None).expect("emit module");
    let luau_tests = module.emit(EmitTarget::Tests, None).expect("emit tests");
    luau_analyze::check("perf-opt-module", &luau_mod);
    luau_analyze::check("perf-opt-tests", &luau_tests);

    // Verify fast_paths uses zero attempt() and zero finite_iteration().
    let fast_body = luau_mod
        .split_once("function functions.f_fast_paths(")
        .unwrap()
        .1
        .split("\nfunction functions.")
        .next()
        .unwrap();
    assert!(!fast_body.contains("attempt("), "unexpected attempt in fast_paths:\n{fast_body}");
    assert!(
        !fast_body.contains("finite_iteration("),
        "unexpected finite_iteration in fast_paths:\n{fast_body}"
    );
    assert!(fast_body.contains("table.insert("), "{fast_body}");
    assert!(fast_body.contains("map_set_local("), "{fast_body}");

    // Verify coalesced float trees still trap R0001 on intermediate overflow.
    for fn_name in ["overflow_diff", "overflow_zero"] {
        assert_eq!(
            module.run(fn_name, &[Value::Number(f64::MAX)]).unwrap_err().code,
            "R0001"
        );
    }

    let script = format!(
        r#"
local luau = require("@lune/luau")
for level = 0, 2 do
    local config = {{ optimizationLevel = level }}
    luau.load(luau.compile([==[{luau_tests}]==], config))()
    local m = luau.load(luau.compile([==[{luau_mod}]==], config))()
    for _, name in {{"overflow_diff", "overflow_zero"}} do
        local ok, err = pcall(m[name], 1.7976931348623157e308)
        assert(not ok and string.find(tostring(err), "R0001", 1, true), name .. ": " .. tostring(err))
    end
end
"#
    );
    run_lune(&script);
}

#[test]
fn direct_inout_hoisted_freeze_and_float_proofs() {
    let source = r#"
fn step_pair(x: int, acc: inout int, buf: inout Array<int>) -> bool {
    acc = acc + x
    buf = buf.push(acc)
    acc > 5
}

fn read_first(arr: Array<int>) -> int {
    arr[0] ?? 0
}

pub fn run_direct(n: int) -> int {
    var acc = 0
    var buf: Array<int> = []
    for i in range(0, n) {
        if step_pair(i, inout acc, inout buf) {
            break
        }
    }
    var sum = 0
    for _ in range(0, n) {
        sum = sum + read_first(buf)
    }
    sum + acc + buf.len()
}

pub fn float_bounds(n: int, x: number) -> number {
    let nf = to_number(n)
    let sq = nf * nf
    let t = clamp(x, 0.0, 1.0)
    let half = x * 0.5
    let scaled = half * t
    sq + scaled
}

pub fn float_unbounded(x: number) -> number {
    x + x
}
"#;
    let module = compile(source).expect("compile direct_inout & float_bounds");
    let dev = module.emit(EmitTarget::Module, Some(2)).unwrap();
    let rel = module
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .unwrap();
    luau_analyze::check("direct-inout-dev", &dev);
    luau_analyze::check("direct-inout-rel", &rel);

    // Multi-return inout ABI: zero `{get = function` closure tables in run_direct!
    let rd = dev
        .split_once("function functions.f_run_direct(")
        .unwrap()
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(!rd.contains("get = function"), "run_direct still allocated inout cell:\n{rd}");
    assert!(rd.contains("table.freeze(v_buf)"), "hoisted loop freeze missing:\n{rd}");
    assert!(!rd.contains("shallow_snapshot(v_buf)"), "shallow_snapshot not hoisted:\n{rd}");

    // Float bounds: all ops in float_bounds are proven finite (0 chk_f), while x + x retains chk_f.
    let fb = dev
        .split_once("function functions.f_float_bounds(")
        .unwrap()
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(!fb.contains("chk_f("), "proven finite float_bounds kept chk_f:\n{fb}");
    let fu = dev
        .split_once("function functions.f_float_unbounded(")
        .unwrap()
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(fu.contains("chk_f("), "unbounded sum lost chk_f:\n{fu}");
    assert_eq!(
        module.run("float_unbounded", &[Value::Number(f64::MAX)]).unwrap_err().code,
        "R0001"
    );

    let Value::Int(ref_rd) = module.run("run_direct", &[Value::Int(6)]).unwrap() else {
        panic!("expected int");
    };
    let Value::Number(ref_fb) = module
        .run("float_bounds", &[Value::Int(10), Value::Number(0.5)])
        .unwrap()
    else {
        panic!("expected number");
    };
    let script = format!(
        r#"
local luau = require("@lune/luau")
for _, src in {{ [==[{dev}]==], [==[{rel}]==] }} do
    for level = 0, 2 do
        local m = luau.load(luau.compile(src, {{ optimizationLevel = level }}))()
        assert(m.run_direct(6) == {ref_rd})
        assert(m.float_bounds(10, 0.5) == {ref_fb:?})
    end
end
"#
    );
    run_lune(&script);
}
