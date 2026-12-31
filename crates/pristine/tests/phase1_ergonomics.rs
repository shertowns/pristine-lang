mod support;

use pristine::{compile, EmitTarget};
use support::run_both_backends;

#[test]
fn early_return_direct_and_cleanup_paths_work_across_backends() {
    let source = r#"
enum Mode { Fast, Slow(n: int), Off }

pub fn guard_divide(a: number, d: number) -> number {
    if d == 0.0 {
        return 0.0
    }
    a / d
}

pub fn find_first_gt(xs: Array<int>, target: int) -> int {
    for i in range(0, xs.len()) {
        if (xs[i] ?? 0) > target {
            return i
        }
    }
    -1
}

pub fn early_unit(log: atom<Array<int>>, x: int) uses writes {
    if x < 0 {
        return
    }
    log.update(|xs| xs.push(x))
}

pub fn early_with_defer(log: atom<Array<int>>, stop: bool) -> int uses writes {
    defer { log.update(|xs| xs.push(1)) }
    defer { log.update(|xs| xs.push(2)) }
    if stop {
        return 7
    }
    log.update(|xs| xs.push(3))
    99
}

pub fn early_inout_direct(acc: inout int, limit: int) -> bool {
    acc = acc + 10
    if acc >= limit {
        return true
    }
    acc = acc + 5
    false
}

pub fn early_match_return(m: Mode) -> int {
    match m {
        Mode.Fast => { return 100 }
        Mode.Slow(n) => {
            if n < 0 { return -1 }
            n * 2
        }
        _ => 0
    }
}

test "early return covers guards, loops, unit, defer, inout, and match" {
    assert guard_divide(10.0, 0.0) == 0.0
    assert guard_divide(10.0, 2.0) == 5.0
    assert find_first_gt([1, 4, 9, 2], 5) == 2
    assert find_first_gt([1, 2, 3], 10) == -1

    let log = atom<Array<int>>([])
    early_unit(log, -5)
    early_unit(log, 42)
    assert log.get() == [42]

    let dlog = atom<Array<int>>([])
    assert early_with_defer(dlog, true) == 7
    assert dlog.get() == [2, 1]

    let dlog2 = atom<Array<int>>([])
    assert early_with_defer(dlog2, false) == 99
    assert dlog2.get() == [3, 2, 1]

    var total = 20
    assert early_inout_direct(inout total, 25)
    assert total == 30
    var total2 = 5
    assert !early_inout_direct(inout total2, 25)
    assert total2 == 20

    assert early_match_return(Mode.Fast) == 100
    assert early_match_return(Mode.Slow(-3)) == -1
    assert early_match_return(Mode.Slow(6)) == 12
    assert early_match_return(Mode.Off) == 0
}
"#;
    run_both_backends("early_return", source);

    // Verify zero-pcall direct-return fast path on guard_divide and find_first_gt.
    let m = compile(
        "pub fn guard_div(a: number, d: number) -> number { if d == 0.0 { return 0.0 } a / d }",
    )
    .unwrap();
    let luau = m.emit(EmitTarget::Module, Some(2)).unwrap();
    assert!(
        !luau.contains("catch_return"),
        "expected direct return fast path without catch_return:\n{luau}"
    );

    // Rejections: speculative block, open TaskScope, affine return type, type mismatch.
    for (bad, code) in [
        ("fn f() -> Option<int> { option { return None } }", "E0210"),
        (
            "fn f() -> int uses yields { let ts = TaskScope.new(); return 1 }",
            "E0230",
        ),
        (
            "resource Lease { deinit {} }\nfn f(c: bool) -> Lease { if c { return Lease.new() } Lease.new() }",
            "E0232",
        ),
        ("fn f() -> int { return true }", "E0201"),
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, code, "{bad}: {}", err.message);
    }
}

