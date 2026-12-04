use std::{fs, path::Path, process::Command};

#[test]
fn structured_concurrency_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = include_str!("fixtures/tasks/schedules.luau");
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(dir.path().join("schedules.luau"), fixture).unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin");
    for (tool, args) in [
        ("luau-analyze", &["tasks.luau", "schedules.luau"][..]),
        ("lune", &["run", "schedules.luau"][..]),
    ] {
        let output = Command::new(bin.join(tool))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("install {tool} using tools/setup-{tool}.sh: {e}"));
        assert!(
            output.status.success(),
            "{tool}\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
