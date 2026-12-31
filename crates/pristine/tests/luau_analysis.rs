mod support;

use pristine::{compile, EmitTarget};
use support::luau_analyze;

#[test]
fn strict_luau_scalar_numeric_and_nominal() {
    for (name, source) in [
        ("maps", include_str!("fixtures/maps.pr")),
        ("strings", include_str!("fixtures/strings.pr")),
        ("options", include_str!("fixtures/options.pr")),
        ("debit", include_str!("fixtures/debit.pr")),
        ("numeric", include_str!("fixtures/numeric.pr")),
        ("fighter", include_str!("fixtures/fighter.pr")),
    ] {
        let module = compile(source).unwrap();
        luau_analyze::check(name, &module.emit(EmitTarget::Module, None).unwrap());
        luau_analyze::check(
            &format!("{name}-tests"),
            &module.emit(EmitTarget::Tests, None).unwrap(),
        );
    }
}

#[test]
fn parallel_actor_worker_is_strict_with_roblox_bindings() {
    let worker = pristine::parallel::ACTOR_WORKER_LUAU
        .strip_prefix("--!strict\n")
        .unwrap();
    let prelude = r#"--!strict
type ModuleScript = {read Name: string}
type BindableEvent = {read Fire: (BindableEvent, ...any) -> ()}
type Bind = (Actor, string, (...any) -> ()) -> ()
type Actor = {read BindToMessage: Bind, read BindToMessageParallel: Bind}
type Script = {read GetActor: (Script) -> Actor?}
return function(script: Script, task: {synchronize: () -> (), desynchronize: () -> ()}, require: (ModuleScript) -> any)
"#;
    luau_analyze::check_clean("actor_worker", &format!("{prelude}{worker}\nend\n"));
}

#[test]
fn strict_analyzer_uses_solver_v2() {
    // The pinned analyzer's default solver accepts this. V2 tracks the
    // possible nil returned by the first operand across both short circuits.
    let source = r#"--!strict
local function read(): any return false end
return function(n: number): boolean
    return read() and n > 0 and n < 10
end
"#;
    let (ok, diagnostics) = luau_analyze::analyze("solver_v2", source);
    assert!(
        !ok && diagnostics.contains("TypeError:") && diagnostics.contains("boolean?"),
        "expected Solver V2 to reject a nullable return, got {diagnostics:?}"
    );
}

#[test]
fn strict_luau_rejects_mistyped_return() {
    let module = compile("pub fn sample()->int { 42 }").unwrap();
    let emitted = module.emit(EmitTarget::Module, None).unwrap();
    let invalid = emitted.replace("return 42", "return false");
    assert_ne!(emitted, invalid);
    let (ok, diagnostics) = luau_analyze::analyze("mistyped", &invalid);
    assert!(!ok && diagnostics.contains("TypeError:"), "{diagnostics}");
}

#[test]
fn unused_bindings_keep_initializers_and_writebacks_in_both_profiles() {
    let source = r#"
fn bump(x:inout int) -> int { x = x + 1; x }
pub fn use_inputs(flag:bool) -> int {
    var count = 0
    let spare = bump(inout count)
    let receipt = if flag { bump(inout count) } else { 4 }
    let marker = "v_spare v_receipt = 0"
    assert marker == "v_spare v_receipt = 0"
    let add = count
    let read:fn(int)->int = |arg| arg+add
    let total = read(3)
    if total == 0 { assert false; return 0 }
    total
}
test "writebacks survive unused results" {
    assert use_inputs(true) == 5 && use_inputs(false) == 4
}
"#;
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for opts in [
        pristine::EmitOptions::dev(None),
        pristine::EmitOptions::release(),
    ] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        let (mapped, _) = module
            .emit_with_sourcemap_options(EmitTarget::Module, opts)
            .unwrap();
        assert_eq!(code, mapped);
        assert!(code.contains("v_spare v_receipt = 0"));
        luau_analyze::check_clean("unread_results", &code);
        let tests = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        support::run_lune(&tests);
    }
}

#[test]
fn linked_analysis_rejects_lints_without_injecting_lines_or_locals() {
    let source = "--!strict\nlocal ignored = game:GetService('Players')\nreturn true\n";
    let (_, warnings) = luau_analyze::analyze_roblox("lint_probe", source);
    assert!(
        warnings.contains("lint_probe.luau(2,7): LocalUnused"),
        "{warnings}"
    );
    assert_eq!(warnings.lines().count(), 1, "{warnings}");
    assert!(std::panic::catch_unwind(|| luau_analyze::check_roblox("lint_probe", source)).is_err());
}

