mod support;

use pristine::{compile, EmitOptions, EmitTarget};
use support::run_both_backends;

#[test]
fn concrete_layouts_propagate_through_nested_calls_and_failable_operations() {
    run_both_backends(
        "generic_layouts",
        r#"
fn wrap<T>(value: T) -> Option<T> { Some(value) }
fn nested<T>(value: T) -> Option<Option<T>> { wrap(wrap(value)) }
fn read<T>(xs: Array<T>) -> Option<T> uses fails { wrap(xs[0]) }
fn insert<T>(m: inout Map<int, T>, key: int, v: T) -> Option<T> {
    let old = m.get(key)
    m.set(key, v)
    old
}
fn add_tag<T, E>(input: Option<T>, error: E) -> Result<(string, T), E> {
    match input { Some(x) => Ok(("found", x)), None => Err(error) }
}
fn traverse<A, B>(a: A, f: fn(A) -> B) -> (B, Option<B>) {
    let b = f(a)
    (b, wrap(b))
}
fn from_body<T>(t: T) -> bool {
    let some = wrap(t)
    match some { Some(_) => true, None => false }
}
pub fn probe() -> bool {
    let none: Option<int> = None
    let x = wrap(none)
    let empty: Array<int> = []
    let missing: Option<int> = read[empty] ?? None
    let first = read[[none]] ?? None
    var m: Map<int, Option<int>> = Map.new()
    let a = insert(inout m, 0, none)
    let b = insert(inout m, 0, Some(4))
    x == Some(none) && first == x && missing == None && a == None && b == x &&
        m.get(0) == Some(Some(4)) && nested(false) == Some(Some(false)) &&
        add_tag(x, "missing") == Ok(("found", none)) && add_tag(none, 5) == Err(5) &&
        traverse(1, |n| int_text(n)) == ("1", Some("1")) && from_body(0) &&
        wrap<int>(1) == wrap(1) && wrap<string>("x") == Some("x")
}
test "layouts" { assert probe() }
"#,
    );
}

#[test]
fn closure_parameters_bound_by_the_caller_can_still_be_generic() {
    run_both_backends(
        "generic_closures",
        r#"
fn find<T>(items: Array<T>, pred: fn(T) -> bool) -> Option<T> {
    for x in items { if pred(x) { return Some(x) } }
    None
}
fn first<T>(items: Array<T>) -> Option<T> { find(items, |x| true) }
test "first" { assert first([true]) == Some(true) }
fn transform<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    var out: Array<B> = []
    for x in xs { out = out.push(f(x)) }
    out
}
fn repeat_items<T>(items: Array<T>) -> Array<T> { transform(items, |x| x) }
fn count<T>(items: Array<T>) -> int {
    let labels = transform(items, |x| "x")
    labels.len()
}
fn optional<T>(items: Array<T>) -> Array<Option<T>> { transform(items, |x| None) }
test "optional" {
    let empty: Option<int> = None
    assert repeat_items([empty, Some(1)]) == [empty, Some(1)]
    assert count([true, false]) == 2
    assert optional([9]) == [empty]
}
"#,
    );
}

#[test]
fn generic_calls_reject_inconsistent_layouts_unbound_closures_and_owners() {
    for (code, source) in [
        ("E0201", "fn wrap<T>(x:T)->Option<T> { Some(x) } fn f()->Option<string> { wrap(1) }"),
        ("E0201", "fn pair<T>(x:T,y:T)->(T,T) { (x,y) } fn f() { let x = pair(1, false) }"),
        ("E0201", "fn same<T>(x:T)->Option<T> { Some(x) } fn f() { let x = same<int>(true) }"),
        ("E0224", "fn check<T>(f:fn(T) -> bool)->bool { true } fn f()->bool { check(|x| true) }"),
        ("E0232", "fn blank<T>()->bool { let x: Option<T> = None; true } fn f()->bool { blank<Connection>() }"),
        ("E0209", "fn head<T>(xs:Array<T>)->Option<T> uses fails { Some(xs[0]) } fn f()->Option<int> { head([1]) }"),
    ] {
        let diagnostic = compile(source).err().expect(source);
        assert_eq!(diagnostic.code, code, "{source}: {}", diagnostic.message);
    }
}