#[test]
fn match_wildcard_works_and_protects_affine_payloads() {
    let source = r#"
enum Event { Ping, Score(n: int), Chat(msg: string, bonus: int), Quit }

pub fn score_of(ev: Event) -> int {
    match ev {
        Event.Score(n) => n,
        Event.Chat(_, bonus) => bonus,
        _ => -1,
    }
}

pub fn unwrap_or_zero(x: Option<int>) -> int {
    match x {
        Some(v) => v,
        _ => 0,
    }
}

pub fn is_ok_res(r: Result<int, string>) -> bool {
    match r {
        Ok(_) => true,
        _ => false,
    }
}

test "match wildcard handles enums, options, and results" {
    assert score_of(Event.Score(42)) == 42
    assert score_of(Event.Chat("hi", 7)) == 7
    assert score_of(Event.Ping) == -1
    assert score_of(Event.Quit) == -1
    assert unwrap_or_zero(Some(9)) == 9
    assert unwrap_or_zero(None) == 0
    assert is_ok_res(Ok(1))
    assert !is_ok_res(Err("nope"))
}
"#;
    run_both_backends("match_wildcard", source);

    // Rejections: wildcard not last, wildcard with bindings, wildcard discarding affine payload.
    for (bad, code) in [
        (
            "enum E { A, B } fn f(e: E) -> int { match e { _ => 0, E.A => 1 } }",
            "E0204",
        ),
        (
            "enum E { A(x: int), B } fn f(e: E) -> int { match e { _(x) => x } }",
            "E0101",
        ),
        (
            "fn f(folder: Folder) -> int uses reads, writes { match Engine.clone(folder) { None => 0, _ => 1 } }",
            "E0230",
        ),
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, code, "{bad}: {}", err.message);
    }
}

#[test]
fn bounded_while_loops_terminate_and_support_control_flow() {
    let source = r#"
pub fn collatz_steps(start: int, cap: int) -> int {
    var n = start
    var steps = 0
    while n > 1 max(cap) {
        if (mod[n, 2] ?? 0) == 0 {
            n = div_floor[n, 2] ?? 1
        } else {
            n = n * 3 + 1
        }
        steps = steps + 1
    }
    steps
}

pub fn sum_while_in_bounds(xs: Array<int>) -> int {
    var i = 0
    var sum = 0
    while i < xs.len() max(xs.len()) {
        sum = sum + (xs[i] ?? 0)
        i = i + 1
    }
    sum
}

pub fn while_break_continue_return(xs: Array<int>, stop_val: int) -> int {
    var i = 0
    var acc = 0
    while i < xs.len() max(xs.len() + 1) {
        let v = xs[i] ?? 0
        i = i + 1
        if v < 0 {
            continue
        }
        if v == stop_val {
            return acc
        }
        if v == 999 {
            break
        }
        acc = acc + v
    }
    acc
}

test "bounded while handles normal stop, cap stop, zero bound, and exits" {
    assert collatz_steps(6, 100) == 8
    assert collatz_steps(6, 3) == 3
    assert collatz_steps(6, 0) == 0
    assert collatz_steps(6, -5) == 0
    assert sum_while_in_bounds([10, 20, 30, 40]) == 100
    assert while_break_continue_return([-1, 5, -2, 10, 999, 50], 100) == 15
    assert while_break_continue_return([3, 4, 7, 100], 7) == 7
}
"#;
    run_both_backends("bounded_while", source);

    for (bad, code) in [
        ("fn f() { while true { } }", "E0002"),
        ("fn f() { while 1 max(5) { } }", "E0201"),
        ("fn f() { while true max(true) { } }", "E0201"),
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, code, "{bad}: {}", err.message);
    }
}

