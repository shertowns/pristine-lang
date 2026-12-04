use std::fs;
use std::path::Path;
use std::process::Command;

pub fn analyze(name: &str, source: &str) -> (bool, String) {
    assert!(source.starts_with("--!strict\n"), "{name} lost strict mode");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("{name}.luau"));
    fs::write(&path, source).unwrap();
    let analyzer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/luau-analyze");
    let output = Command::new(analyzer)
        .arg(&path)
        .output()
        .expect("install the pinned analyzer with tools/setup-luau-analyze.sh");
    let diagnostics = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), diagnostics)
}

pub fn check(name: &str, source: &str) {
    let (ok, diagnostics) = analyze(name, source);
    assert!(ok, "{name}\n{diagnostics}");
    if !diagnostics.is_empty() {
        eprint!("{name} lints\n{diagnostics}");
    }
}