#[test]
fn aggregate_fields_read_values_even_before_another_key() {
    let source = r#"
record Pair { a:int, b:int }
enum Two { Both(a:int,b:int) }
pub fn make(n:int) -> Pair { let x = n; Pair { a:x, b:2 } }
pub fn tuple(n:int) -> (int,int) { let x = n; (x,2) }
pub fn variant(n:int) -> Two { let x = n; Two.Both(x,2) }
pub fn update(p:Pair,n:int) -> Pair { let x = n; Pair { ..p,a:x,b:2 } }
test "uses" {
    assert make(5).a == 5 && tuple(6).0 == 6 && variant(7) == Two.Both(7,2)
    assert update(make(0),8).a == 8
}
"#;
    let module = compile(source).unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    assert_eq!(
        code.matches("local v_x:").count(),
        4,
        "{}",
        code.lines()
            .filter(|l| l.contains("v_x"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    check_profiles(source, "table_fields");
}

fn check_profiles(source: &str, name: &str) {
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for opts in [
        pristine::EmitOptions::dev(None),
        pristine::EmitOptions::release(),
    ] {
        for tests in [false, true] {
            let target = || {
                if tests {
                    EmitTarget::Tests
                } else {
                    EmitTarget::Module
                }
            };
            let code = module.emit_with_options(target(), opts).unwrap();
            let (mapped, _) = module.emit_with_sourcemap_options(target(), opts).unwrap();
            assert_eq!(code, mapped);
            luau_analyze::check_clean(name, &code);
            if tests {
                support::run_lune(&code);
            }
        }
    }
}

#[test]
fn same_spelling_in_disjoint_scopes_keeps_unread_writebacks_quiet() {
    check_profiles(
        r#"
fn bump(x:inout int) -> int { x = x + 1; x }
pub fn calculate(flag:bool) -> int {
    var c = 0
    if flag { let r = bump(inout c) } else { let r = 2; return r }
    let g:fn(int)->int = |y| y+1
    let y = bump(inout c)
    g(c)
}
pub fn reversed(flag:bool) -> int {
    var c = 0
    if flag { let r = 5; return r } else { let r = bump(inout c) }
    c
}
test "read and ignored" {
    assert calculate(true) == 3 && calculate(false) == 2
    assert reversed(true) == 5 && reversed(false) == 1
}
"#,
        "same_spelling",
    )
}

#[test]
fn iterator_bindings_cannot_read_earlier_locals_of_the_same_name() {
    check_profiles(
        r#"
record Cell { n:int }
fn bump(n:inout int) -> int { n = n+1; n }
pub fn sum(xs:Array<int>, flags:Set<int>, cells:Set<Cell>, flag:bool) -> int {
    var c = 0
    if flag {
        let item = bump(inout c)
        let mark = 0
        let cell = 1
        let index = 2
    }
    for item in xs { c = c + 1 }
    for mark in flags { c = c + mark }
    for cell in cells { c = c + cell.n }
    for index in range(0,c) { c = c + index }
    c
}
test "later iterators" {
    let xs:Set<int> = Set.new().insert(3)
    let cells:Set<Cell> = Set.new().insert(Cell{n:2})
    assert sum([5,7],xs,cells,true) == 36
    assert sum([5,7],xs,cells,false) == 28
}
"#,
        "iterator_bindings",
    )
}

#[test]
fn parallel_workers_have_independent_local_names() {
    check_profiles(
        r#"
fn bump(x:inout int) -> int { x = x + 1; x }
pub fn pairs(xs:Array<int>) -> (Array<int>,Array<int>) uses yields in serial {
    let a = Parallel.map(xs, |v| { var c = v; let r = bump(inout c); c })
    let b = Parallel.map(xs, |v| { let r = v + 1; r })
    (a,b)
}
test "workers" { assert pairs([3,5]) == ([4,6],[4,6]) }
"#,
        "parallel_names",
    )
}

#[test]
fn unused_property_parameters_remain_part_of_the_case() {
    check_profiles(
        r#"
property "only one used" (x:int,y:int) { assert y == y && "v_x" == "v_x" }
"#,
        "unused_parameter",
    )
}

#[test]
fn channel_and_owner_map_arguments_with_closures_indent_cleanly() {
    check_profiles(
        r#"
resource Lease { async close { assert true } }
resource record Box { tok:Lease }
fn apply(f:fn(int)->int,k:int) -> int { f(k) }
pub fn send_fn(n:int) -> int uses writes in no_yield {
    let (tx,rx) = oneshot<fn(int)->int>()
    let _ = tx.send(|x| x + n)
    match rx.finish() { Some(g) => g(1), None => 0 }
}
pub fn keyed(n:int) uses writes,yields {
    var m:Map<int,Box> = Map.new()
    let tok = Lease.new()
    let b = Box { tok }
    match m.try_insert(apply(|x| x+n,1),b,2) { Ok(_) => {}, Err(v) => close(v) };
    let other = Lease.new()
    let c = Box { tok:other }
    match m.insert(apply(|x| x+n,1),c) { Some(v) => close(v), None => {} };
    match m.take(apply(|x| x+n,1)) { Some(v) => close(v), None => {} };
    for (k,v) in m.drain() { let _ = k; close(v) }
}
test "closures" { assert send_fn(3) == 4; keyed(3) }
"#,
        "channel_and_owner_map",
    )
}
