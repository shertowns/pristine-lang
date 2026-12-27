mod support;

use pristine::project::compile_input;
use pristine::{EmitTarget, SourceMap};
use std::fs;
use std::process::Command;

#[test]
fn sourcemap_resolves_multi_file_functions_statements_and_lune_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("pristine.toml"),
        "[crate]\nname = \"smap\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/helper.pr"),
        "pub fn boom(x: int) -> int {\n    let doubled = x * 2\n    assert doubled > 10\n    doubled\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.pr"),
        "mod helper;\n\npub fn entry(n: int) -> int {\n    boom(n)\n}\n\ntest \"triggers failure\" {\n    let _ = entry(2)\n}\n",
    )
    .unwrap();

    // 1. Direct API: SourceMap maps emitted lines back to src/helper.pr and src/lib.pr.
    let module = compile_input(root).ok().expect("compile multi-file crate");
    let (luau, map) = module
        .emit_with_sourcemap(EmitTarget::Module, None)
        .unwrap();
    let assert_line = luau
        .lines()
        .enumerate()
        .find_map(|(i, line)| line.contains("R0002: assertion failed").then_some(i + 1))
        .expect("emitted assert line");
    let found = map.lookup(assert_line).expect("sourcemap entry for assert");
    assert!(
        found.file.ends_with("src/helper.pr"),
        "expected src/helper.pr, got {}",
        found.file
    );
    assert_eq!(found.pr_line, 3);
    assert_eq!(found.symbol, "boom");

    // 2. CLI `emit --sourcemap` writes valid JSON SourceMap.
    let map_file = root.join("out.map.json");
    support::assert_ok(support::cli(
        "emit",
        root,
        &["--sourcemap", map_file.to_str().unwrap()],
    ));
    let parsed: SourceMap = serde_json::from_str(&fs::read_to_string(&map_file).unwrap()).unwrap();
    assert_eq!(parsed.lookup(assert_line).unwrap().pr_line, 3);

    // 3. CLI `test --backend lune` and `run --backend lune --optimize 2` annotate stderr with .pr locations.
    let test_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", support::lune_bin())
        .args(["test", root.to_str().unwrap(), "--backend", "lune"])
        .output()
        .unwrap();
    assert!(!test_out.status.success());
    let stderr = String::from_utf8_lossy(&test_out.stderr);
    assert!(
        stderr.contains("src/helper.pr:3:") && stderr.contains("(in boom)"),
        "expected annotated helper.pr:3 frame in stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("src/lib.pr:4:") && stderr.contains("(in entry)"),
        "expected annotated lib.pr:4 frame in stderr:\n{stderr}"
    );

    let run_out = Command::new(env!("CARGO_BIN_EXE_pristine"))
        .env("PRISTINE_LUNE", support::lune_bin())
        .args([
            "run",
            root.to_str().unwrap(),
            "entry",
            "2",
            "--backend",
            "lune",
            "--optimize",
            "2",
        ])
        .output()
        .unwrap();
    assert!(!run_out.status.success());
    let run_stderr = String::from_utf8_lossy(&run_out.stderr);
    assert!(
        run_stderr.contains("src/helper.pr:3:") && run_stderr.contains("(in boom)"),
        "expected annotated helper.pr:3 frame under --optimize 2:\n{run_stderr}"
    );
}

#[test]
fn standalone_host_export_does_not_shift_source_locations() {
    let manifest = "[crate]\nname='screens'\nversion='1.0.0'\nrealm='client'\n";
    for visibility in ["", "pub "] {
        let project = support::temp_project(
            manifest,
            &format!(
                "{visibility}fn screen() -> UiView {{ UiCore.text(\"Ready\") }}\n\
                 pub fn tickets(n:int) -> int {{\n    assert n > 0\n    n\n}}\n"
            ),
        );
        let module = compile_input(project.path()).ok().unwrap();
        for options in [
            pristine::EmitOptions::default(),
            pristine::EmitOptions::release(),
        ] {
            let (code, map) = module
                .emit_with_sourcemap_options(EmitTarget::Module, options)
                .unwrap();
            assert_eq!(
                module
                    .emit_with_options(EmitTarget::Module, options)
                    .unwrap(),
                code
            );
            assert!(code.contains("[\"$setTaskHost\"]"));
            assert!(code.contains("[\"$uiHost\"]"));
            let line = code.lines().position(|l| l.contains("R0002")).unwrap() + 1;
            let entry = map.lookup(line).unwrap();
            assert_eq!(entry.symbol, "tickets");
            assert_eq!(entry.pr_line, 3);
        }
    }
}

