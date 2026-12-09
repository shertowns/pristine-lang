#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitOptions, EmitTarget, Value};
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
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "Lune failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn check_both_backends(name: &str, source: &str) -> String {
    let module = compile(source).unwrap_or_else(|e| {
        let snippet = source.get(e.span.start..e.span.end).unwrap_or("");
        panic!(
            "{name} compile failed ({}) at {:?} ({snippet:?}): {}",
            e.code, e.span, e.message
        )
    });
    module
        .run_tests()
        .unwrap_or_else(|e| panic!("{name} reference tests failed ({}): {}", e.code, e.message));

    let luau_dev = module.emit(EmitTarget::Module, None).expect("emit module");
    luau_analyze::check(&format!("{name}-dev"), &luau_dev);

    let luau_rel = module
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .expect("emit release");
    luau_analyze::check(&format!("{name}-rel"), &luau_rel);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("{name}.pr"));
    fs::write(&file, source).unwrap();
    for args in [
        vec![
            "test",
            file.to_str().unwrap(),
            "--backend",
            "lune",
            "--optimize",
            "0",
        ],
        vec![
            "test",
            file.to_str().unwrap(),
            "--backend",
            "lune",
            "--optimize",
            "2",
        ],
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

fn expect_compile_err(name: &str, source: &str, expected_code: &str) {
    match compile(source) {
        Ok(_) => panic!("{name}: expected compile error {expected_code}, but compiled cleanly"),
        Err(e) => assert_eq!(
            e.code, expected_code,
            "{name}: expected {expected_code}, got {} ({})",
            e.code, e.message
        ),
    }
}

#[test]
fn batch1_closures_returns_divisor_wildcards_channels_and_noise() {
    // B1.1, B1.2, B1.5, B1.6, B1.8 compile-time rejections
    expect_compile_err(
        "b1_1_closure_inherits_failure_depth_option",
        r#"
fn apply(f: fn(Array<int>) -> int) -> int { f([1]) }
pub fn bad() -> Option<int> {
    option { apply(|xs| xs[0]) }
}
"#,
        "E0209",
    );
    expect_compile_err(
        "b1_1_closure_inherits_failure_depth_fails",
        r#"
fn apply(f: fn(Array<int>) -> int) -> int { f([1]) }
pub fn bad() -> int uses fails {
    apply(|xs| xs[0])
}
"#,
        "E0209",
    );
    expect_compile_err(
        "b1_5_inverted_clamp_divisor",
        r#"
pub fn bad(x: number) -> number {
    10.0 / clamp(x, 1.0, 0.0)
}
"#,
        "E0207",
    );
    expect_compile_err(
        "b1_6_admission_wildcard_rejected",
        r#"
pub fn bad(sp: Spawner<writes>) uses writes {
    match detach(sp) { () } {
        Ok(_) => (),
        _ => (),
    }
}
"#,
        "E0230",
    );
    expect_compile_err(
        "b1_6_admission_err_discard_rejected",
        r#"
pub fn bad(sp: Spawner<writes>) uses writes {
    match detach(sp) { () } {
        Ok(_) => (),
        Err(_) => (),
    }
}
"#,
        "E0232",
    );
    expect_compile_err(
        "b1_8_early_return_inside_loop_with_unconsumed_clone",
        r#"
pub fn bad(p: Part) -> int uses reads, writes {
    match Engine.clone(p) {
        Some(o) => {
            for i in range(0, 3) {
                if i == 1 { return 5 }
            }
            Engine.dispose(o)
            0
        },
        None => 0,
    }
}
"#,
        "E0231",
    );
    expect_compile_err(
        "b1_8_early_return_with_open_close_only_channel_endpoint",
        r#"
resource record BoxScope { s: Scope }
pub fn bad(flag: bool) -> int uses writes {
    let (tx, rx) = channel<BoxScope>()
    let _ = tx
    if flag {
        return 1
    }
    let drained = rx.finish()
    for item in drained {
        let BoxScope { s } = item
        close(s)
    }
    0
}
"#,
        "E0230",
    );

    // B1.3: inline closure respects crate capabilities (cannot smuggle writes into pure crate)
    let cap_dir = tempfile::tempdir().unwrap();
    fs::write(
        cap_dir.path().join("pristine.toml"),
        "[crate]\nname = \"pure_cap\"\nversion = \"0.1.0\"\nrealm = \"shared\"\ncapabilities = [\"reads\"]\n",
    )
    .unwrap();
    fs::create_dir_all(cap_dir.path().join("src")).unwrap();
    fs::write(
        cap_dir.path().join("src/lib.pr"),
        r#"
fn run_cb(cb: fn() -> () uses writes) -> () uses writes { cb() }
pub fn smuggle(a: atom<int>) -> () uses writes {
    run_cb(|| { a.set(1) })
}
"#,
    )
    .unwrap();
    let cap_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args(["check", cap_dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!cap_out.status.success(), "closure bypassed crate capabilities");
    let cap_err = String::from_utf8_lossy(&cap_out.stderr);
    assert!(cap_err.contains("E0223"), "expected E0223, got:\n{cap_err}");

    // B1.1 (valid early return inside closure in option), B1.2 (try inside closure + Parallel closure),
    // B1.4 (large-coord noise), B1.5 (valid clamp), B1.7 (closure capturing Sender<int>),
    // B1.9 (sort_by in frame, if let with early-returning then, closure reflexivity)
    let src = r#"
fn apply_res(x: int, f: fn(int) -> Result<int, string>) -> Result<int, string> {
    f(x)
}

fn check_pos(x: int) -> Result<int, string> {
    if x < 0 { Err("neg") } else { Ok(x * 2) }
}

pub fn closure_try_in_non_result(x: int) -> int {
    let r = apply_res(x, |v| {
        let doubled = try check_pos(v)
        Ok(doubled + 1)
    })
    match r {
        Ok(n) => n,
        Err(_) => -1,
    }
}

pub fn parallel_closure_try(xs: Array<int>) -> Array<Result<int, string>> uses yields in serial {
    Parallel.map(xs, |v| {
        let d = try check_pos(v)
        Ok(d + 10)
    })
}

fn apply_int(f: fn(int) -> int, x: int) -> int { f(x) }

pub fn early_return_in_closure_inside_option(x: int) -> Option<int> {
    option {
        apply_int(|v| {
            if v < 0 { return 0 }
            v + 5
        }, x)
    }
}

pub fn sort_in_frame(xs: Array<int>) -> Array<int> uses reads in frame {
    xs.sort_by(|a, b| if a < b { -1 } else if a > b { 1 } else { 0 })
}

pub fn if_let_early_return_then(xs: Array<int>) -> int {
    let fallback = if let v = xs[0] {
        return v * 10
    } else {
        42
    }
    fallback + 1
}

pub fn closure_self_eq() -> bool {
    let f: fn(int) -> int = |x| x + 1
    f == f
}

pub fn closure_captures_sender() -> int uses writes {
    let (tx, rx) = channel<int>()
    let push_val: fn(int) -> () uses writes = |v| {
        let _ = tx.send(v)
        ()
    }
    push_val(10)
    push_val(32)
    var sum = 0
    let drained = rx.finish()
    for v in drained {
        sum = sum + v
    }
    sum
}

pub fn valid_clamp_div(x: number) -> number {
    10.0 / clamp(x, 1.0, 5.0) + 10.0 / clamp(x, -5.0, -1.0)
}

pub fn big_noise(x: number, y: number, z: number) -> number {
    noise(x, y, z)
}

pub fn bounded_noise(x: number) -> number {
    let c = clamp(x, -100.0, 100.0)
    noise(c, 0.25, 0.75)
}

test "batch1 runtime semantics" {
    assert closure_try_in_non_result(5) == 11
    assert closure_try_in_non_result(-3) == -1
    let pr = parallel_closure_try([2, -1, 4])
    assert pr == [Ok(14), Err("neg"), Ok(18)]
    assert early_return_in_closure_inside_option(-2) == Some(0)
    assert early_return_in_closure_inside_option(3) == Some(8)
    assert sort_in_frame([3, 1, 2]) == [1, 2, 3]
    assert if_let_early_return_then([7]) == 70
    assert if_let_early_return_then([]) == 43
    assert closure_self_eq()
    assert closure_captures_sender() == 42
    assert valid_clamp_div(2.0) == -5.0
    let n1 = big_noise(1e40, 0.25, 0.75)
    assert n1 >= -2.0 && n1 <= 2.0
    let n2 = big_noise(-1e308, 3000000000.0, 1000000000000000.5)
    assert n2 >= -2.0 && n2 <= 2.0
    let nb = bounded_noise(12.5)
    assert nb >= -2.0 && nb <= 2.0
}
"#;
    let luau_rel = check_both_backends("batch1_runtime", src);
    // B1.4 + B2.6: bounded noise emits raw math.noise, unbounded emits numeric.noise
    assert!(luau_rel.contains("math.noise("), "bounded noise should use math.noise:\n{luau_rel}");
    assert!(luau_rel.contains("n_noise("), "unbounded noise should use n_noise:\n{luau_rel}");

    // B1.10: huge Array.repeat & Parallel.range counts return catchable R0002 instead of OOM abort
    let oom_mod = compile(
        r#"
pub fn huge_repeat() -> Array<int> { Array.repeat(0, 100000000) }
pub fn huge_parallel() -> Array<int> uses yields in serial { Parallel.range(100000000, |i| i) }
"#,
    )
    .unwrap();
    let e1 = oom_mod.run("huge_repeat", &[]).unwrap_err();
    assert_eq!(e1.code, "R0002", "expected R0002 on huge Array.repeat, got {:?}", e1);
    let e2 = oom_mod.run("huge_parallel", &[]).unwrap_err();
    assert_eq!(e2.code, "R0002", "expected R0002 on huge Parallel.range, got {:?}", e2);
}

#[test]
fn batch2_release_checks_float_proofs_and_z3_verify_soundness() {
    // B2.1..B2.5: release_checks & FloatProofs soundness — every risky op MUST trap R0001 at runtime!
    let src = r#"
pub fn b2_1_inverted_clamp_int(x: int) -> int {
    let c = clamp(x, 5, -1)
    c + 9007199254740991
}

pub fn b2_1_inverted_clamp_float(x: number) -> number {
    let c = clamp(x, 5.0, -1.0)
    sqrt[c] ?? -99.0
}

pub fn b2_2_short_circuit_int_mut(flag: bool) -> int {
    var x = 1
    let _ = flag && ({ x = 9007199254740991; true })
    x + 1
}

pub fn b2_2_short_circuit_float_mut(flag: bool) -> number {
    var y = 1.0
    let _ = flag && ({ y = 1e308; true })
    y + y
}

pub fn b2_3_while_cond_mut() -> int {
    var x = 1
    while ({ x = 9007199254740991; false }) max(3) {
        ()
    }
    x + 1
}

pub fn b2_3_hidden_non_monotone() -> int {
    var j = 0
    for i in range(0, 3) {
        let _ = if i == 1 {
            j = 9007199254740991
            0
        } else {
            j = j + 1
            0
        }
        ()
    }
    j + 1
}

pub fn b2_4_defer_mut() -> int {
    var x = 1
    if true {
        defer { x = 9007199254740991 }
        ()
    }
    x + 1
}

fn step(state: inout int, delta: int) -> Result<int, string> {
    state = state + delta
    Ok(state)
}

pub fn b2_5_inout_transform_opaque(a: atom<int>, d: int) -> Result<int, string> uses reads, writes {
    a.transact(step, d)
}

test "batch2 safe paths" {
    assert b2_1_inverted_clamp_float(10.0) == -99.0
    assert b2_2_short_circuit_int_mut(false) == 2
    assert b2_2_short_circuit_float_mut(false) == 2.0
    let a = atom<int>(10)
    assert b2_5_inout_transform_opaque(a, 5) == Ok(15)
}
"#;
    let luau_rel = check_both_backends("batch2_proofs", src);
    // Verify none of the dangerous ops overflow silently in --release Lune!
    let harness = format!(
        r#"
local mod = (function()
{luau_rel}
end)()
mod["$setTaskHost"]({{
    owned = function(f)
        local list = {{}}
        local ok, r = pcall(f, {{ own = function(c) table.insert(list, c) end }})
        for i = #list, 1, -1 do list[i]() end
        if not ok then error(r, 0) end
        return r
    end,
}})
local function expectTrap(label, fn)
    local ok, err = pcall(fn)
    assert(not ok, label .. " should have trapped R0001")
    assert(string.find(tostring(err), "R0001") ~= nil, label .. " wrong err: " .. tostring(err))
end
expectTrap("b2_2_int", function() mod.b2_2_short_circuit_int_mut(true) end)
expectTrap("b2_2_float", function() mod.b2_2_short_circuit_float_mut(true) end)
expectTrap("b2_3_while", function() mod.b2_3_while_cond_mut() end)
expectTrap("b2_3_monotone", function() mod.b2_3_hidden_non_monotone() end)
expectTrap("b2_4_defer", function() mod.b2_4_defer_mut() end)
print("OK")
"#
    );
    assert_eq!(run_lune(&harness).trim(), "OK");

    // Verify b2_5_inout_transform_opaque retains overflow check on `state + delta`
    let m_trans = compile(src).unwrap();
    let (_, sites) = m_trans.emit_with_check_report(EmitTarget::Module, Some(2)).unwrap();
    let step_site = sites
        .iter()
        .find(|s| s.function == "step" && s.operation == "add")
        .expect("step add check site");
    assert_eq!(step_site.status, "retained", "InoutTransform callee must remain opaque");

    // B2.7, B2.8, B2.9: Z3 verify soundness tests
    let verify_src = r#"
record Pt { x: int }

pub fn b2_7_nested_return_bug(a: bool, b: bool) -> int
    ensures result >= 0
{
    if a {
        if b {
            return -1
        }
        return 1
    }
    2
}

pub fn b2_8_record_assign_ok(seed: Pt) -> int
    ensures result == 2
{
    var r = seed
    r = Pt { x: 2 }
    r.x
}

pub fn b2_8_record_assign_bug(seed: Pt) -> int
    ensures result == 1
{
    var r = seed
    r = Pt { x: 2 }
    r.x
}

pub fn b2_8_sibling_name_reuse(seed: Pt, flag: bool) -> int
    requires seed.x == 3
    ensures result == 7
{
    var acc = 0
    if true {
        let v = seed
        acc = acc + v.x
    }
    if flag || !flag {
        let v = 4
        acc = acc + v
    }
    acc
}

pub fn b2_9_for_scope_no_leak(x: int) -> int
    requires x == 10
    ensures result == 13
{
    var s = 0
    for i in range(0, 3) {
        let tmp = i
        s = s + tmp
    }
    x + s
}
"#;
    let vm = compile(verify_src).unwrap();
    let reports = vm.verify_contracts();
    let status = |f: &str| {
        reports
            .iter()
            .find(|r| r.function == f)
            .unwrap_or_else(|| panic!("missing report for {f}"))
            .status
    };
    assert_eq!(status("b2_7_nested_return_bug"), "refuted");
    assert_eq!(status("b2_8_record_assign_ok"), "proved");
    assert_eq!(status("b2_8_record_assign_bug"), "refuted");
    assert_eq!(status("b2_8_sibling_name_reuse"), "proved");
    assert_eq!(status("b2_9_for_scope_no_leak"), "proved");
}

#[test]
fn batch3_emitter_cow_abi_control_flow_generics_and_emit_tree() {
    // B3.2, B3.3, B3.4, B3.5, B3.6, B3.7, B3.10, B3.11
    let src = r#"
fn take_arr(xs: Array<int>) -> int { xs[0] ?? -1 }

pub fn b3_2_assign_self_read() -> bool {
    var arr = [10, 20]
    let snap = arr
    arr = arr.push(30)
    (snap[0] ?? -1) == 10 && snap.len() == 2 && arr.len() == 3
}

pub fn b3_2_if_let_cond_freeze() -> bool {
    var arr = [1, 2]
    let snap = if let v = { let s = arr; s[0] } {
        arr[0] = 99
        v
    } else {
        -1
    }
    snap == 1 && (arr[0] ?? -1) == 99
}

pub fn b3_2_while_cond_mutates_arr() -> bool {
    var arr = [1, 2]
    var steps = 0
    while { arr[0] = (arr[0] ?? 0) + 1; steps = steps + 1; steps < 3 } max(5) {
        let _ = take_arr(arr)
        ()
    }
    (arr[0] ?? -1) == 4 && steps == 3
}

pub fn b3_2_defer_mutates_and_reads() -> bool {
    var arr = [5, 6]
    var observed = 0
    if true {
        defer {
            observed = take_arr(arr)
            arr[0] = 88
        }
        arr[0] = 7
    }
    let snap = arr
    arr[0] = 99
    observed == 7 && (snap[0] ?? -1) == 88 && (arr[0] ?? -1) == 99
}

pub fn b3_2_loop_iter_freeze() -> bool {
    var arr = [1, 2]
    var snaps: Array<Array<int>> = []
    for i in range(0, 3) {
        arr[0] = i + 10
        snaps = snaps.push(arr)
    }
    ((snaps[0] ?? [])[0] ?? -1) == 10
        && ((snaps[1] ?? [])[0] ?? -1) == 11
        && ((snaps[2] ?? [])[0] ?? -1) == 12
}

pub fn b3_2_sibling_block_name_reuse() -> bool {
    let a = {
        var xs = [1, 2]
        xs[0] = 9
        xs[0] ?? -1
    }
    let b = {
        let xs = [3, 4]
        xs[0] ?? -1
    }
    a == 9 && b == 3
}

pub fn b3_3_direct_mut_in_expr_order() -> int {
    var n = 1
    let r = { n = n + 5; 10 } + n
    r
}

pub fn b3_5_return_in_nested_loop_inside_expr(flag: bool) -> int {
    let v = if flag {
        for i in range(0, 5) {
            if i == 2 { return 77 }
        }
        1
    } else {
        2
    }
    v + 100
}

pub fn b3_6_non_direct_return_pure_scalar(x: int) -> int {
    var acc = x
    defer { acc = acc + 1 }
    if x > 0 { return acc * 2 }
    0
}

pub fn b3_7_diverging_if_expr(flag: bool) -> int {
    let _: int = if flag { return 11 } else { return 22 }
    0
}

fn lookup_arr_generic<T>(xs: Array<T>, i: int, fb: T) -> T {
    xs[i] ?? fb
}

pub fn b3_10_generic_map_bool_and_opt() -> bool {
    var mb: Map<string, bool> = Map.new()
    mb.set("f", false)
    let r_bool = mb["f"] ?? true
    let r_miss = mb["missing"] ?? true
    var mo: Map<string, Option<int>> = Map.new()
    mo.set("none", None)
    mo.set("some", Some(5))
    let r_none = mo["none"] ?? Some(99)
    let r_some = mo["some"] ?? Some(99)
    let r_omiss = mo["missing"] ?? Some(99)
    let opts: Array<Option<int>> = [None, Some(5)]
    let a_bool = lookup_arr_generic([false], 0, true)
    let a_none = lookup_arr_generic(opts, 0, Some(99))
    !r_bool && r_miss && r_none == None && r_some == Some(5) && r_omiss == Some(99) && !a_bool && a_none == None
}

pub fn b3_11_mul_neg_zero(x: int) -> int {
    let a = clamp(x, -5, 5)
    let b = clamp(x, 0, 5)
    a * b
}

fn helper_io(x: inout int, boom: bool) {
    x = 55
    if boom {
        assert false
    }
}

pub fn b3_4_pub_inout_read_only(x: inout int) -> int {
    x + 1
}

pub fn b3_4_pub_inout_panic_writeback(x: inout int, boom: bool) {
    helper_io(inout x, boom)
}

pub fn b3_11_array_set_val_before_oob() -> int {
    var xs = [1, 2]
    xs[99] = { assert false; 1 }
    0
}

test "batch3 emitter fixes" {
    assert b3_2_assign_self_read()
    assert b3_2_if_let_cond_freeze()
    assert b3_2_while_cond_mutates_arr()
    assert b3_2_defer_mutates_and_reads()
    assert b3_2_loop_iter_freeze()
    assert b3_2_sibling_block_name_reuse()
    assert b3_3_direct_mut_in_expr_order() == 16
    assert b3_5_return_in_nested_loop_inside_expr(true) == 77
    assert b3_5_return_in_nested_loop_inside_expr(false) == 102
    assert b3_6_non_direct_return_pure_scalar(5) == 10
    assert b3_7_diverging_if_expr(true) == 11
    assert b3_7_diverging_if_expr(false) == 22
    assert b3_10_generic_map_bool_and_opt()
    assert b3_11_mul_neg_zero(-2) == 0
}
"#;
    let luau_rel = check_both_backends("batch3_emitter", src);

    // Check B3.4 (no spurious set on read-only pub inout, immediate writeback before panic),
    // B3.11 (no -0.0 on elided int mul, array_set evaluates RHS before OOB check)
    let harness = format!(
        r#"
local mod = (function()
{luau_rel}
end)()
mod["$setTaskHost"]({{
    owned = function(f)
        local list = {{}}
        local ok, r = pcall(f, {{ own = function(c) table.insert(list, c) end }})
        for i = #list, 1, -1 do list[i]() end
        if not ok then error(r, 0) end
        return r
    end,
}})
-- B3.4 read-only pub inout must not call set()
local setCalls = 0
local cellVal = 10
local cell = {{
    get = function() return cellVal end,
    set = function(v) setCalls += 1; cellVal = v end,
}}
assert(mod.b3_4_pub_inout_read_only(cell) == 11)
assert(setCalls == 0, "spurious set() on read-only pub inout: " .. tostring(setCalls))

-- B3.4 panic after write inside forwarded helper must preserve writeback
local okPanic = pcall(function() mod.b3_4_pub_inout_panic_writeback(cell, true) end)
assert(not okPanic, "expected panic")
assert(cellVal == 55, "panic lost writeback: " .. tostring(cellVal))

-- B3.11 elided int mul must not return -0.0
local z = mod.b3_11_mul_neg_zero(-2)
assert(z == 0 and (1 / z) > 0, "negative zero leaked from int mul: " .. tostring(1 / z))

-- B3.11 ArraySet evaluates value (assert false -> R0002) BEFORE bounds check (R0001)
local okSet, errSet = pcall(function() mod.b3_11_array_set_val_before_oob() end)
assert(not okSet and string.find(tostring(errSet), "R0002") ~= nil, "wrong eval order: " .. tostring(errSet))
print("OK")
"#
    );
    assert_eq!(run_lune(&harness).trim(), "OK");

    // B3.6: minimal pure-scalar module with non-direct early return (no declarations/applied -> no seal!)
    let pure_scalar = r#"
pub fn f(x: int) -> int {
    var y = x
    defer { y = y + 1 }
    if x > 0 { return y }
    0
}
test "pure scalar" { assert f(3) == 3 }
"#;
    check_both_backends("batch3_pure_scalar_return", pure_scalar);

    // B3.1: `pristine emit-tree --release` and `--optimize 2` must succeed and regenerate cleanly!
    let tree_dir = tempfile::tempdir().unwrap();
    let pkg = tree_dir.path().join("app");
    fs::create_dir_all(pkg.join("src")).unwrap();
    fs::write(
        pkg.join("pristine.toml"),
        "[crate]\nname = \"app\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\"]\n",
    )
    .unwrap();
    fs::write(pkg.join("src/lib.pr"), "pub fn start() -> () { () }\npub fn add(x: int) -> int { x + 1 }\n").unwrap();
    let place = tree_dir.path().join("place");
    fs::create_dir_all(place.join("src")).unwrap();
    fs::write(place.join("src/boot.server.luau"), "-- pristine:bootstrap\n").unwrap();
    fs::write(place.join("src/app.luau"), "-- pristine:module app\n").unwrap();
    fs::write(
        place.join("default.project.json"),
        r#"{
  "name": "emit_tree_release_test",
  "tree": {
    "$className": "DataModel",
    "ServerScriptService": {
      "$className": "ServerScriptService",
      "Boot": { "$path": "src/boot.server.luau" },
      "App": { "$path": "src/app.luau" }
    }
  }
}"#,
    )
    .unwrap();
    let rojo_proj = place.join("default.project.json");
    for extra in [&["--release"][..], &["--release"][..], &["--optimize", "2"][..]] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
        cmd.arg("emit-tree")
            .arg(&pkg)
            .arg("--rojo")
            .arg(&rojo_proj)
            .args(extra);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "emit-tree {extra:?} failed:\nstdout:{}\nstderr:{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // Check leading directives are placed BEFORE `-- pristine-generated:`
    let out_rel = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "emit-tree",
            pkg.to_str().unwrap(),
            "--rojo",
            rojo_proj.to_str().unwrap(),
            "--release",
        ])
        .output()
        .unwrap();
    assert!(out_rel.status.success());
    let app_luau = fs::read_to_string(place.join("src/app.luau")).unwrap();
    let first_lines: Vec<&str> = app_luau.lines().take(4).collect();
    assert_eq!(first_lines[0], "--!native");
    assert_eq!(first_lines[1], "--!optimize 2");
    assert_eq!(first_lines[2], "--!strict");
    assert!(first_lines[3].starts_with("-- pristine-generated: "));

    // B3.11: standalone `mod sub;` sourcemap uses relative paths (not absolute host path)
    let mod_dir = tempfile::tempdir().unwrap();
    fs::write(
        mod_dir.path().join("main.pr"),
        "mod sub;\npub fn run(x: int) -> int { sub_inc(x) }\n",
    )
    .unwrap();
    fs::write(
        mod_dir.path().join("sub.pr"),
        "fn sub_inc(x: int) -> int { x + 1 }\n",
    )
    .unwrap();
    let sm_path = mod_dir.path().join("out.map.json");
    let sm_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "emit",
            mod_dir.path().join("main.pr").to_str().unwrap(),
            "--sourcemap",
            sm_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(sm_out.status.success(), "{}", String::from_utf8_lossy(&sm_out.stderr));
    let sm_text = fs::read_to_string(&sm_path).unwrap();
    assert!(sm_text.contains("\"sub.pr\""), "expected relative sub.pr in sourcemap:\n{sm_text}");
    assert!(
        !sm_text.contains(mod_dir.path().to_str().unwrap()),
        "absolute path leaked into sourcemap:\n{sm_text}"
    );
}

