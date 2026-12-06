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