#[test]
fn contracts_are_reported_once_per_source_declaration_even_without_callers() {
    let source = r#"
pub fn unused<T>(x:T) -> Option<T> ensures false { Some(x) }
pub fn wrapped<T>(x:T) -> Option<T> requires true { Some(x) }
pub fn check_both() -> bool { wrapped(5) == Some(5) && wrapped(true) == Some(true) }
pub fn another<T>(x:T) -> (T,T) ensures false { (x,x) }
"#;
    let reports = compile(source).unwrap().verify_contracts();
    let names = reports
        .iter()
        .map(|r| r.function.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["unused", "wrapped", "another"]);
    for report in reports {
        assert_eq!(report.status, "unknown");
        assert_eq!(report.diagnostic.code, "V0002");
        assert!(report.diagnostic.message.contains("generic"));
    }
}

#[test]
fn test_only_instances_stay_out_of_application_modules() {
    let source = r#"
fn paired<T>(x:T) -> (string, T) { ("used by the application", x) }
fn sample<T>(x:T) -> (string, T) { ("used only in tests", x) }
pub fn label() -> string { paired(123).0 }
test "examples" {
    assert sample(5) == ("used only in tests", 5)
    assert label() == "used by the application"
}
"#;
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for opts in [EmitOptions::dev(None), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        assert!(code.contains("used by the application"));
        assert!(!code.contains("used only in tests"));
        support::luau_analyze::check("app_instance", &code);
        let script = format!("local app=(function()\n{code}\nend)()\nprint(app.label())");
        assert_eq!(support::run_lune(&script).trim(), "used by the application");
        let tests = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        assert!(tests.contains("used only in tests"));
        support::run_lune(&tests);
    }
}

#[test]
fn data_bounds_specialize_atom_snapshots_and_preserve_alias_constraints() {
    run_both_backends(
        "atom_data_bounds",
        r#"
type Cell<T> = atom<T>
fn cell<T: data>(v:T) -> Cell<T> uses writes in no_yield { atom(v) }
fn replace<T: data>(s:atom<T>, v:T) -> T uses reads,writes in no_yield {
    let before = s.get()
    s.set(v)
    before
}
fn wrap_cell<T: data>(value:T) -> Option<T> uses reads,writes {
    let state = cell<Option<T>>(None)
    assert replace(state,Some(value)) == None
    state.get()
}
fn nested<T: data>(v:T) -> T uses reads,writes {
    let x = cell(cell(v))
    x.get().get()
}
record Wallet { coins: int }
test "scalar, nominal, nested and optional snapshots" {
    let n:Option<int> = None
    assert wrap_cell(n) == Some(None)
    assert wrap_cell(Wallet { coins:3 }) == Some(Wallet { coins:3 })
    assert nested("a") == "a"
    let source = cell([1,2])
    let output = replace(source,[3])
    assert output == [1,2] && source.get() == [3]
}
"#,
    );
    for src in [
        "fn f<T>(x: atom<T>) {}",
        "fn f<T: data,U>(x: atom<(T,U)>) {}",
        "type Cache<T> = Option<atom<T>> fn a<T: data>(x: Cache<T>) {} fn b<T>(x: Cache<T>) {}",
        "fn f<T: data>(x:T) {} fn g<U>(x:U) { f(x) }",
        "fn f<T: data>(x:T) {} fn h() {} fn g() { f(h) }",
        "fn f<T: data>() {} fn g() { f<Option<fn()>>() }",
        "fn f<T: data>(x:T) {} record Wrap { work: fn() } fn g(v:Wrap) { f(v) }",
        "fn f<T: data>(x:T) {} fn g<U: fn()>(x:U) { f(x) }",
    ] {
        let diag = compile(src)
            .err()
            .unwrap_or_else(|| panic!("accepted {src}"));
        assert_eq!(diag.code, "E0232", "{src}: {diag:?}");
    }
}