#[test]
fn smarter_e0207_divisor_check_accepts_dominating_proofs_and_rejects_zeros() {
    let source = r#"
pub fn div_eps(a: number, x: number) -> number {
    if x > 1e-6 { a / x } else { 0.0 }
}

pub fn div_ge_one(a: number, x: number) -> number {
    if x >= 1.0 { a / x } else { 0.0 }
}

pub fn div_neg_lt(a: number, x: number) -> number {
    if x < -0.5 { a / x } else { 0.0 }
}

pub fn div_reversed(a: number, x: number) -> number {
    if 1e-6 < x { a / x } else { 0.0 }
}

pub fn div_abs_guard(a: number, x: number) -> number {
    if abs(x) >= 1e-8 { a / x } else { 0.0 }
}

pub fn div_else_branch(a: number, x: number) -> number {
    if x <= 0.0 { 0.0 } else { a / x }
}

pub fn div_early_return_guard(a: number, x: number) -> number {
    if abs(x) < 1e-6 { return 0.0 }
    a / x
}

pub fn div_clamped_and_max(a: number, x: number, n: int) -> number {
    let d1 = max(1e-6, x)
    let d2 = clamp(x, 1.0, 10.0)
    let d3 = min(-1.0, x)
    let r = a / d1 + a / d2 + a / d3
    if n > 0 { r + a / to_number(n) } else { r }
}

test "smarter E0207 nonzero divisor proofs" {
    assert div_eps(6.0, 2.0) == 3.0
    assert div_eps(6.0, 0.0) == 0.0
    assert div_ge_one(8.0, 4.0) == 2.0
    assert div_neg_lt(6.0, -2.0) == -3.0
    assert div_reversed(9.0, 3.0) == 3.0
    assert div_abs_guard(10.0, -2.0) == -5.0
    assert div_else_branch(12.0, 3.0) == 4.0
    assert div_early_return_guard(10.0, -5.0) == -2.0
    assert div_early_return_guard(10.0, 0.0) == 0.0
    let v = div_clamped_and_max(4.0, 2.0, 2)
    assert v == 2.0 + 2.0 - 4.0 + 2.0
}
"#;
    run_both_backends("smarter_e0207", source);

    for bad in [
        "fn f(a: number, x: number) -> number { a / x }",
        "fn f(a: number, x: number) -> number { if x >= 0.0 { a / x } else { 0.0 } }",
        "fn f(a: number, x: number) -> number { if abs(x) >= 0.0 { a / x } else { 0.0 } }",
        "fn f(a: number, x: number) -> number { let d = clamp(x, -1.0, 1.0); a / d }",
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, "E0207", "{bad}: {}", err.message);
    }
}

#[test]
fn divisor_proofs_keep_immutable_local_values() {
    run_both_backends(
        "local_divisors",
        r#"
const END: number = 0.94
pub fn fraction(t: number) -> number {
    let start = 0.7
    let span = END - start
    (t - start) / span
}

pub fn bounded(x: number) -> number {
    let zero = -0.0
    let floor = zero + 0.5
    if x > zero { return 1.0 / x }
    let d = max(floor, x)
    1.0 / d + 1.0 / min(x, -floor) + 1.0 / clamp(x, floor, END)
}

test "local constants compose without replacing runtime values" {
    assert fraction(END) == 1.0
    assert bounded(0.0) == 2.0
    let count = 2
    let twice = count + count
    let alias = twice
    assert 8 / (alias - count) == 4.0
    let divide: fn(number) -> number = |x| x / (to_number(alias) * -0.5)
    assert divide(6.0) == -3.0
}
"#,
    );

    for bad in [
        "fn f() -> number { let x = 0.7; 1.0 / (0.7 - x) }",
        "fn f() -> number { let x = -0.0; 1.0 / (x + x) }",
        "fn f() -> number { let x = 1e-200; 1.0 / (x * x) }",
        "fn f() -> number { let x = 1e20; let y = x + 1.0; 1.0 / (y - x) }",
        "fn f() -> number { let x = 1e308; 1.0 / (x * 2.0) }",
        "fn f() -> number { let x = 9007199254740991; 1 / ((x + 1) - 1) }",
        "fn f() -> number { var x = 2; let y = x; 1 / (y - 1) }",
        "fn f(x: int) -> number { if x != 0 { let y = x; 1 / (y - 1) } else { 0.0 } }",
        "fn f(x: number) -> number { let lo = 1.0; let hi = 0.0; 1.0 / clamp(x, lo, hi) }",
        "fn f(b: bool) -> number { if b { let x = 2; 1 / (x - 1) } else { let x = 1; 1 / (x - 1) } }",
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, "E0207", "{bad}: {}", err.message);
    }
}

