//! Run with `cargo test --test generated_differential`. Override the decimal seed
//! with PRISTINE_DIFF_SEED to explore another reproducible corpus.
use pristine::{compile, EmitTarget, Value, MAX_INT};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Generator(u64);

impl Generator {
    fn index(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((self.0 >> 32) as usize) % count
    }

    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        options[self.index(options.len())]
    }

    fn int(&mut self, depth: u8) -> String {
        if depth == 0 {
            return self
                .pick(&["x", "y", "0", "1", "-1", "3", "9007199254740991"])
                .into();
        }
        let d = depth - 1;
        match self.index(5) {
            0 => format!("(- {})", self.int(d)),
            1 => format!(
                "select_int({}, {}, {})",
                self.boolean(d),
                self.int(d),
                self.int(d)
            ),
            2 => format!(
                "(if {} {{ let tmp{d} = {} tmp{d} }} else {{ {} }})",
                self.boolean(d),
                self.int(d),
                self.int(d)
            ),
            _ => format!(
                "({} {} {})",
                self.int(d),
                self.pick(&["+", "-", "*"]),
                self.int(d)
            ),
        }
    }

    fn boolean(&mut self, depth: u8) -> String {
        if depth == 0 {
            return self.pick(&["flag", "true", "false"]).into();
        }
        let d = depth - 1;
        match self.index(6) {
            0 => format!("(!{})", self.boolean(d)),
            1 => format!(
                "(if {} {{ {} }} else {{ {} }})",
                self.boolean(d),
                self.boolean(d),
                self.boolean(d)
            ),
            2 => format!("positive({})", self.int(d)),
            3 => format!(
                "({} {} {})",
                self.boolean(d),
                self.pick(&["||", "&&", "==", "!="]),
                self.boolean(d)
            ),
            _ => format!(
                "({} {} {})",
                self.int(d),
                self.pick(&["==", "!=", "<", "<=", ">", ">="]),
                self.int(d)
            ),
        }
    }
}

const INPUTS: &[(i64, i64)] = &[
    (0, 0),
    (12, -5),
    (MAX_INT, 1),
    (-MAX_INT, 1),
    (3, MAX_INT / 3),
    (3, MAX_INT / 3 + 1),
    (3, -(MAX_INT / 3 + 1)),
];

fn run_batch(script: &str, level: u8, seed: u64) {
    let dir = std::env::temp_dir().join(format!(
        "pristine-generated-{}-{level}-{seed}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("batch.luau");
    fs::write(&path, script).unwrap();
    let runner = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    let result = Command::new(&runner).arg("run").arg(&path).output();
    fs::remove_dir_all(dir).unwrap();
    let output = result.unwrap_or_else(|e| panic!(
        "cannot run {}: {e}. Run tools/setup-lune.sh then cargo test --test generated_differential", runner.display()
    ));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.lines().any(|line| line == "batch complete"),
        "seed {seed}, optimize {level}: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn seeded_public_module_results_match_luau() {
    let seed = std::env::var("PRISTINE_DIFF_SEED").map_or(20261204, |s| {
        s.parse().expect("PRISTINE_DIFF_SEED must be a decimal u64")
    });
    let mut g = Generator(seed);
    let mut bodies = vec![
        ("int", "x + y".into()),
        ("int", "x - y".into()),
        ("int", "x * y".into()),
        ("bool", "flag && positive(x * y)".into()),
        ("bool", "flag || positive(x * y)".into()),
        (
            "int",
            "if flag { let z = x + y z } else { assert x != y y }".into(),
        ),
    ];
    for _ in 0..64 {
        bodies.push(("int", g.int(4)));
        bodies.push(("bool", g.boolean(4)));
    }

    let mut suites = (0..=2)
        .map(|level| format!("--!optimize {level}\n"))
        .collect::<Vec<_>>();
    for (case, (ty, body)) in bodies.iter().enumerate() {
        let source = format!(
            "pub fn probe(x:int, y:int, flag:bool)->{ty} {{ {body} }}\n\
            fn select_int(p:bool, a:int, b:int)->int {{ if p {{a}} else {{b}} }}\n\
            fn positive(a:int)->bool {{ a > 0 }}"
        );
        let module = compile(&source)
            .unwrap_or_else(|e| panic!("seed {seed}, case {case}: {e:?}\n{source}"));
        let mut checks = String::new();
        for &(x, y) in INPUTS {
            for flag in [false, true] {
                let args = [Value::Int(x), Value::Int(y), Value::Bool(flag)];
                let (condition, expected) = match module.run("probe", &args) {
                    Ok(v) => (format!("ok and actual == {v}"), v.to_string()),
                    Err(e) => {
                        assert!(matches!(e.code, "R0001" | "R0002"), "{e:?}\n{source}");
                        (
                            format!(
                                "not ok and string.match(tostring(actual), 'R%d+') == '{}'",
                                e.code
                            ),
                            e.code.into(),
                        )
                    }
                };
                writeln!(checks, "do local ok, actual = pcall(m.probe, {x}, {y}, {flag})
                    if not ({condition}) then error([[case {case}, probe({x}, {y}, {flag}), expected {expected}
{source}
actual: ]] .. tostring(actual)) end end").unwrap();
            }
        }
        for (level, suite) in suites.iter_mut().enumerate() {
            let code = module.emit(EmitTarget::Module, Some(level as u8)).unwrap();
            assert!(code.starts_with(&format!("--!optimize {level}\n")));
            writeln!(
                suite,
                "do\nlocal m = (function()\n{code}\nend)()\n{checks}end"
            )
            .unwrap();
        }
    }
    for (level, mut script) in suites.into_iter().enumerate() {
        script.push_str("print('batch complete')\n");
        run_batch(&script, level as u8, seed);
    }
}
