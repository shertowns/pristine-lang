use std::{fs, path::Path, process::Command};

const SOURCE: &str = include_str!("fixtures/tasks/channels.pr");

#[test]
fn cli_channel_parity() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = dir.join("tests/fixtures/tasks/channels.pr");
    for (backend, level) in [
        ("reference", "0"),
        ("lune", "0"),
        ("lune", "1"),
        ("lune", "2"),
    ] {
        for (f, args, expected) in [
            ("channel_order", vec![], "46"),
            ("helpers", vec![], "41"),
            ("drain_leases", vec![], "379"),
            ("retry_lease", vec![], "()"),
            ("callback", vec![], "()"),
            ("sender_callback", vec![], "42"),
            ("moved_endpoints", vec![], "Some(13)"),
            ("delivered", vec![], "Some(None)"),
            ("abandoned", vec![], "None"),
            ("fairness", vec!["63"], "0"),
            ("fairness", vec!["64"], "1"),
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
                .arg("run")
                .arg(&source)
                .arg(f)
                .args(args)
                .args(["--backend", backend])
                .args(if backend == "reference" {
                    vec![]
                } else {
                    vec!["--optimize", level]
                })
                .env("PRISTINE_LUNE", dir.join("../../tools/.bin/lune"))
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{backend} {f}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                String::from_utf8(out.stdout).unwrap().trim(),
                expected,
                "{backend} {f}"
            );
        }
    }
}

#[test]
fn luau_channel_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin");
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("channels.luau"),
        include_str!("fixtures/tasks/channel_schedules.luau"),
    )
    .unwrap();
    fs::write(
        dir.path().join("compiled.luau"),
        pristine::compile(SOURCE)
            .unwrap()
            .emit(pristine::EmitTarget::Module, None)
            .unwrap(),
    )
    .unwrap();
    for (tool, args) in [
        (
            "luau-analyze",
            vec!["tasks.luau", "channels.luau", "compiled.luau"],
        ),
        ("lune", vec!["run", "channels.luau"]),
    ] {
        let out = Command::new(bin.join(tool))
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{tool}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn reference_releases_all_transferred_tokens() {
    let m = pristine::compile(SOURCE).unwrap();
    assert_eq!(m.run("drain_leases", &[]).unwrap().to_string(), "379");
    assert!(m.run("unwind_leases", &[]).is_err());
    m.run("retry_lease", &[]).unwrap();
    let counts = m.resource_counts();
    let lease = counts.values().next().unwrap();
    assert_eq!((lease.acquired, lease.released), (5, 5));
}
