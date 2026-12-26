//! Deterministic, well-typed programs. The original seed mapping is also used
//! by the published generated-differential regression suite.
mod expressions;
use pristine::MAX_INT;

struct Generator(u64);

impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        self.0
    }

    fn index(&mut self, count: usize) -> usize {
        ((self.next() >> 32) as usize) % count
    }

    fn number(&mut self) -> f64 {
        loop {
            let value = f64::from_bits(self.next());
            if value.is_finite() {
                return value;
            }
        }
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

pub(super) fn inputs(seed: u64) -> Vec<(i64, i64, bool)> {
    let mut g = Generator(seed);
    let mut random = || (g.next() % (2 * MAX_INT as u64 + 1)) as i64 - MAX_INT;
    let more = [(random(), random()), (random() % 101, random() % 101)];
    INPUTS
        .iter()
        .chain(&more)
        .flat_map(|&(x, y)| [(x, y, false), (x, y, true)])
        .collect()
}

pub(super) fn programs(seed: u64) -> Vec<String> {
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

    // Exercise write-back as the right operand as well as a stand-alone call.
    // Generate these after the original cases to keep their seed mapping stable.
    for (ty, ops) in [
        ("int", &["+", "-", "*"][..]),
        ("bool", &["==", "!=", "<", "<=", ">", ">="][..]),
    ] {
        for op in ops {
            let delta = g.pick(&["1", "-1", "y"]);
            bodies.push((ty, format!("var n = x; n {op} step(inout n, {delta})")));
            bodies.push((ty, format!("var n = x; n {op} {{ n = y; n }}")));
        }
    }

    let mut programs: Vec<_> = bodies
        .iter()
        .map(|(ty, body)| {
            format!(
                "pub fn probe(x:int, y:int, flag:bool)->{ty} {{ {body} }}\n\
            fn select_int(p:bool, a:int, b:int)->int {{ if p {{a}} else {{b}} }}\n\
             fn positive(a:int)->bool {{ a > 0 }}\n\
             fn step(n: inout int, delta: int) -> int {{ n = n + delta; n }}"
            )
        })
        .collect();
    // Keep numeric formatting, type layout, and mutation cases independent
    // of the expression generator above. The probe signature stays uniform.
    for _ in 0..4 {
        programs.push(format!(
            "pub fn probe(x:int,y:int,flag:bool)->string {{ json_encode(if flag {{ {:e} }} else {{ {:e} }}) }}",
            g.number(), g.number()
        ));
    }
    programs.extend([
        r#"record Pair { z:int, a:int }
pub fn probe(x:int,y:int,flag:bool)->string { json_encode(Pair { z:x, a:y }) }"#,
        r#"enum Event { Pair(z:int, a:int), Empty }
pub fn probe(x:int,y:int,flag:bool)->string { json_encode(if flag { Event.Pair(x, y) } else { Event.Empty }) }"#,
        r#"fn wrap<T>(v:T)->Option<T> { Some(v) }
pub fn probe(x:int,y:int,flag:bool)->bool {
    let a: Option<int> = if flag { Some(x) } else { None }
    let b = [wrap(a), wrap(Some(y))]
    b.get(0) == Some(Some(a)) && wrap(false) == Some(false)
}"#,
        r#"fn pair<T>(v:T)->(T,T) { (v,v) }
pub fn probe(x:int,y:int,flag:bool)->bool {
    let a = pair(if flag { x } else { y })
    pair(a).0.1 == x
}"#,
        r#"fn step(n:inout int, d:int)->int { n = n + d; n }
pub fn probe(x:int,y:int,flag:bool)->bool {
    var n = x
    let ok = flag && step(inout n, y) > 0
    ok == (n > y)
}"#,
        r#"fn step(n:inout int, d:int)->int { n = n + d; n }
pub fn probe(x:int,y:int,flag:bool)->int {
    var n = x
    step(inout n, y) - step(inout n, if flag { 1 } else { -1 })
}"#,
        r#"pub fn probe(x:int,y:int,flag:bool)->bool {
    var xs = [x, y]
    let saved = xs
    xs[0] = y
    saved.get(0) == Some(x) && xs.get(0) == Some(y)
}"#,
        r#"pub fn probe(x:int,y:int,flag:bool)->bool {
    var m: Map<int, Option<int>> = Map.new()
    let v: Option<int> = if flag { Some(y) } else { None }
    m.set(x, v)
    let saved = m
    m.remove(x)
    saved.get(x) == Some(v) && m.get(x) == None
}"#,
    ].map(str::to_owned));
    // Append cases so all original seeds and program indices remain replayable.
    g.interactions(&mut programs);
    g.expressions(&mut programs);
    programs
}

