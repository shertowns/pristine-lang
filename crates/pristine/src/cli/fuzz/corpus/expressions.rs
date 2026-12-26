//! Exercise evaluation boundaries that change when expressions are outlined,
//! vector operations are split into coordinates, or builders are snapshotted.
use super::Generator;

impl Generator {
    pub(super) fn expressions(&mut self, out: &mut Vec<String>) {
        self.spatial_order(out);
        self.fallbacks(out);
        self.comparators(out);
        self.snapshots(out);
    }

    fn spatial_order(&mut self, out: &mut Vec<String>) {
        for case in 0..6 {
            let delta = 1 + self.index(1021);
            let change = if case % 2 == 0 {
                "shift(inout n)"
            } else {
                "{ n = n+offset; Engine.vector(to_number(n),0.0,0.0) }"
            };
            let op = self.pick(&["Engine.x", "Engine.magnitude"]);
            let scalar = format!("{op}(Engine.add({change}, Engine.vector(0.0,0.0,0.0)))");
            let body = match case {
                0 => format!("pair(n,{scalar}) == (start,expected)"),
                1 => format!("(n,{scalar}) == (start,expected)"),
                2 => format!("[to_number(n),{scalar}] == [to_number(start),expected]"),
                3 => format!("let p = Sample {{ a:n, b:{scalar} }}; p.a == start && p.b == expected"),
                4 => format!("var p = Sample {{ a:n, b:{scalar} }}; p.a = p.a+1; p.a == start+1 && p.b == expected"),
                _ => format!("var a = [to_number(n),{scalar}]; a = a.push(to_number(n)); a == [to_number(start),expected,expected]"),
            };
            // Nonnegative small integers make the axial length exact.
            out.push(format!(
                r#"
record Sample {{ a:int, b:number }}
fn pair(a:int,b:number) -> (int,number) {{ (a,b) }}
fn shift(n:inout int) -> Vector3 {{ n = n+{delta}; Engine.vector(to_number(n),0.0,0.0) }}
pub fn probe(x:int,y:int,flag:bool)->bool {{
    let start = clamp(if flag {{ x }} else {{ y }},0,100000)
    let offset = {delta}
    let expected = to_number(start+offset)
    var n = start
    let matches = {{ {body} }}
    matches && n == start+offset
}}"#
            ));
        }
    }

    fn fallbacks(&mut self, out: &mut Vec<String>) {
        for case in 0..6 {
            let extra = 1 + self.index(127);
            let count = [1, 16, 17, 24, 25, 48][case] + self.index(5);
            let (ty, value, read) = if case % 2 == 0 {
                (
                    "Option<int>",
                    "if flag { Some(y) } else { None }",
                    "v[] ?? ",
                )
            } else {
                ("Array<int>", "if flag { [] } else { [y] }", "v[0] ?? ")
            };
            let fallback = format!("{}return x", read.repeat(count));
            let compute = match case % 3 {
                0 => format!("let n = {fallback}; n+{extra}"),
                1 => format!("apply(|v| {{ let n = {fallback}; n+{extra} }}, input)"),
                _ => format!("var total = 0; for i in range(0,2) {{ let n = {fallback}; total = total+n+i+{extra} }}; total"),
            };
            let name = if case % 3 == 1 { "input" } else { "v" };
            out.push(format!(
                r#"
fn apply(f:fn({ty})->int, arg:{ty}) -> int {{ f(arg) }}
pub fn probe(x:int,y:int,flag:bool)->int {{
    let {name}:{ty} = {value}
    {compute}
}}"#
            ));
        }
    }

    fn comparators(&mut self, out: &mut Vec<String>) {
        for case in 0..6 {
            let extra = self.index(10007);
            let depth = [1, 22, 23, 24, 25, 48][case] + self.index(4);
            let (setup, expr) = match case % 3 {
                0 => ("", "(a-b)*direction"),
                1 => ("let delta = a-b;", "delta*direction"),
                _ => ("let left = a*direction;", "left-b*direction"),
            };
            let nested = format!("{}{expr}{}", "identity(".repeat(depth), ")".repeat(depth));
            let index = self.index(5);
            out.push(format!(
                r#"
fn identity(z:int) -> int {{ z }}
pub fn probe(x:int,y:int,flag:bool)->int {{
    let direction = if flag {{ 1 }} else {{ -1 }}
    let xs = [clamp(x,-10000,10000),clamp(y,-10000,10000),{extra},0,-{extra}]
    let ordered = xs.sort_by(|a,b| {{ {setup} {nested} }})
    ordered[{index}] ?? -20000
}}"#
            ));
        }
    }

    fn snapshots(&mut self, out: &mut Vec<String>) {
        // The builder is read before a later operand changes it. Cover
        // absent, present-none and present-value in both container kinds.
        for case in 0..6 {
            let key = self.index(40001);
            let (before, after) = match case % 3 {
                0 => ("None", "Some(y)"),
                1 => ("Some(x)", "None"),
                _ => ("Some(y)", "Some(x)"),
            };
            let body = if case < 3 {
                format!(
                    r#"
    var a:Array<Option<int>> = [before,Some({key})]
    let saved = (a,{{ a[0] = after; a }})
    a = a.push(None)
    saved.0.get(0) == Some(before) && saved.1.get(0) == Some(after) &&
        saved.1.get(2) == None && a.get(2) == Some(None)"#
                )
            } else {
                format!(
                    r#"
    var m:Map<int,Option<int>> = Map.new()
    m.set({key},before)
    let saved = (m,{{ m.set({key},after); m }})
    m.remove({key})
    saved.0.get({key}) == Some(before) && saved.1.get({key}) == Some(after) && m.get({key}) == None"#
                )
            };
            out.push(format!(
                r#"
pub fn probe(x:int,y:int,flag:bool)->bool {{
    let before:Option<int> = if flag {{ {before} }} else {{ {after} }}
    let after:Option<int> = if flag {{ {after} }} else {{ {before} }}
    {body}
}}"#
            ));
        }
    }
}
