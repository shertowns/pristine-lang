mod support;

use pristine::{compile, EmitOptions, EmitTarget};
use std::fmt::Write;
use support::{luau_analyze, run_lune_opt};

fn run_all(source: &str, check: &str) {
    let m = compile(source).unwrap();
    m.run_tests().unwrap();
    for mode in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let code = m.emit_with_options(EmitTarget::Module, mode).unwrap();
        luau_analyze::check("chains", &code);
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
    let branch = statements.split("let v120 ").next().unwrap();
    let source = format!("pub fn f(x:int) -> int {{ if x > 0 {{ {branch} v119 }} else {{ {branch} v118 }} }}\ntest \"siblings\" {{ assert f(1) == 120 && f(0) == 118 }}");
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
            if let value = z[] {{ t.0 + v.len() }} else {{ -1 }}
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
