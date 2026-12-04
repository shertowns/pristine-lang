use pristine::{compile, EmitTarget};
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/luau_analyze.rs"]
mod luau_analyze;

const PASS: &str = include_str!("fixtures/properties/pass.pr");
const FAIL: &str = include_str!("fixtures/properties/fail.pr");

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/properties")
        .join(name)
}

fn cli(input: &Path, backend: &str, seed: &str) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg("test")
        .arg(input)
        .args(["--backend", backend, "--seed", seed])
        .output()
        .unwrap();
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

fn exercise(backend: &str) {
    let pass = cli(&fixture("pass.pr"), backend, "42");
    assert!(pass.0 && pass.1.contains("2 tests passed"), "{pass:?}");
    for (seed, witness) in [("42", "2646645908401725"), ("43", "402274543484629")] {
        let input = fixture("seeded.pr");
        let failure = cli(&input, backend, seed);
        assert!(
            !failure.0 && failure.1.contains(&format!("(n = {witness})")),
            "{failure:?}"
        );
        assert_eq!(failure, cli(&input, backend, seed));
    }
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    std::fs::create_dir(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("pristine.toml"),
        "[crate]\nname='properties'\nversion='0.1.0'\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/lib.pr"), PASS).unwrap();
    let passed = cli(dir, backend, "42");
    assert!(
        passed.0 && passed.1.contains("2 tests passed"),
        "{passed:?}"
    );
    std::fs::write(dir.join("src/lib.pr"), FAIL).unwrap();
    for input in [dir, &fixture("fail.pr")] {
        let failed = cli(input, backend, "42");
        assert!(!failed.0);
        let text = &failed.1;
        for expected in [
            "seed 42",
            "weight = 1.0000000000000002",
            "label = \"\"",
            "flag = true",
            "R0002",
            "Replay: pristine test",
            "--seed 42",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        let offset = FAIL.find("item.weight < 1").unwrap();
        assert!(
            text.contains(&format!("byte {offset}")) || text.contains(&format!("bytes {offset}..")),
            "{text}"
        );
        assert_eq!(failed, cli(input, backend, "42"));
    }
}

#[test]
fn cli_file_and_project() {
    exercise("reference");
}

#[test]
#[ignore = "requires pinned Lune and luau-analyze"]
fn pinned_backends() {
    exercise("lune");
    for (name, source) in [
        ("passing", PASS),
        ("failing", FAIL),
        ("seeded", include_str!("fixtures/properties/seeded.pr")),
    ] {
        let module = compile(source).unwrap();
        luau_analyze::check(
            name,
            &module.emit(EmitTarget::SeededTests(42), None).unwrap(),
        );
    }
}

#[test]
fn generated_cases_are_seeded_and_release_omits_them() {
    let m = compile(PASS).unwrap();
    let emit = |seed| m.emit(EmitTarget::SeededTests(seed), None).unwrap();
    let a = emit(42);
    assert_eq!(a, emit(42));
    // Compare the domains themselves, independent of the seed in the report.
    assert_ne!(
        a.split("local function trial").next(),
        emit(43).split("local function trial").next()
    );
    let release = m.emit(EmitTarget::Module, None).unwrap();
    assert!(!release.contains("local function trial") && !release.contains("generated fields"));
}

#[test]
fn rejects_unsupported_domains_and_impure_bodies() {
    for source in [
        "property \"array\" (a: Array<int>) { assert true }",
        "record Outer { a: Array<int> } property \"record\" (o: Outer) { assert true }",
        "property \"duplicates\" (n: int, n: int) { assert true }",
        "fn read()->bool uses reads { true } property \"read\" () { assert read() }",
    ] {
        let d = compile(source).err().expect(source);
        assert!(
            matches!(d.code, "E0250" | "E0202" | "E0220" | "E0222"),
            "{source}: {d:?}"
        );
    }
}
