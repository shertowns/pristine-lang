mod contracts;
mod effects;
mod remote_decl;
mod nominal;
#[path = "parse/generic.rs"]
mod schemes;
mod task_scope;
mod realm;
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
                if bytes.get(i) == Some(&b'.') && !out.last().is_some_and(|t: &Token| t.s == ".") {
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
            i = strings::literal(src, start)?.1;
        } else if [
            "??", "..", "=>", "::", "->", "==", "!=", "<=", ">=", "&&", "||", "<<",
        ]
        .iter()
        .any(|op| src[start..].starts_with(op))
        {
            i += 1;
        } else if !b".{}[]():,;+-*/!<=>|&^~".contains(&b) {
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

/// Normalize checked source for location-independent diagnostic snapshots.
pub(crate) fn contract_tokens<'a>(src: &'a str, base: usize, right_shifts: &[usize]) -> Result<Vec<&'a str>> {
    let mut tokens = lex(src)?.into_iter();
    let mut words = Vec::new();
    while let Some(t) = tokens.next() {
        if t.s == ">" && right_shifts.binary_search(&(base + t.span.start)).is_ok() {
            tokens.next();
            words.push(">>");
        } else if !t.s.is_empty() {
            words.push(t.s);
        }
    }
    Ok(words)
}

const PREFIX_PRECEDENCE: u8 = 11;

