use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/diagnostics")
}

fn check(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("check")
        .arg(path)
        .arg("--json")
        .output()
        .unwrap()
}

// Each TSV row contains the code, one-based line and exact primary source text.
// Require an unambiguous match on that line. All offsets are UTF-8 bytes.
fn expectations(path: &Path, spec: &str) -> Vec<Value> {
    let source = fs::read_to_string(path).unwrap();
    let mut expected = Vec::new();
    for row in spec.lines() {
        let mut fields = row.splitn(3, '\t');
        let code = fields.next().unwrap();
        let line: usize = fields.next().expect("missing line").parse().unwrap();
        let needle = fields.next().expect("missing span text");
        assert!(
            !needle.is_empty() && line > 0,
            "invalid expectation {row:?}"
        );
        let mut lines = source.split_inclusive('\n');
        let offset: usize = lines.by_ref().take(line - 1).map(str::len).sum();
        let content = lines.next().expect("line outside source");
        let index = content.find(needle).expect("span text missing from line");
        assert_eq!(Some(index), content.rfind(needle), "ambiguous span {row:?}");
        let start = offset + index;
        expected.push(json!([code, path, start, start + needle.len()]));
    }
    assert!(!expected.is_empty(), "missing expected diagnostics");
    expected
}

fn run_case(dir: &Path) -> Result<(), String> {
    let path = dir.join("reject.pr");
    let output = check(&path);
    if output.status.success() {
        return Err("unexpected acceptance of reject.pr".into());
    }
    let spec = fs::read_to_string(dir.join("expected.tsv")).unwrap();
    let mut missing = expectations(&path, &spec);
    // Consume every JSON object on stderr, retaining diagnostic multiplicity.
    for diagnostic in serde_json::Deserializer::from_slice(&output.stderr).into_iter::<Value>() {
        let d = diagnostic.map_err(|e| {
            format!(
                "invalid diagnostic: {e}: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        })?;
        let actual = json!([d["code"], d["file"], d["span"]["start"], d["span"]["end"]]);
        let index = missing
            .iter()
            .position(|e| e == &actual)
            .ok_or_else(|| format!("unexpected diagnostic {actual}, outstanding {missing:?}"))?;
        missing.swap_remove(index);
    }
    if !missing.is_empty() {
        return Err(format!("missing diagnostics {missing:?}"));
    }

    let control = check(&dir.join("control.pr"));
    if !control.status.success() || !control.stderr.is_empty() {
        return Err(format!(
            "control failed: {} {}",
            control.status,
            String::from_utf8_lossy(&control.stderr)
        ));
    }
    Ok(())
}

#[test]
fn rejection_fixtures_and_passing_controls() {
    let mut cases: Vec<_> = fs::read_dir(fixtures())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    assert!(!cases.is_empty());
    cases.sort();
    for case in cases {
        run_case(&case).unwrap_or_else(|e| panic!("{}: {e}", case.display()));
    }
}

#[test]
fn harness_detects_wrong_span_and_unexpected_acceptance() {
    let original = fixtures().join("literal-range");
    let copy = tempfile::tempdir().unwrap();
    let dir = copy.path();
    for file in ["reject.pr", "control.pr", "expected.tsv"] {
        fs::copy(original.join(file), dir.join(file)).unwrap();
    }
    run_case(dir).unwrap();
    fs::write(dir.join("expected.tsv"), "E0101\t1\t900719925474099\n").unwrap();
    assert!(run_case(dir)
        .unwrap_err()
        .starts_with("unexpected diagnostic"));

    fs::copy(original.join("expected.tsv"), dir.join("expected.tsv")).unwrap();
    fs::copy(dir.join("control.pr"), dir.join("reject.pr")).unwrap();
    assert!(run_case(dir).unwrap_err().contains("unexpected acceptance"));
}
