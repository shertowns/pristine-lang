mod support;

use pristine::{compile, EmitTarget};
use support::{luau_analyze, run_lune};

#[test]
fn math_and_string_builtins_match_between_reference_and_lune() {
    let source = r#"
test "pure integer and float math" {
    assert abs(-42) == 42
    assert abs(0) == 0
    assert abs(-3.5) == 3.5
    assert sign(-9) == -1 && sign(0) == 0 && sign(9) == 1
    assert sign(-0.5) == -1.0 && sign(0.0) == 0.0 && sign(2.5) == 1.0
    assert min(3, 7) == 3 && max(3, 7) == 7
    assert min(-1.5, 2.5) == -1.5 && max(-1.5, 2.5) == 2.5
    assert clamp(15, 0, 10) == 10
    assert clamp(-5, 0, 10) == 0
    assert clamp(5, 0, 10) == 5
    assert clamp(0.25, 0.0, 1.0) == 0.25
    assert clamp(5, 10, 2) == 2

    let p = pi()
    assert p > 3.14 && p < 3.15
    assert abs(cos(0.0) - 1.0) < 1e-12
    assert abs(sin(p / 2.0) - 1.0) < 1e-12
    assert abs(atan(0.0)) < 1e-12
    assert abs(atan2(1.0, 0.0) - p / 2.0) < 1e-12
    assert abs(rad(180.0) - p) < 1e-12

    let w: i32 = low_i32(-5)
    assert i32_to_int(w) == -5
    let wrap: i32 = low_i32(2147483648)
    assert i32_to_int(wrap) == -2147483648
}

test "failable math primitives" {
    assert abs((sqrt[9.0] ?? -1.0) - 3.0) < 1e-12
    assert (sqrt[-1.0] ?? -1.0) == -1.0
    assert abs((exp[0.0] ?? -1.0) - 1.0) < 1e-12
    assert (exp[1000.0] ?? -1.0) == -1.0
    assert abs((ln[1.0] ?? -1.0)) < 1e-12
    assert (ln[0.0] ?? -1.0) == -1.0
    assert (ln[-2.0] ?? -1.0) == -1.0
    assert abs((asin[0.0] ?? -1.0)) < 1e-12
    assert (asin[2.0] ?? -1.0) == -1.0
    assert abs((acos[1.0] ?? -1.0)) < 1e-12
    assert (acos[-2.0] ?? -1.0) == -1.0
    assert abs((tan[0.0] ?? -1.0)) < 1e-12
    assert abs((deg[pi()] ?? -1.0) - 180.0) < 1e-12
    assert abs((lerp[10.0, 20.0, 0.25] ?? -1.0) - 12.5) < 1e-12
}

test "string builtins and utf8 safety" {
    assert ascii_lower("HeLLo 123!") == "hello 123!"
    assert ascii_lower(as_bytes("HeLLo")) == as_bytes("hello")
    assert bool_text(true) == "true" && bool_text(false) == "false"

    assert str_contains("hello.world", ".wor")
    assert !str_contains("hello", "xyz")
    assert starts_with("prefix_item", "prefix")
    assert starts_with("abc", "")
    assert !starts_with("ab", "abc")
    assert ends_with("item_suffix", "suffix")
    assert ends_with("abc", "")
    assert !ends_with("ab", "abc")

    assert str_trim("  \t hello \r\n ") == "hello"
    assert str_trim("   ") == ""

    assert str_slice("abcdef", 1, 4) == "bcd"
    assert str_slice("abcdef", -10, 2) == "ab"
    assert str_slice("abcdef", 4, 2) == ""
    assert str_slice("aé", 0, 2) == "a"
    assert str_slice("aé", 1, 3) == "é"
    assert str_slice("aé", 2, 3) == ""

    let parts = str_split("a.b..c", ".")
    assert parts.len() == 4
    assert (parts[0] ?? "") == "a"
    assert (parts[1] ?? "") == "b"
    assert (parts[2] ?? "x") == ""
    assert (parts[3] ?? "") == "c"
    assert str_join(parts, "-") == "a-b--c"

    let chars = str_split("aé", "")
    assert chars.len() == 2
    assert (chars[0] ?? "") == "a" && (chars[1] ?? "") == "é"

    assert str_replace("a.b.c", ".", "%") == "a%b%c"
    assert str_replace("hello", "", "x") == "hello"
}
"#;

    let module = compile(source).expect("compile math_and_strings");
    module.run_tests().expect("reference tests");

    let luau_module = module.emit(EmitTarget::Module, None).expect("emit module");
    luau_analyze::check("math-strings-module", &luau_module);

    let luau_tests = module.emit(EmitTarget::Tests, None).expect("emit tests");
    luau_analyze::check("math-strings-tests", &luau_tests);
    run_lune(&luau_tests);
}

