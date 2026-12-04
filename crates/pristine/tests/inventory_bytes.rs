#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};
use std::{fs, path::Path, process::Command};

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
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let run = Command::new(lune)
        .args(["run", "driver.luau"])
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );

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
