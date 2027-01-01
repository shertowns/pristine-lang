mod support;

use pristine::project::compile_input;
use pristine::{compile, EmitTarget, Value};
use std::fs;
use support::luau_analyze;

#[test]
fn leading_minus_explains_a_binding_used_in_its_own_initializer() {
    let source = "fn offset(a: number, b: number) -> number {\n    let edge = min(a, b)\n    -min(edge, 0.0)\n}";
    for text in [
        source.to_owned(),
        source
            .replace("let edge", "var edge: number")
            .replace(")\n    -", ") // bound\r\n    -"),
        "fn f(edges: int) -> int { let edge = edges\n -edge + 1 }".to_owned(),
    ] {
        let d = compile(&text).err().expect(&text);
        assert_eq!(d.code, "E0204");
        assert_eq!(d.span.start, text.rfind("edge").unwrap());
        assert_eq!(&text[d.span.start..d.span.end], "edge");
        assert!(d.message.contains("unknown binding 'edge'"));
        assert!(d.message.contains("subtraction"), "{}", d.message);
        assert!(d.message.contains("return -"), "{}", d.message);
        assert!(!d.message.contains("did you mean"));
    }

    for expr in [
        "a - edge",
        "a -\nedge",
        "a\n -other",
        "a\n +edge",
        "a +\n -edge",
        "(a\n -edge)",
        "min(a\n -edge, 0)",
        "edge\n -a",
    ] {
        let d = compile(&format!("fn f(a: int) -> int {{ let edge = {expr} }}"))
            .err()
            .expect(expr);
        assert_eq!(d.code, "E0204", "{expr}");
        assert!(!d.message.contains("return -"), "{expr}");
    }
    for body in [
        "let edge = a\nreturn -edge",
        "let edge = a;\n-edge",
        "let edge = 0\n-a\nedge",
    ] {
        let m = compile(&format!("pub fn f(a: int) -> int {{ {body} }}")).unwrap();
        assert_eq!(m.run("f", &[Value::Int(3)]).unwrap(), Value::Int(-3));
    }
}

#[test]
fn newline_before_tuple_array_and_block_match_arms_parse_cleanly() {
    let source = r#"
fn get_val(x: int) -> int { x + 1 }

pub fn tuple_after_call(a: int, b: int) -> (int, int) {
    let x = get_val(a)
    (x, b)
}

pub fn array_after_ident(a: int) -> Array<int> {
    let x = a
    [x, x + 1]
}

pub fn multiline_chain() -> Array<int> {
    [1]
        .push(2)
        .push(3)
}

pub fn block_match_without_comma(opt: Option<int>) -> int {
    match opt {
        Some(v) => {
            let doubled = v * 2
            doubled
        }
        None => 0
    }
}

test "parser ergonomics" {
    let pair = tuple_after_call(4, 9)
    assert pair.0 == 5 && pair.1 == 9
    assert array_after_ident(7) == [7, 8]
    assert multiline_chain() == [1, 2, 3]
    assert block_match_without_comma(Some(6)) == 12
    assert block_match_without_comma(None) == 0
}
"#;
    let module = compile(source).expect("compile parser ergonomics");
    module.run_tests().expect("reference parser ergonomics");
    let luau = module.emit(EmitTarget::Module, None).expect("emit");
    luau_analyze::check("parser-ergonomics", &luau);
}

#[test]
fn mod_submodules_keep_duplicate_private_helpers_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"hygiene\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/a.pr"),
        "fn helper(x: int) -> int { x + 10 }\npub fn from_a(x: int) -> int { helper(x) }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/b.pr"),
        "fn helper(x: int) -> int { x * 3 }\npub fn from_b(x: int) -> int { helper(x) }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "mod a;\nmod b;\npub fn combined(x: int) -> int { from_a(x) + from_b(x) }\ntest \"isolated helpers\" { assert combined(2) == 18 }\n",
    )
    .unwrap();

    let module = compile_input(root).unwrap_or_else(|e| match e {
        pristine::project::InputError::Source(d) => panic!("{}: {}", d.code, d.message),
        pristine::project::InputError::Verification(r) => panic!("{}", r.diagnostic.message),
        pristine::project::InputError::Load(m) => panic!("{m}"),
    });
    assert_eq!(
        module.run("combined", &[Value::Int(2)]).unwrap(),
        Value::Int(18)
    );
    module.run_tests().expect("reference hygiene test");
    let luau = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("mod-hygiene", &luau);

    // Calling ambiguous private `helper` from lib.pr is cleanly rejected with E0202.
    fs::write(
        root.join("src/lib.pr"),
        "mod a;\nmod b;\npub fn bad(x: int) -> int { helper(x) }\n",
    )
    .unwrap();
    let err = compile_input(root).err().unwrap();
    match err {
        pristine::project::InputError::Source(d) => {
            assert_eq!(d.code, "E0202");
            assert!(
                d.message.contains("ambiguous private function"),
                "{}",
                d.message
            );
        }
        _ => panic!("expected source diagnostic"),
    }
}