#[test]
fn nested_numeric_builtins_infer_from_arguments_before_rewriting() {
    support::run_both_backends(
        "nested_math",
        r#"
pub fn scale(v:(number, number)) -> number {
    let magnitude = max(abs(v.0), abs(v.1))
    let signum = sign(min(v.1, 0))
    let boundary = clamp(max(abs(v.0), 0), 0, 2)
    magnitude + signum + boundary
}
pub fn whole(x:int) -> int {
    let a = max(abs(x), 2)
    a
}
test "types from inner calls" {
    assert scale((1.5,-2.5)) == 3.0
    assert whole(-5) == 5
}
"#,
    );
    let issue = compile("fn f(n:number, i:int) -> number { max(abs(n), abs(i)) }");
    assert_eq!(issue.err().unwrap().code, "E0201");
}

#[test]
fn numeric_builtins_infer_from_checked_calls_without_an_annotation() {
    support::run_both_backends(
        "numeric_calls",
        r#"
pub fn higher(a: Vector3, b: Vector3) -> number {
    let depth = max(Engine.z(a), Engine.z(b))
    depth
}
fn identity<T>(value: T) -> T { value }
fn take<T>(value: Option<T>) -> T uses fails { value[] }
test "infer the overload from a call in any position" {
    let a = Engine.vector(-1.5, 0, -0.75)
    let b = Engine.vector(0, 0, 2.5)
    assert higher(a, b) == 2.5
    let x = abs(Engine.x(a))
    let y = min(0, Engine.z(a))
    let z = max(min(0, 1), abs(Engine.z(a)))
    let limit = clamp(-1, -2, Engine.z(a))
    let side = sign(Engine.z(a))
    assert x == 1.5 && y == -0.75 && z == 0.75 && limit == -1.0 && side == -1.0
    let offset = max(1 + Engine.z(a), 0)
    let branch = max(0, if true { Engine.z(b) } else { Engine.z(a) })
    assert offset == 0.25 && branch == 2.5
    let cell = atom(0.25)
    let times: fn(number) -> number = |n| n * 1.5
    let via_atom = max(min(0, 1), abs(cell.get()))
    let via_fn = max(-1, times(3))
    let explicit = max(0, identity<number>(2))
    let inferred = max(identity(2.5), 1)
    let whole = max(take[None] ?? 2, 0)
    let before = max(take[None] ?? 2, Engine.z(a))
    let after = max(Engine.z(b), take[None] ?? 2)
    assert via_atom == 0.25 && via_fn == 4.5 && explicit == 2.0
    assert inferred == 2.5 && to_number(whole) == 2.0
    assert before == 2.0 && after == 2.5
}
"#,
    );
    for (source, code) in [
        (
            "fn f(a: Vector3, i: int) { let d = max(Engine.z(a), i) }",
            "E0201",
        ),
        (
            "fn f(a: Vector3) { let d: int = max(0, Engine.z(a)) }",
            "E0201",
        ),
        ("fn f() { let d = abs(Engine.clock()) }", "E0222"),
        ("fn f() { let d = sign(Engine.x()) }", "E0205"),
    ] {
        assert_eq!(compile(source).err().expect(source).code, code, "{source}");
    }
}
