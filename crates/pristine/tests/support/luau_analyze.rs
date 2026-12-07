use std::fs;
use std::path::Path;
use std::process::Command;

pub fn analyze(name: &str, source: &str) -> (bool, String) {
    assert!(
        source
            .lines()
            .take_while(|l| l.starts_with("--!"))
            .any(|l| l == "--!strict"),
        "{name} lost strict mode"
    );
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

#[allow(dead_code)]
pub fn check_roblox(name: &str, source: &str) {
    assert!(
        !source.contains("getfenv"),
        "{name} emitted getfenv() in a linked Roblox script (disables Luau safeenv fastcalls)"
    );
    let globals = concat!(
        "--!strict\n",
        "local game: any, task: any, warn: any, require: any = nil, nil, nil, nil\n",
        "local Instance: any, Enum: any, Random: any, RaycastParams: any, OverlapParams: any, TweenInfo: any = nil, nil, nil, nil, nil, nil\n",
        "local Color3: any, Vector2: any, Vector3: any, CFrame: any = nil, nil, nil, nil\n",
        "local UDim: any, UDim2: any, Font: any = nil, nil, nil\n",
        "local NumberSequence: any, NumberSequenceKeypoint: any = nil, nil\n",
    );
    let with_globals = source.replacen("--!strict\n", globals, 1);
    check(name, &with_globals);
}
