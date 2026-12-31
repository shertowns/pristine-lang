mod support;

use pristine::{compile, EmitOptions, EmitTarget};
use std::fmt::Write;
use support::{luau_analyze, run_lune_opt};

fn run_all(source: &str, check: &str) {
    run_with_strict_probe(source, check, |_| None);
}

// A few stress inputs exceed Solver V2's own complexity budget. Choose
// their strict inputs up front. Reference and Lune always run at full size.
fn run_with_strict_probe(source: &str, check: &str, probe: impl Fn(EmitOptions) -> Option<String>) {
    let m = compile(source).unwrap();
    m.run_tests().unwrap();
    for mode in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let code = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        let strict = probe(mode).map(|input| {
            compile(&input)
                .unwrap()
                .emit_with_options(EmitTarget::Module, mode)
                .unwrap()
        });
        luau_analyze::check_clean("chains", strict.as_deref().unwrap_or(&code));
        let host = format!("local api = (function()\n{code}\nend)()\n{check}\nprint('checked')");
        for level in 0..=2 {
            assert_eq!(run_lune_opt(&host, level).trim(), "checked");
        }
    }
}

#[test]
fn long_chains_fit_the_parser_checker_and_luau_on_a_regular_library_thread() {
    // A test thread may have a smaller stack than the main CLI.
    let mut source = String::from("pub fn total(x:int) -> int { x");
    source.push_str(&" + x".repeat(224));
    source.push_str(" }\npub fn series(x:int) -> Array<int> { let xs: Array<int> = []; xs");
    for i in 0..224 {
        write!(source, ".push(x+{i})").unwrap();
    }
    source.push_str(
        r#" }
test "retains order" {
    let xs = series(3)
    assert xs.len() == 224 && total(3) == 675
    for i in range(0,224) { assert xs.get(i) == Some(3+i) }
}
"#,
    );
    run_all(
        &source,
        r#"
        assert(api.total(3) == 675)
        local xs = api.series(3)
        assert(#xs == 224 and table.isfrozen(xs))
        for i = 1,224 do assert(xs[i] == 2+i) end
        local ok, err = pcall(api.total,9007199254740991)
        assert(not ok and string.find(tostring(err),"R0001"))
    "#,
    );
}

#[test]
fn chunked_expressions_preserve_writeback_short_circuit_and_failure_order() {
    let mut source = String::from(
        r#"
fn next(n: inout int) -> int { n = n+1; n }
fn stepped(n: inout int) -> bool { next(inout n) < 43 }
pub fn visits(start: int) -> int {
    var n = start
    let completed = true"#,
    );
    source.push_str(&" && stepped(inout n)".repeat(96));
    source.push_str(
        r#"
    if completed { -1 } else { n }
}
pub fn ordered() -> bool {
    var n = 0
    let empty: Array<int> = []
    let xs = empty"#,
    );
    source.push_str(&".push(next(inout n))".repeat(86));
    source.push_str(
        r#"
    for i in range(0,86) { assert xs.get(i) == Some(i+1) }
    n == 86 && xs.len() == 86
}
pub fn checked(x: int) -> int {
    x + 1 - 1"#,
    );
    source.push_str(&" + 1 - 1".repeat(60));
    source.push_str(
        r#"
}
test "effects run once and remain lazy" {
    assert visits(0) == 43 && visits(40) == 43 && visits(44) == 45
    assert ordered() && checked(7) == 7
}
"#,
    );
    run_all(
        &source,
        r#"
        assert(api.visits(0) == 43 and api.visits(40) == 43 and api.visits(44) == 45)
        assert(api.ordered() and api.checked(7) == 7)
        local ok, err = pcall(api.checked,9007199254740991)
        assert(not ok and string.find(tostring(err),"R0001"))
    "#,
    );
}

#[test]
fn excessive_syntax_gets_a_diagnostic_instead_of_aborting() {
    for s in [
        format!("fn f() -> bool {{ {}true }}", "!".repeat(400)),
        format!(
            "fn f() -> int {{ {}1{} }}",
            "(".repeat(400),
            ")".repeat(400)
        ),
        format!(
            "fn f(x: {}int{}) {{}}",
            "Array<".repeat(400),
            ">".repeat(400)
        ),
        format!("fn f(x:int) -> int {{ x{} }}", " + x".repeat(400)),
        format!(
            "fn f(xs:Array<int>) -> Array<int> {{ xs{} }}",
            ".push(0)".repeat(400)
        ),
        format!(
            "fn f() {{ {}{} }}",
            "if true {".repeat(400),
            "}".repeat(400)
        ),
        format!("fn f() {{ {}{{}} }}", "if true {} else ".repeat(400)),
    ] {
        let err = compile(&s).err().unwrap();
        assert_eq!(err.code, "E0002", "{err:?}");
        assert!(err.message.contains("nesting"), "{err:?}");
        assert!(err.span.end <= s.len() && err.span.start < err.span.end);
    }
}

#[test]
fn binding_budget_includes_parameters_and_reuses_space_across_siblings() {
    let statements = (0..200)
        .map(|i| format!("let v{i} = x+{i}\n"))
        .collect::<String>();
    let err = compile(&format!("pub fn f(x:int) -> int {{ {statements} v199 }}"))
        .err()
        .unwrap();
    assert_eq!(err.code, "E0302");
    assert!(err.message.contains("200 Luau locals"));
    let mut branch = "let v0 = x\n".to_owned();
    for i in 1..120 {
        writeln!(branch, "let v{i} = v{} + 1", i - 1).unwrap();
    }
    let source = format!("pub fn f(x:int) -> int {{ if x > 0 {{ {branch} v119 }} else {{ {branch} v119-1 }} }}\ntest \"siblings\" {{ assert f(1) == 120 && f(0) == 118 }}");
    run_all(&source, "assert(api.f(1) == 120 and api.f(0) == 118)");
}

#[test]
fn tuple_temporaries_expire_and_right_nested_calls_stay_within_registers() {
    let mut source = String::from("pub fn collect(x:int) -> Array<int> {\n");
    let mut values = Vec::new();
    for i in 0..98 {
        writeln!(source, "let (a{i},b{i}) = (x+{i},x-{i})").unwrap();
        values.push(format!("a{i},b{i}"));
    }
    writeln!(source, "[{}] }}", values.join(",")).unwrap();
    writeln!(
        source,
        "pub fn nested(x:int) -> int {{ {}42{} }}",
        "max(x,".repeat(224),
        ")".repeat(224)
    )
    .unwrap();
    source.push_str(
        r#"
test "all bindings are available but the tuple temporaries are gone" {
    let xs = collect(1)
    assert xs.len() == 196 && xs.get(195) == Some(-96)
    assert nested(17) == 42 && nested(55) == 55
}
"#,
    );
    run_all(
        &source,
        r#"
        assert(api.nested(17) == 42 and api.nested(55) == 55)
        local xs = api.collect(1)
        for i = 0,97 do assert(xs[i*2+1] == i+1 and xs[i*2+2] == 1-i) end
    "#,
    );
}

#[test]
fn vector_splitting_reserves_space_for_ordinary_locals() {
    let mut source = String::from("pub fn frame(x:int) -> Array<number> {\n");
    let mut values = Vec::new();
    for i in 0..45 {
        writeln!(
            source,
            "let a{i} = Engine.vector(to_number(x)+1.0,to_number(x)+2.0,to_number(x)+3.0)"
        )
        .unwrap();
        values.push(format!("Engine.magnitude(a{i})"));
    }
    for i in 0..145 {
        writeln!(source, "let b{i} = x+{i}").unwrap();
        values.push(format!("to_number(b{i})"));
    }
    writeln!(source, "[{}] }}", values.join(",")).unwrap();
    source.push_str(
        r#"
test "mixed vector and scalar values" {
    let xs = frame(3)
    assert xs.len() == 190 && xs.get(189) == Some(147.0)
    assert abs((xs[0] ?? 0.0) - 8.774964387392123) < 1e-12
}
"#,
    );
    run_all(
        &source,
        r#"
        local xs = api.frame(3)
        assert(#xs == 190 and xs[190] == 147)
        for i = 1,45 do assert(math.abs(xs[i] - math.sqrt(77)) < 1e-12) end
    "#,
    );
}

#[test]
fn scalarized_calls_budget_expanded_arguments_and_vector_temporaries() {
    let mut source = String::new();
    let mut checks = String::new();
    let mut host = String::new();
    // Keep every caller local live across the call. A release-only signature
    // change turns 33 vectors into 99 Luau arguments. Direct vector results
    // and inout writebacks use different emission paths.
    for (name, width, count, depth, arg, result) in [
        ("single", 33, 160, 1, "v", "acc"),
        ("vector", 33, 160, 1, "v", "Engine.vector(acc,0,0)"),
        ("nested", 15, 120, 3, "v", "acc+z"),
        ("mixed", 15, 120, 3, "v", "acc+z"),
        (
            "spills",
            15,
            185,
            3,
            "Engine.delta(Engine.vector(4,0,0),v)",
            "acc+z",
        ),
        (
            "writeback",
            25,
            173,
            1,
            "Engine.delta(Engine.vector(4,0,0),v)",
            "acc",
        ),
    ] {
        let parameters = (0..width)
            .map(|i| format!("p{i}:Vector3"))
            .collect::<Vec<_>>()
            .join(",");
        let mut args = vec![arg; width];
        if name == "mixed" {
            args[0] = "Engine.delta(Engine.vector(4,0,0),v)";
        }
        let args = args.join(",");
        let vector = name == "vector";
        let writeback = name == "writeback";
        let ret = if vector { "Vector3" } else { "number" };
        let last = width - 1;
        let extra = if writeback {
            ",n:inout int"
        } else if depth > 1 {
            ",z:number"
        } else {
            ""
        };
        let bump = if writeback { "n=n+1;" } else { "" };
        writeln!(
            source,
            r#"
fn take_{name}({parameters}{extra}) -> {ret} {{
    {bump}
    var acc = Engine.x(p0) + Engine.x(p{last})
    for i in range(0,2) {{ acc = acc+to_number(i) }}
    {result}
}}
pub fn {name}(k:int) -> number {{
    let v = Engine.vector(2,0,0)"#
        )
        .unwrap();
        let mut call = format!("take_{name}({args}");
        if writeback {
            source.push_str("var n = 0\n");
            call.push_str(",inout n)");
        } else if depth > 1 {
            call = format!("{}1.0{}", (call + ",").repeat(depth), ")".repeat(depth));
        } else {
            call.push(')');
        }
        let mut sum = String::new();
        for i in 0..count {
            writeln!(source, "let x{i} = k+{i}").unwrap();
            write!(sum, "+x{i}").unwrap();
        }
        let value = if vector { "Engine.x(r)" } else { "r" };
        let changed = if writeback { "n" } else { "0" };
        writeln!(
            source,
            "let r = {call}; {value}+to_number({changed}{sum}) }}"
        )
        .unwrap();
        let expected = count * (count + 3) / 2 + 5 * depth + usize::from(depth > 1 || writeback);
        writeln!(checks, "assert {name}(2) == {expected}").unwrap();
        writeln!(host, "assert(api.{name}(2) == {expected})").unwrap();
    }
    writeln!(source, "test \"vector calls\" {{ {checks} }}").unwrap();
    run_all(&source, &host);
}

#[test]
fn nested_calls_preserve_earlier_effects_and_limit_vector_temporaries() {
    let pairs = 220;
    let scales = 145;
    let chain = |base: &str| {
        format!(
            "{}{base}{}",
            "Engine.scale(".repeat(scales),
            ",1.0)".repeat(scales)
        )
    };
    let arguments = format!(
        "{}{}{}",
        "pair(step(inout n),".repeat(pairs),
        pairs + 1,
        ")".repeat(pairs),
    );
    let value = chain("Engine.vector(to_number(step(inout n)),0.0,0.0)");
    let source = format!(
        r#"
        fn step(n: inout int) -> int {{ n = n + 1; n }}
        fn pair(first: int, next: int) -> int {{ assert next == first + 1; first }}
        fn scaled(v: Vector3) -> Vector3 {{ {} }}
        pub fn sample(run: bool) -> int {{
            var n = 0
            let taken = run && {arguments} == 1
            assert taken == run
            let v = {value}
            assert Engine.x(scaled(v)) == to_number(n)
            let d = Engine.magnitude(Engine.delta({value},v))
            assert d == 1.0
            n
        }}
        test "order" {{ assert sample(false) == 2 && sample(true) == 222 }}
        "#,
        chain("v")
    );
    run_all(
        &source,
        "assert(api.sample(false) == 2 and api.sample(true) == 222)",
    );
}

#[test]
fn vector_arguments_in_a_hoisted_distance_run_once() {
    // A previous scalar replacement copied the AST under magnitude(delta)
    // and lost the identity of a subexpression evaluated by the outer chain.
    let source = format!(
        r#"
        fn bump(n: inout int) -> Vector3 {{
            n = n + 1
            Engine.vector(to_number(n), 0.0, 0.0)
        }}
        fn helper(a: Vector3, x: number, b: Vector3) -> number {{
            Engine.x(a) + x + Engine.x(b)
        }}
        pub fn sample() -> (number, int) {{
            var n = 0
            let z = Engine.vector(0.0, 0.0, 0.0)
            let r = helper(z, Engine.magnitude(Engine.delta({}bump(inout n){}, z)), Engine.add(z, z))
            (r, n)
        }}
        test "one read" {{ assert sample() == (1.0, 1) }}
    "#,
        "Engine.add(z,".repeat(25),
        ")".repeat(25)
    );
    run_all(
        &source,
        "local pair = api.sample() assert(pair.f_0 == 1 and pair.f_1 == 1)",
    );
}

#[test]
fn deep_fallbacks_indices_and_aggregate_values_use_bounded_frames() {
    let n = 220;
    let nest = |left: &str, value: &str, right: &str| {
        format!("{}{value}{}", left.repeat(n), right.repeat(n))
    };
    let source = format!(
        r#"
        pub fn fallback(x: Option<int>) -> int {{ {}0 }}
        pub fn at(xs: Array<int>) -> int {{ {} ?? -1 }}
        pub fn lookup(x: int) -> int {{
            var m: Map<int,int> = Map.new()
            m.set(0,x)
            {} ?? -1
        }}
        pub fn divided(x: int) -> int {{ {} ?? -1 }}
        pub fn nested(x: int) -> int {{
            let z = {}
            let t = {}
            let v = {}
            if let value = z[] {{ if value != None {{ t.0 + v.len() }} else {{ -2 }} }} else {{ -1 }}
        }}
        test "all families" {{
            assert fallback(None) == 0 && fallback(Some(7)) == 7
            assert at([0]) == 0 && at([]) == -1
            assert lookup(0) == 0 && lookup(1) == -1
            assert divided(-12) == -12 && nested(7) == 8
        }}
    "#,
        "x[] ?? ".repeat(n),
        nest("xs[", "0", "]"),
        nest("m[", "0", "]"),
        nest("div_floor[", "x", ",1]"),
        nest("Some(", "x", ")"),
        nest("(x,", "x", ")"),
        format_args!("{}x{}", "[".repeat(64), "]".repeat(64))
    );
    run_all(
        &source,
        r#"
        assert(api.fallback(nil) == 0 and api.fallback(7) == 7)
        assert(api.at({0}) == 0 and api.at({}) == -1)
        assert(api.lookup(0) == 0 and api.lookup(1) == -1)
        assert(api.divided(-12) == -12 and api.nested(7) == 8)
    "#,
    );
}

#[test]
fn resolved_array_depth_is_bounded_even_across_aliases() {
    let array = |n: usize| format!("{}int{}", "Array<".repeat(n), ">".repeat(n));
    let aliases = format!("type Rows = {}\ntype Matrix = Array<Rows>", array(64));
    let literal = format!("{}0{}", "[".repeat(65), "]".repeat(65));
    for source in [
        format!("fn f(x:{}) {{}}", array(65)),
        format!("{aliases}\nfn f(x:Matrix) {{}}"),
        format!("fn f() {{ let xs = {literal} }}"),
    ] {
        let diagnostic = compile(&source).err().unwrap();
        assert_eq!(diagnostic.code, "E0302", "{diagnostic:?}");
        assert!(diagnostic.message.contains("64 levels"));
    }
    let source = format!("pub fn f(x:{}) -> int {{ x.len() }}", array(64));
    run_all(&source, "assert(api.f({})==0 and not pcall(api.f, {1}))");
}

#[test]
fn generated_temporaries_scopes_and_endpoints_share_the_budget() {
    let mut prefix = String::new();
    for i in 0..195 {
        writeln!(prefix, "let v{i} = x+{i}").unwrap();
    }
    for tail in [
        "let (a,b)=(v0,v1) let c = match Some(a) {Some(u)=>u, None=>b} c",
        "for i in range(0,1) {assert i==0} v1",
        "if let a = Some(2)[] {a} else {v1}",
        "let (tx,rx)=channel<int>() let done=rx.finish() v1",
        "let owner=TaskScope.new() let next=v1 close(owner) next",
    ] {
        let source = format!("pub fn f(x:int)->int uses writes,yields {{ {prefix}{tail} }}");
        let err = compile(&source).err().unwrap();
        assert_eq!(err.code, "E0302", "{tail}: {err:?}");
    }
}

#[test]
fn outlined_helpers_and_wide_argument_lists_stay_in_separate_frames() {
    // All the array elements need outlining at the same depth. A single
    // set of sibling helpers for this expression would exceed 200 locals.
    let item = format!("{}x{}", "abs(".repeat(25), ")".repeat(25));
    let items = vec![item; 210].join(",");
    let mut source =
        format!("pub fn many(x:int) -> int {{ let xs = [{items}]; (xs[209] ?? 0)+xs.len() }}\n");
    let params = (0..145)
        .map(|i| format!("p{i}:int"))
        .collect::<Vec<_>>()
        .join(",");
    let args = (0..145)
        .map(|i| format!("v{i}"))
        .collect::<Vec<_>>()
        .join(",");
    writeln!(
        source,
        "fn take({params}) -> int {{ let result = p0+p144; result }}"
    )
    .unwrap();
    source.push_str("pub fn wide(x:int) -> int {\n");
    for i in 0..145 {
        writeln!(source, "let v{i} = x+{i}").unwrap();
    }
    writeln!(source, "take({args}) }}").unwrap();
    // Weighted chunking must also work when a call's last argument
    // contains another large call. Include more than one batch of helpers.
    let wide = format!("take({}", "x,".repeat(144));
    let program = |depth| {
        format!(
            "{source}pub fn deep(x:int) -> int {{ {}x{} }}\n",
            wide.repeat(depth),
            ")".repeat(depth)
        )
    };
    let mut source = program(38);
    source.push_str(
        r#"
test "every register frame fits" {
    assert many(-4) == 214 && wide(1) == 146 && deep(2) == 78
}
"#,
    );
    // Keep all 210 outlined items and 145 arguments. The nested call alone
    // exceeds V2's recursion budget at depth 38.
    run_with_strict_probe(
        &source,
        "assert(api.many(-4) == 214 and api.wide(1) == 146 and api.deep(2) == 78)",
        |_| Some(program(24)),
    );
}

#[test]
fn spreads_are_snapshot_reads_even_with_no_edits_inside_an_expression() {
    let mut source = String::from(
        r#"
record R { n:int, terms:Array<int> }
fn peek(r:R) -> int { r.n }
fn first(r:R) -> int { r.terms[0] ?? 0 }
pub fn demo(x:int) -> (int,int,int,int,int,int) {
    let a = R { n:x, terms:[x] }
    var b = R { ..a }
    b.n = 2*x
    b.terms[0] = 2*x
    let c = R { ..b }
    b.n = 3*x
    b.terms[0] = 3*x
    (a.n,first(a),c.n,first(c),peek(R { ..b }),first(R { ..b }))
}
record Single { x:int }
"#,
    );
    for (name, left, right) in [("fields", "Single { x:", " }.x"), ("tuples", "(0,", ").1")] {
        writeln!(
            source,
            "pub fn {name}(x:int) -> int {{ {}x{} }}",
            left.repeat(85),
            right.repeat(85)
        )
        .unwrap();
    }
    writeln!(
        source,
        "pub fn spreads(x:int) -> int {{ ({}Single {{ x }}{}).x }}",
        "Single { ..".repeat(120),
        " }".repeat(120)
    )
    .unwrap();
    source.push_str(
        r#"
test "old values" {
    assert demo(1) == (1,1,2,2,3,3)
    assert fields(2) == 2 && tuples(3) == 3 && spreads(7) == 7
}
"#,
    );
    run_all(
        &source,
        r#"
        local r = api.demo(1)
        assert(r.f_0 == 1 and r.f_1 == 1 and r.f_2 == 2 and r.f_3 == 2 and r.f_4 == 3 and r.f_5 == 3)
        assert(api.fields(2) == 2 and api.tuples(3) == 3 and api.spreads(7) == 7)
    "#,
    );
}

#[test]
fn lexical_callback_nesting_is_bounded_even_for_unbraced_lambdas() {
    let callbacks = |depth| {
        format!(
        "fn apply(g:fn()->int) -> int {{ g() }} pub fn f(x:int) -> int {{ {}x{} }}\n test \"captures\" {{ assert f(7) == 7 }}",
        "apply(|| ".repeat(depth), ")".repeat(depth)
    )
    };
    run_all(&callbacks(64), "assert(api.f(7) == 7)");
    for depth in [65, 110] {
        let diagnostic = compile(&callbacks(depth)).err().unwrap();
        assert_eq!(diagnostic.code, "E0302");
        assert!(diagnostic.message.contains("closure nesting"));
    }
}

#[test]
fn outlined_comparators_keep_parameters_locals_and_outer_captures() {
    let source = format!(
        r#"
fn id(x:int) -> int {{ x }}
pub fn ascending(xs:Array<int>) -> Array<int> {{
    xs.sort_by(|a,b| {}a-b{})
}}
pub fn order(xs:Array<int>, direction:int) -> Array<int> {{
    xs.sort_by(|a,b| {{
        let diff = a-b
        {}diff*direction{}
    }})
}}
test "closures" {{
    assert ascending([3,1,2]) == [1,2,3]
    assert order([1,4,2,4],-1) == [4,4,2,1]
}}
"#,
        "id(".repeat(25),
        ")".repeat(25),
        "id(".repeat(76),
        ")".repeat(76)
    );
    run_all(
        &source,
        r#"
        assert(table.concat(api.ascending({3,1,2}), ",") == "1,2,3")
        assert(table.concat(api.order({1,4,2,4}, -1), ",") == "4,4,2,1")
    "#,
    );
}

#[test]
fn deep_updates_and_tuple_returning_calls_keep_field_access_in_the_budget() {
    let mut updated = "Box { n:x }".to_owned();
    for i in 1..=220 {
        updated = format!("Box {{ ..{updated}, n:{i} }}");
    }
    let source = format!(
        r#"
record Box {{ n:int }}
fn wrap(x:int) -> (int,int) {{ (x+1,0) }}
pub fn probe(x:int) -> (int,int) {{
    let result = {updated}
    (result.n,{}x{})
}}
test "updates" {{ assert probe(1) == (220,111) }}
"#,
        "wrap(".repeat(110),
        ").0".repeat(110)
    );
    run_all(
        &source,
        "local v = api.probe(1); assert(v.f_0 == 220 and v.f_1 == 111)",
    );
}

#[test]
fn fallback_returns_stop_at_the_right_function_boundary() {
    let source = format!(
        r#"
fn apply(f:fn(Option<int>)->int, x:Option<int>) -> int {{ f(x) }}
pub fn closure(x:Option<int>) -> int {{
    let cell = apply(|arg| {{ let y = {}return 7; y+1 }}, x)
    cell+10
}}
pub fn lookup(x:Option<int>) -> int {{
    let y = {}return 42
    y+1
}}
pub fn looped(x:Option<int>) -> int {{
    var total = 0
    for i in range(0,3) {{
        let y = {}return 42
        total = total+y+i
    }}
    total
}}
test "fallback scopes" {{
    assert lookup(None)==42 && lookup(Some(5))==6
    assert closure(None)==17 && closure(Some(5))==16
    assert looped(None)==42 && looped(Some(5))==18
}}
"#,
        "arg[] ?? ".repeat(17),
        "x[] ?? ".repeat(220),
        "x[] ?? ".repeat(32),
    );
    run_all(
        &source,
        r#"
        assert(api.lookup(nil)==42 and api.lookup(5)==6)
        assert(api.closure(nil)==17 and api.closure(5)==16)
        assert(api.looped(nil)==42 and api.looped(5)==18)
    "#,
    );
}

#[test]
fn fallback_attempts_do_not_accumulate_scratch_locals() {
    let mut source = String::from("pub fn f(xs:Array<int>) -> int {\n");
    let mut sum = String::new();
    for i in 0..180 {
        writeln!(source, "let v{i} = {i}").unwrap();
        write!(sum, "+v{i}").unwrap();
    }
    writeln!(
        source,
        "let r = {}0; r{sum} }}",
        "(xs[0]+xs[0]) ?? ".repeat(15)
    )
    .unwrap();
    source.push_str("test \"attempts\" { assert f([])==16110 && f([7])==16124 }");
    run_all(&source, "assert(api.f({})==16110 and api.f({7})==16124)");
}

#[test]
fn wide_inout_calls_keep_record_writeback_inside_the_scratch_budget() {
    let params = (0..10)
        .map(|i| format!("p{i}:inout int"))
        .collect::<Vec<_>>()
        .join(",");
    let mutate = (0..10)
        .map(|i| format!("p{i} = p{i}+1; "))
        .collect::<String>();
    let args = (0..9).fold(String::from("inout r.a"), |s, i| format!("{s},inout v{i}"));
    let mut locals = String::new();
    let mut sum = String::new();
    for i in 0..193 {
        writeln!(locals, "var v{i} = 1").unwrap();
        write!(sum, "+v{i}").unwrap();
    }
    let source = format!(
        r#"
record R {{ a:int }}
fn bump({params}) -> int {{ {mutate} p0 }}
fn step({params}) {{ {mutate} }}
fn check({params}) -> bool {{ {mutate} p0==5 }}
pub fn run(x:int) -> int {{
    var r = R {{ a:x }}
    {locals}
    let first = bump({args})
    var last = 0
    last = bump({args})
    step({args})
    if check({args}) {{ last = last+1 }}
    first+last+r.a{sum}
}}
test "writeback" {{ assert run(1)==240 }}
"#
    );
    run_all(&source, "assert(api.run(1)==240)");
}

#[test]
fn aggregate_elements_cannot_reset_the_resolved_array_budget() {
    let mut aliases = String::from("type T0 = int\n");
    for i in 0..64 {
        writeln!(aliases, "type T{} = Array<(int,T{i})>", i + 1).unwrap();
    }
    run_all(
        &format!("{aliases}pub fn width(rows:T64) -> int {{ rows.len() }}"),
        "assert(api.width({})==0 and not pcall(api.width, {1}))",
    );
    for shape in [
        "(T64,int)",
        "(int,T64)",
        "Map<int,T64>",
        "Result<T64,string>",
        "Result<string,T64>",
        "fn(int) -> T64",
        "fn(T64) -> int",
        "Option<(T64,int)>",
    ] {
        let src = format!("{aliases}type Last = Array<{shape}>\nfn f(xs:Last) {{}}");
        let diagnostic = compile(&src)
            .err()
            .unwrap_or_else(|| panic!("accepted {shape}"));
        assert_eq!(diagnostic.code, "E0302", "{shape}: {diagnostic:?}");
        assert!(diagnostic.message.contains("64 levels"));
    }
}

#[test]
fn json_schemas_use_one_descriptor_per_type_even_across_nominal_boundaries() {
    let mut source = String::from("record Row0 { a:Array<int> }\n");
    for i in 1..75 {
        writeln!(source, "record Row{i} {{ a:Array<Row{}> }}", i - 1).unwrap();
    }
    // Both branches share a type. Inlining their descriptors recursively
    // would produce thousands of copies and overflow Luau's register file.
    for i in 0..12 {
        let child = if i == 0 {
            "int".to_owned()
        } else {
            format!("Pair{}", i - 1)
        };
        writeln!(source, "record Pair{i} {{ a:{child}, b:{child} }}").unwrap();
    }
    let program = |decoded_row| {
        format!(
            r#"{source}
pub fn round_trip() -> bool {{
    let encoded = json_encode(Row74 {{a:[]}})
    match json_decode<Row{decoded_row}>(encoded) {{
        Ok(v) => v.a.len() == 0 && json_encode(v) == encoded,
        Err(_) => false
    }}
}}
pub fn pair(s:string) -> bool {{
    match json_decode<Pair11>(s) {{ Ok(_) => true, Err(_) => false }}
}}
test "schema references" {{ assert round_trip() && !pair("{{}}") }}
"#,
        )
    };
    let source = program(74);
    // The 75-level release decoder alone exceeds V2's inference budget.
    // Keep the full encoder and Pair tree. An empty array decodes at either depth.
    run_with_strict_probe(
        &source,
        "assert(api.round_trip() and not api.pair('{}'))",
        |mode| mode.release.then(|| program(31)),
    );
    let module = compile(&source).unwrap();
    for mode in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, mode).unwrap();
        assert_eq!(code.matches("{k='rec',id=").count(), 75 + 12);
    }
}

#[test]
fn json_counts_ignored_and_overwritten_fields_toward_the_wire_depth() {
    let mut source = String::from(
        r#"record Value { x:int }
pub fn accepts(s:string) -> bool {
    match json_decode<Value>(s) { Ok(v) => v.x == 3, Err(_) => false }
}
test "wire depth" {
"#,
    );
    let mut host = String::new();
    let array = |n: usize, inner: &str| format!("{}{inner}{}", "[".repeat(n), "]".repeat(n));
    for (extra, ok) in [
        (array(63, "0"), true),
        (array(64, "0"), false),
        (array(63, "[]"), true),
        (array(64, r#"0"#) + r#","ignored":0"#, false),
        (serde_json::to_string(&r#"\"[{"#.repeat(85)).unwrap(), true),
    ] {
        let json = format!(r#"{{"x":3,"ignored":{extra}}}"#);
        let literal = serde_json::to_string(&json).unwrap();
        writeln!(source, "assert accepts({literal}) == {ok}").unwrap();
        writeln!(host, "assert(api.accepts({literal}) == {ok})").unwrap();
    }
    source.push('}');
    run_all(&source, &host);
}

#[test]
fn nested_branches_and_indexed_assignments_share_luau_scratch_space() {
    let locals = |count| {
        let mut bindings = String::new();
        let mut sum = String::new();
        for i in 0..count {
            writeln!(bindings, "let v{i} = {i}").unwrap();
            write!(sum, "+v{i}").unwrap();
        }
        (bindings, sum)
    };
    let (near, total) = locals(195);
    let (many, subtotal) = locals(165);
    let source = format!(
        r#"
record R {{ a:int }}
fn bump(n:inout int) -> bool {{ n = n+1; true }}
pub fn branch(xs:Array<int>) -> int {{
    {near}
    var r = R {{ a:1 }}
    if bump(inout r.a) {{ if bump(inout r.a) {{ r.a = 9 }} }}
    r.a{total}
}}
pub fn write(xs:Array<int>) -> int {{
    {near}
    var ys = [1]
    ys[0] = (xs[0]+xs[0]) ?? 4
    (ys[0] ?? 9){total}
}}
pub fn choose(xs:Array<int>) -> int {{
    {many}
    let r = {}1{}
    r{subtotal}
}}
pub fn early(x:Option<int>) -> int {{
    {near}
    let r = x[] ?? return 55
    r{total}
}}
test "temporary lifetimes" {{
    assert branch([])==18924
    assert write([])==18919 && write([5])==18925
    assert choose([])==13531 && choose([3])==13536
    assert early(None)==55 && early(Some(5))==18920
}}
"#,
        "(xs[0]+xs[0]) ?? if xs.len() > 0 { 0 } else { ".repeat(18),
        " }".repeat(18),
    );
    run_all(
        &source,
        r#"
        assert(api.branch({})==18924)
        assert(api.write({})==18919 and api.write({5})==18925)
        assert(api.choose({})==13531 and api.choose({3})==13536)
        assert(api.early(nil)==55 and api.early(5)==18920)
    "#,
    );
}

#[test]
fn outlined_siblings_do_not_capture_each_others_inputs() {
    let mut source = String::from(
        r#"
record Key { a:int, b:int }
fn advance(x:inout int) -> int { x=x+1; x }
pub fn lookup(k:int) -> int {
    var m:Map<Key,int> = Map.new()
"#,
    );
    let mut sum = String::new();
    for i in 0..194 {
        writeln!(source, "var v{i} = k+{i}").unwrap();
        write!(sum, "+v{i}").unwrap();
    }
    // v0 changes after the lookup and before its final two reads. The
    // intervening helper calls must observe that same live binding.
    writeln!(
        source,
        "m.set(Key {{ a:k,b:v0 }},4); (m[Key {{ a:k,b:v0 }}] ?? 0)+advance(inout v0){sum}+v0 }}"
    )
    .unwrap();
    let mut calls = String::new();
    for i in 0..18 {
        writeln!(
            source,
            "fn h{i}(k:int) -> int {{ var a=k; for j in range(0,2) {{ a=a+j }}; a }}"
        )
        .unwrap();
        write!(calls, "h{i}(k)+").unwrap();
    }
    source.push_str("pub fn helpers(k:int) -> int {\n");
    let mut total = String::new();
    for i in 0..185 {
        writeln!(source, "let v{i} = k+{i}").unwrap();
        write!(total, "+v{i}").unwrap();
    }
    writeln!(source, "{calls}0{total} }}").unwrap();
    source.push_str(
        r#"test "large captures" {
    assert lookup(2)==19120
    assert helpers(2)==17444
}"#,
    );
    run_all(
        &source,
        "assert(api.lookup(2)==19120 and api.helpers(2)==17444)",
    );
}

fn balanced_sum(terms: &[String]) -> String {
    if terms.len() == 1 {
        return terms[0].clone();
    }
    let (a, b) = terms.split_at(terms.len() / 2);
    format!("({} + {})", balanced_sum(a), balanced_sum(b))
}

#[test]
fn wide_balanced_subtrees_keep_separate_captures_after_many_siblings() {
    let mut source = String::new();
    let mut terms = Vec::new();
    for i in 0..20 {
        writeln!(
            source,
            "fn h{i}(k:int) -> int {{ var a=k; for j in range(0,2) {{ a=a+j }}; a }}"
        )
        .unwrap();
        terms.push(format!("h{i}(k)"));
    }
    source.push_str("pub fn f(k:int) -> int {\n");
    for i in 0..193 {
        writeln!(source, "var v{i} = k+{i}").unwrap();
        terms.push(format!("v{i}"));
    }
    // The left operand fills more than 32 helper slots. On the right
    // a shallow tree alone captures more than 200 variables and functions.
    let chains = vec![format!("(k{})", "+k".repeat(39)); 40];
    writeln!(
        source,
        "{} + {}{}{} }}",
        balanced_sum(&chains),
        "(k+".repeat(35),
        balanced_sum(&terms),
        ")".repeat(35)
    )
    .unwrap();
    source.push_str(r#"test "all terms" { assert f(2)==22244 && f(0)==18548 }"#);
    run_all(&source, "assert(api.f(2)==22244 and api.f(0)==18548)");
}

#[test]
fn unit_variants_share_a_capture_even_with_hundreds_of_tags_or_locals() {
    for (count, locals) in [(55, 155), (235, 10)] {
        let tags: Vec<_> = (0..count).map(|i| format!("V{i}")).collect();
        let checks: Vec<_> = tags
            .iter()
            .map(|t| format!("(if tag == Big.{t} {{ 1 }} else {{ 0 }})"))
            .collect();
        let mut source = format!(
            "enum Big {{ {} }}\nfn score(k:int,tag:Big)->int {{\n",
            tags.join(", ")
        );
        let mut values = Vec::new();
        for i in 0..locals {
            writeln!(source, "var x{i}=k+{i}").unwrap();
            values.push(format!("x{i}"));
        }
        writeln!(
            source,
            "(k{}) + {} + {} }}",
            "+k".repeat(30),
            balanced_sum(&values),
            balanced_sum(&checks)
        )
        .unwrap();
        let expected = 32 + locals * (locals + 1) / 2;
        writeln!(source, "pub fn f()->int {{ score(1,Big.V{}) }}", count - 1).unwrap();
        writeln!(
            source,
            "test \"one tag matches\" {{ assert f()=={expected} }}"
        )
        .unwrap();
        run_all(&source, &format!("assert(api.f() == {expected})"));
    }
}

#[test]
fn direct_and_inlined_constructors_allow_all_enum_arms() {
    run_all(
        r#"
enum E { Unit, Pair(a:int,s:string) }
fn mk(n:int)->E { E.Pair(n,"ab") }
pub fn tail()->int { match E.Pair(5,"ok") { Unit=>0, Pair(a,s)=>a+byte_len(s) } }
pub fn inlined()->int { 1+match mk(1) { Unit=>0, Pair(a,s)=>a+byte_len(s) } }
pub fn local_match()->int {
    let v=match mk(8) { Unit=>0, Pair(a,s)=>a+byte_len(s) }
    v
}
test "constructor tags" { assert tail()==7 && inlined()==4 && local_match()==10 }
"#,
        "assert(api.tail()==7 and api.inlined()==4 and api.local_match()==10)",
    );
}

#[test]
fn nested_match_operands_keep_payloads_and_evaluation_order() {
    let mut wildcard = "x".to_owned();
    let mut left = "x".to_owned();
    for i in 0..15 {
        left = format!("(match Some(x) {{ None=>0, Some(a{i})=>a{i}+{left} }} + 1)");
    }
    for _ in 0..72 {
        wildcard = format!("(1 + match Some(x) {{ None => 0, Some(_) => {wildcard} }})");
    }
    // The innermost arm needs bindings from both sides of a helper
    // boundary. A failed match must skip every later increment.
    let mut chain = "a0+a17+a47+count".to_owned();
    for i in (0..48).rev() {
        let value = if i == 0 {
            "x".into()
        } else {
            format!("a{}+1", i - 1)
        };
        chain = format!(
            "(1 + match maybe({value}) {{ None => 0, Some(a{i}) => {{
                let step{i} = 1; count=count+step{i}; {chain}
            }} }})"
        );
    }
    let source = format!(
        r#"
fn maybe(x:int) -> Option<int> {{ if x==0 {{ None }} else {{ Some(x) }} }}
pub fn wildcard(x:int) -> int {{ {wildcard} }}
pub fn left(x:int) -> int {{ {left} }}
pub fn stages(x:int) -> int {{
    var count=0
    let result={chain}
    result+count
}}
test "non-tail decisions" {{
    assert wildcard(5)==77 && left(2)==47
    assert stages(2)==214 && stages(0)==1 && stages(-3)==7
}}"#
    );
    run_all(
        &source,
        "assert(api.wildcard(5)==77 and api.left(2)==47 and api.stages(2)==214 and api.stages(0)==1 and api.stages(-3)==7)",
    );
}

#[test]
fn embedded_callbacks_and_blocks_respect_local_lifetimes() {
    let mut calls = "x".to_owned();
    let mut option = "(x[] ?? 0)".to_owned();
    let mut blocks = "x".to_owned();
    for i in 0..33 {
        calls = format!(
            "(1 + match Some(x) {{ None => 0, Some(a{i}) => apply(a{i}, |y{i}| y{i}+{calls}) }})"
        );
        option = format!("(1 + if let a{i} = x[] {{ a{i}+{option} }} else {{ 0 }})");
        blocks = format!("(1 + {{ var b{i}=x; b{i}=b{i}+1; b{i}+{blocks} }})");
    }
    let reads = "+v".repeat(60);
    let source = format!(
        r#"
fn apply(n:int, callback:fn(int)->int) -> int {{ callback(n) }}
fn advance(n:inout int) -> int {{ n=n+1; n }}
pub fn calls(x:int) -> int {{ {calls} }}
pub fn optionals(x:Option<int>) -> int {{ {option} }}
pub fn blocks(x:int) -> int {{ {blocks} }}
pub fn changed(x:int) -> int {{
    1 + {{ var v=x; 0{reads}+advance(inout v){reads} }}
}}
test "nested scopes" {{
    assert calls(2)==101 && blocks(2)==134 && changed(2)==304
    assert optionals(Some(2))==101 && optionals(None)==1
}}"#
    );
    run_all(
        &source,
        r#"
        assert(api.calls(2)==101 and api.blocks(2)==134 and api.changed(2)==304)
        assert(api.optionals(2)==101 and api.optionals(nil)==1)
        "#,
    );
}

#[test]
fn nested_match_bindings_stay_in_the_checked_frame() {
    let arms = |n, empty: &str, leaf: &str| {
        format!(
            "{}{leaf}{}",
            format!("match Some(x) {{ None => {empty}, Some(_) => ").repeat(n),
            " }".repeat(n)
        )
    };
    let subjects = |n| {
        format!(
            "{}Some(x){}",
            "match ".repeat(n),
            " { None => Some(0), Some(_) => Some(x) }".repeat(n)
        )
    };
    let program = |depth| {
        format!(
            r#"
pub fn select(x:int) -> int {{ {} }}
pub fn assign(x:int) -> int {{ let y = {}; y }}
pub fn discard(x:int) -> int {{ {}; x }}
pub fn subject(x:int) -> int {{ let y = {}; y[] ?? 0 }}
test "select" {{
    assert select(7)==7 && assign(6)==6 && discard(5)==5 && subject(4)==4
}}"#,
            arms(depth, "0", "x"),
            arms(depth, "0", "x"),
            arms(depth, "()", "()"),
            subjects(depth)
        )
    };
    // Each of the four match forms exceeds V2's depth limit on its own.
    run_with_strict_probe(
        &program(195),
        "assert(api.select(7)==7 and api.assign(6)==6 and api.discard(5)==5 and api.subject(4)==4)",
        |_| Some(program(90)),
    );
    let excessive = format!("pub fn f(x:int) -> Option<int> {{ {} }}", subjects(200));
    assert_eq!(compile(&excessive).err().unwrap().code, "E0302");
}