#[test]
fn pruning_fully_inlined_helpers_keeps_the_next_assert_at_its_original_line() {
    let source = "fn two(n:int)->int { n*2 }\nfn one(n:int)->int { n+1 }\npub fn charge(n:int)->int {\n let k=two(n)+one(n)\n assert k<10\n k\n}\n";
    let project = support::temp_project("[crate]\nname='pruned'\nversion='1.0.0'", source);
    let m = compile_input(project.path()).ok().unwrap();
    let options = pristine::EmitOptions::release();
    let plain = m.emit_with_options(EmitTarget::Module, options).unwrap();
    let (mapped, map) = m
        .emit_with_sourcemap_options(EmitTarget::Module, options)
        .unwrap();
    assert_eq!(plain, mapped);
    assert!(!map
        .entries
        .iter()
        .any(|e| e.symbol == "one" || e.symbol == "two"));
    let line = mapped.lines().position(|l| l.contains("R0002")).unwrap() + 1;
    let entry = map.lookup(line).unwrap();
    assert_eq!(entry.symbol, "charge");
    assert_eq!(entry.pr_line, 5);
    support::luau_analyze::check_clean("pruned_map", &mapped);
}

#[test]
fn parallel_workers_moved_out_of_functions_and_tests_keep_their_source() {
    let source = r#"pub fn compute(xs:Array<int>)->Array<int> uses yields in serial {
    Parallel.map(xs, |x| {
        let reused = x + 1
        assert x > 0
        x + 1
    })
}
test "separate worker" {
    let xs = Parallel.map([2], |item| {
        let reused = item
        assert reused != 0
        item * 2
    })
    assert xs == [4]
}
property "bindings" (unused:int, n:int) {
    assert n != 0 || n == 0
}"#;
    let project = support::temp_project(
        "[crate]\nname='workers'\nversion='1.0.0'\ncapabilities=['yields']",
        source,
    );
    let m = compile_input(project.path()).ok().unwrap();
    for options in [
        pristine::EmitOptions::default(),
        pristine::EmitOptions::release(),
    ] {
        let target = || EmitTarget::ReportedTests {
            seed: 1,
            filter: None,
            root_only: false,
        };
        let plain = m.emit_with_options(target(), options).unwrap();
        let (mapped, map) = m.emit_with_sourcemap_options(target(), options).unwrap();
        assert_eq!(plain, mapped);
        assert!(!mapped.contains('\0'));
        let lines: Vec<_> = mapped
            .lines()
            .enumerate()
            .filter(|(_, l)| l.contains("assert(") && l.contains("R0002"))
            .filter_map(|(i, _)| map.lookup(i + 1).map(|e| (e.symbol.as_str(), e.pr_line)))
            .collect();
        assert_eq!(
            lines,
            [
                ("compute", 4),
                ("test \"separate worker\"", 11),
                ("test \"separate worker\"", 14),
                ("test \"bindings\"", 17)
            ]
        );
        support::luau_analyze::check_clean("worker_map", &mapped);
    }
}

#[test]
fn forwarded_inout_call_keeps_its_own_map_without_the_direct_variant() {
    let source = "fn helper(x: inout int) {\n    x = x + 1\n    assert x < 5\n}\npub fn entry(x: inout int) -> int { helper(inout x); x }";
    let project = support::temp_project("[crate]\nname='forward'\nversion='1.0.0'", source);
    let m = compile_input(project.path()).ok().unwrap();
    for options in [
        pristine::EmitOptions::default(),
        pristine::EmitOptions::release(),
    ] {
        let plain = m.emit_with_options(EmitTarget::Module, options).unwrap();
        let (mapped, map) = m
            .emit_with_sourcemap_options(EmitTarget::Module, options)
            .unwrap();
        assert_eq!(mapped, plain);
        let lines = mapped
            .lines()
            .enumerate()
            .filter(|(_, l)| l.contains("R0002"))
            .map(|(i, _)| i + 1)
            .collect::<Vec<_>>();
        assert!(!lines.is_empty());
        for line in lines {
            let at = map
                .lookup(line)
                .unwrap_or_else(|| panic!("no mapping at {line} in {mapped}"));
            assert_eq!(at.symbol, "helper");
            assert_eq!(at.pr_line, 3);
        }
        support::luau_analyze::check_clean("forwarded_inout_map", &mapped);
    }
    let out = support::cli("run", project.path(), &["entry", "10", "--backend", "lune"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        err.contains("src/lib.pr:3:") && err.contains("(in helper)"),
        "{err}"
    );
}
