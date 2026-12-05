#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};
use std::io::Write;
use std::process::{Command, Stdio};

fn run_lune(script: &str) {
    let lune = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/.bin/lune");
    let mut child = Command::new(&lune)
        .args(["run", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lune");
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "Lune failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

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
