#[path = "support/luau_analyze.rs"]
mod analyzer;

use pristine::EmitTarget;
use std::{fs, path::Path, process::Command};

#[test]
fn raw_nested_arrays_and_lexical_cleanup() {
    let source = include_str!("fixtures/arrays/snapshot.pr");
    let module = pristine::compile(source).unwrap();
    module.run_tests().unwrap();
    let code = module.emit(EmitTarget::Module, None).unwrap();
    analyzer::check("array_snapshot", &code);
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("array.luau"), code).unwrap();
    fs::write(
        temp.path().join("tasks.luau"),
        include_str!("../src/tasks.luau"),
    )
    .unwrap();
    fs::write(
        temp.path().join("driver.luau"),
        include_str!("fixtures/arrays/snapshot.luau"),
    )
    .unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(temp.path())
        .args(["run", "driver.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(temp.path().join("test.pr"), source).unwrap();
    for level in ["0", "1", "2"] {
        let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(temp.path())
            .args(["test", "test.pr", "--backend", "lune", "--optimize", level])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
