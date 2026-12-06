use pristine::{compile, Value};
use std::process::Command;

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
    std::fs::write(temp.path().join("key.pr"), source).unwrap();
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
