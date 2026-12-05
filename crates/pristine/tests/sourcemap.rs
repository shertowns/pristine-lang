use pristine::project::compile_input;
use pristine::{EmitTarget, SourceMap};
use std::fs;
use std::path::Path;
use std::process::Command;

fn lune_path() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune")
}

#[test]
fn sourcemap_resolves_multi_file_functions_statements_and_lune_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"smap\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/helper.pr"),
        "pub fn boom(x: int) -> int {\n    let doubled = x * 2\n    assert doubled > 10\n    doubled\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "mod helper;\n\npub fn entry(n: int) -> int {\n    boom(n)\n}\n\ntest \"triggers failure\" {\n    let _ = entry(2)\n}\n",
    )
    .unwrap();

    // 1. Direct API: SourceMap maps emitted lines back to src/helper.pr and src/lib.pr.
    let module = compile_input(root).ok().expect("compile multi-file crate");
    let (luau, map) = module.emit_with_sourcemap(EmitTarget::Module, None).unwrap();
    let assert_line = luau
        .lines()
        .enumerate()
        .find_map(|(i, line)| line.contains("R0002: assertion failed").then_some(i + 1))
        .expect("emitted assert line");
    let found = map.lookup(assert_line).expect("sourcemap entry for assert");
    assert!(
        found.file.ends_with("src/helper.pr"),
        "expected src/helper.pr, got {}",
        found.file
    );
    assert_eq!(found.pr_line, 3);
    assert_eq!(found.symbol, "boom");

    // 2. CLI `emit --sourcemap` writes valid JSON SourceMap.
    let map_file = root.join("out.map.json");
    let emit_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .args([
            "emit",
            root.to_str().unwrap(),
            "--sourcemap",
            map_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        emit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_out.stderr)
    );
    let parsed: SourceMap = serde_json::from_str(&fs::read_to_string(&map_file).unwrap()).unwrap();
    assert_eq!(parsed.lookup(assert_line).unwrap().pr_line, 3);

    // 3. CLI `test --backend lune` and `run --backend lune --optimize 2` annotate stderr with .pr locations.
    let test_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", lune_path())
        .args(["test", root.to_str().unwrap(), "--backend", "lune"])
        .output()
        .unwrap();
    assert!(!test_out.status.success());
    let stderr = String::from_utf8_lossy(&test_out.stderr);
    assert!(
        stderr.contains("src/helper.pr:3:") && stderr.contains("(in boom)"),
        "expected annotated helper.pr:3 frame in stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("src/lib.pr:4:") && stderr.contains("(in entry)"),
        "expected annotated lib.pr:4 frame in stderr:\n{stderr}"
    );

    let run_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", lune_path())
        .args([
            "run",
            root.to_str().unwrap(),
            "entry",
            "2",
            "--backend",
            "lune",
            "--optimize",
            "2",
        ])
        .output()
        .unwrap();
    assert!(!run_out.status.success());
    let run_stderr = String::from_utf8_lossy(&run_out.stderr);
    assert!(
        run_stderr.contains("src/helper.pr:3:") && run_stderr.contains("(in boom)"),
        "expected annotated helper.pr:3 frame under --optimize 2:\n{run_stderr}"
    );
}
