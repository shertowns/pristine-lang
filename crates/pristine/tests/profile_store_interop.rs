#[path = "support/luau_analyze.rs"]
mod luau_analyze;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn existing_profile_store_sessions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let example = root.join("examples/profile-store-interop");
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("src")).unwrap();
    fs::create_dir(dir.join("slots")).unwrap();
    for file in [
        "src/lib.pr",
        "pristine.toml",
        "native-review.json",
        "adapter.luau",
        "profiles.project.json",
        "slots/Profiles.luau",
        "slots/Bootstrap.server.luau",
    ] {
        fs::copy(example.join(file), dir.join(file)).unwrap();
    }
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
        cmd.current_dir(dir);
        cmd
    };
    run(cli().args(["check", "."]));
    // Additional source-only callers exercise the two handoff refusal paths.
    let src = fs::read_to_string(dir.join("src/lib.pr")).unwrap()
        + include_str!("fixtures/profile_store/refusal.pr");
    let review_file = dir.join("native-review.json");
    let mut review: Value = serde_json::from_slice(&fs::read(&review_file).unwrap()).unwrap();
    review["."]["interface_sha256"] = format!("{:x}", Sha256::digest(&src)).into();
    fs::write(review_file, review.to_string()).unwrap();
    fs::write(dir.join("src/lib.pr"), src).unwrap();
    run(cli().args([
        "build",
        ".",
        "--rojo",
        "profiles.project.json",
        "-o",
        "profiles.rbxlx",
    ]));
    let place = dir.join("profiles.rbxlx");
    let bytes = fs::read_to_string(&place).unwrap();
    for (index, node) in roxmltree::Document::parse(&bytes)
        .unwrap()
        .descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
        .enumerate()
    {
        let source = node.text().unwrap().replacen(
            "--!strict\n",
            "--!strict\nlocal game:any,task:any,require:any,warn:any=nil,nil,nil,nil\n",
            1,
        );
        luau_analyze::check(&format!("profiles_{index}"), &source);
    }
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("tools/.bin/lune"));
    if let Some(package) = std::env::var_os("PRISTINE_PROFILE_STORE_DIR") {
        run(Command::new(&lune)
            .arg("run")
            .arg(
                root.join(
                    "crates/pristine/tests/fixtures/host_libraries/profile-store-package.luau",
                ),
            )
            .arg(&place)
            .arg(Path::new(&package).join("src/init.luau")));
    }
    run(Command::new(lune)
        .current_dir(root)
        .args([
            "run",
            "crates/pristine/tests/fixtures/profile_store/schedules.luau",
        ])
        .arg(place));
}
