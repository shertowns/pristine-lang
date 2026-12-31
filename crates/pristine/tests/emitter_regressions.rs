mod support;

use pristine::{compile, EmitOptions, EmitTarget};
use support::{luau_analyze, run_lune_opt};

fn modes() -> [EmitOptions; 2] {
    [EmitOptions::dev(Some(0)), EmitOptions::release()]
}

#[test]
fn unit_fields_keep_their_singleton_type_across_construction_and_spread() {
    let m = compile(include_str!("fixtures/dispatch/units.pr")).unwrap();
    m.run_tests().unwrap();
    let value = m.run("token", &[]).unwrap();
    for mode in modes() {
        let output = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        let (ok, diagnostics) = luau_analyze::analyze("unit-fields", &output);
        assert!(
            ok && !diagnostics.contains("PlaceholderRead"),
            "{diagnostics}"
        );
        let call = m
            .emit_with_options(
                EmitTarget::Call("replace", std::slice::from_ref(&value)),
                mode,
            )
            .unwrap();
        luau_analyze::check("unit-call", &call);
        let host = format!(
            r#"
            local api = (function()
            {output}
            end)()
            assert(api.make().p_0 and api.yes().p_0 and api.word().p_0 == "yes")
            assert(api.pair().f_0 and api.replace(api.token()).f_state)
            assert(api.from_fn().p_1 and api.late(true).p_0)
            assert(api.batch()[2] and api.present() and api.nothing() == nil)
            assert(not pcall(api.from_arg, false))
            assert(api.by_enum(api.from_fn()).p_1 and api.by_option(true).p_0)
            assert(api.by_if_let(nil).tag == "B" and api.by_if_let(true).tag == "U")
            assert(api.by_loop({{true, true}})[2].p_0)
            assert(not pcall(api.by_loop, {{true, false}}))
            assert(api.by_index({{}}) and api.by_default(nil) and api.by_cheap({{}}, nil).f_0)
            assert(api.by_nested({{true}}, true).f_3 and api.by_nested({{}}, nil).f_2)
            assert(api.sum_option(3, 2) == 50 and api.sum_option(nil, 2) == nil)
            assert(api.by_generic({{}}, true).f_1 and api.by_block(nil) == nil and api.by_block(true))
            assert(api.repeated(1)[2] and api.repeated_literal(2)[2])
            assert(api.ignores().invoke(7) and not pcall(api.ignores().invoke, "7"))
            print("ok")
            "#
        );
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&host, level).trim(), "ok");
        }
    }
}

#[test]
fn result_with_a_unit_arm_widens_literal_and_optional_payloads() {
    let m = compile(
        r#"
        pub fn fail() -> Result<(), string> { Err("closed") }
        pub fn word() -> Result<string, ()> { Ok("ready") }
        pub fn no() -> Result<(), bool> { Err(false) }
        pub fn yes() -> Result<bool, ()> { Ok(true) }
        pub fn value() -> Result<(), Option<string>> { Err(Some("full")) }
        pub fn absent() -> Result<(), Option<bool>> { Err(None) }
        pub fn nil_ok() -> Result<(), ()> { Ok(()) }
        pub fn detail() -> Result<(), (string,int)> { Err(("site",42)) }
    "#,
    )
    .unwrap();
    for mode in modes() {
        let output = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check("unit-result-payload", &output);
        let host = format!(
            r#"
            local api = (function()
            {output}
            end)()
            assert(api.fail().p_0 == "closed" and api.word().p_0 == "ready")
            assert(api.no().p_0 == false and api.yes().p_0 == true)
            assert(api.value().p_0 == "full" and api.absent().p_0 == nil)
            assert(api.nil_ok().p_0 == true and api.detail().p_0.f_1 == 42)
            print("ok")
        "#
        );
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&host, level).trim(), "ok");
        }
    }
}

#[test]
fn matching_and_closing_a_displaced_resource_emits_strict_unit() {
    let m = compile(include_str!(
        "fixtures/diagnostics/record-map-unhandled/control.pr"
    ))
    .unwrap();
    for mode in modes() {
        let output = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check("displaced-resource", &output);
    }
}

