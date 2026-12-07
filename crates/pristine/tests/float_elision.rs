use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};
#[path = "support/luau_analyze.rs"]
mod luau_analyze;

fn cli(command: &str, args: &[&str]) -> Output {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/contracts/binary64/float_elision.pr");
    Command::new(env!("CARGO_BIN_EXE_pristine"))
        .arg(command)
        .arg(source)
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn body<'a>(code: &'a str, name: &str) -> &'a str {
    code.split_once(&format!("function functions.f_{name}("))
        .unwrap()
        .1
        .split("\nfunction functions.")
        .next()
        .unwrap()
}

#[test]
fn report_matches_release_bodies() {
    let rows: Vec<Value> =
        serde_json::from_str(&success(cli("check-report", &["--json"]))).unwrap();
    let code = success(cli("emit", &["--optimize", "2"]));
    let bounded = body(&code, "bounded");
    assert!(bounded.contains("v_x >= 0e0 and v_x <= 1e0"));
    let square = body(&code, "zeroTimesSquare");
    assert_eq!(square.matches("chk_f(").count(), 1);
    assert!(square.contains("0e0 * "));
    for (name, op, raw) in [
        ("bounded", "number_add", "v_x + v_a"),
        ("bounded", "number_sub", "v_sum - v_x"),
        ("bounded", "number_mul", "v_delta * v_a"),
        ("bounded", "number_div", "v_product / 2e0"),
        ("half", "number_div", "v_x / 2e0"),
        ("lerp", "number_sub", "v_y - v_x"),
        ("lerp", "number_mul", ""),
        ("advisory", "number_mul", ""),
        ("stale", "number_mul", ""),
        ("divide", "number_div", ""),
    ] {
        let found: Vec<_> = rows
            .iter()
            .filter(|r| r["function"] == name && r["operation"] == op)
            .collect();
        assert_eq!(found.len(), 1, "{name}/{op}: {rows:?}");
        let row = found[0];
        let helper = if op == "number_div" { "chk_div(" } else { "chk_f(" };
        let body = body(&code, name);
        if raw.is_empty() {
            assert_eq!(row["status"], "retained", "{row}");
            assert!(body.contains(helper), "{body}");
        } else {
            assert_eq!(row["status"], "elided", "{row}");
            assert!(body.contains(raw), "{body}");
            if name != "lerp" {
                assert!(!body.contains(helper), "{body}");
            } else {
                assert_eq!(body.matches("chk_f(").count(), 1, "{body}");
            }
            for key in ["left_range", "right_range", "result_range"] {
                let range = row["float_proof"][key]
                    .as_array()
                    .unwrap_or_else(|| panic!("{row}"));
                assert_eq!(range.len(), 2, "{row}");
                assert!(
                    range[0].as_f64().unwrap() <= range[1].as_f64().unwrap(),
                    "{row}"
                );
            }
            if op == "number_add" {
                for (key, hi) in [
                    ("left_range", 1.0),
                    ("right_range", 1.0),
                    ("result_range", 2.0),
                ] {
                    let range = &row["float_proof"][key];
                    assert_eq!(range[0].as_f64(), Some(0.0), "{row}");
                    assert_eq!(range[1].as_f64(), Some(hi), "{row}");
                }
            }
        }
    }
}

fn exercise(backend: &str) {
    const MAX: &str = "1.7976931348623157e308";
    for (args, expected) in [
        (&["bounded", "0.5", "-2"][..], Ok(0.0_f64)),
        (&["bounded", "0.5", "0.5"], Ok(0.125)),
        (&["bounded", "0.5", MAX], Ok(0.5)),
        (&["bounded", "2", "0"], Err("E0301")),
        (&["half", "-0.0"], Ok(-0.0)),
        (&["half", "5e-324"], Ok(0.0)),
        (&["half", "-5e-324"], Ok(-0.0)),
        (&["half", "1e-323"], Ok(f64::from_bits(1))),
        (&["zeroTimesSquare", MAX], Err("R0001")),
        (&["zeroTimesSquare", "-3"], Ok(0.0)),
        (&["lerp", "-1", "1", "2"], Ok(3.0)),
        (&["lerp", "-1", "1", MAX], Err("R0001")),
        (&["advisory", MAX], Err("R0001")),
        (&["stale", "0.5"], Err("R0001")),
        (&["divide", "1", "-0.0"], Ok(0.0)),
        (&["divide", "1", "-0.5"], Ok(-2.0)),
        (&["divide", "1", "5e-324"], Err("R0001")),
    ] {
        let mut run = args.to_vec();
        run.extend(["--backend", backend]);
        if backend == "lune" {
            run.extend(["--optimize", "2"]);
        }
        let output = cli("run", &run);
        match expected {
            Ok(value) => {
                let actual = success(output).trim().parse::<f64>().unwrap();
                assert_eq!(actual.to_bits(), value.to_bits(), "{run:?}");
            }
            Err(code) => {
                assert!(!output.status.success(), "{run:?}: {output:?}");
                assert!(
                    String::from_utf8_lossy(&output.stderr).contains(code),
                    "{run:?}: {output:?}"
                );
            }
        }
    }
}

#[test]
fn reference_boundaries() {
    exercise("reference");
}

#[test]
#[ignore = "requires pinned Lune"]
fn optimized_lune_boundaries() {
    exercise("lune");
}

#[test]
#[ignore = "requires pinned Lune and Luau analyzer"]
fn exported_easing_matches_luau_at_all_optimization_levels() {
    let example = include_str!("../../../examples/easing.pr");
    let source = format!(
        "{example}\n\
        fn unexpected() -> number {{ assert false; 0.0 }}\n\
        pub fn cube(x: number) -> number {{ pow[x, 3.0] ?? unexpected() }}\n\
        pub fn nested(s: string) -> number {{ pow[parse_number[s], 3.0] ?? 9.0 }}\n\
        pub fn twiceRead(x: inout number) -> number {{ x + x }}"
    );
    let module = pristine::compile(&source).unwrap();
    module.run_tests().unwrap();
    let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("easing", &code);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("easing.luau"), code).unwrap();
    std::fs::write(
        dir.path().join("compare.luau"),
        r#"
local luau, fs = require("@lune/luau"), require("@lune/fs")
for level = 0, 2 do
    local api = luau.load(luau.compile(fs.readFile("easing.luau"), {optimizationLevel = level}))()
    for i = -1000, 101000 do
        local x = i / 100000
        local t = math.clamp(x, 0, 1)
        assert(api.outCubic(x) == 1 - math.pow(1 - t, 3))
        assert(api.smoothstep(x) == t * t * (3 - 2 * t))
    end
    assert(1 / api.cube(-0.0) == -math.huge)
    assert(api.nested("2") == 8 and api.nested("bad") == 9)
    local ok, err = pcall(api.cube, 1e308)
    assert(not ok and string.find(tostring(err), "R0002", 1, true))
    local reads = 0
    local value = api.twiceRead({get = function()
        reads += 1
        return if reads == 1 then 2 else math.huge
    end, set = function() end})
    assert(reads == 1 and value == 4)
end
"#,
    )
    .unwrap();
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
        .current_dir(dir.path())
        .args(["run", "compare.luau"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
