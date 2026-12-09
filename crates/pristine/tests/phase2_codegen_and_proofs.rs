#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::verify::{verify, Contract, Outcome};
use pristine::{compile, EmitOptions, EmitTarget, Value};
use serde_json::json;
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
    for args in [
        vec!["test", file.to_str().unwrap(), "--backend", "lune", "--optimize", "0"],
        vec!["test", file.to_str().unwrap(), "--backend", "lune", "--optimize", "2"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(&args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name} {:?} failed:\nstdout:\n{}\nstderr:\n{}",
            args,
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
fn phase2_snapshot_seal_sort_and_sentinel_elision() {
    let source = r#"
record PrivatePt { x: int, y: int }
pub record PublicPt { x: int, y: int }
record WithMap { tag: int, m: Map<string, int> }

fn sum_pts(n: int) -> int {
    var acc = 0
    for i in range(0, n) {
        let p = PrivatePt { x: i, y: i + 1 }
        let pair = (p.x, p.y)
        acc = acc + pair.0 + pair.1
    }
    acc
}

fn take_len(xs: Array<int>) -> int {
    xs.len()
}

pub fn run_private_and_sort(n: int) -> Array<int> {
    var xs = [5, 1, 4, 2, 3]
    var total = sum_pts(n)
    for x in xs {
        total = total + x
    }
    let sorted = xs.sort_by(|a, b| if a < b { -1 } else if a > b { 1 } else { 0 })
    let tail = sorted.slice(1, 4)
    let combined = tail.concat([total])
    combined.push(xs.len())
}

pub fn make_public(x: int, y: int) -> PublicPt {
    PublicPt { x: x, y: y }
}

pub fn zero_iter_while_does_not_leak_frozen() -> bool {
    var arr = [10, 20, 30]
    while take_len(arr) > 0 max(0) {
        assert false
    }
    let snap = arr
    arr[0] = 999
    (snap[0] ?? -1) == 10 && (arr[0] ?? -1) == 999
}

pub fn default_lhs_freeze_does_not_corrupt_unfrozen() -> bool {
    var arr = [1, 2, 3]
    let v = (take_len(arr) + arr[99]) ?? 42
    arr[0] = 77
    v == 42 && (arr[0] ?? -1) == 77
}

pub fn map_mutation_invalidates_frozen_record() -> bool {
    var r = WithMap { tag: 1, m: Map.new() }
    r.m.set("k", 10)
    let snap1 = r
    r.m.set("k", 20)
    let snap2 = r
    r.tag = 99
    r.m.set("k", 30)
    (snap1.m["k"] ?? -1) == 10
        && snap1.tag == 1
        && (snap2.m["k"] ?? -1) == 20
        && snap2.tag == 1
        && (r.m["k"] ?? -1) == 30
        && r.tag == 99
}

pub fn defer_does_not_leak_freeze(log: atom<Array<int>>) -> bool uses writes {
    var arr = [7, 8]
    defer {
        log.update(|xs| xs.push(1))
    }
    let snap = arr
    arr[0] = 55
    (snap[0] ?? -1) == 7 && (arr[0] ?? -1) == 55
}

test "phase 2.1 snapshot, seal, sort_by, and freeze soundness" {
    let out = run_private_and_sort(3)
    assert out == [2, 3, 4, 24, 5]
    assert make_public(1, 2) == PublicPt { x: 1, y: 2 }
    assert zero_iter_while_does_not_leak_frozen()
    assert default_lhs_freeze_does_not_corrupt_unfrozen()
    assert map_mutation_invalidates_frozen_record()
    let log = atom<Array<int>>([])
    assert defer_does_not_leak_freeze(log)
    assert log.get() == [1]
}
"#;
    let luau = run_both_backends("phase2_snap_seal", source);

    // PrivatePt and local tuple inside `sum_pts` must not emit `seal(`.
    let sum_pts_body = fn_body(&luau, "sum_pts");
    assert!(!sum_pts_body.contains("seal("), "private record/tuple still sealed:\n{sum_pts_body}");

    // `sort_by(|a, b| ...)` emits a direct Luau function without `callable_body(` wrapper.
    let sort_body = fn_body(&luau, "run_private_and_sort");
    assert!(!sort_body.contains("callable_body("), "sort_by closure wrapped:\n{sort_body}");
    assert!(!sort_body.contains("shallow_snapshot("), "redundant shallow_snapshot in read-only ops:\n{sort_body}");

    // Encode-only and decode-only Array<Option<int>> modules only emit the helper they use.
    let enc_only = compile(
        r#"
pub fn make_opts() -> Array<Option<int>> {
    [Some(1), None]
}
"#,
    )
    .unwrap();
    let enc_luau = enc_only
        .emit_with_options(EmitTarget::Module, EmitOptions { release: true, ..Default::default() })
        .unwrap();
    assert!(enc_luau.contains("local function arr_enc("), "{enc_luau}");
    assert!(!enc_luau.contains("local function arr_dec("), "unused arr_dec emitted:\n{enc_luau}");
    luau_analyze::check("phase2-enc-only", &enc_luau);

    let dec_only = compile(
        r#"
pub fn read_opt(xs: Array<Option<int>>, i: int) -> int {
    match xs[i] ?? None {
        Some(v) => v,
        None => -1,
    }
}
"#,
    )
    .unwrap();
    let dec_luau = dec_only
        .emit_with_options(EmitTarget::Module, EmitOptions { release: true, ..Default::default() })
        .unwrap();
    assert!(dec_luau.contains("local function arr_dec("), "{dec_luau}");
    assert!(!dec_luau.contains("local function arr_enc("), "unused arr_enc emitted:\n{dec_luau}");
    luau_analyze::check("phase2-dec-only", &dec_luau);
}

#[test]
fn phase2_iife_lifting_direct_return_and_div_mod() {
    let source = r#"
enum Kind { A(n: int), B(n: int), C }
record Cfg { a: int, b: int }

pub fn lifted_ops(k: Kind, xs: Array<int>, idx: int, opt: Option<int>) -> int {
    let from_match = match k {
        Kind.A(n) => {
            if n < 0 { return -10 }
            n + 1
        }
        Kind.B(n) => n * 2,
        _ => 0,
    }
    let from_if = if from_match == 0 {
        return 77
    } else {
        let tmp = from_match + 3
        tmp
    }
    let cfg = Cfg { a: from_if, b: 1 }
    let updated = Cfg { ..cfg, b: from_if + 2 }
    let from_arr = xs[idx] ?? (updated.a + updated.b)
    let from_opt = opt[] ?? (updated.a * 2)
    from_arr + from_opt
}

pub fn fast_div_mod(n: int, d: int) -> int {
    if n >= 0 && d >= 1 {
        let q = div_floor[n, d] ?? 0
        let r = mod[n, d] ?? 0
        q * d + r
    } else {
        -1
    }
}

pub fn exact_neg_huge_mod(a: int, b: int) -> int {
    mod[a, b] ?? -1
}

test "phase 2.2 lifted control flow, direct return, and exact div_floor/mod" {
    assert lifted_ops(Kind.A(-1), [10], 0, Some(5)) == -10
    assert lifted_ops(Kind.C, [10], 0, Some(5)) == 77
    assert lifted_ops(Kind.A(4), [10], 0, Some(5)) == 15
    assert lifted_ops(Kind.B(3), [10], 5, None) == 38
    assert fast_div_mod(17, 5) == 17
    assert fast_div_mod(0, 3) == 0
    // -MAX_INT mod 3002399751580331 must stay exact (2, not 1 from float rounding).
    assert exact_neg_huge_mod(-9007199254740991, 3002399751580331) == 2
}
"#;
    let luau = run_both_backends("phase2_iife_divmod", source);

    let lifted_body = fn_body(&luau, "lifted_ops");
    assert!(!lifted_body.contains("(function("), "IIFE still emitted in lifted_ops:\n{lifted_body}");
    assert!(!lifted_body.contains("catch_return("), "catch_return used in lifted_ops:\n{lifted_body}");

    let dm_body = fn_body(&luau, "fast_div_mod");
    assert!(!dm_body.contains("n_div_floor("), "n_div_floor not lowered:\n{dm_body}");
    assert!(!dm_body.contains("n_modulo("), "n_modulo not lowered:\n{dm_body}");
    assert!(dm_body.contains("math.floor("), "expected math.floor:\n{dm_body}");

    // Negative MAX_INT modulo must retain `n_modulo(` for IEEE-754 exactness.
    let neg_body = fn_body(&luau, "exact_neg_huge_mod");
    assert!(neg_body.contains("n_modulo("), "expected n_modulo retained for huge negative dividend:\n{neg_body}");
}

#[test]
fn phase2_interprocedural_proofs_and_closure_parallel_float_elision() {
    let source = r#"
fn private_kernel(a: int, b: int, x: number, y: number) -> number {
    let s = a + b
    let f = x * y + to_number(s)
    sqrt[x * x + y * y] ?? 0.0 + f
}

fn sneaky_early_return(flag: bool) -> number {
    if flag {
        return 1.0e300
    }
    1.0
}

fn called_from_generic(x: int) -> int {
    x + 1
}

fn generic_caller<T>(dummy: T, x: int) -> int {
    let _ = dummy
    called_from_generic(x)
}

pub fn drive_private() -> number {
    var total = 0.0
    for i in range(0, 10) {
        total = total + private_kernel(i, 5, 1.5, 2.5)
    }
    total
}

pub fn parallel_float_work(n: int) -> Array<number> uses yields in serial {
    if n < 0 || n > 100 {
        return []
    }
    Parallel.range(n, |i| {
        let fi = to_number(i)
        let d = sqrt[fi * fi + 1.0] ?? 0.0
        d * 2.0 + 1.0
    })
}

pub fn sort_closure_float_work(xs: Array<number>) -> Array<number> {
    xs.sort_by(|a, b| {
        let ca = clamp(a, -10.0, 10.0)
        let cb = clamp(b, -10.0, 10.0)
        if ca * ca < cb * cb { -1 } else if ca * ca > cb * cb { 1 } else { 0 }
    })
}

pub fn sneaky_overflow(flag: bool) -> number {
    sneaky_early_return(flag) * 1.0e300
}

pub fn generic_overflow(x: int) -> int {
    generic_caller(0, x)
}

test "phase 2.3 interprocedural & closure/parallel float elision" {
    assert drive_private() > 0.0
    let ys = parallel_float_work(5)
    assert ys.len() == 5
    let sorted = sort_closure_float_work([-3.0, 1.0, -2.0])
    assert sorted == [1.0, -2.0, -3.0]
    assert sneaky_overflow(false) == 1.0e300
    assert generic_overflow(10) == 11
}
"#;
    let luau = run_both_backends("phase2_interproc", source);

    // Private kernel receives tight caller intervals: no chk_i, no chk_f, no n_sqrt!
    let kernel_body = fn_body(&luau, "private_kernel");
    assert!(!kernel_body.contains("chk_i("), "interproc int check not elided:\n{kernel_body}");
    assert!(!kernel_body.contains("chk_f("), "interproc float check not elided:\n{kernel_body}");
    assert!(!kernel_body.contains("n_sqrt("), "interproc sqrt not elided:\n{kernel_body}");

    // Parallel.range closure gets FloatProofs elision (`math.sqrt`, no `chk_f`).
    let par_worker = luau
        .split_once("parallel_workers[\"__pw_0\"] = function(")
        .expect("parallel worker def")
        .1
        .split("\nend\n")
        .next()
        .unwrap();
    assert!(par_worker.contains("math.sqrt("), "expected math.sqrt in Parallel closure:\n{par_worker}");
    assert!(!par_worker.contains("chk_f("), "expected chk_f elided in Parallel closure:\n{par_worker}");

    // sort_by closure gets FloatProofs elision (`ca * ca < cb * cb`, no `chk_f`).
    let sort_body = fn_body(&luau, "sort_closure_float_work");
    assert!(!sort_body.contains("chk_f("), "expected chk_f elided in sort_by closure:\n{sort_body}");

    // Soundness: early-return `sneaky_early_return(true) * 1e300` MUST still trap R0001 in --release O2,
    // and `called_from_generic(MAX_INT)` MUST still trap R0001 in --release O2!
    let script = format!(
        r#"
local luau = require("@lune/luau")
local m = luau.load(luau.compile([==[{luau}]==], {{ optimizationLevel = 2 }}))()
local ok1, err1 = pcall(m.sneaky_overflow, true)
assert(not ok1 and string.find(tostring(err1), "R0001"), "expected R0001 from sneaky_overflow(true), got " .. tostring(ok1) .. " / " .. tostring(err1))
local ok2, err2 = pcall(m.generic_overflow, 9007199254740991)
assert(not ok2 and string.find(tostring(err2), "R0001"), "expected R0001 from generic_overflow(MAX_INT), got " .. tostring(ok2) .. " / " .. tostring(err2))
"#
    );
    run_lune(&script);
}

#[test]
fn phase2_z3_verify_early_return_wildcard_and_bounded_while() {
    let scalar_src = r#"
fn pos(x: int) -> bool { x >= 0 && x <= 10 }
fn non_neg(x: int, result: int) -> bool { result >= 0 && result <= x + 5 }
fn exact_loop(n: int, result: int) -> bool { result == n }

fn early_ok(x: int) -> int {
    if x == 0 {
        return 0
    }
    if x > 5 {
        return x + 1
    }
    x + 2
}

fn early_bug(x: int) -> int {
    if x == 3 {
        return -1
    }
    x
}

fn while_ok(n: int) -> int {
    var acc = 0
    while acc < n max(10) {
        acc = acc + 1
    }
    acc
}

fn while_early_ok(n: int) -> int {
    var acc = 0
    while acc < 20 max(12) {
        if acc == n {
            return acc
        }
        acc = acc + 1
    }
    acc
}

fn while_bug(n: int) -> int {
    var acc = 0
    while acc < n max(4) {
        acc = acc + 1
    }
    acc
}

fn value_if_mutates(c: bool) -> int {
    var y = 0
    let _ = if c { y = 10; 1 } else { 2 }
    y
}
fn is_zero(c: bool, result: int) -> bool { result == 0 }
"#;
    let m = compile(scalar_src).unwrap();
    assert_eq!(
        verify(&m, "early_ok", Contract { requires: &["pos"], ensures: &["non_neg"] }),
        Outcome::Proved
    );
    assert!(matches!(
        verify(&m, "early_bug", Contract { requires: &["pos"], ensures: &["non_neg"] }),
        Outcome::Refuted { args, .. } if args == [Value::Int(3)]
    ));
    assert_eq!(
        verify(&m, "while_ok", Contract { requires: &["pos"], ensures: &["exact_loop"] }),
        Outcome::Proved
    );
    assert_eq!(
        verify(&m, "while_early_ok", Contract { requires: &["pos"], ensures: &["exact_loop"] }),
        Outcome::Proved
    );
    assert!(matches!(
        verify(&m, "while_bug", Contract { requires: &["pos"], ensures: &["exact_loop"] }),
        Outcome::Refuted { .. }
    ));
    // Soundness: value-position `if` mutating an outer `var` must NOT falsely prove `result == 0`.
    let mut_out = verify(&m, "value_if_mutates", Contract { requires: &[], ensures: &["is_zero"] });
    assert!(
        matches!(mut_out, Outcome::Unknown(_) | Outcome::Refuted { .. }),
        "expected Unknown or Refuted for value_if_mutates, got {mut_out:?}"
    );

    // Aggregate: unit enum + `_ =>` wildcard, Option<int> + `let x = match ... { None => return ... }`,
    // `let y = if ... { return ... }`, and bounded while.
    let agg_src = r#"
enum Color { Red, Green, Blue, Yellow }
record Boxed { v: int }

fn ok_color(c: Color, opt: Option<int>) -> int
    ensures result >= 0
{
    let base = match c {
        Color.Red => 1,
        _ => 2,
    }
    let extra = match opt {
        Some(n) => {
            if n < 0 { return 0 }
            if n > 100 { return 100 }
            n
        }
        None => return base,
    }
    let bonus = if extra == 0 {
        return base
    } else {
        1
    }
    var acc = base + bonus
    while acc < 5 max(4) {
        acc = acc + 1
    }
    acc
}

fn bad_wildcard(c: Color) -> int
    ensures result > 0
{
    match c {
        Color.Red => 1,
        _ => 0,
    }
}
"#;
    let am = compile(agg_src).unwrap();
    let agg_reports = am.verify_contracts();
    let status_of = |reports: &[pristine::verify::Report], name: &str| {
        let r = reports
            .iter()
            .find(|r| r.function == name)
            .unwrap_or_else(|| panic!("missing verify report for {name}"));
        (r.status, r.diagnostic.message.clone())
    };
    assert_eq!(status_of(&agg_reports, "ok_color").0, "proved", "{:?}", status_of(&agg_reports, "ok_color"));
    assert_eq!(status_of(&agg_reports, "bad_wildcard").0, "refuted", "{:?}", status_of(&agg_reports, "bad_wildcard"));

    // Collection verifier: `_ =>` wildcard on unit enum in an inout Map contract.
    let coll_src = r#"
enum Tier { Low, Mid, High }
record Ledger { scores: Map<int, int> }
fn record_tier(s: inout Ledger, k: int, hi: bool, mid: bool) -> int
    ensures result >= 1
{
    let t = if hi { Tier.High } else if mid { Tier.Mid } else { Tier.Low }
    let pts = match t {
        Tier.High => 10,
        _ => 1,
    }
    s.scores.set(k, pts)
    pts
}
fn bad_record_tier(s: inout Ledger, k: int, hi: bool, mid: bool) -> int
    ensures result >= 5
{
    let t = if hi { Tier.High } else if mid { Tier.Mid } else { Tier.Low }
    let pts = match t {
        Tier.High => 10,
        _ => 1,
    }
    s.scores.set(k, pts)
    pts
}
"#;
    let cm = compile(coll_src).unwrap();
    let coll_reports = cm.verify_contracts();
    assert_eq!(status_of(&coll_reports, "record_tier").0, "proved", "{:?}", status_of(&coll_reports, "record_tier"));
    assert_eq!(status_of(&coll_reports, "bad_record_tier").0, "refuted", "{:?}", status_of(&coll_reports, "bad_record_tier"));
}

#[test]
fn phase2_trivial_helper_inlining_and_soundness() {
    let source = r#"
record Vec2 { x: number, y: number }

fn cross2d(a: Vec2, b: Vec2, c: Vec2) -> number {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn swap_add(a: int, b: int) -> int {
    (b + 1) + a
}

fn bump_log(log: atom<Array<int>>) -> int uses writes {
    log.update(|xs| xs.push(42))
    1
}

pub fn eval_cross(ax: number, ay: number, bx: number, by: number, cx: number, cy: number) -> number {
    let a = Vec2 { x: ax, y: ay }
    let b = Vec2 { x: bx, y: by }
    let c = Vec2 { x: cx, y: cy }
    cross2d(a, b, c)
}

pub fn eval_side_effect_order(log: atom<Array<int>>, big: int) -> int uses writes {
    swap_add(bump_log(log), big)
}

test "phase 2.4 helper inlining preserves results" {
    assert eval_cross(0.0, 0.0, 3.0, 0.0, 0.0, 4.0) == 12.0
    let log = atom<Array<int>>([])
    assert eval_side_effect_order(log, 10) == 12
    assert log.get() == [42]
}
"#;
    let luau = run_both_backends("phase2_inline", source);

    // `cross2d` should be inlined and its dead `local function f_cross2d` removed.
    assert!(!luau.contains("local function f_cross2d("), "cross2d was not inlined & pruned:\n{luau}");

    // Soundness: `swap_add(bump_log(log), MAX_INT)` must execute `bump_log(log)` BEFORE `MAX_INT + 1` fails!
    let order_src = r#"
fn swap_add(a: int, b: int) -> int {
    (b + 1) + a
}
fn bump_log(log: atom<Array<int>>) -> int uses writes {
    log.update(|xs| xs.push(42))
    1
}
pub fn observe_before_fail(log: atom<Array<int>>, big: int) -> int uses writes {
    swap_add(bump_log(log), big)
}
pub fn make_log() -> atom<Array<int>> uses writes {
    atom<Array<int>>([])
}
pub fn read_log(log: atom<Array<int>>) -> Array<int> uses reads {
    log.get()
}
"#;
    let om = compile(order_src).unwrap();
    let om_luau = om
        .emit_with_options(
            EmitTarget::Module,
            EmitOptions { optimize: Some(2), release: true, mangle: false, ..Default::default() },
        )
        .unwrap();
    luau_analyze::check("phase2-inline-order", &om_luau);
    let script = format!(
        r#"
local luau = require("@lune/luau")
local m = luau.load(luau.compile([==[{om_luau}]==], {{ optimizationLevel = 2 }}))()
local log = m.make_log()
local ok, err = pcall(m.observe_before_fail, log, 9007199254740991)
assert(not ok and string.find(tostring(err), "R0001"), "expected R0001, got " .. tostring(ok) .. " " .. tostring(err))
local entries = m.read_log(log)
assert(#entries == 1 and entries[1] == 42, "side effect in arg 0 must run before arg 1 overflow!")
"#
    );
    run_lune(&script);
}

#[test]
fn phase2_multifile_rojo_parallel_and_actor_pool() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();

    // Create two crates: `worker_pkg` (dependency) and `app` (root), both using `Parallel.*`.
    fs::create_dir_all(root.join("worker_pkg/src")).unwrap();
    fs::write(
        root.join("worker_pkg/pristine.toml"),
        "[crate]\nname = \"worker_pkg\"\nversion = \"0.1.0\"\ncapabilities = [\"yields\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("worker_pkg/src/lib.pr"),
        r#"
pub record SharedBias { offset: int }

pub fn run_dep_parallel(n: int, offset: int) -> Array<int> uses yields in serial {
    let bias = SharedBias { offset: offset }
    Parallel.range_with(n, bias, |i, b| i * 2 + b.offset)
}
"#,
    )
    .unwrap();

    fs::create_dir_all(root.join("app/src")).unwrap();
    fs::write(
        root.join("app/pristine.toml"),
        "[crate]\nname = \"app\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"yields\"]\n\n[dependencies]\nworker_pkg = { path = \"../worker_pkg\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("app/src/lib.pr"),
        r#"
use worker_pkg::{run_dep_parallel};

pub fn run_both(n: int) -> Array<int> uses yields in serial {
    let a = run_dep_parallel(n, 10)
    let b = Parallel.map_with(a, 5, |x, k| x + k)
    b
}
"#,
    )
    .unwrap();

    fs::write(root.join("boot.server.luau"), "-- pristine:bootstrap\n").unwrap();
    fs::write(root.join("app.luau"), "-- pristine:module app\n").unwrap();
    fs::write(root.join("worker_pkg.luau"), "-- pristine:module worker_pkg\n").unwrap();

    let project_json = json!({
        "name": "ParallelPlace",
        "emitLegacyScripts": true,
        "tree": {
            "$className": "DataModel",
            "ServerScriptService": {
                "$className": "ServerScriptService",
                "Boot": { "$path": "boot.server.luau" },
                "App": { "$path": "app.luau" },
                "WorkerPkg": { "$path": "worker_pkg.luau" }
            }
        }
    });
    fs::write(root.join("place.project.json"), project_json.to_string()).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(root)
        .args(["emit-tree", "app", "--rojo", "place.project.json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "emit-tree failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let app_luau = fs::read_to_string(root.join("app.luau")).unwrap();
    let dep_luau = fs::read_to_string(root.join("worker_pkg.luau")).unwrap();
    assert!(app_luau.contains("[\"$parallel\"] = (state :: any).parallel_ops"), "{app_luau}");
    assert!(dep_luau.contains("parallel_workers[\"__pw_"), "{dep_luau}");
    assert!(app_luau.contains("parallel_workers[\"__pw_"), "{app_luau}");

    // Verify both crates got distinct hashed worker prefixes so keys cannot collide!
    let extract_key = |src: &str| -> String {
        let rest = src.split_once("parallel_workers[\"__pw_").unwrap().1;
        rest.split_once('"').unwrap().0.to_owned()
    };
    assert_ne!(
        extract_key(&app_luau),
        extract_key(&dep_luau),
        "linked parts must use distinct hashed parallel worker prefixes"
    );

    // Execute the linked modules in Lune with a mock 4-Actor pool verifying per-job shared caching
    // and `pristine_parallel_release(moduleScript, jobId)` cleanup across both linked parts!
    let driver = format!(
        r#"
local luau = require("@lune/luau")
local task = require("@lune/task")

local depFn = luau.load(luau.compile([==[{dep_luau}]==], {{ optimizationLevel = 2 }}))()

local workerNode = {{ __dep = true }}
local sss = {{
    WorkerPkg = workerNode,
    WaitForChild = function(_self, name)
        if name == "WorkerPkg" then return workerNode end
        error("unexpected child: " .. tostring(name))
    end,
    FindFirstChild = function(_self, name)
        if name == "WorkerPkg" then return workerNode end
        return nil
    end,
}}
local mockGame = {{
    GetService = function(_self, name)
        if name == "ServerScriptService" then return sss end
        return {{}}
    end,
    BindToClose = function(_self, _fn) end,
}}
local env = {{
    game = mockGame,
    task = task,
    warn = function() end,
    require = function(target)
        if type(target) == "table" and target.__dep then
            return depFn
        end
        return require(target)
    end,
}}
local appChunk = luau.load(luau.compile([==[{app_luau}]==], {{ optimizationLevel = 2 }}), {{ environment = env }})
local api = appChunk()
assert(api["$parallel"] ~= nil, "expected $parallel on linked root module")

local function deepClone(v)
    if type(v) ~= "table" then return v end
    local copy = {{}}
    for k, val in v do copy[deepClone(k)] = deepClone(val) end
    return copy
end

local function makeBindable()
    local listeners = {{}}
    return {{
        Event = {{
            Connect = function(_self, fn)
                table.insert(listeners, fn)
                return {{ Disconnect = function() listeners = {{}} end }}
            end,
        }},
        Fire = function(_self, ...)
            for _, fn in table.clone(listeners) do fn(...) end
        end,
        Destroy = function() listeners = {{}} end,
    }}
end

local dispatched = 0
local sharedTransfers = 0
local releases = 0
local actorCache = {{}}
local actors = {{}}
for w = 1, 4 do
    actorCache[w] = {{}}
    actors[w] = {{
        SendMessage = function(_self, msg, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13)
            if msg == "pristine_parallel_release" then
                local modScript, jobId = a1, a2
                releases += 1
                if actorCache[w][modScript] ~= nil then
                    actorCache[w][modScript][jobId] = nil
                    if next(actorCache[w][modScript]) == nil then
                        actorCache[w][modScript] = nil
                    end
                end
                return
            end
            assert(msg == "pristine_parallel_chunk")
            local modScript, actorIdx, workerId, mode, items, inMask, shared, s, e, reply, jobId, hasOutSentinel, hasShared =
                a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13
            dispatched += 1
            if hasShared then
                sharedTransfers += 1
                if actorCache[w][modScript] == nil then actorCache[w][modScript] = {{}} end
                actorCache[w][modScript][jobId] = deepClone(shared)
            end
            task.defer(function()
                local cached = if actorCache[w][modScript] ~= nil then actorCache[w][modScript][jobId] else nil
                local effShared = if hasShared then cached elseif shared == nil then cached else deepClone(shared)
                local ok, chunkOut, outMask = pcall(
                    api["$parallel"].runChunk,
                    workerId,
                    mode,
                    deepClone(items),
                    deepClone(inMask),
                    effShared,
                    s,
                    e,
                    hasOutSentinel
                )
                reply:Fire(jobId, actorIdx, s, e, ok, deepClone(chunkOut), deepClone(outMask))
            end)
        end,
    }}
end

api["$parallel"].configure({{
    actors = actors,
    moduleScript = {{ __mockMod = "App" }},
    makeBindable = makeBindable,
    resume = function(co) task.spawn(co) end,
    minItems = 8,
}})

local res = api.run_both(48)
assert(#res == 48, "expected 48 items, got " .. tostring(#res))
for i = 1, 48 do
    local want = (i - 1) * 2 + 10 + 5
    assert(res[i] == want, "index " .. tostring(i) .. ": got " .. tostring(res[i]) .. " want " .. tostring(want))
end
assert(dispatched >= 16, "expected parallel dispatch across both crates, got " .. tostring(dispatched))
assert(sharedTransfers <= 8, "expected <= 4 shared transfers per job (<= 8 total), got " .. tostring(sharedTransfers))
assert(releases == sharedTransfers, "expected release for every cached actor")
for w = 1, 4 do
    assert(next(actorCache[w]) == nil, "expected empty actor cache after release")
end
"#
    );
    run_lune(&driver);
}