struct Parser<'a> {
    declaration_types: Vec<(Type, Span)>,
    module_id: usize,
    signals: std::collections::HashMap<String, Type>,
    has_ui: bool,
    has_analytics: bool,
    has_asset_types: bool,
    has_spatial: bool,
    has_engine: bool,
    has_realm: bool,
    has_scopes: bool,
    branches: bool,
    activation: usize,
    scope_names: Vec<String>,
    opaque_resources: std::collections::HashSet<String>,
    resources: std::collections::HashMap<String, (OwnerKind, Name)>,
    map_keys: Vec<(Type, Span)>,
    shared_types: Vec<(Type, Span)>,
    aliases: std::collections::HashMap<String, generic::Alias>,
    declared_aliases: std::collections::HashMap<String, generic::Alias>,
    dense: bool,
    right_shifts: Vec<usize>,
    tokens: Vec<Token<'a>>,
    at: usize,
    applied: Vec<Applied>,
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
        if t.s.starts_with("__release_") || !t
            .s
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || matches!(
                t.s,
                "record"
                    | "enum"
                    | "match"
                    | "fn"
                    | "pub"
                    | "const"
                    | "if"
                    | "else"
                    | "let"
                    | "inout"
                    | "var"
                    | "option"
                    | "uses"
                    | "fails"
                    | "test"
                    | "assert"
                    | "true"
                    | "false"
                    | "int"
                    | "bool"
                    | "string"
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
        if self.take("Connection") { self.has_scopes = true; return Ok(Type::Owner(OwnerKind::Connection)); }
        if matches!(self.peek().s, "Scope" | "TaskScope") { return Ok(Type::Owner(self.owner_type()?)); }
        if let Some((kind, _)) = self.resources.get(self.peek().s) { let ty = Type::Owner(*kind); self.at += 1; return Ok(ty); }
        if matches!(self.peek().s,"Sender"|"Receiver"|"OneshotSender"|"OneshotReceiver") {
            let constructor=self.peek().s;
            self.at+=1;
            self.expect("<")?;
            let payload=self.ty()?;
            self.close_angle()?;
            let kind=if constructor.ends_with("Sender"){channels::Kind::Sender}else{channels::Kind::Receiver};
            self.has_scopes=true;
            return Ok(Applied::intern(&mut self.applied,Applied::Endpoint(kind,payload,constructor.starts_with("Oneshot"))));
        }
        if self.take("Spawner") {
            self.has_scopes = true;
            return Ok(Type::Realm(RealmType::Spawner(self.task_bound()?)));
        }
        if self.take("Panic") { self.has_realm = true; return Ok(Type::Realm(RealmType::Panic)); }
        if self.take("fn") {
            return self.callable_type(None);
        }
        if self.take("dyn") {
            let name = self.name()?;
            return self.trait_type(&name);
        }
        if self.take("(") {
            let fields = self.list(")", |p| p.ty())?;
            if fields.is_empty() { return Ok(Type::Unit); }
            if fields.len() < 2 {
                return Err(self.expected("at least two tuple components"));
            }
            return Ok(Applied::intern(&mut self.applied, Applied::Tuple(fields)));
        }
        if self.take("Array") {
            self.expect("<")?;
            let start = self.peek().span.start;
            let item = self.ty()?;
            let span = Span {
                start,
                end: self.tokens[self.at - 1].span.end,
            };
            generic::element(item, &self.applied, span)?;
            self.dense |= item == Type::Param;
            self.close_angle()?;
            return Ok(Applied::intern(&mut self.applied, Applied::Array(item)));
        }
        if matches!(self.peek().s, "Option" | "Result" | "Map" | "Deque" | "Set" | "atom" | "Completion") {
            let constructor = self.peek().s;
            self.at += 1;
            self.expect("<")?;
            let start = self.peek().span.start;
            let first = self.ty()?;
            if constructor == "Map" {
                self.map_keys.push((
                    first,
                    Span {
                        start,
                        end: self.tokens[self.at - 1].span.end,
                    },
                ));
            }
            let shape = match constructor {
                "Completion" => {
                    self.has_scopes = true;
                    self.has_realm = true;
                    Applied::Completion(first)
                }
                "atom" => Applied::Atom(first),
                "Deque" => Applied::Deque(first),
                "Set" => Applied::Set(first),
                "Option" => Applied::Option(first),
                "Map" => {
                    self.expect(",")?;
                    Applied::Map(first, self.ty()?)
                }
                "Result" => {
                    self.expect(",")?;
                    Applied::Result(first, self.ty()?)
                }
                _ => unreachable!(),
            };
            self.close_angle()?;
            let ty = Applied::intern(&mut self.applied, shape);
            if matches!(constructor, "Deque" | "atom" | "Set" | "Completion") {
                self.shared_types.push((ty, Span { start, end: self.tokens[self.at-1].span.end }));
            }
            Ok(ty)
        } else if let Some(kind) = match self.peek().s {
            "UiBuilder" => Some(UiType::Builder), "UiView" => Some(UiType::View),
            "UiSurface" => Some(UiType::Surface), _ => None,
        } {
            self.at += 1;
            self.has_ui = true;
            self.has_scopes = true;
            Ok(Type::Ui(kind))
        } else if self.take("AppScope") {
            self.has_realm = true;
            Ok(Type::Realm(RealmType::AppScope))
        } else if let Some(kind) = AssetKind::named(self.peek().s) {
            self.has_asset_types = true;
            self.at += 1;
            Ok(Type::Asset(kind))
        } else if let Some(kind) = spatial::Kind::named(self.peek().s).filter(|kind| {
            matches!(kind, spatial::Kind::Vector | spatial::Kind::Pose | spatial::Kind::Color | spatial::Kind::Hit)
                || !(self.types.contains_key(self.peek().s) || self.aliases.contains_key(self.peek().s))
        }) {
            self.at += 1;
            self.has_engine = true;
            self.has_spatial = true;
            Ok(Type::Spatial(kind))
        } else if let Some(class) = HandleClass::named(self.peek().s) {
            self.at += 1;
            self.has_engine = true;
            Ok(Type::Engine(class))
        } else if self.take("int") {
            Ok(Type::Int)
        } else if self.take("number") {
            self.number_type()
        } else if self.take("u32") {
            Ok(Type::U32)
        } else if self.take("i32") {
            Ok(Type::I32)
        } else if self.take("bytes") {
            Ok(Type::Bytes)
        } else if self.take("string") {
            Ok(Type::String)
        } else if self.take("bool") {
            Ok(Type::Bool)
        } else {
            let n = self.qualified_name()?;
            if let Some(alias) = self.aliases.get(&n.text).copied() {
                if !alias.generic {
                    return Ok(alias.body);
                }
                self.expect("<")?;
                let start = self.peek().span.start;
                let arg = self.ty()?;
                let span = Span {
                    start,
                    end: self.tokens[self.at - 1].span.end,
                };
                self.close_angle()?;
                if alias.dense {
                    generic::element(arg, &self.applied, span)?;
                    self.dense |= arg == Type::Param;
                }
                let first = self.applied.len();
                let ty = generic::substitute(alias.body, arg, &mut self.applied, span)?;
                for id in first..self.applied.len() {
                    if matches!(self.applied[id], Applied::Completion(_)) {
                        self.shared_types.push((Type::Applied(id), span));
                    }
                }
                return Ok(ty);
            }
            self.types
                .get(&n.text)
                .copied()
                .ok_or_else(|| error("E0204", n.span, "unknown type"))
        }
    }
    fn statement_branches(a: &Block, b: &Block, followed: bool) -> bool {
        let may_be_write = |block: &Block| {
            block
                .value
                .as_ref()
                .is_none_or(|e| matches!(e.kind, ExprKind::LoopExit(_)) || matches!(&e.kind, ExprKind::Method(_, n, _) if n.text == "set"))
        };
        may_be_write(a) && may_be_write(b) && (followed || a.value.is_none() || b.value.is_none())
    }
    fn discard_tail(block: &mut Block) {
        if let Some(value) = block.value.take() {
            block.statements.push(Statement::Discard(*value));
        }
    }
    fn block(&mut self) -> Result<Block> {
        let start = self.peek().span.start;
        self.expect("{")?;
        let inherited_scopes = self.scope_names.len();
        let mut statements = Vec::new();
        let mut value = None;
        while self.peek().s != "}" {
            if matches!(self.peek().s, "let" | "var") {
                let mutable = self.peek().s == "var";
                self.at += 1;
                if self.tokens.get(self.at+1).is_some_and(|t| t.s=="{") {
                    let record = self.name()?;
                    let ty = *self.types.get(&record.text).ok_or_else(|| error("E0204",record.span,"unknown record pattern"))?;
                    self.expect("{")?;
                    let fields = self.list("}", |p| {
                        let field=p.name()?;
                        let binding=if p.take(":") {p.name()?} else {field.clone()};
                        Ok((field,binding))
                    })?;
                    self.expect("=")?;
                    let owner=self.name()?;
                    statements.push(Statement::UnpackRecord(ty, fields, owner));
                    self.take(";"); continue;
                }
                if self.take("(") {
                    let sender = self.name()?;
                    self.expect(",")?;
                    let receiver = self.name()?;
                    let mut names = vec![sender.clone(), receiver.clone()];
                    while self.take(",") { names.push(self.name()?); }
                    self.expect(")")?;
                    self.expect("=")?;
                    if self.peek().s == "sync" && !mutable {
                        statements.push(self.group(names, None)?);
                        self.take(";"); continue;
                    }
                    if names.len() != 2 { return Err(self.expected("sync")); }
                    let one = self.take("oneshot");
                    if !one { self.expect("channel")?; }
                    self.expect("<")?;
                    let item = self.ty()?;
                    self.close_angle()?;
                    self.expect("(")?;
                    self.expect(")")?;
                    self.has_scopes = true;
                    statements.push(Statement::Channel(sender, receiver, item, one));
                    self.take(";");
                    continue;
                }
                let name = self.name()?;
                let ty = if self.take(":") {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect("=")?;
                if self.peek().s == "race" && !mutable {
                    let span = self.peek().span;
                    let mut group = self.group(vec![], None)?;
                    if self.expression_continues() {
                        let e = Self::group_expression(group, span);
                        statements.push(Statement::Let(name, ty, self.expr_postfix(e, 0)?));
                    } else {
                        let Statement::Group { bindings, hint, .. } = &mut group else { unreachable!() };
                        bindings.push(name);
                        *hint = ty;
                        statements.push(group);
                    }
                    self.take(";"); continue;
                }
                if self.take("move") {
                    if ty.is_some() {return Err(self.expected("inferred owner move"));}
                    let old = self.name()?;
                    if self.scope_names.contains(&old.text) {self.scope_names.push(name.text.clone());}
                    statements.push(Statement::MoveOwner(name, old));
                    self.take(";"); continue;
                }
                if let Some((mut kind, cleanup)) = self.owner_constructor()? {
                    if let (OwnerKind::Task(0), Some(Type::Owner(wanted @ OwnerKind::Task(_)))) = (kind, ty) { kind = wanted; }
                    if ty.is_some_and(|ty| ty != Type::Owner(kind)) {
                        return Err(self.expected("inferred TaskScope binding"));
                    }
                    self.has_scopes = true;
                    self.scope_names.push(name.text.clone());
                    statements.push(Statement::OpenScope(name, kind, cleanup));
                    self.take(";");
                    continue;
                }
                let e = self.expr(0)?;
                statements.push(if mutable {
                    Statement::Var(name, ty, e)
                } else {
                    Statement::Let(name, ty, e)
                });
            } else if self.peek().s == "branch" {
                let span = self.peek().span;
                self.at += 1;
                self.branches = true;
                self.has_scopes = true;
                statements.push(Statement::Branch(Name {text:format!("0branches_{}", self.activation), span}, self.activation_block()?, vec![]));
            } else if matches!(self.peek().s, "race" | "sync") {
                let span = self.peek().span;
                let mut stmt = self.group(vec![], None)?;
                if self.expression_continues() {
                    let expr = Self::group_expression(stmt, span);
                    value = Some(Box::new(self.expr_postfix(expr, 0)?));
                    break;
                }
                if self.peek().s == "}" { value = Some(Box::new(Self::group_value(&mut stmt, span))); }
                statements.push(stmt);
            } else if let Some(stmt) = self.owner_operation()? { statements.push(stmt);
            } else if self.take("for") {
                let (key,item)=if self.take("(") {
                    let key=self.name()?;self.expect(",")?;let item=self.name()?;self.expect(")")?;(Some(key),item)
                } else {(None,self.name()?)};
                self.expect("in")?;
                let next = self.tokens.get(self.at + 1).map(|t| t.s);
                if key.is_none() && self.peek().s == "range" && next == Some("(") {
                    self.at += 2;
                    let first = self.expr(0)?;
                    self.expect(",")?;
                    let end = self.expr(0)?;
                    self.expect(")")?;
                    statements.push(Statement::ForRange(item, first, end, self.block()?));
                } else if next == Some(".") && self.tokens.get(self.at + 2).is_some_and(|t| t.s == "drain") {
                    let map = self.name()?;
                    self.expect(".")?; self.expect("drain")?; self.expect("(")?; self.expect(")")?;
                    statements.push(Statement::ForOwnerMap(key, item, map, self.block()?));
                } else if let Some(key) = key {
                    let source = self.expr(0)?;
                    statements.push(Statement::ForMap(key, item, source, self.block()?));
                } else {
                    let source = self.expr(0)?;
                    let body = self.block()?;
                    statements.push(match source.kind {
                        ExprKind::Name(n) => Statement::ForDrained(item, n, body),
                        _ => Statement::ForArray(item, source, body),
                    });
                }
            } else if self.task_operation() {
                statements.push(self.task_submission_or_drain()?);
            } else if self.peek().s == "resource" && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "{") {
                let span = self.peek().span;
                self.at += 2;
                self.expect("deinit")?;
                statements.push(Statement::LexicalDeinit(span, self.block()?));
                self.expect("}")?;
                self.has_scopes = true;
            } else if self.peek().s == "defer"
                && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "{")
            {
                let span = self.peek().span;
                self.at += 1;
                statements.push(Statement::Defer(span, self.block()?));
            } else if self.take("assert") {
                statements.push(Statement::Assert(self.expr(0)?));
            } else {
                let e = self.expr(0)?;
                if self.take("=") {
                    let place = Place::from_expr(&e)
                        .ok_or_else(|| error("E0211", e.span, "assignment requires a place"))?;
                    statements.push(Statement::Assign(place, self.expr(0)?));
                } else if matches!(e.kind,ExprKind::Match(..)) && self.peek().s == ";" || matches!(
                    e.kind,
                    ExprKind::Realm(RealmExpr::Register(_)) | ExprKind::Engine(..)
                        | ExprKind::Call(..)
                        | ExprKind::ProfileScope(..) | ExprKind::Sleep(..) | ExprKind::RemoteSend(..) | ExprKind::RemoteEvent(..)
                        | ExprKind::Signal(..)
                        | ExprKind::Invoke(..)
                        | ExprKind::Method(..)
                        | ExprKind::Instantiate(..)
                        | ExprKind::Primitive(..) | ExprKind::Bracket(..)
                ) && self.peek().s != "}"
                {
                    statements.push(Statement::Discard(e));
                } else {
                    let statement_position = self.peek().s != "}";
                    match e.kind {
                        ExprKind::If(c, mut a, mut b)
                            if Self::statement_branches(&a, &b, statement_position) =>
                        {
                            Self::discard_tail(&mut a);
                            Self::discard_tail(&mut b);
                            statements.push(Statement::If(None, *c, a, b))
                        }
                        ExprKind::IfLet(n, c, mut a, mut b)
                            if Self::statement_branches(&a, &b, statement_position) =>
                        {
                            Self::discard_tail(&mut a);
                            Self::discard_tail(&mut b);
                            statements.push(Statement::If(Some(n), *c, a, b))
                        }
                        _ => {
                            value = Some(Box::new(e));
                            break;
                        }
                    }
                }
            }
            self.take(";");
        }
        let end = self.peek().span.end;
        self.expect("}")?;
        self.scope_names.truncate(inherited_scopes);
        Ok(Block {
            statements,
            value,
            span: Span { start, end },
        })
    }
    fn expr(&mut self, min: u8) -> Result<Expr> {
        let t = self.peek();
        let kind = if matches!(t.s, "sync" | "race") {
            let group = self.group(vec![], None)?;
            Self::group_expression(group, t.span).kind
        } else if matches!(t.s,"break" | "continue") {
            self.at += 1;
            ExprKind::LoopExit(t.s=="break")
        } else if self.take("[") {
            ExprKind::Array(self.list("]", |p| p.expr(0))?)
        } else if self.take("inout") {
            let root = self.name()?;
            let mut fields = Vec::new();
            while self.take(".") {
                fields.push(self.name()?);
            }
            ExprKind::Inout(Place { root, fields })
        } else if self.take("try") {
            ExprKind::Try(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if matches!(t.s, "Some" | "None" | "Ok" | "Err") {
            self.at += 1;
            let name = Name {
                text: t.s.into(),
                span: t.span,
            };
            let args = if t.s == "None" {
                vec![]
            } else {
                self.expect("(")?;
                self.list(")", |p| p.expr(0))?
            };
            ExprKind::Variant(name, args)
        } else if self.take("match") {
            self.match_expr()?
        } else if self.take("if") {
            let binding = if self.take("let") {
                let n = self.name()?;
                self.expect("=")?;
                Some(n)
            } else {
                None
            };
            let cond = self.expr(0)?;
            let yes = self.block()?;
            let no = if self.take("else") { self.block()? } else if yes.value.as_ref().is_some_and(|e| matches!(e.kind,ExprKind::LoopExit(_))) {
                Block { statements: vec![], value: None, span: yes.span }
            } else { return Err(self.expected("else")); };
            if let Some(n) = binding {
                ExprKind::IfLet(n, Box::new(cond), yes, no)
            } else {
                ExprKind::If(Box::new(cond), yes, no)
            }
        } else if self.take("option") {
            let b = self.block()?;
            ExprKind::OptionBlock(Box::new(Expr {
                span: b.span,
                ty: None,
                kind: ExprKind::Block(b),
            }))
        } else if self.peek().s == "{" {
            ExprKind::Block(self.block()?)
        } else if self.take("~") {
            ExprKind::BitNot(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if self.take("!") {
            ExprKind::Not(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if self.take("-") {
            ExprKind::Neg(Box::new(self.expr(PREFIX_PRECEDENCE)?))
        } else if self.peek().s == "(" && self.tokens.get(self.at + 1).is_some_and(|t| t.s == ")") {
            self.at += 2;
            ExprKind::Unit
        } else if self.take("(") {
            let e = self.expr(0)?;
            if self.take(",") {
                let mut fields = vec![e];
                fields.extend(self.list(")", |p| p.expr(0))?);
                if fields.len() < 2 {
                    return Err(self.expected("at least two tuple components"));
                }
                ExprKind::Tuple(fields)
            } else {
                self.expect(")")?;
                e.kind
            }
        } else if t.s.starts_with('"') {
            self.at += 1;
            ExprKind::String(strings::literal(t.s, 0)?.0)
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
        } else if self.take("impl") {
            self.implementation()?
        } else {
            let name = self.qualified_name()?;
            if self.peek().s == "." && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "send")
                && self.types.contains_key(&format!("{}.Request", name.text)) {
                let request = self.types[&format!("{}.Request", name.text)];
                self.at += 2;
                self.expect("(")?;
                let payload = self.expr(0)?;
                self.expect(")")?;
                ExprKind::RemoteSend(name, request, Box::new(payload))
            } else if self.peek().s == "." && self.tokens.get(self.at + 1).is_some_and(|t| matches!(t.s, "sendTo" | "onClient" | "onServer"))
                && self.types.contains_key(&format!("{}.Request", name.text)) {
                let request = self.types[&format!("{}.Request", name.text)];
                self.at += 1;
                let op = match self.name()?.text.as_str() {
                    "sendTo" => remote::Op::SendTo, "onServer" => remote::Op::OnServer, _ => remote::Op::OnClient,
                };
                self.has_engine |= op != remote::Op::OnClient;
                self.has_scopes |= op != remote::Op::SendTo;
                self.expect("(")?;
                let args = self.list(")", |p| {
                    if op == remote::Op::OnClient && p.take("|") {
                        let param = p.name()?;
                        p.expect("|")?;
                        let body = p.block()?;
                        Ok(Expr { span: body.span, kind: ExprKind::EventHandler(Some(param), body), ty: None })
                    } else {p.expr(0)}
                })?;
                ExprKind::RemoteEvent(name, request, op, args)
            } else if name.text == "UiCore" {
                self.has_ui = true;
                self.has_scopes = true;
                ExprKind::UiBuilder
            } else if let Some(realm) = self.realm_expression(&name)? {
                ExprKind::Realm(realm)
            } else if name.text == "parent_to" && self.take("(") {
                self.has_engine = true;
                ExprKind::Engine(engine::Operation::ParentTo, self.list(")", |p| p.expr(0))?)
            } else if name.text == "Engine" && self.take(".") {
                let member = self.name()?;
                let op = engine::Operation::named(&member)?;
                self.has_spatial |= matches!(op, engine::Operation::Spatial(_));
                self.has_analytics |= op == engine::Operation::LogCustomEvent;
                self.has_engine = true;
                self.expect("(")?;
                ExprKind::Engine(op, self.list(")", |p| {
                    if op.is_subscription() && p.take("|") {
                        let param = p.name()?;
                        p.expect("|")?;
                        let body = p.block()?;
                        Ok(Expr { span: body.span, kind: ExprKind::EventHandler(Some(param), body), ty: None })
                    } else {p.expr(0)}
                })?)
            } else if name.text == "profile" && self.peek().s == "." && self.tokens.get(self.at + 1).is_some_and(|t| t.s == "scope") {
                self.at += 2;
                self.expect("(")?;
                let label = self.expr(0)?;
                self.expect(",")?;
                self.expect("||")?;
                let mut body = self.expr(0)?;
                if let ExprKind::Block(block) = &mut body.kind {
                    block.value.get_or_insert_with(|| Box::new(Expr {
                        kind: ExprKind::Unit, span: block.span, ty: None,
                    }));
                }
                self.expect(")")?;
                ExprKind::ProfileScope(Box::new(label), Box::new(body))
            } else if name.text == "sleep" && self.take("(") {
                self.has_scopes = true;
                let seconds = self.expr(0)?;
                self.expect(")")?;
                ExprKind::Sleep(Box::new(seconds))
            } else if name.text == "atom" && matches!(self.peek().s, "(" | "<") {
                let item = if self.take("<") {
                    let ty = self.ty()?;
                    self.close_angle()?;
                    Some(ty)
                } else { None };
                self.expect("(")?;
                let value = self.expr(0)?;
                self.expect(")")?;
                ExprKind::Atom(item, Box::new(value))
            } else if name.text == "Deque" && self.take(".") {
                self.expect("new")?;
                self.expect("(")?;
                self.expect(")")?;
                ExprKind::EmptyDeque
            } else if name.text == "Set" && self.take(".") {
                self.expect("new")?;
                self.expect("(")?;
                self.expect(")")?;
                ExprKind::EmptySet
            } else if name.text == "Map" && (self.take("(") || self.take(".") && {self.expect("new")?; self.expect("(")?; true}) {
                self.expect(")")?;
                ExprKind::EmptyMap
            } else if let Some(&ty @ Type::Nominal(_)) = self.types.get(&name.text) {
                self.construct(ty)?
            } else if self.explicit_call() {
                self.expect("<")?;
                let start = self.peek().span.start;
                let arg = self.ty()?;
                let span = Span {
                    start,
                    end: self.tokens[self.at - 1].span.end,
                };
                self.expect(">")?;
                self.expect("(")?;
                ExprKind::Instantiate(name, arg, span, self.list(")", |p| p.expr(0))?)
            } else if self.take("(") {
                ExprKind::Call(name, self.list(")", |p| p.expr(0))?)
            } else if self.take("[") {
                let args = self.list("]", |p| p.expr(0))?;
                match self.aliases.get(&name.text) {
                    Some(generic::Alias { generic: false, body: Type::Refined(bounds), .. }) =>
                        ExprKind::Primitive(failure::Primitive::Refine(*bounds), args),
                    _ => ExprKind::Bracket(name, args),
                }
            } else {
                ExprKind::Name(name)
            }
        };
        let left = Expr {
            kind,
            span: Span {
                start: t.span.start,
                end: self.tokens[self.at - 1].span.end,
            },
            ty: None,
        };
        self.expr_postfix(left, min)
    }

    fn expression_continues(&self) -> bool {
        matches!(self.peek().s, "." | "[" | "(" | "&" | "|" | "^" | "<<" | "??" | "||" | "&&" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "+" | "-" | "*" | "/")
    }

    fn transform_argument(&mut self) -> Result<Expr> {
        if !self.take("|") {
            return self.expr(0);
        }
        let param = self.name()?;
        self.expect("|")?;
        let body = self.expr(0)?;
        Ok(Expr { span: body.span, kind: ExprKind::Transform(param, Box::new(body)), ty: None })
    }

    fn expr_postfix(&mut self, mut left: Expr, min: u8) -> Result<Expr> {
        while matches!(self.peek().s, "." | "[" | "(") {
            let start = left.span.start;
            let kind = if self.take("(") {
                ExprKind::Invoke(Box::new(left), self.list(")", |p| p.expr(0))?)
            } else if self.take("[") {
                if self.take("]") {
                    ExprKind::ExtractOption(Box::new(left))
                } else {
                    let key = self.expr(0)?;
                    self.expect("]")?;
                    ExprKind::MapGet(Box::new(left), Box::new(key), Default::default())
                }
            } else {
                self.expect(".")?;
                let t = self.peek();
                let field = if t.s.bytes().all(|b| b.is_ascii_digit()) && !t.s.is_empty() {
                    self.at += 1;
                    Name {
                        text: t.s.into(),
                        span: t.span,
                    }
                } else {
                    self.name()?
                };
                if self.take("(") {
                    let args = if field.text == "connect" && (self.peek().s == "|" || self.peek().s == "||") {
                        let param = if self.take("||") {
                            None
                        } else {
                            self.expect("|")?;
                            let param = self.name()?;
                            self.expect("|")?;
                            Some(param)
                        };
                        let body = self.block()?;
                        let mut args = vec![Expr {span: body.span, kind: ExprKind::EventHandler(param, body), ty: None}];
                        if self.take(",") { args.push(self.expr(0)?); }
                        self.expect(")")?;
                        args
                    } else if matches!(field.text.as_str(), "on_input" | "on_click" | "on_hover" | "on_press")
                        && (self.peek().s == "|" || self.peek().s == "||")
                    {
                        let param = if self.take("||") {
                            None
                        } else {
                            self.expect("|")?;
                            let param = self.name()?;
                            self.expect("|")?;
                            Some(param)
                        };
                        let body = self.block()?;
                        self.expect(")")?;
                        vec![Expr {span: body.span, kind: ExprKind::EventHandler(param, body), ty: None}]
                    } else if matches!(field.text.as_str(), "keyed_rows" | "mount_state") {
                        self.list(")", |p| p.transform_argument())?
                    } else if matches!(field.text.as_str(), "update" | "filter") && self.peek().s == "|" {
                        let transform = self.transform_argument()?;
                        self.expect(")")?;
                        vec![transform]
                    } else { self.list(")", |p| p.expr(0))? };
                    if let ExprKind::Name(n) = &left.kind {
                        if let Some(ty) = self.signals.get(&n.text) {
                            let op = match field.text.as_str() {
                                "connect" => { self.has_scopes = true; SignalOp::Connect },
                                "emit" => SignalOp::Emit,
                                _ => {
                                    return Err(error(
                                        "E0225",
                                        field.span,
                                        "unknown signal operation",
                                    ))
                                }
                            };
                            ExprKind::Signal(n.clone(), op, *ty, args)
                        } else {
                            ExprKind::Method(Box::new(left), field, args)
                        }
                    } else {
                        ExprKind::Method(Box::new(left), field, args)
                    }
                } else {
                    ExprKind::Field(Box::new(left), field)
                }
            };
            left = Expr {
                span: Span {
                    start,
                    end: self.tokens[self.at - 1].span.end,
                },
                ty: None,
                kind,
            };
        }
        loop {
            // Keep each '>' as a type delimiter with its own span. Only a
            // pair of adjacent tokens in infix position forms a right shift.
            let token = self.peek();
            let right_shift = token.s == ">" && self.tokens.get(self.at + 1).is_some_and(|next| {
                next.s == ">" && token.span.end == next.span.start
            });
            let (prec, op) = match if right_shift { ">>" } else { token.s } {
                "||" => (1, Op::Or),
                "&&" => (2, Op::And),
                "==" => (3, Op::Eq),
                "!=" => (3, Op::Ne),
                "<" => (4, Op::Lt),
                "<=" => (4, Op::Le),
                ">" => (4, Op::Gt),
                ">=" => (4, Op::Ge),
                // From loose to tight: comparisons, OR, XOR, AND, shifts, sums,
                // products, then prefix operators. Infix operators associate left.
                "|" => (5, Op::Word(WordOp::Or)),
                "^" => (6, Op::Word(WordOp::Xor)),
                "&" => (7, Op::Word(WordOp::And)),
                "<<" => (8, Op::Word(WordOp::Shl)),
                ">>" => (8, Op::Word(WordOp::Shr)),
                "+" => (9, Op::Add),
                "-" => (9, Op::Sub),
                "*" => (10, Op::Mul),
                "/" => (10, Op::Div),
                _ => break,
            };
            if prec < min {
                break;
            }
            if right_shift {
                self.right_shifts.push(token.span.start);
                self.at += 1;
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
        if min == 0 && self.take("??") {
            let right = self.expr(0)?;
            let span = Span {
                start: left.span.start,
                end: right.span.end,
            };
            left = Expr {
                kind: ExprKind::Default(Box::new(left), Box::new(right)),
                span,
                ty: None,
            };
        }
        Ok(left)
    }
}

pub(super) fn module_at(
    src: &str,
    offset: usize,
    module_id: usize,
    applied: Vec<Applied>,
    available: &std::collections::HashMap<(String, String), generic::Alias>,
    source_path: Option<&std::path::Path>,
) -> Result<(Module, Vec<(Name, Name)>)> {
    let tokens = lex(src)?;
    let mut types = std::collections::HashMap::new();
    for (i, w) in tokens.windows(2).enumerate() {
        let is_remote = w[0].s == "remote"
            && w[1].s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && tokens.get(i + 2).is_some_and(|t| t.s == "{");
        if !is_remote && !matches!(w[0].s, "record" | "enum") { continue; }
        if i > 0 && tokens[i-1].s == "resource" && tokens.get(i+3).is_some_and(|t| matches!(t.s,"deinit"|"async")) { continue; }
        let id = Type::Nominal(offset + types.len());
        let key = if is_remote { format!("{}.Request", w[1].s) } else { w[1].s.into() };
        if types.insert(key, id).is_some() {
            return Err(error("E0202", w[1].span, "duplicate type"));
        }
    }
    let mut declarations = Vec::new();
    let mut p = Parser {
        module_id,
        declaration_types: vec![],
        signals: Default::default(),
        has_ui: false,
        has_analytics: false,
        has_asset_types: false,
        has_spatial: false,
        has_engine: false,
        has_realm: false,
        has_scopes: false,
        branches: false,
        activation: 0,
        scope_names: Vec::new(),
        resources: Default::default(),
        opaque_resources: Default::default(),
        map_keys: vec![],
        shared_types: vec![],
        aliases: Default::default(),
        declared_aliases: Default::default(),
        dense: false,
        applied,
        types,
        right_shifts: Vec::new(),
        tokens,
        at: 0,
    };
    let mut decoders = Vec::new();
    let mut materialized_exports = Vec::new();
    let mut constants = Vec::new();
    let mut serves = Vec::new();
    let mut remotes = Vec::new();
    let mut imports = Vec::new();
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    while !p.peek().s.is_empty() {
        if p.take("serve") {
            serves.push(p.serve_binding()?);
        } else if p.take("use") {
            let alias = if p.peek().s.starts_with('"') {
                let alias = strings::literal(p.peek().s, 0)?.0;
                let span = p.peek().span;
                p.at += 1;
                Name { text: alias, span }
            } else {
                p.name()?
            };
            p.expect("::")?;
            let function = p.name()?;
            p.expect(";")?;
            if let Some(alias_ty) = available.get(&(alias.text.clone(), format!("{}.Request", function.text))) {
                if p.types.insert(format!("{}.Request", function.text), alias_ty.body).is_some() {
                    return Err(error("E0202", function.span, "duplicate remote import"));
                }
            } else if let Some(&ty) = available.get(&(alias.text.clone(), function.text.clone())) {
                if !ty.public {
                    return Err(error("E0402", function.span, "private type alias"));
                }
                if p.types.contains_key(&function.text)
                    || p.aliases.insert(function.text.clone(), ty).is_some()
                {
                    return Err(error("E0202", function.span, "duplicate imported type"));
                }
            } else {
                imports.push((alias, function));
            }
        } else if matches!(p.peek().s, "test" | "property") {
            let property = p.peek().s == "property";
            p.at += 1;
            let t = p.peek();
            if !t.s.starts_with('"') {
                return Err(p.expected("quoted test name"));
            }
            p.at += 1;
            let params = if property {
                p.expect("(")?;
                Some(p.list(")", |p| {
                    let name = p.name()?;
                    p.expect(":")?;
                    let ty = p.ty()?;
                    Ok((name, p.inline_refinement(ty)?))
                })?)
            } else { None };
            tests.push(Test {
                params,
                source: None,
                name: Name {
                    text: strings::literal(t.s, 0)?.0,
                    span: t.span,
                },
                body: p.block()?,
            });
        } else {
            let public = p.take("pub");
            let keyword = p.peek().s;
            if matches!(keyword, "factory" | "config" | "asset" | "scene") {
                p.at += 1;
                let name = p.name()?;
                let mode = match keyword {
                    "factory" => Materialization::Factory,
                    "config" if p.peek().s == "=" => Materialization::Config,
                    _ => {
                        functions.push(p.content_declaration(public, keyword, name)?);
                        continue;
                    }
                };
                if !public { return Err(error("E0240", name.span, format!("a host {keyword} requires pub"))); }
                p.expect("=")?;
                let producer = p.name()?;
                p.expect(";")?;
                materialized_exports.push(MaterializedExport { name, producer, mode });
                continue;
            }
            if p.take("decoder") {
                let name = p.name()?;
                if !public { return Err(error("E0240", name.span, "a host decoder requires pub")); }
                p.expect(":")?;
                let ty = p.ty()?;
                let max_entries = if p.take("max_entries") {
                    if let Ok(count) = p.peek().s.parse::<u32>() {
                        p.at += 1;
                        Some(DecoderLimit::Count(count))
                    } else {
                        let name = p.name().map_err(|_| {
                            p.expected("an unsigned 32-bit decimal entry limit or integer constant name")
                        })?;
                        Some(DecoderLimit::Constant(name))
                    }
                } else { None };
                p.expect(";")?;
                decoders.push(HostDecoder { name, ty, max_entries });
                continue;
            }
            if p.take("const") {
                let name = p.name()?;
                p.expect(":")?;
                let ty = p.ty()?;
                p.expect("=")?;
                let value = p.expr(0)?;
                constants::Constant::validate_literal(&value)?;
                p.take(";");
                constants.push(constants::Constant { name, public, ty, value });
                continue;
            }
            if p.take("remote") {
                let (remote, decl) = p.remote_declaration()?;
                declarations.push(decl);
                remotes.push(remote);
                continue;
            }
            if p.take("opaque") {
                if p.peek().s == "record" {
                    let mut decl=p.declaration()?;
                    if !matches!(&decl.shape,Shape::Record(fields) if fields.is_empty()) {return Err(error("E0240",decl.name.span,"opaque record cannot expose fields"));}
                    if public { p.declaration_types.push((decl.id, decl.name.span)); }
                    decl.opaque=true;
                    declarations.push(decl);
                    continue;
                }
                p.expect("resource")?;
                p.opaque_resources.insert(p.peek().s.to_owned());
                functions.push(p.resource_declaration()?);
                continue;
            }
            if p.take("resource") {
                if p.peek().s == "record" && p.tokens.get(p.at+1).is_some_and(|n| p.types.contains_key(n.s)) {
                    p.has_scopes = true;
                    let mut declaration = p.declaration()?;
                    if public { p.declaration_types.push((declaration.id, declaration.name.span)); }
                    declaration.resource = true;
                    declarations.push(declaration);
                } else { functions.push(p.resource_declaration()?); }
                continue;
            }
            if p.take("trait") {
                p.trait_declaration(public)?;
                continue;
            }
            if p.take("signal") {
                p.signal_declaration(public)?;
                continue;
            }
            if p.take("type") {
                p.alias(public)?;
                continue;
            }
            if matches!(p.peek().s, "record" | "enum") {
                let d = p.declaration()?;
                if public { p.declaration_types.push((d.id, d.name.span)); }
                declarations.push(d);
                continue;
            }
            let native = p.take("native");
            let native_client = native && p.take("client");
            let native_wait = native && !native_client && p.take("wait");
            let native_net = if native && !native_client && p.take("net") {
                p.expect("(")?;
                let endpoint = p.name()?;
                let request = *p.types.get(&format!("{}.Request", endpoint.text))
                    .ok_or_else(|| error("E0252", endpoint.span, "import the native remote schema"))?;
                p.expect(")")?;
                Some((endpoint, request))
            } else { None };
            p.expect("fn")?;
            let name = p.name()?;
            let (param, bound) = p.function_parameter()?;
            p.dense = false;
            p.expect("(")?;
            let mut params = Vec::new();
            let mut inout = Vec::new();
            if p.peek().s != ")" {
                loop {
                    let param = p.name()?;
                    p.expect(":")?;
                    inout.push(p.take("inout"));
                    let ty = p.ty()?;
                    params.push((param, p.inline_refinement(ty)?));
                    if !p.take(",") {
                        break;
                    }
                }
            }
            p.expect(")")?;
            let result = if p.take("->") { p.ty()? } else { Type::Unit };
            let (effects, explicit_authority) = p.effect_contract(false)?;
            let signature_end = p.tokens[p.at - 1].span.end;
            let mut requires = Vec::new();
            while p.take("requires") {
                requires.push(p.expr(0)?);
            }
            let mut ensures = Vec::new();
            while p.take("ensures") {
                ensures.push(p.expr(0)?);
            }
            for (n, ty) in &params { if matches!(ty, Type::Owner(_)) { p.scope_names.push(n.text.clone()); } }
            let body = if native {
                p.expect(";")?;
                Block { statements: vec![], value: None, span: name.span }
            } else { p.activation_block()? };
            p.scope_names.clear();
            if let Some(param) = &param {
                p.types.remove(&param.text);
            }
            functions.push(Function {
                references: Vec::new(),
                config: None,
                signature_end,
                native,
                native_wait,
                native_net,
                native_client,
                deinit: false, acquires: false,
                explicit_authority,
                bound,
                generic: param.is_some(),
                dense: p.dense,
                requires,
                ensures,
                propagates: false,
                guard_arguments: false,
                checked_entry: false,
                checked_return: false,
                snapshots: Vec::new(),
                effects,
                source: None,
                public,
                name,
                params,
                inout,
                result,
                body,
            });
        }
    }
    // Reports reprint checked source. Preserve actual shifts while keeping
    // nested generic delimiters in their existing canonical spelling.
    let mut right_shifts = std::collections::BTreeMap::new();
    if let Some(path) = source_path.filter(|_| !p.right_shifts.is_empty()) {
        right_shifts.insert(path.to_owned(), p.right_shifts);
    }
    Ok((
        Module {
            right_shifts,
            constants,
            has_asset_types: p.has_asset_types,
            assets: Default::default(),
            serve_type_sources: Default::default(),
            generated_sources: Default::default(),
            source_routes: Default::default(),
            declaration_types: p.declaration_types,
            decoders,
            materialized_exports,
            serves,
            store_binding: None,
            store_authorized: false,
            marketplace_authorized: false,
            marketplace_binding: None,
            release: false,
            store_schema: None,
            remotes, remote_uses: Default::default(), transport_realm: None, remote_targets: Default::default(), remote_outbox: Default::default(),
            proof_inputs: Default::default(),
            proof_assumptions: Default::default(),
            native_modules: Default::default(),
            player_handlers: Default::default(),
            has_ui: p.has_ui,
            has_analytics: p.has_analytics,
            analytics_events: Default::default(),
            model_native_point_to_local: Default::default(),
            model_blockcast: Default::default(),
            model_scene: Default::default(),
            profile_events: Default::default(),
            gameplay_seeds: Default::default(),
            model_players: Default::default(),
            resource_counts: Default::default(),
            signal_handlers: Default::default(),
            has_spatial: p.has_spatial,
            has_engine: p.has_engine,
            has_realm: p.has_realm,
            initializers: Default::default(),
            has_scopes: p.has_scopes,
            applied: p.applied,
            map_keys: p.map_keys,
            shared_types: p.shared_types,
            aliases: p.declared_aliases,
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
