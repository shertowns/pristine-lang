mod support;

use pristine::{compile, EmitTarget, Value};
use std::fs;
use support::luau_analyze;

#[test]
fn inventory_bytes_match_native_luau_on_both_backends() {
    let module = compile(include_str!("fixtures/inventory_bytes.pr")).unwrap();
    let exports = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("inventory_bytes", &exports);
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("module.luau"), exports).unwrap();
    fs::write(
        temp.path().join("driver.luau"),
        include_str!("fixtures/inventory_bytes.luau"),
    )
    .unwrap();
    support::run_lune_in(temp.path(), "driver.luau", &[]);

    let cases = fs::read_to_string(temp.path().join("cases.tsv")).unwrap();
    assert!(!cases.is_empty());
    for line in cases.lines() {
        let mut fields = line.split('\t');
        let name = fields.next().unwrap();
        let expected = fields.next().unwrap();
        let args = fields.map(str::to_owned).collect::<Vec<_>>();
        let args = module.parse_args(name, &args).unwrap();
        assert_eq!(
            module.run(name, &args).unwrap().to_string(),
            expected,
            "{line}"
        );
    }
}

#[test]
fn byte_operations_reject_wrong_types_and_arity() {
    for (expression, result, code) in [
        ("ascii_lower(s)", "bytes", "E0201"),
        ("bytes_trim(s)", "bytes", "E0201"),
        ("bytes_contains(s,b)", "bool", "E0201"),
        ("bytes_contains(b,s)", "bool", "E0201"),
        ("ascii_lower(b)", "string", "E0201"),
        ("bytes_trim(b)", "string", "E0201"),
        ("ascii_lower()", "bytes", "E0205"),
        ("ascii_lower(b,b)", "bytes", "E0205"),
        ("bytes_trim()", "bytes", "E0205"),
        ("bytes_trim(b,b)", "bytes", "E0205"),
        ("bytes_contains(b)", "bool", "E0205"),
        ("bytes_contains(b,b,b)", "bool", "E0205"),
    ] {
        let source = format!("fn bad(b:bytes, s:string) -> {result} {{ {expression} }}");
        assert_eq!(
            compile(&source).err().expect(&source).code,
            code,
            "{source}"
        );
    }
    for op in ["<", "<=", ">", ">=", "==", "!="] {
        for (lhs, rhs) in [("s", "b"), ("b", "s")] {
            let source = format!("fn bad(b:bytes, s:string) -> bool {{ {lhs} {op} {rhs} }}");
            assert_eq!(
                compile(&source).err().expect(&source).code,
                "E0201",
                "{source}"
            );
        }
    }
}

#[test]
fn raw_bytes_stay_distinct_from_text_on_both_cli_backends() {
    let source = "pub fn key(asset: bytes) -> bytes { bytes_concat(asset, as_bytes(\"|0\")) }";
    let module = compile(source).unwrap();
    assert_eq!(
        module.run("key", &[Value::Bytes(vec![255, 0])]).unwrap(),
        Value::Bytes(vec![255, 0, 124, 48])
    );
    assert!(compile("fn bad(b: bytes) -> string { b }").is_err());
    assert!(compile("fn bad(s: string) -> bytes { s }").is_err());
    for name in ["0x0", "0xfg", "text"] {
        assert!(module.parse_args("key", &[name.into()]).is_err());
    }
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("key.pr"), source).unwrap();
    for backend in ["reference", "lune"] {
        let stdout = support::assert_ok(support::cli_in(
            temp.path(),
            &["run", "key.pr", "key", "0xff000a", "--backend", backend],
        ));
        assert_eq!(stdout.trim(), "0xff000a7c30");
    }
}