#[test]
fn z3_verify_proves_and_refutes_var_if_for_range_and_int_math() {
    let source = r#"
record Stats { hp: int, max_hp: int }

pub fn bonus_tier(score: int) -> int
    requires score >= 0 && score <= 1000
    ensures result >= 1 && result <= 3
{
    var tier = 1
    if score >= 500 {
        tier = 3
    } else if score >= 100 {
        tier = 2
    }
    tier
}

pub fn add_five_steps(base: int) -> int
    requires base >= 0 && base <= 100
    ensures result == base + 10
{
    var acc = base
    for i in range(0, 5) {
        acc = acc + i
    }
    acc
}

pub fn clamp_health(hp: int, max_hp: int) -> int
    requires max_hp >= 0 && max_hp <= 1000 && hp >= -1000 && hp <= 2000
    ensures result >= 0 && result <= max_hp
{
    clamp(hp, 0, max_hp)
}

pub fn apply_damage(s: Stats, dmg: int) -> Stats
    requires s.hp >= 0 && s.max_hp >= s.hp && s.max_hp <= 1000 && dmg >= 0 && dmg <= 1000
    ensures result.hp >= 0 && result.hp <= s.hp
{
    var next = s
    if dmg > 0 {
        next.hp = max(0, next.hp - dmg)
    }
    next
}
"#;
    let module = compile(source).expect("compile verified functions");
    let reports = module.verify_contracts();
    assert_eq!(reports.len(), 4);
    for r in &reports {
        assert_eq!(
            r.status, "proved",
            "expected '{}' to prove, got {} ({})",
            r.function, r.status, r.diagnostic.message
        );
    }

    // Also verify a buggy imperative function is refuted with a concrete counterexample!
    let buggy = r#"
pub fn bad_tier(score: int) -> int
    requires score >= 0 && score <= 1000
    ensures result >= 2
{
    var tier = 1
    if score >= 500 {
        tier = 3
    }
    tier
}
"#;
    let bad_mod = compile(buggy).expect("compile buggy");
    let bad_reports = bad_mod.verify_contracts();
    assert_eq!(bad_reports.len(), 1);
    assert_eq!(bad_reports[0].status, "refuted");
}