#[test]
fn record_writes_select_only_the_helpers_they_call() {
    let replace = compile(
        r#"
record R { n: int }
pub fn updated(r: R, change: bool) -> R {
    var current = r
    if change { current = R { n: 1 } }
    current
}
"#,
    )
    .unwrap();
    // The factory needs nominal_types solely through owned.
    let factory =
        compile("record R { n: int } pub fn make() -> R { var r = R { n: 0 } r }").unwrap();
    let nested = compile(
        r#"
record R { n: int }
record Pair { left: R, right: R }
pub fn make() -> Pair { Pair { left: R { n: 1 }, right: R { n: 2 } } }
pub fn updated(p: Pair) -> Pair {
    var current = p
    current.left.n = 3
    current
}
"#,
    )
    .unwrap();
    for mode in modes() {
        for m in [&replace, &factory] {
            let module = m.emit_with_options(EmitTarget::Module, mode).unwrap();
            luau_analyze::check_clean("whole-record", &module);
            assert!(module.contains("local function owned<"));
            assert!(!module.contains("writable_record") && !module.contains("write_path"));
        }

        let module = nested.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check_clean("nested-record", &module);
        assert_eq!(module.matches("local function write_path<").count(), 1);
        let host = format!(
            r#"
local api = (function()
{module}
end)()
local old = api.make()
local new = api.updated(old)
assert(old.f_left.f_n == 1 and new.f_left.f_n == 3)
assert(api.updated(new).f_right.f_n == 2)
"#
        );
        run_lune_opt(&host, mode.optimize.unwrap());
    }
}

#[test]
fn string_literals_do_not_select_runtime_helpers() {
    for (prefix, literal) in [
        ("", "callable_body("),
        ("", "owned( writable_record( write_path("),
        ("", "signal_emit( signal_connect( readRobloxProp( writeRobloxProp("),
        (
            "type Numbers = Map<int, int>",
            "seal( nominal_types( snapshot( shallow_snapshot( chk_i( chk_f( map_sizes( present_none( callable_bounds(",
        ),
        (
            "pub fn empty() -> Array<Option<int>> { [None] }",
            "map_new(",
        ),
        (
            "pub fn empty() -> Map<int,int> { Map.new() }",
            "map_remove(",
        ),
    ] {
        let label = |text| {
            compile(&format!(
                r#"{prefix} pub fn label() -> string {{ "{text}" }}"#
            ))
            .unwrap()
        };
        let control = literal.replace('(', "!");
        for mode in modes() {
            let actual = label(literal)
                .emit_with_options(EmitTarget::Module, mode)
                .unwrap();
            let expected = label(&control)
                .emit_with_options(EmitTarget::Module, mode)
                .unwrap();
            assert_eq!(actual, expected.replace(&control, literal));
            luau_analyze::check("literal-helpers", &actual);
        }
    }
}

#[test]
fn map_loops_decode_only_referenced_values_including_optional_payloads() {
    let m = compile(
        r#"
pub fn keys(xs:Map<string,Option<int>>) -> int {
    var count=0
    for (key,value) in xs {
        if key != "v_value" { count=count+1 }
    }
    count
}
pub fn total(xs:Map<string,Option<int>>) -> int {
    var sum=0
    for (key,value) in xs {
        if key != "" { sum=sum+(value[] ?? 10) }
    }
    sum
}
pub fn run() -> int {
    var entries:Map<string,Option<int>> = Map.new()
    entries.set("a",Some(3))
    entries.set("b",None)
    entries.set("v_value",Some(0))
    keys(entries)*100+total(entries)
}
test "both loops" { assert run() == 213 }
"#,
    )
    .unwrap();
    m.run_tests().unwrap();
    for mode in modes() {
        let output = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        let (ok, diagnostics) = luau_analyze::analyze("value-reads", &output);
        assert!(ok && diagnostics.is_empty(), "{diagnostics}");
        assert_eq!(
            output
                .matches("if stored == present_none then nil else stored")
                .count(),
            1
        );
        let host = format!("local api = (function()\n{output}\nend)()\nprint(api.run())");
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&host, level).trim(), "213");
        }
    }
}

