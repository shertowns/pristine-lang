#![allow(dead_code)]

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

pub fn check_clean(name: &str, source: &str) {
    let (ok, diagnostics) = analyze(name, source);
    assert!(ok && diagnostics.is_empty(), "{name}\n{diagnostics}");
}

pub fn check_with_roblox_globals(name: &str, source: &str) {
    let globals = concat!(
        "--!strict\n",
        "local game: any, task: any, warn: any, require: any = nil, nil, nil, nil\n",
        "local Instance: any, Enum: any, Random: any, RaycastParams: any, OverlapParams: any, TweenInfo: any = nil, nil, nil, nil, nil, nil\n",
        "local Color3: any, Vector2: any, Vector3: any, CFrame: any = nil, nil, nil, nil\n",
        "local UDim: any, UDim2: any, Font: any = nil, nil, nil\n",
        "local NumberSequence: any, NumberSequenceKeypoint: any = nil, nil\n",
    );
    check(name, &source.replacen("--!strict\n", globals, 1));
}

pub fn check_roblox(name: &str, source: &str) {
    assert!(
        !source.contains("getfenv"),
        "{name} emitted getfenv() in a linked Roblox script (disables Luau safeenv fastcalls)"
    );
    check_with_roblox_globals(name, source);
}

pub fn rbxlx_sources(place: &Path) -> Vec<String> {
    let xml = fs::read_to_string(place).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    doc.descendants()
        .filter(|n| n.attribute("name") == Some("Source"))
        .filter_map(|n| n.text().map(str::to_owned))
        .collect()
}

pub fn check_rbxlx(prefix: &str, place: &Path) -> usize {
    let mut count = 0;
    for src in rbxlx_sources(place) {
        if src
            .lines()
            .take_while(|l| l.starts_with("--!"))
            .any(|l| l == "--!strict")
        {
            check_roblox(&format!("{prefix}_{count}"), &src);
            count += 1;
        }
    }
    count
}
