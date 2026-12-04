#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, Value, MAX_INT};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const SOURCE: &str = include_str!("fixtures/numeric.pr");

#[test]
fn typed_literals_calls_and_guards() {
    let module = compile(SOURCE).unwrap();
    module.run_tests().unwrap();
    assert_eq!(module.run("product", &[]).unwrap(), Value::U32(1));
    assert_eq!(
        module.run("signed", &[Value::I32(i32::MAX)]).unwrap(),
        Value::I32(i32::MIN)
    );
    assert_eq!(
        module
            .run("ratio", &[Value::Int(3), Value::Int(2)])
            .unwrap(),
        Value::Number(1.5)
    );
    for (name, args, code) in [
        ("times_three", vec![Value::Int(3002399751580331)], "R0001"),
        ("twice", vec![Value::Number(f64::MAX)], "R0001"),
        (
            "quotient",
            vec![Value::Number(f64::MAX), Value::Number(0.5)],
            "R0001",
        ),
        ("twice", vec![Value::Number(f64::NAN)], "E0301"),
        ("scientific", vec![Value::Number(f64::INFINITY)], "E0301"),
        (
            "fixed",
            vec![Value::Number(f64::NAN), Value::Int(2)],
            "E0301",
        ),
        ("times_three", vec![Value::Int(MAX_INT + 1)], "E0301"),
        ("signed", vec![Value::U32(0)], "E0301"),
    ] {
        assert_eq!(module.run(name, &args).unwrap_err().code, code);
    }
    for (src, code) in [
        ("fn f()->i32 { 2147483648 }", "E0101"),
        ("fn f()->i32 { -2147483649 }", "E0101"),
        ("fn f()->u32 { 0x100000000 }", "E0101"),
        ("fn f()->u32 { -1 }", "E0101"),
        ("fn f()->number { 1e309 }", "E0101"),
        ("fn f()->int { 0x20000000000000 }", "E0101"),
        ("fn f(x:int)->number { x }", "E0201"),
        ("fn f(x:i32,y:u32)->bool { x == y }", "E0201"),
        (
            "fn f(x:number)->bool { true } fn g(x:int)->bool { f(x) }",
            "E0201",
        ),
        ("fn f(x:number)->number { 1 / x }", "E0207"),
        (
            "fn f(x:number,y:number)->number { if x != 0 { 1 / y } else { 0 } }",
            "E0207",
        ),
        ("fn f()->number { 1 / -0.0 }", "E0207"),
        ("fn f()->string { number_text[1] }", "E0209"),
        (r#"fn f()->string { format_fixed[1, 2.0] ?? "" }"#, "E0201"),
        ("fn f()->number { parse_number[1] ?? 2 }", "E0201"),
        ("fn f()->number { pow[1] ?? 2 }", "E0205"),
        ("fn f(x:int)->int { div_floor[x,2] }", "E0209"),
    ] {
        assert_eq!(compile(src).err().unwrap().code, code, "{src}");
    }
    let guard = compile("fn f(x:number)->bool { x == 0 || 1 / x > 0 }").unwrap();
    assert_eq!(
        guard.run("f", &[Value::Number(-0.0)]).unwrap(),
        Value::Bool(true)
    );
    let minimal = compile("pub fn f()->u32 { 1 }")
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    assert!(!minimal.contains("local numeric"));
    let product = compile("pub fn f()->u32 { 2*2 }")
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    assert!(product.contains("function numeric.u32_mul"));
    assert!(!product.contains("function numeric.u32_add"));
}

#[test]
fn exported_numeric_boundaries_at_each_optimization_level() {
    let module = compile(SOURCE).unwrap();
    let source = module.emit(EmitTarget::Module, None).unwrap();
    let tests = module.emit(EmitTarget::Tests, None).unwrap();
    luau_analyze::check("numeric-exports", &source);
    luau_analyze::check("numeric-tests", &tests);
    let extreme_fixed = format!("{:.17}", -f64::MAX);
    assert_eq!(extreme_fixed.len(), 328);
    assert_eq!(
        module
            .run("fixed", &[Value::Number(-f64::MAX), Value::Int(17)])
            .unwrap(),
        Value::String(extreme_fixed.clone())
    );
    let runner = format!(
        r#"
local luau = require("@lune/luau")
for level = 0, 2 do
    local config = {{optimizationLevel = level}}
    luau.load(luau.compile([==[{tests}]==], config))()
    local m = luau.load(luau.compile([==[{source}]==], config))()
    local function rejects(code, f, ...)
        local ok, err = pcall(f, ...)
        assert(not ok and string.find(tostring(err), code, 1, true), tostring(err))
    end
    rejects("R0001", m.times_three, 3002399751580331)
    rejects("R0001", m.twice, 1.7976931348623157e308)
    rejects("R0001", m.quotient, 1.7976931348623157e308, 0.5)
    rejects("E0301", m.signed, 2147483648)
    rejects("E0301", m.signed, 1.5)
    rejects("E0301", m.ratio, 9007199254740992, 1)
    rejects("E0301", m.twice, 0/0)
    rejects("E0301", m.twice, math.huge)
    rejects("E0301", m.scientific, math.huge)
    rejects("E0301", m.fixed, 0/0, 2)
    assert(m.fixed(-1.7976931348623157e308, 17) == "{extreme_fixed}")
    assert(m.parsed(string.rep("1", 4096) .. "x") == 42)
    assert(m.parsed("1" .. string.char(0) .. "2") == 42)
    assert(1/m.quotient(-0.0, 2) == -math.huge)
    assert(1/m.ratio(-0.0, 2) == math.huge)
end
"#
    );
    let mut child =
        Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
            .args(["run", "-"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(runner.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn cli_arguments_and_literal_rejections_precede_execution() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("numeric.pr");
    std::fs::write(&fixture, SOURCE).unwrap();
    let bad = dir.path().join("bad.pr");
    std::fs::write(&bad, "pub fn bad()->u32 { 0x100000000 }").unwrap();
    for level in [None, Some("0"), Some("1"), Some("2")] {
        for (src, args, expected) in [
            (&fixture, vec!["quotient", "3e0", "2"], Ok("1.5")),
            (&fixture, vec!["identity", "0xffffffff"], Ok("4294967295")),
            (&fixture, vec!["identity", "4294967296"], Err("E0301")),
            (&fixture, vec!["twice", "NaN"], Err("E0301")),
            (&bad, vec!["bad"], Err("E0101")),
        ] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
            cmd.arg("run").arg(src).args(args);
            if let Some(level) = level {
                cmd.args(["--backend", "lune", "--optimize", level]);
            }
            let out = cmd.output().unwrap();
            match expected {
                Ok(value) => {
                    assert!(
                        out.status.success(),
                        "{}",
                        String::from_utf8_lossy(&out.stderr)
                    );
                    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), value);
                }
                Err(code) => {
                    assert!(!out.status.success());
                    assert!(String::from_utf8_lossy(&out.stderr).contains(code));
                }
            }
        }
    }
}

#[test]
fn word_operator_types_and_grammar() {
    compile(
        "fn keep<T>(x:T)->T { x }
         fn nested()->Option<Option<u32>> { let x:Option<Option<u32>>=None
             keep<Option<Option<u32>>>(x) }
         fn update(a:atom<u32>) uses writes { a.update(|n| n | 1) }",
    )
    .unwrap();
    for (source, code, token) in [
        ("fn f(a:i32,b:u32)->i32 { a ^ b }", "E0201", "b"),
        ("fn f(a:u32,b:i32)->u32 { a & b }", "E0201", "b"),
        ("fn f(a:int)->int { a | 1 }", "E0201", "a"),
        ("fn f(a:bool)->bool { ~a }", "E0201", "a"),
        ("fn f(a:number)->number { a >> 1 }", "E0201", "a"),
        ("fn f(a:u32,b:u32)->u32 { a << b }", "E0201", "b"),
        ("fn f(a:i32)->i32 { a >> 1.5 }", "E0201", "1.5"),
        ("fn f(a:u32)->u32 { a > > 1 }", "E0002", ">"),
        ("fn f(a:u32)->u32 { a << }", "E0002", "}"),
    ] {
        let diagnostic = compile(source).err().unwrap();
        assert_eq!(diagnostic.code, code, "{source}");
        assert_eq!(
            &source[diagnostic.span.start..diagnostic.span.end],
            token,
            "{source}"
        );
    }
}

#[test]
fn verifier_reports_unsupported_word_operations() {
    use pristine::verify::{verify, Contract, Outcome};
    let module = compile("fn bits()->bool { let x:u32 = 1; ~x << 1 == 0 }").unwrap();
    assert!(matches!(
        verify(&module, "bits", Contract::default()),
        Outcome::Unknown(_)
    ));
}

#[test]
fn scanner_matches_game_hashes_and_wraps_safe_integer_counters() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/scanner-hash.pr");
    let source = include_str!("../../../examples/scanner-hash.pr");
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    for level in ["0", "1", "2"] {
        let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("test")
            .arg(&path)
            .args(["--backend", "lune", "--optimize", level])
            .output()
            .unwrap();
        assert!(run.status.success(), "Lune at O{level}: {run:?}");
        assert!(String::from_utf8_lossy(&run.stdout).contains("2 tests passed"));
    }
    let api = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("scanner-hash", &api);
    for source in [
        "fn f(x:number)->u32 { low_u32(x) }",
        "fn f(x:i32)->int { u32_to_int(x) }",
    ] {
        assert_eq!(compile(source).err().unwrap().code, "E0201");
    }
}