#[test]
fn tuple_destructuring_semicolon_free_match_and_to_number_work_across_backends() {
    let source = r#"
enum Item {
    Num(v: int),
    Skip,
}

fn stats(x: int, y: int) -> (int, int, string) {
    (x + y, x * y, "ok")
}

pub fn destructure_and_match(xs: Array<Item>) -> number in frame {
    var total = 0
    for item in xs {
        let (sum, _, label) = stats(total, 1)
        assert byte_len(label) == 2
        match item {
            Item.Num(v) => { total = sum + v }
            Item.Skip => { total = total + 0 }
        }
    }
    let (a, b) = (total, 2)
    to_number(a) + to_number(b) * 0.5
}

pub fn exact_ratio(n: int) -> number
    requires n >= 0 && n <= 100
    ensures result >= 0.0 && result <= 100.0
{
    to_number(n)
}

test "step 4 ergonomics" {
    assert destructure_and_match([Item.Num(4), Item.Skip, Item.Num(6)]) == 13.0
    assert exact_ratio(42) == 42.0
}
"#;
    let module = compile(source).expect("compile step 4");
    module.run_tests().expect("reference step 4");
    let reports = module.verify_contracts();
    assert_eq!(reports.len(), 1);
    assert_eq!(
        reports[0].status, "proved",
        "{}",
        reports[0].diagnostic.message
    );
    let luau = module.emit(EmitTarget::Module, None).expect("emit step 4");
    luau_analyze::check("step4-ergonomics", &luau);

    // Parity on Lune O0/O2.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("erg.pr");
    fs::write(&file, source).unwrap();
    for opt in ["0", "2"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args([
                "test",
                file.to_str().unwrap(),
                "--backend",
                "lune",
                "--optimize",
                opt,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "O{opt}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Error cases for tuple destructuring.
    for (bad, expected) in [
        ("fn f() { let (a, b) = 42 }", "tuple"),
        ("fn f() { let (a, b) = (1, 2, 3) }", "3 element"),
        ("fn f() { let (a, a) = (1, 2) }", "duplicate"),
        ("fn f() { var (a, b) = (1, 2) }", "use let"),
    ] {
        let err = compile(bad).err().expect(bad);
        assert!(err.message.contains(expected), "{bad}: {}", err.message);
    }
}

#[test]
fn grouped_use_imports_resolve_functions_types_and_remotes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("shared/src")).unwrap();
    fs::create_dir_all(root.join("app/src")).unwrap();
    fs::write(
        root.join("shared/pristine.toml"),
        "[crate]\nname = \"my-shared\"\nversion = \"0.1.0\"\nrealm = \"shared\"\ncapabilities = [\"remotes\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("shared/src/lib.pr"),
        r#"
pub type Score = int;
pub remote Ping {
    request: { seq: int },
    limits: { depth: 4, elements: 8, bytes: 128, rate: 10 per 1 s },
}
pub fn add(a: Score, b: Score) -> Score { a + b }
pub fn mul(a: Score, b: Score) -> Score { a * b }
"#,
    )
    .unwrap();
    fs::write(
        root.join("app/pristine.toml"),
        "[crate]\nname = \"app\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"writes\", \"remotes\"]\n[dependencies]\n\"my-shared\" = { path = \"../shared\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("app/src/lib.pr"),
        r#"
use "my-shared"::{Score, Ping, add, mul,};

pub fn compute(x: Score) -> Score {
    mul(add(x, 2), 3)
}

pub fn send_ping(seq: int) uses writes, io(remotes) in no_yield {
    Ping.send(Ping.Request { seq })
}

test "grouped use" {
    assert compute(4) == 18
}
"#,
    )
    .unwrap();
    let module = compile_input(&root.join("app")).unwrap_or_else(|e| match e {
        pristine::project::InputError::Source(d) => panic!("{}: {}", d.code, d.message),
        pristine::project::InputError::Verification(r) => panic!("{}", r.diagnostic.message),
        pristine::project::InputError::Load(m) => panic!("{m}"),
    });
    module.run_tests().expect("grouped use tests");
    let luau = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("grouped-use", &luau);

    // Empty grouped import rejected cleanly.
    fs::write(root.join("app/src/lib.pr"), "use \"my-shared\"::{};\n").unwrap();
    assert!(compile_input(&root.join("app")).is_err());
}

#[test]
fn multi_param_generics_and_higher_order_functions_work_across_backends() {
    let source = r#"
type Pair<A, B> = (A, B);
type Lookup<K, V> = Map<K, Option<V>>;
type DensePair<A, B> = (Array<A>, Array<B>);

fn map<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    var out: Array<B> = []
    for x in xs {
        out = out.push(f(x))
    }
    out
}

fn fold<A, B>(xs: Array<A>, init: B, step: fn(B, A) -> B) -> B {
    var acc = init
    for x in xs {
        acc = step(acc, x)
    }
    acc
}

fn compose_apply<A, B, C>(x: A, f: fn(A) -> B, g: fn(B) -> C) -> C {
    g(f(x))
}

fn apply_bound<A, B, F: fn(A) -> B>(x: A, f: F) -> B {
    f(x)
}

fn to_label(n: int) -> string {
    if n > 0 { "pos" } else { "zero" }
}

fn str_len(s: string) -> int {
    byte_len(s)
}

fn add_len(acc: int, s: string) -> int {
    acc + byte_len(s)
}

pub fn run_generics() -> Pair<int, string> {
    let labels = map([1, 0, 5], to_label)
    let explicit = map<int, string>([2, 0], to_label)
    let total = fold(labels, 0, add_len) + fold(explicit, 0, add_len)
    let composed = compose_apply(7, to_label, str_len)
    let bounded = apply_bound(0, to_label)
    var table: Lookup<string, int> = Map.new()
    table["a"] = Some(total + composed)
    let pair: DensePair<int, string> = ([1, 2], ["x"])
    let sum = match table.get("a") {
        Some(inner) => match inner { Some(v) => v + pair.0.len() + pair.1.len(), None => 0 },
        None => 0,
    }
    (sum, bounded)
}

test "multi-param generics" {
    let (n, label) = run_generics()
    // labels = ["pos", "zero", "pos"] -> 3+4+3 = 10
    // explicit = ["pos", "zero"] -> 3+4 = 7
    // composed = 3, pair lens = 2 + 1 = 3 -> 10 + 7 + 3 + 3 = 23
    assert n == 23
    assert label == "zero"
}
"#;
    let module = compile(source).expect("compile multi-param generics");
    module.run_tests().expect("reference multi-param generics");
    let luau = module
        .emit(EmitTarget::Module, None)
        .expect("emit multi-param generics");
    luau_analyze::check("multi-param-generics", &luau);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("gen.pr");
    fs::write(&file, source).unwrap();
    for opt in ["0", "2"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args([
                "test",
                file.to_str().unwrap(),
                "--backend",
                "lune",
                "--optimize",
                opt,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "O{opt}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Dense optional arrays via aliases and generic higher-order functions now compile and run.
    for ok in [
        "type DensePair<A, B> = (Array<A>, Array<B>); pub fn f(p: DensePair<Option<int>, int>) -> int { p.0.len() + p.1.len() }",
        "fn map<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> { var o: Array<B> = [] for x in xs { o = o.push(f(x)) } o } fn opt(x: int) -> Option<int> { if x > 0 { Some(x) } else { None } } pub fn f() -> Array<Option<int>> { map([1, 0, 2], opt) }",
    ] {
        compile(ok).expect(ok);
    }

    // Error cases: wrong alias arity, wrong explicit call arity.
    for (bad, code) in [
        ("type Pair<A, B> = (A, B); fn f(p: Pair<int>) {}", "E0201"),
        (
            "fn id2<A, B>(a: A, b: B) -> A { a } fn f() -> int { id2<int>(1, 2) }",
            "E0201",
        ),
    ] {
        let err = compile(bad).err().expect(bad);
        assert_eq!(err.code, code, "{bad}: {}", err.message);
    }
}

#[test]
fn relaxed_engine_clone_arms_allow_statements_and_stay_unwind_safe() {
    let source = r#"
pub fn clone_and_configure(tpl: Folder, parent: Folder, title: string) -> Option<Instance> uses reads, writes {
    match Engine.clone(tpl) {
        Some(o) => {
            let target = parent
            let label = title
            let inst = parent_to(o, target)
            inst.setName(label)
            Some(inst)
        }
        None => None
    }
}

pub fn clone_dispose_with_statements(tpl: Folder) -> int uses reads, writes {
    var count = 0
    match Engine.clone(tpl) {
        Some(o) => {
            count = count + 1
            Engine.dispose(o)
            count = count + 10
        }
        None => {}
    }
    count
}

pub fn clone_unwind_before_consume(tpl: Folder, parent: Folder) -> Instance uses reads, writes {
    match Engine.clone(tpl) {
        Some(o) => {
            assert false
            parent_to(o, parent)
        }
        None => Engine.asInstance(parent)
    }
}
"#;
    let module = compile(source).expect("compile relaxed clone");
    let luau = module
        .emit(EmitTarget::Module, None)
        .expect("emit relaxed clone");
    luau_analyze::check("relaxed-clone", &luau);

    let tpl = Value::Engine(pristine::ModelInstance::new(
        "Folder",
        "tpl",
        vec![],
        false,
        true,
    ));
    let root = Value::Engine(pristine::ModelInstance::new(
        "Folder",
        "root",
        vec![],
        false,
        false,
    ));

    let configured = module
        .run(
            "clone_and_configure",
            &[tpl.clone(), root.clone(), Value::String("Boss".into())],
        )
        .unwrap();
    assert!(configured.to_string().starts_with("Some("), "{configured}");
    assert_eq!(
        module
            .run("clone_dispose_with_statements", std::slice::from_ref(&tpl))
            .unwrap(),
        Value::Int(11)
    );
    assert!(module
        .run("clone_unwind_before_consume", &[tpl, root])
        .is_err());

    let counts = module.resource_counts()["OwnedInstance"];
    assert_eq!(counts.acquired, 3);
    assert_eq!(counts.transferred, 1);
    assert_eq!(
        counts.released, 2,
        "unwind before parent_to must still dispose OwnedInstance"
    );

    // Negative cases must still be rejected.
    for bad in [
        "fn f(h: Folder) -> Instance uses reads, writes { match Engine.clone(h) { Some(o) => { let leak = o parent_to(o, h) }, None => Engine.asInstance(h) } }",
        "fn f(h: Folder, flag: bool) uses reads, writes { match Engine.clone(h) { Some(o) => { if flag { Engine.dispose(o) } }, None => {} } }",
        "fn f(h: Folder) uses reads, writes { for i in range(0, 2) { match Engine.clone(h) { Some(o) => { if i == 0 { break } Engine.dispose(o) }, None => {} } } }",
    ] {
        assert!(compile(bad).is_err(), "expected rejection: {bad}");
    }
}

#[test]
fn relaxed_channel_matches_and_expressions_work_for_copyable_and_token_channels() {
    let source = r#"
resource record Lease { async close() uses yields {} }

pub fn oneshot_match_expr() -> int uses writes in no_yield {
    let (tx, rx) = oneshot<int>()
    let sent = match tx.send(42) {
        Ok(_) => 10,
        Err(v) => v,
    }
    var got = 0
    got = match rx.finish() {
        Some(v) => v,
        None => 0,
    }
    sent + got
}

pub fn channel_receive_match() -> int uses writes, yields {
    let (tx, rx) = channel<int>()
    let _ = tx.send(19)
    let first = match rx.receive() {
        Some(v) => v,
        None => 0,
    }
    let drained = rx.finish()
    var rest = 0
    for item in drained {
        rest = rest + item
    }
    first + rest
}

pub fn token_oneshot_value_match() -> int uses writes, yields {
    let (tx, rx) = oneshot<Lease>()
    let lease = Lease.new()
    let send_score = match tx.send(lease) {
        Ok(_) => 100,
        Err(t) => {
            close(t)
            0
        }
    }
    let recv_score = match rx.finish() {
        Some(t) => {
            close(t)
            23
        }
        None => 0,
    }
    send_score + recv_score
}

test "relaxed channels" {
    assert oneshot_match_expr() == 52
    assert channel_receive_match() == 19
    assert token_oneshot_value_match() == 123
}
"#;
    let module = compile(source).expect("compile relaxed channels");
    module.run_tests().expect("reference relaxed channels");
    let lease = module.resource_counts().values().next().copied().unwrap();
    assert_eq!((lease.acquired, lease.released), (1, 1));

    let luau = module
        .emit(EmitTarget::Module, None)
        .expect("emit relaxed channels");
    luau_analyze::check("relaxed-channels", &luau);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ch.pr");
    fs::write(&file, source).unwrap();
    for opt in ["0", "2"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args([
                "test",
                file.to_str().unwrap(),
                "--backend",
                "lune",
                "--optimize",
                opt,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "O{opt}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Affine safety must still hold: double-consuming or short-circuiting oneshot send is rejected.
    for bad in [
        "fn f() uses writes in no_yield { let (tx, rx) = oneshot<int>() match tx.send(1) { Ok(_) => { let _ = tx.send(2) }, Err(_) => {} } let _ = rx.finish() }",
        "fn f(flag: bool) -> bool uses writes in no_yield { let (tx, rx) = oneshot<int>() let b = flag && match tx.send(1) { Ok(_) => true, Err(_) => false } let _ = rx.finish() b }",
    ] {
        assert!(compile(bad).is_err(), "expected rejection: {bad}");
    }
}
