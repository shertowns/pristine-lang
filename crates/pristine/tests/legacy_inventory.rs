#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget, Value};
use std::{fs, path::Path, process::Command};

#[test]
fn binary_inventory_migration() {
    let source = include_str!("../../../examples/legacy-inventory/migration.pr");
    let module = compile(source).unwrap();
    module.run_tests().unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    luau_analyze::check("legacy_inventory", &code);
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("module.luau"), code).unwrap();
    fs::write(
        temp.path().join("run.luau"),
        include_str!("fixtures/decoders/inventory.luau"),
    )
    .unwrap();
    let lune = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune");
    let run = Command::new(lune)
        .args(["run", "run.luau"])
        .current_dir(temp.path())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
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
        let run = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .args(["run", "key.pr", "key", "0xff000a", "--backend", backend])
            .current_dir(temp.path())
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8(run.stdout).unwrap().trim(),
            "0xff000a7c30"
        );
    }
}