#[test]
fn constant_divisors_use_checked_arithmetic() {
    run_both_backends(
        "constant_divisors",
        r#"
const WALK: number = 6.4
pub fn stride(x: number) -> number { x / (9.5 - WALK) }

test "nonzero constant trees and immutable aliases" {
    assert stride(9.5 - WALK) == 1.0
    let d = -(2 * (3 + 1))
    assert 12 / d == -1.5
    assert 1.5 / (3 / (2 + 2)) == 2.0
}
"#,
    );

    for bad in [
        "fn f() -> number { 1 / (3 - 3) }",
        "fn f() -> number { let d = 1e-200 * 1e-200; 1.0 / d }",
        "fn f() -> number { 1.0 / ((1e20 + 1.0) - 1e20) }",
        "fn f() -> number { 1 / ((9007199254740991 + 1) - 1) }",
        "fn f() -> number { 1.0 / (1e308 * 2.0) }",
        "fn f(x: number) -> number { 1.0 / (x + 1.0) }",
        "fn f() -> number { var d = 3 + 1; 1 / d }",
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, "E0207", "{bad}: {}", err.message);
    }
}

#[test]
fn uniform_inline_closures_work_in_sort_by_generics_and_bindings() {
    let source = r#"
record Item { key: int, weight: int }

fn map_arr<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    var out: Array<B> = []
    for x in xs {
        out = out.push(f(x))
    }
    out
}

fn fold_arr<A, B>(xs: Array<A>, init: B, f: fn(B, A) -> B) -> B {
    var acc = init
    for x in xs {
        acc = f(acc, x)
    }
    acc
}

fn call_thunk<T, F: fn() -> T>(f: F) -> T {
    f()
}

pub fn demo(scale: int) -> int {
    let items = [
        Item { key: 3, weight: 10 },
        Item { key: 1, weight: 30 },
        Item { key: 2, weight: 20 },
    ]
    let sorted = items.sort_by(|a, b| {
        if a.key < b.key { return -1 }
        if a.key > b.key { return 1 }
        0
    })
    let weights = map_arr(sorted, |it| it.weight * scale)
    let sum = fold_arr(weights, 0, |acc, w| acc + w)
    let bonus = call_thunk(|| 7)
    let pick_second: fn(int, int) -> int = |_, b| b
    sum + bonus + pick_second(99, 3)
}

test "inline closures work everywhere fn(...) is expected" {
    assert demo(2) == (30 + 20 + 10) * 2 + 7 + 3
}
"#;
    run_both_backends("inline_closures", source);

    // Rejections: untyped closure, wrong arity, capturing mutable var, exceeding effects.
    for (bad, code) in [
        ("fn f() { let g = |x| x + 1 }", "E0224"),
        ("fn apply(x: int, f: fn(int) -> int) -> int { f(x) } fn g() -> int { apply(1, |a, b| a + b) }", "E0224"),
        ("fn apply(x: int, f: fn(int) -> int) -> int { f(x) } fn g() -> int { var k = 1; apply(2, |x| x + k) }", "E0230"),
        ("fn apply(x: int, f: fn(int) -> int) -> int { f(x) } fn g(a: atom<int>) -> int uses reads { apply(2, |x| x + a.get()) }", "E0222"),
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, code, "{bad}: {}", err.message);
    }
}

#[test]
fn dense_optional_arrays_preserve_length_and_roundtrip_json() {
    let source = r#"
fn map_arr<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    var out: Array<B> = []
    for x in xs {
        out = out.push(f(x))
    }
    out
}

fn id_arr<T>(xs: Array<T>, fallback: T) -> Array<T> {
    var out = xs
    if out.len() > 0 {
        let first = out[0] ?? fallback
        out[0] = first
    }
    out
}

pub fn make_sparse_like() -> Array<Option<int>> {
    var xs: Array<Option<int>> = [None, Some(10), None, Some(20)]
    xs = xs.push(None)
    xs[2] = Some(15)
    xs[1] = None
    xs
}

pub fn repeat_nones(n: int) -> Array<Option<int>> {
    Array.repeat(None, n)
}

pub fn sum_present(xs: Array<Option<int>>) -> int {
    var total = 0
    for item in xs {
        match item {
            Some(v) => { total = total + v }
            None => {}
        }
    }
    total
}

pub fn sort_options(xs: Array<Option<int>>) -> Array<Option<int>> {
    xs.sort_by(|a, b| {
        let av = match a { Some(v) => v, None => -1000 }
        let bv = match b { Some(v) => v, None => -1000 }
        av - bv
    })
}

