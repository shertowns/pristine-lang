use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contracts")
}

fn run(command: &str, paths: &[&Path], json: bool) -> String {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cli.arg(command).args(paths);
    if json {
        cli.arg("--json");
    }
    let out = cli.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn diff(a: &Path, b: &Path) -> Value {
    serde_json::from_str(&run("guarantee-diff", &[a, b], true)).unwrap()
}

#[test]
fn guarantee_text_preserves_shifts_and_normalizes_nested_type_delimiters() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("words.pr");
    let check = |nested: &str| {
        fs::write(&source, format!(
            "pub fn half(x:u32)->u32 ensures result == x >> 1 {{ x >> 1 }}
             pub fn keep(xs:{nested})->{nested} {{ xs }}"
        )).unwrap();
        serde_json::from_str::<Value>(&run("guarantees", &[&source], true)).unwrap()
    };
    let compact = check("Option<Option<u32>>");
    let spaced = check("Option<Option<u32> >");
    assert_eq!(compact["functions"]["half"]["ensures"][0]["text"], "result == x >> 1");
    let signature = &compact["functions"]["keep"]["signature"];
    assert_eq!(signature, &spaced["functions"]["keep"]["signature"]);
    assert!(signature.as_str().unwrap().contains("u32 > >"));
}

fn copy_package(from: &Path, to: &Path) {
    fs::create_dir_all(to.join("src")).unwrap();
    for file in ["pristine.toml", "src/lib.pr"] {
        fs::copy(from.join(file), to.join(file)).unwrap();
    }
}

#[test]
fn json_named_project_and_snapshot_work_in_either_position() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("moved.json");
    let snapshot = temp.path().join("saved.json");
    copy_package(&fixtures().join("versions/old"), &project);
    fs::write(&snapshot, run("guarantees", &[&project], true)).unwrap();

    for (old, new) in [(&project, &snapshot), (&snapshot, &project)] {
        assert_eq!(diff(old, new)["changes"], json!([]));
    }

    let missing = temp.path().join("missing.json");
    let invalid = temp.path().join("invalid.json");
    fs::write(&invalid, "{").unwrap();
    let missing_error = fs::read(&missing).unwrap_err().to_string();
    for (file, error) in [(&missing, missing_error.as_str()), (&invalid, "EOF")] {
        for paths in [[file, &project], [&project, file]] {
            let out = Command::new(env!("CARGO_BIN_EXE_pristine"))
                .arg("guarantee-diff")
                .args(paths)
                .output()
                .unwrap();
            assert!(!out.status.success());
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains(&format!("{}: {error}", file.display())),
                "{stderr}"
            );
        }
    }
}

#[test]
fn directional_implications_roundtrip_through_a_relocated_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let old = temp.path().join("v1");
    let new = temp.path().join("v2");
    copy_package(&fixtures().join("versions/old"), &old);
    copy_package(&fixtures().join("versions/new"), &new);
    let result = diff(&old, &new);
    let status = &result["compatibility"];
    assert_eq!(status["previously_admitted"]["status"], "compatible");
    assert_eq!(status["equivalent"]["status"], "compatible");
    assert_eq!(status["restrict"]["witness"], json!({"x":0}));
    for f in ["remove", "weaken"] {
        let w = &status[f]["witness"];
        assert_eq!(status[f]["status"], "incompatible");
        assert!(w["x"].as_i64().unwrap() >= 0 && w["result"].as_i64().unwrap() >= 0);
        assert_ne!(w["x"], w["result"]);
    }
    assert_eq!(status["opaque_change"]["status"], "unestablished");
    let reverse = diff(&new, &old);
    for f in ["restrict", "weaken", "remove"] {
        assert_eq!(reverse["compatibility"][f]["status"], "compatible");
    }

    let snapshot = temp.path().join("public-v1.json");
    let data = run("guarantees", &[&old], true);
    fs::write(&snapshot, &data).unwrap();
    assert!(!data.contains(temp.path().to_str().unwrap()));
    let moved = temp.path().join("another-checkout");
    fs::rename(old, &moved).unwrap();
    assert_eq!(data, run("guarantees", &[&moved], true));
    assert_eq!(result, diff(&snapshot, &new));
    let source = moved.join("src/lib.pr");
    let text = fs::read_to_string(&source).unwrap();
    fs::write(
        &source,
        format!("// offset change\n{}", text.replace(" >= ", "   >=   ")),
    )
    .unwrap();
    assert_eq!(diff(&snapshot, &moved)["changes"], json!([]));
    let human = run("guarantee-diff", &[&snapshot, &new], false);
    assert!(human.contains("opaque_change: unestablished") && human.contains("result == x"));
}

