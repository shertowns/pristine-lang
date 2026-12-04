#[path = "support/luau_analyze.rs"]
mod luau_analyze;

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
fn reviewed_ability_callbacks_follow_their_session() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let example = root.join("examples/ability-context");
    let temp = tempfile::tempdir().unwrap();
    let place = temp.path().join("abilities.rbxlx");
    run(Command::new(env!("CARGO_BIN_EXE_pristine"))
        .current_dir(example)
        .args(["build", ".", "--rojo", "abilities.project.json", "-o"])
        .arg(&place));

    let xml = std::fs::read_to_string(&place).unwrap();
    for (index, node) in roxmltree::Document::parse(&xml)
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
        luau_analyze::check(&format!("abilities_{index}"), &source);
    }
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("tools/.bin/lune"));
    run(Command::new(lune)
        .current_dir(root)
        .args([
            "run",
            "crates/pristine/tests/fixtures/ability_context/sessions.luau",
        ])
        .arg(place));
}
