use super::*;
use std::collections::HashSet;
use std::fmt::Write;

pub enum Target<'a> {
    Module,
    Tests,
    Call(&'a str, &'a [Value]),
}
pub use Target as EmitTarget;

#[derive(Default)]
struct Emitter {
    helpers: HashSet<String>,
    location: String,
}

impl Emitter {
    fn set_source(&mut self, source: Option<&SourceFile>) {
        self.location.clear();
        if let Some(source) = source {
            // Escape the filename for a double-quoted Luau literal.
            for byte in source.path.to_string_lossy().bytes() {
                match byte {
                    b' '..=b'~' if !matches!(byte, b'"' | b'\\') => {
                        self.location.push(char::from(byte))
                    }
                    _ => write!(self.location, "\\{byte:03}").unwrap(),
                }
            }
            self.location.push_str(" at ");
        }
    }

    fn runtime(&mut self) -> String {
        if self.helpers.is_empty() {
            return String::new();
        }
        // Helpers are in dependency order so a single reverse pass closes the
        // set of required definitions, including constants and local functions.
        let (source, _) = numeric::LUAU.split_once("--@end").unwrap();
        let mut selected = Vec::new();
        for section in source
            .split("--@helper ")
            .skip(1)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let (header, body) = section.split_once('\n').unwrap();
            let mut names = header.split_whitespace();
            if self.helpers.contains(names.next().unwrap()) {
                self.helpers.extend(names.map(str::to_owned));
                selected.push(body);
            }
        }
        let mut out = String::from("local numeric = {}\n");
        for body in selected.into_iter().rev() {
            out.push_str(body);
        }
        out
    }

    fn arithmetic(&mut self, ty: Type, op: &str, a: &str, b: &str, at: usize) -> String {
        let prefix = match ty {
            Type::Int => "int",
            Type::Number => "number",
            Type::U32 => "u32",
            Type::I32 => "i32",
            Type::Bool | Type::Nominal(_) => unreachable!(),
        };
        let name = format!("{prefix}_{op}");
        self.helpers.insert(name.clone());
        let call = format!("numeric.{name}({a}, {b})");
        match ty {
            Type::Int | Type::Number => {
                let message = if ty == Type::Int {
                    "integer overflow"
                } else {
                    "non-finite numeric result"
                };
                format!(
                    "(assert({call}, \"R0001: {message} at {}byte {at}\"))",
                    self.location
                )
            }
            _ => call,
        }
    }

    fn entry_guards(&mut self, f: &Function) -> String {
        let mut out = String::new();
        for (p, ty) in &f.params {
            let v = format!("v_{}", p.text);
            let condition = match ty {
                Type::Nominal(id) => format!("type({v}) == 'table' and nominal_types[{v}] == {id}"),
                Type::Bool => format!("type({v}) == 'boolean'"),
                Type::Number => {
                    self.helpers.insert("finite".into());
                    format!("type({v}) == 'number' and numeric.finite({v}) ~= nil")
                }
                ty => {
                    let (lo, hi) = match ty {
                        Type::Int => (-MAX_INT, MAX_INT),
                        Type::I32 => (i32::MIN.into(), i32::MAX.into()),
                        Type::U32 => (0, u32::MAX.into()),
                        _ => unreachable!(),
                    };
                    format!("type({v}) == 'number' and {v} >= {lo} and {v} <= {hi} and {v} == math.floor({v})")
                }
            };
            writeln!(
                out,
                "    assert({condition}, 'E0301: invalid argument {}')",
                p.text
            )
            .unwrap();
            if matches!(ty, Type::Int | Type::I32 | Type::U32) {
                writeln!(out, "    if {v} == 0 then {v} = 0 end").unwrap();
            }
        }
        out
    }

    fn block(&mut self, b: &Block, indent: &str) -> String {
        let mut out = String::new();
        for s in &b.statements {
            match s {
                Statement::Let(n, _, e) => writeln!(
                    out,
                    "{indent}local v_{}: {} = {}",
                    n.text,
                    e.ty.unwrap().luau(),
                    self.expr(e)
                )
                .unwrap(),
                Statement::Assert(e) => writeln!(
                    out,
                    "{indent}assert({}, \"R0002: assertion failed at {}byte {}\")",
                    self.expr(e),
                    self.location,
                    e.span.start
                )
                .unwrap(),
            }
        }
        if let Some(e) = &b.value {
            writeln!(out, "{indent}return {}", self.expr(e)).unwrap();
        }
        out
    }
    fn branch(&mut self, b: &Block) -> String {
        let tail = b.value.as_ref().unwrap();
        if b.statements.is_empty() {
            return self.expr(tail);
        }
        format!(
            "(function(): {}\n{}end)()",
            tail.ty.unwrap().luau(),
            self.block(b, "    ")
        )
    }
    fn expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Construct(Type::Nominal(id), tag, args, base) => {
                let mut fields = Vec::new();
                if let Some(tag) = tag {
                    fields.push(format!("tag = '{}'", tag.text));
                }
                for (i, (n, arg)) in args.iter().enumerate() {
                    let key = n
                        .as_ref()
                        .map(|n| format!("f_{}", n.text))
                        .unwrap_or_else(|| format!("p_{i}"));
                    fields.push(format!("{key} = {}", self.expr(arg)));
                }
                if let Some(base) = base {
                    format!("(function() local edits = {{{}}}; local value = table.clone({}); for k,v in edits do (value :: any)[k] = v end; return seal({id}, value) end)()",fields.join(", "),self.expr(base))
                } else {
                    format!("seal({id}, {{{}}})", fields.join(", "))
                }
            }
            ExprKind::Construct(..) => unreachable!(),
            ExprKind::Field(base, n) => format!("({}).f_{}", self.expr(base), n.text),
            ExprKind::Match(value, arms) => {
                let mut out = format!(
                    "(function(): {}\nlocal subject = {}\n",
                    e.ty.unwrap().luau(),
                    self.expr(value)
                );
                for (i, a) in arms.iter().enumerate() {
                    writeln!(
                        out,
                        "{} subject.tag == '{}' then",
                        if i == 0 { "if" } else { "elseif" },
                        a.variant.text
                    )
                    .unwrap();
                    for (i, n) in a.bindings.iter().enumerate() {
                        writeln!(out, "local v_{} = subject.p_{i}", n.text).unwrap();
                    }
                    out.push_str(&self.block(&a.body, "    "));
                }
                out.push_str("end\nerror('invalid variant')\nend)()");
                out
            }
            ExprKind::Number(n) => format!("{n:e}"),
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Name(n) => format!("v_{}", n.text),
            ExprKind::Call(n, args) => format!(
                "functions.f_{}({})",
                n.text,
                args.iter()
                    .map(|arg| self.expr(arg))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ExprKind::Neg(a) => {
                let a = self.expr(a);
                let ty = e.ty.unwrap();
                if ty == Type::Number {
                    format!("(-({a}))")
                } else {
                    self.arithmetic(ty, "sub", "0", &a, e.span.start)
                }
            }
            ExprKind::Not(a) => format!("(not {})", self.expr(a)),
            ExprKind::If(c, a, b) => format!(
                "(if {} then {} else {})",
                self.expr(c),
                self.branch(a),
                self.branch(b)
            ),
            ExprKind::Bin(op, a, b) => {
                if matches!(op, Op::Eq | Op::Ne) && matches!(a.ty, Some(Type::Nominal(_))) {
                    return format!(
                        "({}same_value({}, {}))",
                        if matches!(op, Op::Ne) { "not " } else { "" },
                        self.expr(a),
                        self.expr(b)
                    );
                }
                let a = self.expr(a);
                let b = self.expr(b);
                let symbol = match op {
                    Op::Add | Op::Sub | Op::Mul | Op::Div => {
                        let name = match op {
                            Op::Add => "add",
                            Op::Sub => "sub",
                            Op::Mul => "mul",
                            _ => "div",
                        };
                        return self.arithmetic(e.ty.unwrap(), name, &a, &b, e.span.start);
                    }
                    Op::Eq => "==",
                    Op::Ne => "~=",
                    Op::Lt => "<",
                    Op::Le => "<=",
                    Op::Gt => ">",
                    Op::Ge => ">=",
                    Op::And => "and",
                    Op::Or => "or",
                };
                format!("({a} {symbol} {b})")
            }
        }
    }
}
impl Module {
    pub fn emit(&self, target: Target<'_>, optimize: Option<u8>) -> Result<String> {
        let mut out = String::new();
        if let Some(level) = optimize {
            if level > 2 {
                return Err(error(
                    "E0302",
                    Span { start: 0, end: 0 },
                    "optimization level must be 0, 1 or 2",
                ));
            }
            writeln!(out, "--!optimize {level}").unwrap();
        }
        out.push_str("--!strict\n");
        let header_len = out.len();
        if !self.declarations.is_empty() {
            out.push_str(include_str!("nominal.luau"));
            for d in &self.declarations {
                let body = match &d.shape {
                    Shape::Record(fs) => format!(
                        "{{ {} }}",
                        fs.iter()
                            .map(|(n, t)| format!("f_{}: {}", n.text, t.luau()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    Shape::Enum(vs) => vs
                        .iter()
                        .map(|(v, fs)| {
                            let mut fields = vec![format!("tag: '{}'", v.text)];
                            fields.extend(
                                fs.iter()
                                    .enumerate()
                                    .map(|(i, (_, t))| format!("p_{i}: {}", t.luau())),
                            );
                            format!("{{ {} }}", fields.join(", "))
                        })
                        .collect::<Vec<_>>()
                        .join(" | "),
                };
                writeln!(
                    out,
                    "-- {}\ntype {} = {}",
                    d.name.text,
                    d.id.luau(),
                    if body.is_empty() { "never" } else { &body }
                )
                .unwrap();
            }
        }
        out.push_str("local functions = {}\n");
        let mut emitter = Emitter::default();
        for &idx in &self.order {
            let f = &self.functions[idx];
            if self.project {
                emitter.set_source(f.source.as_deref());
            }
            let params = f
                .params
                .iter()
                .map(|(n, t)| format!("v_{}: {}", n.text, t.luau()))
                .collect::<Vec<_>>()
                .join(", ");
            let mut guards = if f.public {
                emitter.entry_guards(f)
            } else {
                String::new()
            };
            if f.checked_entry {
                for pre in &f.requires {
                    writeln!(
                        guards,
                        "    assert({}, \"R0003: precondition false at {}byte {}\")",
                        emitter.expr(pre),
                        emitter.location,
                        pre.span.start
                    )
                    .unwrap();
                }
            }
            writeln!(
                out,
                "function functions.f_{}({params}): {}\n{}{}end",
                f.name.text,
                f.result.luau(),
                guards,
                emitter.block(&f.body, "    ")
            )
            .unwrap();
        }
        match target {
            Target::Module => {
                out.push_str("return {\n");
                for f in &self.functions {
                    if f.public {
                        writeln!(
                            out,
                            "    [\"{}\"] = functions.f_{},",
                            f.name.text, f.name.text
                        )
                        .unwrap();
                    }
                }
                out.push_str("}\n");
            }
            Target::Tests => {
                for t in &self.tests {
                    if self.project {
                        emitter.set_source(t.source.as_deref());
                    }
                    writeln!(out, "do\n{}end", emitter.block(&t.body, "    ")).unwrap();
                }
            }
            Target::Call(name, args) => {
                self.check_entry(name, args)?;
                let f = self.functions.iter().find(|f| f.name.text == name).unwrap();
                let args = args
                    .iter()
                    .map(Value::luau_literal)
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    out,
                    "local result: {} = functions.f_{name}({args})",
                    f.result.luau()
                )
                .unwrap();
                match f.result {
                    Type::Int | Type::U32 | Type::I32 => out.push_str(
                        "print(if result == 0 then \"0\" else string.format(\"%.0f\", result))\n",
                    ),
                    Type::Number => out.push_str("print(string.format(\"%.17g\", result))\n"),
                    Type::Nominal(_) => {
                        let names = self
                            .declarations
                            .iter()
                            .map(|d| {
                                format!(
                                    "[{}] = '{}'",
                                    match d.id {
                                        Type::Nominal(id) => id,
                                        _ => unreachable!(),
                                    },
                                    d.name.text
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        writeln!(out, "local names: {{[number]: string}} = {{{names}}}").unwrap();
                        out.push_str(include_str!("nominal_display.luau"));
                    }
                    Type::Bool => out.push_str("print(tostring(result))\n"),
                }
            }
        }
        out.insert_str(header_len, &emitter.runtime());
        Ok(out)
    }
}