#[test]
fn only_live_direct_calls_keep_private_inout_variants() {
    let source = r#"
        fn bump(x: inout int) { x = x + 1 }
        fn twice(x: inout int) { bump(inout x) bump(inout x) }
        pub fn forward(x: inout int) { twice(inout x) }
        fn only_in_tests() -> int { var x = 10 twice(inout x) x }
        test "internal" { assert only_in_tests() == 12 }
    "#;
    for direct in [false, true] {
        let direct_caller = if direct {
            "pub fn run() -> int { var y = 6 twice(inout y) y }"
        } else {
            ""
        };
        let project = support::temp_project(
            "[crate]\nname='forwarder'\nversion='1.0.0'\nrealm='shared'\n",
            &format!("{source}{direct_caller}"),
        );
        let dir = project.path();
        support::assert_ok(support::cli("test", dir, &["--release"]));
        for flags in [&[][..], &["--release", "--no-mangle"][..]] {
            let code = support::assert_ok(support::cli("emit", dir, flags));
            let (ok, diagnostics) = luau_analyze::analyze("inout-chain", &code);
            assert!(ok && diagnostics.is_empty(), "{diagnostics}");
            assert!(!code.contains("only_in_tests"));
            for name in ["bump", "twice"] {
                assert_eq!(
                    code.contains(&format!("local function f_{name}(")),
                    direct,
                    "{code}"
                );
            }
            let host = format!(
                r#"
                local m = (function()
                {code}
                end)()
                local seen = {{5}}
                m.forward({{get = function() return seen[#seen] end,
                    set = function(n) table.insert(seen, n) end}})
                assert(#seen == 3 and seen[2] == 6 and seen[3] == 7)
                if {direct} then assert(m.run() == 8) end
                print("ok")
                "#
            );
            for level in 0..=2 {
                assert_eq!(run_lune_opt(&host, level).trim(), "ok");
            }
        }
    }
}

#[test]
fn map_dependencies_include_runtime_calls_and_nested_argument_literals() {
    let m = compile(
        r#"
        record Bag { data: Array<Map<int,int>> }
        pub fn make() -> Bag {
            var m: Map<int,int> = Map.new()
            m.set(1, 7)
            Bag { data: [m] }
        }
        pub fn read(b: Bag) -> int { b.data[0][1] ?? 0 }
        pub fn erase(m: inout Map<(int,int),int>) { m.remove((1,2)) }
    "#,
    )
    .unwrap();
    let args = [m.run("make", &[]).unwrap()];
    let sets = compile("pub fn empty() -> Set<(int,int)> { Set.new() }").unwrap();
    for mode in modes() {
        let module = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        // map_remove calls map_contains. A flat local write does not need map_set.
        luau_analyze::check("map-helpers", &module);
        assert_eq!(module.matches("local function map_contains(").count(), 1);
        assert!(!module.contains("local function map_set("));
        let call = m
            .emit_with_options(EmitTarget::Call("read", &args), mode)
            .unwrap();
        luau_analyze::check("nested-map-call", &call);
        assert_eq!(run_lune_opt(&call, mode.optimize.unwrap()).trim(), "7");
        let set = sets.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check("composite-set-helpers", &set);
        assert_eq!(set.matches("local function map_set(").count(), 1);
    }
}

#[test]
fn spatial_export_wrappers_preserve_callable_identity() {
    let m = compile(
        r#"
        type Factory = fn() -> Vector3
        fn vector() -> Vector3 { Engine.vector(1.0, 2.0, 3.0) }
        pub fn named() -> Factory { vector }
        pub fn make() -> Factory { || vector() }
        pub fn forward(f: Factory) -> Factory { f }
        pub fn same(a: Factory, b: Factory) -> bool { a == b }
        pub fn is_named(f: Factory) -> bool { f == vector }
        "#,
    )
    .unwrap();
    let named = [m.run("named", &[]).unwrap()];
    for mode in modes() {
        let output = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check("callable-spatial-export", &output);
        let call = m
            .emit_with_options(EmitTarget::Call("is_named", &named), mode)
            .unwrap();
        assert_eq!(run_lune_opt(&call, mode.optimize.unwrap()).trim(), "true");
        let script = format!(
            r#"
            local api = (function()
            {output}
            end)()
            local f = api.make()
            assert(api.same(f, api.forward(f)))
            assert(not api.same(f, api.make()))
            assert(api.same(api.named(), api.named()))
            assert(table.isfrozen(f.invoke()))
            print("ok")
            "#
        );
        assert_eq!(run_lune_opt(&script, mode.optimize.unwrap()).trim(), "ok");
    }
}

#[test]
fn host_arguments_keep_callable_identity_across_effect_widening() {
    let m = compile(
        r#"
        fn pure_fn() -> int { 7 }
        pub fn closure() -> fn() -> int { || 7 }
        pub fn named() -> fn() -> int { pure_fn }
        pub fn wide() -> fn() -> int uses writes { pure_fn }
        pub fn widen(f: fn() -> int) -> fn() -> int uses writes { f }
        pub fn same(a: fn() -> int uses writes, b: fn() -> int uses writes) -> bool { a == b }
        "#,
    )
    .unwrap();
    let closure = m.run("closure", &[]).unwrap();
    let widened = m.run("widen", std::slice::from_ref(&closure)).unwrap();
    for (a, b, same) in [
        (closure.clone(), widened, true),
        (
            m.run("named", &[]).unwrap(),
            m.run("wide", &[]).unwrap(),
            true,
        ),
        (closure, m.run("closure", &[]).unwrap(), false),
    ] {
        assert_eq!(m.run("same", &[a, b]).unwrap(), pristine::Value::Bool(same));
    }
    for profile in modes() {
        let code = m.emit_with_options(EmitTarget::Module, profile).unwrap();
        luau_analyze::check("host-callable-identity", &code);
        let script = format!(
            r#"local api = (function()
            {code}
            end)()
            local f = api.closure()
            assert(api.same(f, api.widen(f)))
            assert(api.same(api.named(), api.wide()))
            assert(not api.same(f, api.closure()))
            print("ok")"#
        );
        assert_eq!(
            run_lune_opt(&script, profile.optimize.unwrap()).trim(),
            "ok"
        );
    }
}

#[test]
fn reordered_runtime_arguments_are_evaluated_once_in_the_selected_branch() {
    let project = support::temp_project(
        "[crate]\nname='ordered_ui'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]\n",
        r#"
        fn step(n: inout int, digit: int) -> int { n = n * 10 + digit; digit }
        fn use_view(view: UiView) -> bool { true }
        pub fn rim(run: bool) -> int {
            var n = 0
            let widget = if run {
                UiCore.text(int_text(step(inout n, 1))).rim(
                    int_text(step(inout n, 2)), Engine.rgb(step(inout n, 3), 0, 0),
                    to_number(step(inout n, 4)), to_number(step(inout n, 5)) * 0.1)
            } else { UiCore.text("skip") }
            n
        }
        pub fn lazy(run: bool) -> int {
            var n = 0
            let ok = run && use_view(UiCore.text("x").rim(
                int_text(step(inout n, 1)), Engine.rgb(0,0,0), to_number(step(inout n, 2)), 0.0))
            n
        }
        pub fn repeat_order() -> int {
            var n = 0
            let xs = Array.repeat(step(inout n, 1), step(inout n, 2))
            assert xs == [1, 1]
            n
        }
        "#,
    );
    for flags in [&[][..], &["--release"][..]] {
        let output = support::assert_ok(support::cli("emit", project.path(), flags));
        luau_analyze::check("ordered-ui", &output);
        let script = format!(
            r#"
            local api = (function()
            {output}
            end)()
            assert(api.rim(true) == 12345 and api.rim(false) == 0)
            assert(api.lazy(true) == 12 and api.lazy(false) == 0)
            assert(api.repeat_order() == 12)
            print("ok")
        "#
        );
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&script, level).trim(), "ok");
        }
    }
}

#[test]
fn vector_preludes_cannot_run_before_mutable_reads_or_owned_constructor_fields() {
    let source = include_str!("fixtures/dispatch/spatial-order.pr");
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for mode in modes() {
        let code = module.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check("spatial-order", &code);
        let host = format!(
            "local api = (function()\n{code}\nend)()\nassert(api.arguments() and api.arrays() and api.records())\nprint('ok')"
        );
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&host, level).trim(), "ok");
        }
    }
}