test "dense Array<Option<T>> operations, generics, equality, and JSON" {
    let xs = make_sparse_like()
    assert xs.len() == 5
    assert xs == [None, None, Some(15), Some(20), None]
    assert sum_present(xs) == 35

    // Indexing distinguishes in-bounds None from out-of-bounds fallback.
    let in_bounds_none = xs[0] ?? Some(-1)
    assert match in_bounds_none { None => true, Some(_) => false }
    let oob_fallback = xs[99] ?? Some(-1)
    assert match oob_fallback { Some(v) => v == -1, None => false }

    // get() returns Option<Option<int>>: None (OOB), Some(None), Some(Some(v)).
    assert match xs.get(99) { None => true, Some(_) => false }
    assert match xs.get(0) { Some(inner) => match inner { None => true, Some(_) => false }, None => false }
    assert match xs.get(2) { Some(inner) => match inner { Some(v) => v == 15, None => false }, None => false }

    // Array.repeat(None, 4) creates a dense 4-element array.
    let n4 = repeat_nones(4)
    assert n4.len() == 4
    assert n4 == [None, None, None, None]

    // set() and sort_by() preserve None slots densely.
    let updated = match n4.set(2, Some(7)) { Some(a) => a, None => [] }
    assert updated == [None, None, Some(7), None]
    let sorted = sort_options([Some(5), None, Some(1), None, Some(3)])
    assert sorted == [None, None, Some(1), Some(3), Some(5)]

    // Nested Option<Option<int>> inside Array.
    let nested: Array<Option<Option<int>>> = [None, Some(None), Some(Some(9))]
    assert nested.len() == 3
    assert match nested[0] ?? Some(Some(0)) { None => true, _ => false }
    assert match nested[1] ?? None { Some(inner) => match inner { None => true, Some(_) => false }, None => false }
    assert match nested[2] ?? None { Some(inner) => match inner { Some(v) => v == 9, None => false }, None => false }

    // Generics preserve None sentinels.
    let mapped = map_arr([1, 0, 2, 0], |x| if x > 0 { Some(x * 10) } else { None })
    assert mapped == [Some(10), None, Some(20), None]
    let echoed = id_arr(mapped, None)
    assert echoed == mapped

    // JSON encode/decode round-trip.
    let enc = json_encode(mapped)
    assert enc == "[10,null,20,null]"
    let dec = json_decode<Array<Option<int>>>(enc)
    assert match dec { Ok(arr) => arr == mapped && arr.len() == 4, Err(_) => false }
}
"#;
    run_both_backends("dense_optional_arrays", source);
}

