//! Run with `cargo test --test generated_differential`. Override the decimal seed
//! with PRISTINE_DIFF_SEED to explore another reproducible corpus.
mod support;

use pristine::{compile, EmitOptions, EmitTarget, Value, MAX_INT};
use std::fmt::Write;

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

fn run_batch(script: &str, profile: EmitOptions, seed: u64) {
    let stdout = support::run_lune_opt(script, profile.optimize.unwrap());
    assert!(
        stdout.lines().any(|line| line == "batch complete"),
        "seed {seed}, {profile:?}: missing batch complete\n{stdout}"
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
            "var n = x; if flag { step(inout n, y) } else { n }".into(),
        ),
        (
            "int",
            "var n = x; let a = [step(inout n, y), n]; a[1] ?? x".into(),
        ),
        (
            "int",
            "var m: Map<int,int> = Map.new(); m.set(x, y); m[y] ?? x".into(),
        ),
        ("int", "if flag { return x } x + y".into()),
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
        .map(|level| EmitOptions::dev(Some(level)))
        .chain([EmitOptions::release()])
        .map(|profile| (profile, String::new()))
        .collect::<Vec<_>>();
    for (case, (ty, body)) in bodies.iter().enumerate() {
        let source = format!(
            "pub fn probe(x:int, y:int, flag:bool)->{ty} {{ {body} }}\n\
            fn select_int(p:bool, a:int, b:int)->int {{ if p {{a}} else {{b}} }}\n\
             fn positive(a:int)->bool {{ a > 0 }}\n\
             fn step(n: inout int, delta: int) -> int {{ n = n + delta; n }}"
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
        for (profile, suite) in &mut suites {
            let code = module
                .emit_with_options(EmitTarget::Module, *profile)
                .unwrap();
            let level = profile.optimize.unwrap();
            assert!(code
                .lines()
                .take(2)
                .any(|line| line == format!("--!optimize {level}")));
            writeln!(
                suite,
                "do\nlocal m = (function()\n{code}\nend)()\n{checks}end"
            )
            .unwrap();
        }
    }
    for (profile, mut script) in suites {
        script.push_str("print('batch complete')\n");
        run_batch(&script, profile, seed);
    }
}