#[test]
fn batch4_parallel_multi_vm_spatial_and_json_fixes() {
    // B4.1 static rejections
    expect_compile_err(
        "b4_1_parallel_spatial_hit_rejected",
        r#"
pub fn bad(xs: Array<SpatialHit>) -> Array<number> uses yields in serial {
    Parallel.map(xs, |h| Engine.hitDistance(h))
}
"#,
        "E0224",
    );
    expect_compile_err(
        "b4_1_parallel_local_closure_var_rejected",
        r#"
pub fn bad(xs: Array<int>, p: Part) -> Array<int> uses yields in serial {
    let w: fn(int) -> int in frame = |x| {
        let _ = p
        x + 1
    }
    Parallel.map(xs, w)
}
"#,
        "E0224",
    );
    expect_compile_err(
        "b4_1_parallel_captures_sender_rejected",
        r#"
pub fn bad(xs: Array<int>) -> Array<int> uses writes, yields in serial {
    let (tx, rx) = channel<int>()
    let out = Parallel.map(xs, |x| {
        let _ = tx
        x + 1
    })
    let _ = rx.finish()
    out
}
"#,
        "E0224",
    );
    expect_compile_err(
        "b4_1_parallel_recursive_enum_rejected",
        r#"
enum Tree { Leaf, Node(children: Array<Tree>) }
pub fn bad(xs: Array<Tree>) -> Array<int> uses yields in serial {
    Parallel.map(xs, |_| 1)
}
"#,
        "E0224",
    );

    // B4.1 TRUE TWO-VM ACTOR TEST (separate module instances, metatables stripped, functions forbidden!)
    let par_src = r#"
pub record Coord { x: int, y: int }
pub record Pack {
    opts: Array<Option<int>>,
    flat_map: Map<string, Option<int>>,
    comp_map: Map<Coord, Option<int>>,
    pos: Vector3,
    frame: CFrame,
}

pub fn make_pack(n: int) -> Pack {
    var fm: Map<string, Option<int>> = Map.new()
    fm.set("some", Some(n))
    fm.set("none", None)
    var cm: Map<Coord, Option<int>> = Map.new()
    cm.set(Coord { x: 1, y: 2 }, Some(n * 10))
    cm.set(Coord { x: 3, y: 4 }, None)
    Pack {
        opts: [Some(n), None, Some(n + 1)],
        flat_map: fm,
        comp_map: cm,
        pos: Engine.vector(to_number(n), 2.0, 3.0),
        frame: Engine.pose(Engine.vector(1.0, 0.0, 0.0), 0.0, 0.0, 0.0),
    }
}

pub fn roundtrip_parallel(items: Array<Pack>, shared: Pack) -> Array<Pack> uses yields in serial {
    Parallel.map_with(items, shared, |it, sh| {
        assert it.opts.len() == 3
        assert (it.opts[1] ?? Some(99)) == None
        assert it.flat_map.len() == 2
        assert (it.flat_map["none"] ?? Some(99)) == None
        assert it.comp_map.len() == 2
        assert (it.comp_map[Coord { x: 3, y: 4 }] ?? Some(99)) == None
        assert sh.comp_map.len() == 2
        assert sh == sh
        let shifted = Engine.pointToWorld(it.frame, Engine.add(it.pos, sh.pos))
        let v = match it.opts[0] ?? None { Some(n) => n, None => 0 }
        let sv = match sh.flat_map["some"] ?? None { Some(n) => n, None => 0 }
        var out_cm = it.comp_map
        out_cm.set(Coord { x: 5, y: 6 }, Some(v + sv))
        Pack {
            opts: [Some(v + sv), None],
            flat_map: it.flat_map,
            comp_map: out_cm,
            pos: shifted,
            frame: it.frame,
        }
    })
}

pub fn fail_worker(xs: Array<int>, shared: Array<Option<int>>) -> Array<int> uses yields in serial {
    Parallel.map_with(xs, shared, |x, s| {
        assert x != 3
        x + s.len()
    })
}
"#;
    let par_mod = compile(par_src).unwrap();
    let par_luau = par_mod
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .unwrap();
    luau_analyze::check("b4_1_parallel_multi_vm", &par_luau);
    let actor_luau = pristine::parallel::ACTOR_WORKER_LUAU;
    let luau_escaped = serde_json::to_string(&par_luau).unwrap();
    let actor_escaped = serde_json::to_string(actor_luau).unwrap();
    let multi_vm_harness = format!(
        r##"
local luau = require("@lune/luau")
local task = require("@lune/task")

local MOD_SRC = {luau_escaped}
local ACTOR_SRC = {actor_escaped}

-- Strict Roblox-faithful cross-Actor clone: strips ALL metatables, rejects ANY function!
local function strictCrossVmClone(v, path)
    local t = type(v)
    if t == "function" then
        error("CROSS-VM FUNCTION LEAK at " .. (path or "root"))
    elseif t ~= "table" then
        return v
    end
    local out = {{}}
    for k, val in v do
        out[strictCrossVmClone(k, (path or "root") .. ".<key>")] = strictCrossVmClone(val, (path or "root") .. "." .. tostring(k))
    end
    return out
end

local function loadModuleVm()
    local fn = luau.load(MOD_SRC, {{ debugName = "vm_mod" }})
    return fn()
end

-- Spawn 4 isolated Actor VMs, each running ACTOR_SRC with its own require() returning a distinct module VM!
local releaseCount = 0
local forceRequireError = false
local forceSendErrorIdx = nil
local function makeActor(idx)
    local handlers = {{}}
    local actorObj = {{}}
    function actorObj:BindToMessage(topic, fn)
        handlers[topic] = fn
    end
    function actorObj:BindToMessageParallel(topic, fn)
        handlers[topic] = fn
    end
    function actorObj:SendMessage(topic, ...)
        if forceSendErrorIdx == idx and topic == "pristine_parallel_chunk" then
            error("injected SendMessage failure")
        end
        if topic == "pristine_parallel_release" then
            releaseCount += 1
        end
        local args = {{...}}
        local nArgs = select("#", ...)
        -- Clone all payload arguments EXCEPT Instance/BindableEvent refs (args[1]=moduleScript, args[10]=reply)
        local cloned = {{}}
        for i = 1, nArgs do
            if topic == "pristine_parallel_chunk" and (i == 1 or i == 10) then
                cloned[i] = args[i]
            elseif topic == "pristine_parallel_release" and i == 1 then
                cloned[i] = args[i]
            else
                cloned[i] = strictCrossVmClone(args[i], topic .. "[" .. i .. "]")
            end
        end
        local fn = handlers[topic]
        task.defer(function()
            fn(table.unpack(cloned, 1, nArgs))
        end)
    end
    local env = setmetatable({{
        script = {{ GetActor = function() return actorObj end }},
        task = {{
            synchronize = function() end,
            desynchronize = function() end,
        }},
        require = function(ms)
            if forceRequireError then error("injected require failure") end
            return loadModuleVm()
        end,
        _G = {{}},
    }}, {{ __index = _G }})
    local actorChunk = luau.load(ACTOR_SRC, {{ debugName = "actor_" .. idx, environment = env }})
    actorChunk()
    return actorObj
end

local function makeBindable()
    local cb = nil
    local destroyed = false
    return {{
        Event = {{
            Connect = function(_, f)
                cb = f
                return {{ Disconnect = function() cb = nil end }}
            end
        }},
        Fire = function(_, ...)
            if cb == nil then return end
            -- Strict cross-VM clone on reply payload too!
            local args = {{...}}
            local cloned = {{}}
            for i = 1, select("#", ...) do
                cloned[i] = strictCrossVmClone(args[i], "reply[" .. i .. "]")
            end
            cb(table.unpack(cloned, 1, select("#", ...)))
        end,
        Destroy = function() destroyed = true end,
    }}
end

local coord = loadModuleVm()
local fakeModuleScript = {{ Name = "ParMod" }}
local actors = {{ makeActor(1), makeActor(2), makeActor(3), makeActor(4) }}
coord["$parallel"].configure({{
    actors = actors,
    moduleScript = fakeModuleScript,
    makeBindable = makeBindable,
    resume = function(co) coroutine.resume(co) end,
    minItems = 2,
}})

-- 1. Full cross-VM roundtrip of nested Option arrays, flat Map<Option>, composite Map<Option>, Record ==, Vector3 & CFrame!
local items = {{}}
for i = 1, 8 do
    items[i] = coord.make_pack(i)
end
local shared = coord.make_pack(100)
local out = coord.roundtrip_parallel(items, shared)
assert(#out == 8, "wrong out len")
for i = 1, 8 do
    local p = out[i]
    assert(#p.f_opts == 2, "nested opts len")
    assert(p.f_opts[1] == i + 100, "opts[1] mismatch")
    assert(p.f_pos[1] == i + 101 and p.f_pos[2] == 4 and p.f_pos[3] == 6, "Vector3 math/restamp failed")
    -- Verify coordinator-side equality and spatial export work on restamped values!
    assert(coord["$toVector3"] ~= nil)
end
assert(releaseCount > 0, "pristine_parallel_release was never sent")

-- 2. Worker error releases jobShared cleanly and propagates error
local beforeRel = releaseCount
local okFail, errFail = pcall(function()
    coord.fail_worker({{1, 2, 3, 4, 5, 6}}, {{10}})
end)
assert(not okFail, "expected worker error")
task.wait(0.05)
assert(releaseCount > beforeRel, "jobShared leaked on worker error")

-- 3. SendMessage failure on actor 2 does NOT deadlock and still releases actor 1's shared state
local beforeSendRel = releaseCount
forceSendErrorIdx = 2
local okSend, errSend = pcall(function()
    coord.roundtrip_parallel(items, shared)
end)
forceSendErrorIdx = nil
assert(not okSend and string.find(tostring(errSend), "injected SendMessage") ~= nil, "wrong send err: " .. tostring(errSend))
task.wait(0.05)
assert(releaseCount > beforeSendRel, "jobShared leaked on SendMessage error")

-- 4. Require failure on fresh Actor VM does NOT deadlock!
local badActors = {{ makeActor(11), makeActor(12) }}
coord["$parallel"].configure({{
    actors = badActors,
    moduleScript = {{ Name = "FreshMod" }},
    makeBindable = makeBindable,
    resume = function(co) coroutine.resume(co) end,
    minItems = 2,
}})
forceRequireError = true
local okReq, errReq = pcall(function()
    coord.roundtrip_parallel(items, shared)
end)
forceRequireError = false
assert(not okReq and string.find(tostring(errReq), "injected require") ~= nil, "wrong require err: " .. tostring(errReq))

print("MULTI_VM_OK")
"##
    );
    assert_eq!(run_lune(&multi_vm_harness).trim(), "MULTI_VM_OK");

    // B4.1 linked-module Actor VM boot guard: Actor require() must NOT re-run init/start/BindToClose!
    let boot_dir = tempfile::tempdir().unwrap();
    let pkg = boot_dir.path().join("srv");
    fs::create_dir_all(pkg.join("src")).unwrap();
    fs::write(
        pkg.join("pristine.toml"),
        "[crate]\nname = \"srv\"\nversion = \"0.1.0\"\nrealm = \"server\"\ncapabilities = [\"reads\", \"writes\", \"yields\"]\n",
    )
    .unwrap();
    fs::write(
        pkg.join("src/lib.pr"),
        r#"
pub fn start() -> () uses reads, writes {
    let _ = Engine.create("Folder", Engine.workspace())
    ()
}
pub fn work(xs: Array<int>) -> Array<int> uses yields in serial {
    Parallel.map(xs, |x| x * 3)
}
"#,
    )
    .unwrap();
    let place = boot_dir.path().join("place");
    fs::create_dir_all(place.join("src")).unwrap();
    fs::write(place.join("src/boot.server.luau"), "-- pristine:bootstrap\n").unwrap();
    fs::write(place.join("src/srv.luau"), "-- pristine:module srv\n").unwrap();
    fs::write(
        place.join("default.project.json"),
        r#"{
  "name": "actor_boot_guard",
  "tree": {
    "$className": "DataModel",
    "ServerScriptService": {
      "$className": "ServerScriptService",
      "Boot": { "$path": "src/boot.server.luau" },
      "Srv": { "$path": "src/srv.luau" }
    }
  }
}"#,
    )
    .unwrap();
    let emit_boot = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "emit-tree",
            pkg.to_str().unwrap(),
            "--rojo",
            place.join("default.project.json").to_str().unwrap(),
            "--release",
        ])
        .output()
        .unwrap();
    assert!(
        emit_boot.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_boot.stderr)
    );
    let srv_luau = fs::read_to_string(place.join("src/srv.luau")).unwrap();
    let srv_esc = serde_json::to_string(&srv_luau).unwrap();
    let boot_guard_harness = format!(
        r##"
local luau = require("@lune/luau")
local task = require("@lune/task")
local bindCalls = 0
local createCalls = 0
local fakeWs = {{}}
local fakeGame = {{
    BindToClose = function() bindCalls += 1 end,
    GetService = function(_, name)
        if name == "Workspace" then return fakeWs end
        return {{}}
    end,
}}
local fakeInst = {{
    new = function()
        createCalls += 1
        return {{ Parent = nil }}
    end,
}}
local actorEnv = setmetatable({{
    game = fakeGame,
    Instance = fakeInst,
    task = task,
    warn = function() end,
    _G = {{ __pristine_actor_vm = true }},
}}, {{ __index = _G }})
local mod = luau.load({srv_esc}, {{ debugName = "srv_actor", environment = actorEnv }})()
assert(bindCalls == 0, "Actor VM registered BindToClose: " .. tostring(bindCalls))
assert(createCalls == 0, "Actor VM ran start(): " .. tostring(createCalls))
assert(mod["$parallel"] ~= nil, "Actor VM missing $parallel")
print("BOOT_GUARD_OK")
"##
    );
    assert_eq!(run_lune(&boot_guard_harness).trim(), "BOOT_GUARD_OK");

    // B4.2: spatial.luau lerpPose NaN, exportNative NaN, freezeDeep DAG blowup, pub fn freezes (fails/generic/inout/callable)
    let sp_src = r#"