#[test]
fn parallel_api_works_across_backends_and_mock_actor_pool() {
    let source = r#"
record Config { scale: int, bias: int }
record Sample { idx: int, value: int }

fn square(x: int) -> int { x * x }
fn affine_score(x: int, cfg: Config) -> int { x * cfg.scale + cfg.bias }

pub fn run_map(xs: Array<int>) -> Array<int> uses yields in serial {
    Parallel.map(xs, square)
}

pub fn run_map_closure(xs: Array<int>) -> Array<int> uses yields in serial {
    Parallel.map(xs, |x| {
        if x < 0 { return 0 }
        x * 3
    })
}

pub fn run_map_capturing(xs: Array<int>, factor: int) -> Array<int> uses yields in serial {
    Parallel.map(xs, |x| x * factor)
}

pub fn run_map_with(xs: Array<int>, cfg: Config) -> Array<int> uses yields in serial {
    Parallel.map_with(xs, cfg, affine_score)
}

pub fn run_range_samples(n: int, cfg: Config) -> Array<Sample> uses yields in serial {
    Parallel.range_with(n, cfg, |i, c| Sample { idx: i, value: i * c.scale + c.bias })
}

pub fn run_opt_parallel(xs: Array<Option<int>>) -> Array<Option<int>> uses yields in serial {
    Parallel.map(xs, |opt| match opt {
        Some(v) => if v > 0 { Some(v * 2) } else { None },
        None => None,
    })
}

pub fn opt_roundtrip(n: int) -> bool uses yields in serial {
    var xs: Array<Option<int>> = []
    var expected: Array<Option<int>> = []
    for i in range(0, n) {
        if (mod[i, 3] ?? 0) == 0 {
            xs = xs.push(None)
            expected = expected.push(None)
        } else if (mod[i, 3] ?? 0) == 1 {
            xs = xs.push(Some(-i))
            expected = expected.push(None)
        } else {
            xs = xs.push(Some(i))
            expected = expected.push(Some(i * 2))
        }
    }
    let got = run_opt_parallel(xs)
    got == expected && got.len() == n
}

pub fn samples_match(n: int) -> bool uses yields in serial {
    let cfg = Config { scale: 3, bias: 1 }
    let got = run_range_samples(n, cfg)
    var expected: Array<Sample> = []
    for i in range(0, n) {
        expected = expected.push(Sample { idx: i, value: i * 3 + 1 })
    }
    got == expected
}

test "Parallel map, map_with, range, range_with, and Option arrays" {
    assert run_map([1, 2, 3, 4]) == [1, 4, 9, 16]
    assert run_map_closure([-2, 0, 2, 5]) == [0, 0, 6, 15]
    assert run_map_capturing([2, 3, 4], 10) == [20, 30, 40]
    assert run_map_with([1, 2, 3], Config { scale: 5, bias: 2 }) == [7, 12, 17]
    assert Parallel.range(0, |i| i + 1) == []
    assert Parallel.range(-3, |i| i + 1) == []
    assert Parallel.range(4, |i| i * 2) == [0, 2, 4, 6]
    assert samples_match(24)
    assert run_opt_parallel([None, Some(3), Some(-1), Some(7), None]) == [None, Some(6), None, Some(14), None]
}
"#;
    run_both_backends("parallel_api", source);

    // Exercise the actual multi-Actor pull-queue pool path in Lune (4 mock actors completing out-of-order,
    // verifying work-stealing dispatch, Option sentinel masking, and Nominal record restamping).
    let module = compile(source).unwrap();
    let luau_mod = module.emit(EmitTarget::Module, Some(2)).unwrap();
    let driver = format!(
        r#"local luau = require('@lune/luau')
local task = require('@lune/task')
local api = luau.load(luau.compile([==[{luau_mod}]==], {{optimizationLevel=2}}))()
assert(type(api["$parallel"]) == "table", "expected $parallel runtime export")

-- Simulate 4 independent Roblox Actor VMs with cloned tables (no shared nominal_types table!).
local function deepClone(v)
    if type(v) ~= "table" then return v end
    local copy = {{}}
    for k, val in v do
        copy[k] = deepClone(val)
    end
    return copy
end

local function makeBindable()
    local listeners = {{}}
    return {{
        Event = {{
            Connect = function(_self, fn)
                local idx = #listeners + 1
                listeners[idx] = fn
                return {{
                    Disconnect = function()
                        listeners[idx] = nil
                    end,
                }}
            end,
        }},
        Fire = function(_self, ...)
            for _, fn in listeners do
                fn(...)
            end
        end,
        Destroy = function() end,
    }}
end

local dispatched = 0
local sharedTransfers = 0
local releases = 0
local usedActors = {{}}
local actorSharedCache = {{}}
local actors = {{}}
for w = 1, 4 do
    actorSharedCache[w] = {{}}
    actors[w] = {{
        SendMessage = function(_self, msg, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13)
            if msg == "pristine_parallel_release" then
                local jobId = a2
                releases += 1
                actorSharedCache[w][jobId] = nil
                return
            end
            assert(msg == "pristine_parallel_chunk", "unexpected actor message: " .. tostring(msg))
            local actorIdx, workerId, mode, items, inMask, shared, s, e, reply, jobId, hasOutSentinel, hasShared =
                a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13
            dispatched += 1
            usedActors[actorIdx] = true
            if hasShared then
                sharedTransfers += 1
                actorSharedCache[w][jobId] = deepClone(shared)
            end
            -- Complete asynchronously (staggered defer/wait to force out-of-order multi-actor execution).
            task.defer(function()
                if actorIdx % 2 == 1 then task.wait(0) end
                local effectiveShared = if hasShared then actorSharedCache[w][jobId] elseif shared == nil then actorSharedCache[w][jobId] else deepClone(shared)
                local ok, out, outMask = pcall(
                    api["$parallel"].runChunk,
                    workerId,
                    mode,
                    deepClone(items),
                    deepClone(inMask),
                    effectiveShared,
                    s,
                    e,
                    hasOutSentinel
                )
                -- Deep-clone output to simulate cross-Actor VM table transfer (drops nominal_types!).
                reply:Fire(jobId, actorIdx, s, e, ok, deepClone(out), deepClone(outMask))
            end)
        end,
    }}
end

api["$parallel"].configure({{
    actors = actors,
    moduleScript = "mock_module",
    makeBindable = makeBindable,
    resume = task.spawn,
    minItems = 4,
}})

local xs = {{}}
for i = 1, 32 do xs[i] = i end
local squares = api.run_map(xs)
assert(#squares == 32)
for i = 1, 32 do
    assert(squares[i] == i * i, "mismatch at " .. tostring(i))
end
assert(dispatched > 4, "expected pull-queue chunking (>4 chunks), got " .. tostring(dispatched))
local actorCount = 0
for _ in usedActors do actorCount += 1 end
assert(actorCount == 4, "expected all 4 actors used, got " .. tostring(actorCount))

-- Test per-job shared caching: across 64 items (~16 chunks on 4 actors), `shared` must be
-- transferred at most once per actor (<= 4 times) and released cleanly after job completion.
local prevDispatched = dispatched
sharedTransfers = 0
releases = 0
assert(api.samples_match(64), "expected restamped Sample records to match via same_value")
local sampleChunks = dispatched - prevDispatched
assert(sampleChunks > 8, "expected >8 chunks for 64 items, got " .. tostring(sampleChunks))
assert(sharedTransfers >= 1 and sharedTransfers <= 4, "expected shared transferred <= 4 times, got " .. tostring(sharedTransfers))
assert(releases == sharedTransfers, "expected release for every cached actor, got " .. tostring(releases) .. " vs " .. tostring(sharedTransfers))
for w = 1, 4 do
    assert(next(actorSharedCache[w]) == nil, "expected actor " .. tostring(w) .. " shared cache to be empty")
end

-- Test dense Option<int> sentinel masking (both inMask and outMask) across Actor boundaries.
assert(api.opt_roundtrip(20), "expected Option<int> parallel roundtrip across 4 actors")
local mapped = api.run_map_closure({{-3, -1, 0, 1, 2, 3, 4, 5}})
assert(#mapped == 8 and mapped[1] == 0 and mapped[2] == 0 and mapped[8] == 15)
"#
    );
    support::run_lune(&driver);

    // Rejections: non-yielding caller, impure worker, nested Parallel, non-snapshot inputs/outputs/captures.
    for (bad, code) in [
        ("fn f(xs: Array<int>) -> Array<int> in frame { Parallel.map(xs, |x| x + 1) }", "E0222"),
        ("fn f(xs: Array<int>, a: atom<int>) -> Array<int> uses reads, yields in serial { Parallel.map(xs, |x| x + a.get()) }", "E0222"),
        ("fn impure(x: int) -> int uses reads { x } fn f(xs: Array<int>) -> Array<int> uses reads, yields in serial { Parallel.map(xs, impure) }", "E0224"),
        ("fn f(xs: Array<int>) -> Array<Array<int>> uses yields in serial { Parallel.map(xs, |x| Parallel.range(x, |i| i)) }", "E0222"),
        ("fn f(ps: Array<Part>) -> Array<int> uses yields in serial { Parallel.map(ps, |_| 1) }", "E0224"),
        ("fn f(xs: Array<int>, a: atom<int>) -> Array<int> uses yields in serial { Parallel.map_with(xs, a, |x, _| x) }", "E0224"),
        ("fn f(xs: Array<int>, p: Part) -> Array<Part> uses yields in serial { Parallel.map(xs, |_| p) }", "E0224"),
        ("fn g(x: int) -> int { x } fn f(xs: Array<int>) -> Array<fn(int) -> int> uses yields in serial { Parallel.map(xs, |_| g) }", "E0224"),
        ("fn f(xs: Array<int>, s: Set<int>) -> Array<int> uses yields in serial { Parallel.map_with(xs, s, |x, _| x) }", "E0224"),
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, code, "{bad}: {}", err.message);
    }
}
