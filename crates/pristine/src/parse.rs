mod nominal;
use super::*;

#[derive(Clone, Copy)]
struct Token<'a> {
    s: &'a str,
    span: Span,
}
fn lex(src: &str) -> Result<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        i += 1;
        if b.is_ascii_whitespace() {
            continue;
        }
        if src[start..].starts_with("//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b.is_ascii_digit() {
            if src[start..].starts_with("0x") {
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
                    i += 1;
                }
            } else {
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                if bytes.get(i) == Some(&b'.') {
                    i += 1;
                    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                }
                if matches!(bytes.get(i), Some(b'e' | b'E')) {
                    i += 1;
                    if matches!(bytes.get(i), Some(b'-' | b'+')) {
                        i += 1;
                    }
                    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                }
            }
            if bytes
                .get(i)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            {
                return Err(error(
                    "E0002",
                    Span { start, end: i + 1 },
                    "invalid numeric literal",
                ));
            }
        } else if b.is_ascii_alphabetic() || b == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
        } else if b == b'"' {
            while i < bytes.len() && !matches!(bytes[i], b'"' | b'\n' | b'\r') {
                i += 1;
            }
            if bytes.get(i) != Some(&b'"') {
                return Err(error(
                    "E0001",
                    Span { start, end: i },
                    "unterminated test name",
                ));
            }
            i += 1;
        } else if ["..", "=>", "::", "->", "==", "!=", "<=", ">=", "&&", "||"]
            .iter()
            .any(|op| src[start..].starts_with(op))
        {
            i += 1;
        } else if !b".{}():,;+-*/!<=>".contains(&b) {
            let end = start + src[start..].chars().next().unwrap().len_utf8();
            return Err(error("E0001", Span { start, end }, "unexpected character"));
        }
        out.push(Token {
            s: &src[start..i],
            span: Span { start, end: i },
        });
    }
    out.push(Token {
        s: "",
        span: Span { start: i, end: i },
    });
    Ok(out)
}

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    at: usize,
    types: std::collections::HashMap<String, Type>,
}
impl<'a> Parser<'a> {
    fn peek(&self) -> Token<'a> {
        self.tokens[self.at]
    }
    fn take(&mut self, s: &str) -> bool {
        if self.peek().s == s {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, s: &str) -> Result<()> {
        if self.take(s) {
            Ok(())
        } else {
            Err(self.expected(s))
        }
    }
    fn expected(&self, what: &str) -> Diagnostic {
        error(
            "E0002",
            self.peek().span,
            format!("expected {what}, found {:?}", self.peek().s),
        )
    }
    fn name(&mut self) -> Result<Name> {
        let t = self.peek();
        if !t
            .s
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || matches!(
                t.s,
                "record"
                    | "enum"
                    | "match"
                    | "fn"
                    | "pub"
                    | "if"
                    | "else"
                    | "let"
                    | "test"
                    | "assert"
                    | "true"
                    | "false"
                    | "int"
                    | "bool"
                    | "number"
                    | "u32"
                    | "i32"
            )
        {
            return Err(self.expected("identifier"));
        }
        self.at += 1;
        Ok(Name {
            text: t.s.into(),
            span: t.span,
        })
    }
    fn ty(&mut self) -> Result<Type> {
        if self.take("int") {
            Ok(Type::Int)
        } else if self.take("number") {
            Ok(Type::Number)
        } else if self.take("u32") {
            Ok(Type::U32)
        } else if self.take("i32") {
            Ok(Type::I32)
        } else if self.take("bool") {
            Ok(Type::Bool)
        } else {
            let n = self.name()?;
            self.types
                .get(&n.text)
                .copied()
                .ok_or_else(|| error("E0204", n.span, "unknown type"))
        }
    }
    fn block(&mut self) -> Result<Block> {
        let start = self.peek().span.start;
        self.expect("{")?;
        let mut statements = Vec::new();
        let mut value = None;
        while self.peek().s != "}" {
            if self.take("let") {
                let name = self.name()?;
                let ty = if self.take(":") {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect("=")?;
                statements.push(Statement::Let(name, ty, self.expr(0)?));
            } else if self.take("assert") {
                statements.push(Statement::Assert(self.expr(0)?));
            } else {
                value = Some(Box::new(self.expr(0)?));
                break;
            }
            self.take(";");
        }
        let end = self.peek().span.end;
        self.expect("}")?;
        Ok(Block {
            statements,
            value,
            span: Span { start, end },
        })
    }
    fn expr(&mut self, min: u8) -> Result<Expr> {
        let t = self.peek();
        let kind = if self.take("match") {
            self.match_expr()?
        } else if self.take("if") {
            let cond = self.expr(0)?;
            let yes = self.block()?;
            self.expect("else")?;
            let no = self.block()?;
            ExprKind::If(Box::new(cond), yes, no)
        } else if self.take("!") {
            ExprKind::Not(Box::new(self.expr(7)?))
        } else if self.take("-") {
            ExprKind::Neg(Box::new(self.expr(7)?))
        } else if self.take("(") {
            let e = self.expr(0)?;
            self.expect(")")?;
            e.kind
        } else if self.take("true") {
            ExprKind::Bool(true)
        } else if self.take("false") {
            ExprKind::Bool(false)
        } else if t.s.starts_with(|c: char| c.is_ascii_digit()) {
            self.at += 1;
            if !t.s.starts_with("0x") && t.s.contains(['.', 'e', 'E']) {
                let value =
                    t.s.parse::<f64>()
                        .map_err(|_| error("E0002", t.span, "invalid number literal"))?;
                ExprKind::Number(
                    numeric::finite(value)
                        .ok_or_else(|| error("E0101", t.span, "number literal is not finite"))?,
                )
            } else {
                let n = if let Some(hex) = t.s.strip_prefix("0x") {
                    if hex.is_empty() {
                        return Err(error("E0002", t.span, "expected hexadecimal digits"));
                    }
                    i64::from_str_radix(hex, 16)
                } else {
                    t.s.parse()
                };
                ExprKind::Int(n.ok().filter(|n| *n <= MAX_INT).ok_or_else(|| {
                    error(
                        "E0101",
                        t.span,
                        "integer literal exceeds the exact int range",
                    )
                })?)
            }
        } else {
            let name = self.name()?;
            if let Some(&ty) = self.types.get(&name.text) {
                self.construct(ty)?
            } else if self.take("(") {
                let mut args = Vec::new();
                if self.peek().s != ")" {
                    loop {
                        args.push(self.expr(0)?);
                        if !self.take(",") {
                            break;
                        }
                    }
                }
                self.expect(")")?;
                ExprKind::Call(name, args)
            } else {
                ExprKind::Name(name)
            }
        };
        let mut left = Expr {
            kind,
            span: Span {
                start: t.span.start,
                end: self.tokens[self.at - 1].span.end,
            },
            ty: None,
        };
        while self.take(".") {
            let field = self.name()?;
            let kind = ExprKind::Field(Box::new(left), field);
            left = Expr {
                span: Span {
                    start: t.span.start,
                    end: self.tokens[self.at - 1].span.end,
                },
                ty: None,
                kind,
            };
        }
        loop {
            let (prec, op) = match self.peek().s {
                "||" => (1, Op::Or),
                "&&" => (2, Op::And),
                "==" => (3, Op::Eq),
                "!=" => (3, Op::Ne),
                "<" => (4, Op::Lt),
                "<=" => (4, Op::Le),
                ">" => (4, Op::Gt),
                ">=" => (4, Op::Ge),
                "+" => (5, Op::Add),
                "-" => (5, Op::Sub),
                "*" => (6, Op::Mul),
                "/" => (6, Op::Div),
                _ => break,
            };
            if prec < min {
                break;
            }
            self.at += 1;
            let right = self.expr(prec + 1)?;
            let span = Span {
                start: left.span.start,
                end: right.span.end,
            };
            left = Expr {
                kind: ExprKind::Bin(op, Box::new(left), Box::new(right)),
                span,
                ty: None,
            };
        }
        Ok(left)
    }
}

pub(super) fn module(src: &str) -> Result<(Module, Vec<(Name, Name)>)> {
    module_at(src, 0)
}
pub(super) fn module_at(src: &str, offset: usize) -> Result<(Module, Vec<(Name, Name)>)> {
    let tokens = lex(src)?;
    let mut types = std::collections::HashMap::new();
    for w in tokens
        .windows(2)
        .filter(|w| matches!(w[0].s, "record" | "enum"))
    {
        let id = Type::Nominal(offset + types.len());
        if types.insert(w[1].s.into(), id).is_some() {
            return Err(error("E0202", w[1].span, "duplicate type"));
        }
    }
    let mut declarations = Vec::new();
    let mut p = Parser {
        types,
        tokens,
        at: 0,
    };
    let mut imports = Vec::new();
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    while !p.peek().s.is_empty() {
        if p.take("use") {
            let alias = if let Some(alias) = p
                .peek()
                .s
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
            {
                let span = p.peek().span;
                p.at += 1;
                Name {
                    text: alias.to_owned(),
                    span,
                }
            } else {
                p.name()?
            };
            p.expect("::")?;
            let function = p.name()?;
            p.expect(";")?;
            imports.push((alias, function));
        } else if p.take("test") {
            let t = p.peek();
            if !t.s.starts_with('"') {
                return Err(p.expected("quoted test name"));
            }
            p.at += 1;
            tests.push(Test {
                source: None,
                name: Name {
                    text: t.s[1..t.s.len() - 1].into(),
                    span: t.span,
                },
                body: p.block()?,
            });
        } else {
            let public = p.take("pub");
            if matches!(p.peek().s, "record" | "enum") {
                declarations.push(p.declaration()?);
                continue;
            }
            p.expect("fn")?;
            let name = p.name()?;
            p.expect("(")?;
            let mut params = Vec::new();
            if p.peek().s != ")" {
                loop {
                    let param = p.name()?;
                    p.expect(":")?;
                    params.push((param, p.ty()?));
                    if !p.take(",") {
                        break;
                    }
                }
            }
            p.expect(")")?;
            p.expect("->")?;
            let result = p.ty()?;
            let mut requires = Vec::new();
            while p.take("requires") {
                requires.push(p.expr(0)?);
            }
            let mut ensures = Vec::new();
            while p.take("ensures") {
                ensures.push(p.expr(0)?);
            }
            functions.push(Function {
                requires,
                ensures,
                checked_entry: false,
                source: None,
                public,
                name,
                params,
                result,
                body: p.block()?,
            });
        }
    }
    Ok((
        Module {
            identity: Arc::default(),
            declarations,
            project: false,
            functions,
            tests,
            order: Vec::new(),
        },
        imports,
    ))
}