#[test]
fn data_bound_has_no_unchecked_polymorphic_module_entry() {
    let source = r#"
pub fn carry<T: data>(x:T) -> T { x }
pub fn concrete(x:int) -> int { carry(x) }
test "wrapper" { assert concrete(7) == 7 }
"#;
    let module = compile(source).unwrap();
    let script = module.emit(EmitTarget::Module, None).unwrap();
    assert!(!script.contains("[\"carry\"] ="), "{script}");
    assert!(script.contains("[\"concrete\"] ="));
    module.run_tests().unwrap();
}

#[test]
fn specialized_connections_transfer_once_and_obey_ordinary_ownership_rules() {
    let source = r#"
type data = int
signal changed: fn(int) uses reads,writes in no_yield;
fn subscribe<T: data>(a: atom<T>, value:T) -> Connection uses writes in no_yield authority(reads,writes) {
    changed.connect(|_| { a.set(value) })
}
fn forward<U: data>(a:atom<U>,v:U) -> Connection uses writes in no_yield authority(reads,writes) {
    subscribe(a,v)
}
pub fn forward_int(a:atom<int>) -> Connection uses writes in no_yield authority(reads,writes) {
    forward(a,7)
}
test "the owner disconnects the specialized signal" {
    let s = Scope.new()
    let count = atom<data>(0)
    let c = forward_int(count)
    s.own(c)
    let name = atom("old")
    let d = subscribe<string>(name,"new")
    s.own(d)
    changed.emit(4)
    assert count.get() == 7 && name.get() == "new"
    dispose(s)
    count.set(0)
    changed.emit(5)
    assert count.get() == 0
}
"#;
    run_both_backends("data_alias_connection", source);
    for (invalid, code) in [("", "E0232"), ("s.own(c) s.own(c)", "E0230")] {
        let diag = compile(&source.replace("s.own(c)", invalid)).err().unwrap();
        assert_eq!(diag.code, code, "{diag:?}");
    }
}

#[test]
fn data_bound_does_not_hide_existing_callable_aliases() {
    for (alias, bound) in [
        ("type data = fn(int) -> int", "data"),
        ("type data<T> = fn(T) -> T", "data<int>"),
    ] {
        run_both_backends(
            "data_callable_alias",
            &format!(
                r#"
{alias}
fn call<F:{bound}>(f:F)->int {{ f(8) }}
test "a callable data alias is still a callable bound" {{ assert call(|x| x+1) == 9 }}
"#
            ),
        );
    }
}

#[test]
fn sort_comparators_keep_their_callable_layout_after_specialization() {
    run_both_backends(
        "generic_sort",
        r#"
pub fn sort_with<T, C: fn(T, T) -> int>(xs: Array<T>, cmp: C) -> Array<T> {
    xs.sort_by(cmp)
}
fn descending(a:int,b:int) -> int { b-a }
test "compare through a callable bound" {
    assert sort_with([3,1,2],|a,b| a-b) == [1,2,3]
    assert sort_with([1,1,3],descending) == [3,1,1]
    assert sort_with(["abc","z"],|a,b| byte_len(a)-byte_len(b)) == ["z","abc"]
}
"#,
    );
}

#[test]
fn tuple_arguments_retain_the_identity_field_on_named_and_inline_callables() {
    run_both_backends(
        "callable_tuple",
        r#"
type Pair<T> = (fn(T)->T,fn(T)->T)
fn combine<T>(pair:Pair<T>,x:T)->T {
    let a=pair.0
    let b=pair.1
    b(a(x))
}
fn plus(x:int)->int {x+1}
fn twice(x:int)->int {x*2}
pub fn probe()->int { combine((plus,twice),2) }
test "opaque identity in nested callable tables" {
    assert probe()==6
    assert combine<int>((twice,|x| x-1),3)==5
}
"#,
    );
}