pub record Holder { v: Vector3, a: Option<HolderBox>, b: Option<HolderBox> }
pub record HolderBox { v: Vector3 }

pub fn b4_2_lerp_huge(t: number) -> CFrame {
    let a = Engine.pose(Engine.vector(0.0, 0.0, 0.0), 0.0, 0.0, 0.0)
    let b = Engine.pose(Engine.vector(0.0, 0.0, 0.0), 0.0, 3.0, 0.0)
    Engine.lerpPose(a, b, t)
}

pub fn b4_2_fails_vec(ok: bool) -> Vector3 uses fails {
    assert ok
    Engine.vector(1.0, 2.0, 3.0)
}

pub fn b4_2_generic_id<T>(x: T) -> T {
    x
}

pub fn b4_2_inout_vec(v: inout Vector3) {
    v = Engine.add(v, Engine.vector(1.0, 0.0, 0.0))
}

fn mk_v() -> Vector3 { Engine.vector(4.0, 5.0, 6.0) }

pub fn b4_2_callable_vec() -> fn() -> Vector3 {
    mk_v
}

pub fn b4_2_shared_dag() -> Array<Array<Vector3>> {
    let leaf = Engine.vector(1.0, 2.0, 3.0)
    var cur = [leaf, leaf]
    var layers: Array<Array<Vector3>> = [cur]
    for _ in range(0, 20) {
        layers = layers.push(cur)
    }
    layers
}
"#;
    let sp_mod = compile(sp_src).unwrap();
    // Reference interpreter traps R0001 on lerpPose(1e308)
    let sp_ref_err = sp_mod
        .run("b4_2_lerp_huge", &[Value::Number(1.5e308)])
        .unwrap_err();
    assert_eq!(sp_ref_err.code, "R0001");

    let sp_luau = sp_mod
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .unwrap();
    luau_analyze::check("b4_2_spatial", &sp_luau);
    let sp_harness = format!(
        r#"
local mod = (function()
{sp_luau}
end)()
-- lerpPose(1e308) must trap R0001 instead of producing NaN CFrame
local okLerp, errLerp = pcall(function() mod.b4_2_lerp_huge(1.5e308) end)
assert(not okLerp and string.find(tostring(errLerp), "R0001") ~= nil, "lerpPose NaN not caught: " .. tostring(errLerp))

-- pub fn uses fails freezes Vector3
local okF, vF = mod.b4_2_fails_vec(true)
assert(okF and table.isfrozen(vF), "fails pub fn did not freeze Vector3")

-- generic pub fn freezes Vector3
local vG = mod.b4_2_generic_id(vF)
assert(table.isfrozen(vG), "generic pub fn did not freeze Vector3")

-- pub fn inout writeback freezes Vector3
local stored = vF
mod.b4_2_inout_vec({{ get = function() return stored end, set = function(nv) stored = nv end }})
assert(table.isfrozen(stored) and stored[1] == 2, "inout writeback did not freeze Vector3")

-- pub fn returning Callable freezes Vector3 returned by .invoke()
local cb = mod.b4_2_callable_vec()
local vC = cb.invoke()
assert(table.isfrozen(vC) and vC[1] == 4, "returned Callable did not freeze Vector3")

-- exportNative rejects NaN component (returns nil)
local badVec = setmetatable({{0/0, 0, 0}}, getmetatable(vF))
assert(mod["$toVector3"](badVec) == nil, "exportNative accepted NaN")

-- freezeDeep on shared DAG completes fast and freezes leaf
local dag = mod.b4_2_shared_dag()
assert(table.isfrozen(dag[1][1]), "DAG leaf not frozen")
print("SPATIAL_OK")
"#
    );
    assert_eq!(run_lune(&sp_harness).trim(), "SPATIAL_OK");

    // B4.3: json_codec duplicate-key parity & depth-65 null check
    let json_src = r#"
