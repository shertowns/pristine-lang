#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::project::compile_input;
use pristine::{compile, EmitTarget, Value};
use std::fs;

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
            assert!(d.message.contains("ambiguous private function"), "{}", d.message);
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
    assert_eq!(reports[0].status, "proved", "{}", reports[0].diagnostic.message);
    let luau = module.emit(EmitTarget::Module, None).expect("emit step 4");
    luau_analyze::check("step4-ergonomics", &luau);

    // Parity on Lune O0/O2.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("erg.pr");
    fs::write(&file, source).unwrap();
    for opt in ["0", "2"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["test", file.to_str().unwrap(), "--backend", "lune", "--optimize", opt])
            .output()
            .unwrap();
        assert!(out.status.success(), "O{opt}: {}", String::from_utf8_lossy(&out.stderr));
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