#[test]
fn inferred_generic_tuples_mix_erased_named_and_fresh_callables() {
    run_both_backends(
        "inferred_callable_tuple",
        r#"
fn zero()->int {1}
fn one()->int {2}
fn pick<T>(c:bool,a:T,b:T)->T { if c {a} else {b} }
pub fn probe(c:bool)->int {
    let a:fn()->int = || 7
    let pair=pick(c,(zero,one),(a,a))
    let swapped=pick(c,(a,a),(one,zero))
    let f=pair.0
    let g=swapped.0
    f()*10+g()
}
test "table fields keep a common opaque identity" {
    assert probe(true)==17 && probe(false)==72
}
"#,
    );
}

#[test]
fn multiline_expressions_at_nested_statement_depth_emit_clean_luau() {
    let source = r#"
fn map(n:int, f:fn(int)->int)->int { f(n) }
pub fn outer(y:Option<int>) {
    match y { Some(n) => { let _ = map(n,|x| x+n) }, None => {}, }
}
pub fn if_let_case(y:Option<int>) {
    if let n = y[] { let _ = map(n, |x| x + n) }
}
pub fn nested_sort_opt(a:bool, b:bool, xs:Array<Option<int>>) -> Array<Option<int>> {
    if a { if b { return xs.sort_by(|x,y| (x[] ?? 0) - (y[] ?? 0)) } }
    xs
}
fn both(f:fn(int)->int,g:fn(int)->int)->int { f(g(2)) }
pub fn nested_call(a:bool,b:bool,c:bool,n:int)->int {
    if a { if b { if c {
        let f:fn(int)->int = |x| x + n
        return both(|x| f(x) - n,|x| x+n)
    } } }
    n
}
"#;
    let module = compile(source).unwrap();
    for opts in [EmitOptions::dev(None), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        support::luau_analyze::check_clean("nested_closure", &code);
    }
}

#[test]
fn multiline_arguments_keep_their_indent_inside_short_wrappers() {
    let source = r#"
record Holder { m:Map<string, fn(int)->int> }
fn apply(a:int, f:fn(int)->int) -> int { f(a) }
fn wrap(f:fn(int)->int) -> Option<fn(int)->int> { Some(f) }

pub fn if_let_closure(n:int) -> int {
    if let f = wrap(|x| x + n)[] { return f(2) }
    0
}
pub fn if_let_sort(xs:Array<Option<int>>) -> int {
    if let v = xs.sort_by(|x, y| (x[] ?? 0) - (y[] ?? 0)).get(0)[] { return v[] ?? 0 }
    0
}
pub fn default_attempt_closure(n:int, opt:Option<int>) -> int {
    apply(opt[], |x| x + n) ?? 0
}
pub fn default_extract_sort(xs:Array<Option<int>>) -> int {
    (xs.sort_by(|x, y| (x[] ?? 0) - (y[] ?? 0)).get(0)[] ?? None)[] ?? 0
}
pub fn if_let_expr_sort(xs:Array<Option<int>>) -> int {
    1 + if let v = xs.sort_by(|x, y| (x[] ?? 0) - (y[] ?? 0)).get(0)[] { v[] ?? 0 } else { 0 }
}
pub fn field_map_set_closure(h:Holder, n:int) -> Holder {
    var cur = h
    cur.m.set("k", |x| x + n)
    cur
}
test "calls in embedded statements preserve values and fallback behavior" {
    assert if_let_closure(5) == 7
    let values:Array<Option<int>> = [Some(9),Some(2)]
    assert if_let_sort(values) == 2 && if_let_sort([]) == 0
    assert default_attempt_closure(7,Some(3)) == 10 && default_attempt_closure(7,None) == 0
    assert default_extract_sort(values) == 2 && default_extract_sort([]) == 0
    assert if_let_expr_sort(values) == 3 && if_let_expr_sort([]) == 1
    let h = field_map_set_closure(Holder { m:Map.new() },7)
    if let f = h.m["k"] { assert f(3) == 10 } else { assert false }
}
"#;
    let module = compile(source).unwrap();
    for opts in [EmitOptions::dev(None), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        let (mapped, _) = module
            .emit_with_sourcemap_options(EmitTarget::Module, opts)
            .unwrap();
        assert_eq!(code, mapped);
        support::luau_analyze::check_clean("inline_closure", &code);
        let tests = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        support::run_lune(&tests);
    }
}