record Item { x: int, note: Option<string> }

pub fn dec_item(s: string) -> Result<Item, string> {
    json_decode<Item>(s)
}

pub fn dec_map(s: string) -> Result<Map<string, int>, string> {
    json_decode<Map<string, int>>(s)
}

test "b4_3 json duplicate keys match serde_json" {
    assert dec_item("{\"x\": \"bad\", \"x\": 42}") == Ok(Item { x: 42, note: None })
    assert dec_item("{\"x\": 1, \"x\": null}") == Err("missing required field 'x'") || match dec_item("{\"x\": 1, \"x\": null}") { Err(_) => true, Ok(_) => false }
    let m = dec_map("{\"a\": \"bad\", \"a\": 7}")
    match m {
        Ok(mp) => { assert (mp["a"] ?? -1) == 7 && mp.len() == 1 },
        Err(_) => { assert false },
    }
}
"#;
    check_both_backends("b4_3_json_dups", json_src);

    // Depth-65 null check inside nested records
    let mut deep_src = String::new();
    for i in 0..=64 {
        if i == 64 {
            deep_src.push_str("record N64 { leaf: Option<int> }\n");
        } else {
            deep_src.push_str(&format!("record N{i} {{ next: N{} }}\n", i + 1));
        }
    }
    deep_src.push_str("pub fn dec_deep(s: string) -> Result<N0, string> { json_decode<N0>(s) }\n");
    let mut deep_json = String::new();
    for _ in 0..64 {
        deep_json.push_str("{\"next\":");
    }
    deep_json.push_str("{\"leaf\":null}");
    for _ in 0..64 {
        deep_json.push('}');
    }
    let deep_mod = compile(&deep_src).unwrap();
    let deep_luau = deep_mod
        .emit_with_options(EmitTarget::Module, EmitOptions::release())
        .unwrap();
    let deep_json_esc = serde_json::to_string(&deep_json).unwrap();
    let deep_harness = format!(
        r#"
local mod = (function()
{deep_luau}
end)()
local res = mod.dec_deep({deep_json_esc})
assert(res.tag == "Err", "expected depth-65 null to be rejected, got Ok")
print("DEPTH_OK")
"#
    );
    assert_eq!(run_lune(&deep_harness).trim(), "DEPTH_OK");
}
