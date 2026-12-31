#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::process::Command;

pub fn analyze(name: &str, source: &str) -> (bool, String) {
    analyze_source(name, source, false, &[])
}

fn analyze_source(name: &str, source: &str, roblox: bool, flags: &[&str]) -> (bool, String) {
    assert!(
        source
            .lines()
            .take_while(|l| l.starts_with("--!"))
            .any(|l| l == "--!strict"),
        "{name} lost strict mode"
    );
    let dir = tempfile::tempdir().unwrap();
    if roblox {
        // Analyze the exact deployed bytes. Fake local declarations cause
        // LocalUnused warnings and move every subsequent diagnostic.
        let config = serde_json::json!({"globals":[
            "game", "task", "warn", "require", "Instance", "Enum", "Random", "RaycastParams", "OverlapParams", "TweenInfo",
            "Color3", "Vector2", "Vector3", "CFrame", "UDim", "UDim2", "Font", "NumberSequence", "NumberSequenceKeypoint",
        ]});
        fs::write(dir.path().join(".luaurc"), config.to_string()).unwrap();
    }
    let path = dir.path().join(format!("{name}.luau"));
    fs::write(&path, source).unwrap();
    let analyzer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/luau-analyze");
    let output = Command::new(analyzer)
        .args(["-j1", "--mode=strict"])
        .args(flags)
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

pub fn analyze_roblox(name: &str, source: &str) -> (bool, String) {
    analyze_source(name, source, true, &[])
}

pub fn check_v2(name: &str, source: &str, roblox: bool) {
    let (ok, diagnostics) = analyze_source(name, source, roblox, &["--fflags=LuauSolverV2=true"]);
    assert!(ok && diagnostics.is_empty(), "{name} (V2)\n{diagnostics}");
}

pub fn check_with_roblox_globals(name: &str, source: &str) {
    let (ok, diagnostics) = analyze_roblox(name, source);
    assert!(ok && diagnostics.is_empty(), "{name}\n{diagnostics}");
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