impl Generator {
    fn interactions(&mut self, out: &mut Vec<String>) {
        // The divisor is statically nonzero but computing it mutates the
        // dividend. Include both call writeback and a block assignment.
        for op in ["div_floor", "mod"] {
            for loan in [true, false] {
                let d = 2 + self.index(113);
                let delta = 1 + self.index(997);
                let write = if loan {
                    format!("clamp(step(inout n, {delta}), {d}, {d})")
                } else {
                    format!("{{ n = n + {delta}; {d} }}")
                };
                out.push(format!(
                    r#"
fn step(n:inout int, delta:int) -> int {{ n = n + delta; n }}
fn compute(v:int) -> int uses fails {{
    var n = clamp(v, -1000000, 1000000)
    let r = {op}[n, {write}]
    r * 2 + n
}}
pub fn probe(x:int,y:int,flag:bool)->int {{ compute[if flag {{ x }} else {{ y }}] ?? -1 }}"#
                ));
            }
        }
        for word in ["i32", "u32"] {
            for op in ["+", "-", "*"] {
                let mask = self.next() as u32;
                let shift = self.index(32);
                let direction = self.pick(&["<<", ">>"]);
                let combine = self.pick(&["^", "&", "|"]);
                out.push(format!(
                    r#"
pub fn probe(x:int,y:int,flag:bool)->int {{
    let a = low_{word}(x)
    let b = low_{word}(y)
    let c = (a {op} b) {combine} low_{word}({mask})
    {word}_to_int(if flag {{ c {direction} {shift} }} else {{ ~c }})
}}"#
                ));
            }
        }
        for op in ["+", "-", "*", "/"] {
            let weight = self.pick(&["0.1", "0.5", "1.125", "0.000001", "127.5", "1.0e120"]);
            let limit = self.index(1000) + 1;
            out.push(format!(
                r#"
type Bounded = number where -{limit} <= self && self <= {limit};
pub fn probe(x:int,y:int,flag:bool)->string {{
    let a = to_number(if flag {{ x }} else {{ y }})
    let b = max(0.25, abs(to_number(y)) * {weight})
    let n = a {op} b
    if let small = Bounded[n] {{ json_encode(small) }} else {{ json_encode(-n) }}
}}"#
            ));
        }
        for _ in 0..4 {
            let skip = self.index(4);
            let stop = 5 + self.index(4);
            let exit = self.index(8);
            let check = self.pick(&["value < 0", "value == 0", "value > 0"]);
            let update = self.pick(&["+", "-", "*"]);
            out.push(format!(
                r#"
fn read(value:int) -> Result<int,int> {{ if {check} {{ Err(value) }} else {{ Ok(value) }} }}
fn run(x:int,y:int,flag:bool) -> Result<int,int> {{
    var sum = 1
    for i in range(0, 10) {{
        if i == {skip} {{ continue }}
        if i == {stop} {{ break }}
        if flag && i == {exit} {{ return Ok(i) }}
        let value = try read(if i < 3 {{ x }} else {{ y }})
        sum = sum {update} value
    }}
    Ok(sum)
}}
pub fn probe(x:int,y:int,flag:bool)->int {{
    match run(x,y,flag) {{ Ok(v) => v, Err(e) => -e }}
}}"#
            ));
        }
        for index in 0..6 {
            let count = self.index(7) + 1;
            let position = self.index(count + 1);
            let key = self.index(13);
            let (ty, present, absent) = match index % 3 {
                0 => ("Option<int>", "Some(x)", "None"),
                1 => ("Result<Option<int>,int>", "Ok(Some(y))", "Err(x)"),
                _ => ("(Option<int>,int)", "(Some(y),x)", "(None,y)"),
            };
            let mut source = format!(
                r#"
fn wrap<T>(item:T)->Option<T> {{ Some(item) }}
fn first<T>(items:Array<T>, fallback:T)->T {{ items[0] ?? fallback }}
fn replicate<T>(v:T)->Array<T> {{ Array.repeat(v, {count}) }}
fn store<T>(key:int, value:T)->Map<int,T> {{
    var m:Map<int,T> = Map.new()
    m.set(key, value)
    m
}}
pub fn probe(x:int,y:int,flag:bool)->bool {{
    let a:{ty} = if flag {{ {present} }} else {{ {absent} }}
    let values = replicate(a)
    let m = store({key}, first(values, a))
    let copy = [wrap(a), wrap(a)]
    m.get({key}) == Some(a) && copy.get(1) == Some(Some(a))
        && values.get({position}) == Some(a)
}}"#
            );
            if index >= 3 {
                // Fill the local slots before the helpers that probe actually
                // calls. Unused trailing functions would exercise no dispatch.
                use std::fmt::Write;
                let mut prefix = String::new();
                for i in 0..(65 + self.index(16)) {
                    writeln!(prefix, "fn helper_{i}(v:int)->int {{ v }}").unwrap();
                }
                source.insert_str(0, &prefix);
            }
            out.push(source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seeded_interactions_change_and_all_case_numbers_are_stable() {
        let first = programs(20261204);
        let other = programs(u64::MAX);
        assert_eq!(first, programs(20261204));
        assert_eq!((first.len(), other.len()), (216, 216));
        assert!(first[138].contains("n + step(inout n,"));
        assert!(first[167].contains("m.remove(x)"));
        for (index, (a, b)) in first.iter().zip(&other).enumerate().skip(168) {
            assert_ne!(a, b, "static interaction at {index}");
            let module =
                pristine::compile(a).unwrap_or_else(|e| panic!("case {index}: {e:?}\n{a}"));
            if (186..192).contains(&index) {
                let code = module.emit(pristine::EmitTarget::Module, None).unwrap();
                for helper in ["first", "replicate", "__inst_0_wrap", "__inst_0_store"] {
                    let table = code.contains(&format!("function functions.f_{helper}"));
                    assert_eq!(table, index >= 189, "case {index}, helper {helper}");
                }
            }
            pristine::compile(b).unwrap_or_else(|e| panic!("case {index}: {e:?}\n{b}"));
        }
    }
}
