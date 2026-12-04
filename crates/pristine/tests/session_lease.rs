use std::{path::Path, process::Command};

#[test]
fn session_lease_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = "crates/pristine/tests/fixtures/sessions/schedules.luau";
    for (tool, args) in [
        (
            "luau-analyze",
            vec![
                "examples/player-sessions/lease.luau",
                "crates/pristine/tests/fixtures/sessions/mock.luau",
                fixture,
            ],
        ),
        ("lune", vec!["run", fixture]),
    ] {
        let output = Command::new(root.join("tools/.bin").join(tool))
            .current_dir(&root)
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