#[test]
fn checked_dependency_evidence_is_scoped_to_the_verified_caller() {
    let temp = tempfile::tempdir().unwrap();
    let caller = temp.path().join("caller");
    let dependency = temp.path().join("dependency");
    for (name, to) in [("caller", &caller), ("dependency", &dependency)] {
        copy_package(&fixtures().join("accounts/boundary").join(name), to);
    }
    let file = temp.path().join("old.json");
    let summary = run("guarantees", &[&caller], true);
    fs::write(&file, &summary).unwrap();
    let summary: Value = serde_json::from_str(&summary).unwrap();
    let p = &summary["functions"]["purchase"];
    assert_eq!(p["ensures"][0]["evidence"], "verified proof");
    let assumption = &p["normal_return_assumptions"][0];
    assert_eq!(assumption["callee"], "debit");
    assert_eq!(
        assumption["checks"][0]["source"],
        json!({"file":"ledger/src/lib.pr","start":185,"end":290})
    );
    assert_eq!(
        assumption["checks"][1]["evidence"],
        "release postcheck on direct verified call"
    );
    let dep: Value = serde_json::from_str(&run("guarantees", &[&dependency], true)).unwrap();
    assert_eq!(
        dep["functions"]["debit"]["ensures"][0]["evidence"],
        "advisory declaration"
    );

    let src = caller.join("src/lib.pr");
    let text = fs::read_to_string(&src).unwrap();
    fs::write(&src, text.replace("debit(inout account, price)", "0")).unwrap();
    let removed = diff(&file, &caller);
    assert!(removed["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["aspect"] == "proof assumptions" && c["after"] == json!([])));
    fs::write(&src, text).unwrap();
    let manifest = caller.join("pristine.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest)
            .unwrap()
            .replace("verify = true", "verify = false"),
    )
    .unwrap();
    let weaker = diff(&file, &caller);
    assert_eq!(
        weaker["compatibility"]["purchase"]["status"],
        "unestablished"
    );
    assert!(weaker["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["aspect"] == "normal-return evidence"
            && c["after"] == json!(["advisory declaration"])));
}

#[test]
fn checked_entry_and_its_release_elision_share_the_source_premise() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"checked\"\nversion = \"1.0.0\"\nverify = true\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "pub fn inc(x: int) -> int requires x < 9007199254740991 ensures result == x + 1 { x + 1 }",
    )
    .unwrap();
    let summary: Value = serde_json::from_str(&run("guarantees", &[root], true)).unwrap();
    let f = &summary["functions"]["inc"];
    let pre = &f["requires"][0];
    assert_eq!(pre["evidence"], "release entry check");
    assert!(f["release_elisions"][0]["premises"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["evidence"] == "checked-requires" && p["source"] == pre["source"]));
    let ffi = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/player-sessions");
    let native: Value = serde_json::from_str(&run("guarantees", &[&ffi], true)).unwrap();
    let promise = &native["trusted_native"]["src/lib.pr::save"];
    assert_eq!(promise["evidence"], "trusted native-review.json");
    assert!(promise["reviewed_modules"]
        .as_object()
        .unwrap()
        .contains_key("lease.luau"));
    assert_eq!(promise["reviewed_code_sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn old_type_alias_bounds_and_checked_arithmetic_survive_serialization() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.pr");
    let new = dir.path().join("new.pr");
    let snapshot = dir.path().join("old.json");
    let source = "type Score = number where 0 <= self && self <= 100\n\
        pub fn score(x: Score) -> Score { x }\n\
        pub fn guarded(x: int, skip: bool) -> int requires skip || x < 9007199254740991 { x }";
    fs::write(&old, source).unwrap();
    fs::write(
        &new,
        source
            .replace("<= 100", "<= 90")
            .replace("skip || x < 9007199254740991", "x + 1 > x"),
    )
    .unwrap();
    fs::write(&snapshot, run("guarantees", &[&old], true)).unwrap();
    let change = diff(&snapshot, &new);
    assert_eq!(change["compatibility"]["score"]["status"], "unestablished");
    assert_eq!(
        change["compatibility"]["guarded"]["witness"],
        json!({"x":9007199254740991_i64,"skip":true})
    );
}

#[test]
fn transitive_predicate_bodies_and_dense_constraints_survive_a_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("lib.pr");
    let snapshot = dir.path().join("old.json");
    let source = "fn allowed(x:int)->bool { x >= 0 }
                  fn forwarded(x:int)->bool { allowed(x) }
                  pub fn enter(x:int)->bool requires forwarded(x) { true }
                  pub fn keep<T>(x:T)->T { x }";
    fs::write(&file, source).unwrap();
    fs::write(&snapshot, run("guarantees", &[&file], true)).unwrap();
    fs::write(&file, format!("// moved spans\n{source}")).unwrap();
    assert_eq!(diff(&snapshot, &file)["changes"], json!([]));
    fs::write(&file, source.replace("x >= 0", "x > 0").replace("{ x }", "{ let items = [x]; x }")).unwrap();
    let changes = diff(&snapshot, &file);
    assert_eq!(changes["compatibility"]["enter"]["status"], "unestablished");
    assert_eq!(changes["compatibility"]["keep"]["status"], "incompatible");
    let changes = changes["changes"].as_array().unwrap();
    assert!(changes.iter().any(|c| c["name"] == "enter" && c["aspect"] == "contract helper definitions"));
    assert!(changes.iter().any(|c| c["name"] == "keep" && c["after"]["resolved_types"]["type_parameter_requires_dense_element"] == true));
}
