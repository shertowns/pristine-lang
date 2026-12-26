//! Deterministic, well-typed programs. The original seed mapping is also used
//! by the published generated-differential regression suite.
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
    programs
}
