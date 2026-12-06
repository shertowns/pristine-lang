mod stmt;
mod expr;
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
    newline_before: bool,
}
fn lex(src: &str) -> Result<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut saw_newline = false;
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        i += 1;
        if b.is_ascii_whitespace() {
            if b == b'\n' {
                saw_newline = true;
            }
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
            newline_before: saw_newline,
        });
        saw_newline = false;
    }
    out.push(Token {
        s: "",
        span: Span { start: i, end: i },
        newline_before: saw_newline,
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

/// Collect top-level `mod <name>;` declarations from a source file without
/// touching `mod[a, b]` modulo expressions inside blocks.
pub(crate) fn top_level_mods(src: &str) -> Result<Vec<(String, Span, Span)>> {
    let tokens = lex(src)?;
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < tokens.len() {
        match tokens[i].s {
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            "mod" if depth == 0 => {
                let start = tokens[i].span.start;
                let Some(name_tok) = tokens.get(i + 1) else {
                    return Err(error("E0002", tokens[i].span, "expected module name"));
                };
                if name_tok.s.is_empty()
                    || !name_tok
                        .s
                        .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                {
                    return Err(error("E0002", name_tok.span, "expected module name"));
                }
                let Some(semi) = tokens.get(i + 2).filter(|t| t.s == ";") else {
                    let span = tokens.get(i + 2).map_or(name_tok.span, |t| t.span);
                    return Err(error("E0002", span, "expected ';' after module declaration"));
                };
                out.push((
                    name_tok.s.to_owned(),
                    Span { start, end: semi.span.end },
                    name_tok.span,
                ));
                i += 2;
            }
            _ => {}
        }
        i += 1;
    }
    Ok(out)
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
    has_scheduler: bool,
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
            self.has_scheduler=true;
            return Ok(Applied::intern(&mut self.applied,Applied::Endpoint(kind,payload,constructor.starts_with("Oneshot"))));
        }
        if self.take("Spawner") {
            self.has_scopes = true;
            self.has_scheduler = true;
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
                    self.has_scheduler = true;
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
            self.has_scheduler = true;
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
        } else if let Some(class) = HandleClass::named(self.peek().s).filter(|class| {
            class.is_core()
                || !(self.types.contains_key(self.peek().s) || self.aliases.contains_key(self.peek().s))
        }) {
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
            self.types.get(&n.text).copied().ok_or_else(|| {
                const BUILTIN_TYPES: &[&str] = &[
                    "int", "number", "bool", "string", "bytes", "u32", "i32",
                    "Array", "Map", "Set", "Option", "Result", "Deque", "atom",
                    "Instance", "Folder", "Model", "Player", "AudioPlayer", "BasePart",
                    "Part", "MeshPart", "Humanoid", "Sound", "ProximityPrompt", "Highlight",
                    "Attachment", "PointLight", "SpotLight", "SurfaceLight", "ParticleEmitter",
                    "Vector2", "Vector3", "CFrame", "Color3", "UDim", "UDim2", "Font",
                    "SpatialHit", "Connection", "Scope", "TaskScope", "AppScope",
                    "UiBuilder", "UiView", "UiSurface", "ImageAsset", "SoundAsset", "MeshAsset",
                ];
                let hint = suggest(
                    &n.text,
                    self.types
                        .keys()
                        .chain(self.aliases.keys())
                        .map(String::as_str)
                        .chain(BUILTIN_TYPES.iter().copied()),
                );
                error("E0204", n.span, with_hint("unknown type", hint))
            })
        }
    }
}

pub(super) fn module_at(
    src: &str,
    offset: usize,
    module_id: usize,
    applied: Vec<Applied>,
    available: &std::collections::HashMap<(String, String), generic::Alias>,
    source_path: Option<&std::path::Path>,
    source_file: Option<&project::SourceFile>,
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
        has_scheduler: false,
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
    let mut alias_origins: std::collections::HashMap<String, (String, String, usize)> =
        Default::default();
    let mut remote_origins: std::collections::HashMap<String, (String, String, usize)> =
        Default::default();
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    while !p.peek().s.is_empty() {
        if p.peek().s == "mod" {
            return Err(error(
                "E0401",
                p.peek().span,
                "module declarations require compiling from a file or package directory",
            ));
        } else if p.take("serve") {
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
            let file_id = source_file.map_or(0, |s| s.file_id_at(function.span.start));
            if let Some(alias_ty) = available.get(&(alias.text.clone(), format!("{}.Request", function.text))) {
                let key = format!("{}.Request", function.text);
                if p.types.contains_key(&key) {
                    let same_from_other_file = remote_origins.get(&key).is_some_and(|(a, n, f)| {
                        a == &alias.text && n == &function.text && *f != file_id
                    });
                    if !same_from_other_file {
                        return Err(error("E0202", function.span, "duplicate remote import"));
                    }
                } else {
                    p.types.insert(key.clone(), alias_ty.body);
                    remote_origins.insert(key, (alias.text, function.text, file_id));
                }
            } else if let Some(&ty) = available.get(&(alias.text.clone(), function.text.clone())) {
                if !ty.public {
                    return Err(error("E0402", function.span, "private type alias"));
                }
                if p.types.contains_key(&function.text) {
                    return Err(error("E0202", function.span, "duplicate imported type"));
                }
                if p.aliases.contains_key(&function.text) {
                    let same_from_other_file =
                        alias_origins.get(&function.text).is_some_and(|(a, n, f)| {
                            a == &alias.text && n == &function.text && *f != file_id
                        });
                    if !same_from_other_file {
                        return Err(error("E0202", function.span, "duplicate imported type"));
                    }
                } else {
                    p.aliases.insert(function.text.clone(), ty);
                    alias_origins.insert(function.text.clone(), (alias.text, function.text, file_id));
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
                    p.has_scheduler = true;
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
            model_services: Default::default(),
            resource_counts: Default::default(),
            signal_handlers: Default::default(),
            has_spatial: p.has_spatial,
            has_engine: p.has_engine,
            has_realm: p.has_realm,
            initializers: Default::default(),
            has_scopes: p.has_scopes,
            has_scheduler: p.has_scheduler,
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
