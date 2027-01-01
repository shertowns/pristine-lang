mod contracts;
mod derive;
mod effects;
mod expr;
mod model;
mod nominal;
mod providers;
mod realm;
mod remote_decl;
#[path = "parse/generic.rs"]
mod schemes;
mod stmt;
mod task_scope;
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Token<'a> {
    pub(super) s: &'a str,
    pub(super) span: Span,
    newline_before: bool,
}
pub(super) fn lex(src: &str) -> Result<Vec<Token<'_>>> {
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
                    return Err(error(
                        "E0002",
                        span,
                        "expected ';' after module declaration",
                    ));
                };
                out.push((
                    name_tok.s.to_owned(),
                    Span {
                        start,
                        end: semi.span.end,
                    },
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

#[derive(Default)]
struct Parser<'a> {
    nesting: usize,
    height: usize,
    callback_depth: usize,
    module_id: usize,
    signals: std::collections::HashMap<String, Type>,
    features: engine::Features,
    has_asset_types: bool,
    has_realm: bool,
    branches: bool,
    activation: usize,
    scope_names: Vec<String>,
    leading_minus_refs: std::collections::HashSet<usize>,
    resources: std::collections::HashMap<String, (OwnerKind, Name)>,
    map_keys: Vec<(Type, Span)>,
    data_bounds: generic::DataBounds,
    shared_types: Vec<(Type, Span, generic::DataBounds)>,
    aliases: std::collections::HashMap<String, generic::Alias>,
    declared_aliases: std::collections::HashMap<String, generic::Alias>,
    alias_positions: std::collections::HashMap<&'a str, usize>,
    in_alias: bool,
    derived: bool,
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
        if t.s.starts_with("__release_")
            || !t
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
    // Track both recursive descent and the trees built iteratively by
    // postfix calls and left-associative operators. Siblings use the same
    // budget, so wide arrays and long lists of statements stay cheap.
    const MAX_DEPTH: usize = 256;

    fn too_deep(&self, span: Span) -> Diagnostic {
        error(
            "E0002",
            span,
            format!(
                "syntax nesting exceeds {} levels; split the expression or type into smaller parts",
                Self::MAX_DEPTH
            ),
        )
    }

    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let start = self.peek().span;
        if self.nesting >= Self::MAX_DEPTH {
            return Err(self.too_deep(start));
        }
        let siblings = std::mem::take(&mut self.height);
        self.nesting += 1;
        let result = with_stack(|| parse(self));
        self.nesting -= 1;
        let height = self.height + 1;
        self.height = siblings.max(height);
        if result.is_ok() && height > Self::MAX_DEPTH {
            return Err(self.too_deep(start));
        }
        result
    }

    fn extend_expression(&mut self) -> Result<()> {
        self.height += 1;
        if self.height >= Self::MAX_DEPTH {
            return Err(self.too_deep(self.peek().span));
        }
        Ok(())
    }

    fn ty(&mut self) -> Result<Type> {
        let span = self.peek().span;
        let ty = self.nested(Self::type_inner)?;
        Applied::check_array_depth(ty, &self.applied, span)?;
        Ok(ty)
    }

    fn type_inner(&mut self) -> Result<Type> {
        // Aliases expand in declaration order. A later alias with the name
        // of a Roblox class must not silently change the meaning of a type
        // half way through a module. Records and active parameters are known.
        let token = self.peek();
        if self
            .alias_positions
            .get(token.s)
            .is_some_and(|&i| self.at < i)
            && !self.types.contains_key(token.s)
            && !self.aliases.contains_key(token.s)
        {
            return Err(error(
                "E0204",
                token.span,
                format!("type alias '{}' must be declared before use", token.s),
            ));
        }
        if self.take("Connection") {
            self.features.has_scopes = true;
            return Ok(Type::Owner(OwnerKind::Connection));
        }
        if matches!(self.peek().s, "Scope" | "TaskScope") {
            return Ok(Type::Owner(self.owner_type()?));
        }
        if let Some((kind, _)) = self.resources.get(self.peek().s) {
            let ty = Type::Owner(*kind);
            self.at += 1;
            return Ok(ty);
        }
        if matches!(
            self.peek().s,
            "Sender" | "Receiver" | "OneshotSender" | "OneshotReceiver"
        ) {
            let constructor = self.peek().s;
            self.at += 1;
            self.expect("<")?;
            let payload = self.ty()?;
            self.close_angle()?;
            let kind = if constructor.ends_with("Sender") {
                channels::Kind::Sender
            } else {
                channels::Kind::Receiver
            };
            self.features.has_scopes = true;
            self.features.has_scheduler = true;
            return Ok(Applied::intern(
                &mut self.applied,
                Applied::Endpoint(kind, payload, constructor.starts_with("Oneshot")),
            ));
        }
        if self.take("Spawner") {
            self.features.has_scopes = true;
            self.features.has_scheduler = true;
            return Ok(Type::Realm(RealmType::Spawner(self.task_bound()?)));
        }
        if self.take("Panic") {
            self.has_realm = true;
            return Ok(Type::Realm(RealmType::Panic));
        }
        if self.take("fn") {
            return self.callable_type();
        }
        if self.take("(") {
            let fields = self.list(")", |p| p.ty())?;
            if fields.is_empty() {
                return Ok(Type::Unit);
            }
            if fields.len() < 2 {
                return Err(self.expected("at least two tuple components"));
            }
            return Ok(Applied::intern(&mut self.applied, Applied::Tuple(fields)));
        }
        if self.take("Array") {
            self.expect("<")?;
            let item = self.ty()?;
            self.close_angle()?;
            return Ok(Applied::intern(&mut self.applied, Applied::Array(item)));
        }
        if matches!(
            self.peek().s,
            "Option" | "Result" | "Map" | "Set" | "atom" | "Completion"
        ) {
            let constructor = self.peek().s;
            self.at += 1;
            self.expect("<")?;
            let start = self.peek().span.start;
            let first = self.ty()?;
            if constructor == "Map" && !self.in_alias {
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
                    self.features.has_scopes = true;
                    self.features.has_scheduler = true;
                    self.has_realm = true;
                    Applied::Completion(first)
                }
                "atom" => Applied::Atom(first),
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
            if matches!(constructor, "atom" | "Set" | "Completion") && !self.in_alias {
                self.shared_types.push((
                    ty,
                    Span {
                        start,
                        end: self.tokens[self.at - 1].span.end,
                    },
                    self.data_bounds,
                ));
            }
            Ok(ty)
        } else if let Some(kind) = match self.peek().s {
            "UiBuilder" => Some(UiType::Builder),
            "UiView" => Some(UiType::View),
            "UiSurface" => Some(UiType::Surface),
            _ => None,
        } {
            self.at += 1;
            self.features.has_ui = true;
            self.features.has_scopes = true;
            self.features.has_scheduler = true;
            Ok(Type::Ui(kind))
        } else if self.take("Lifetime") {
            self.features.has_engine = true;
            self.features.lifetimes = true;
            Ok(Type::Realm(RealmType::Lifetime))
        } else if self.take("AppScope") {
            self.has_realm = true;
            Ok(Type::Realm(RealmType::AppScope))
        } else if let Some(kind) = AssetKind::named(self.peek().s) {
            self.has_asset_types = true;
            self.at += 1;
            Ok(Type::Asset(kind))
        } else if self.peek().s == "Roblox"
            && self.tokens.get(self.at + 1).is_some_and(|t| t.s == ".")
        {
            self.at += 2;
            let name = self.name()?;
            let ty = bindings::native::NativeType::named(&name.text).ok_or_else(|| {
                error(
                    "E0204",
                    name.span,
                    format!("unknown native Roblox type '{}'", name.text),
                )
            })?;
            self.features.native();
            Ok(Type::Roblox(ty))
        } else if self.peek().s == "Enum"
            && self.tokens.get(self.at + 1).is_some_and(|t| t.s == ".")
        {
            self.at += 2;
            let name = self.name()?;
            let kind = spatial::Kind::enum_family(&name.text).ok_or_else(|| {
                error(
                    "E0204",
                    name.span,
                    format!("unknown Roblox enum family '{}'", name.text),
                )
            })?;
            self.features.has_engine = true;
            self.features.has_spatial = true;
            Ok(Type::Spatial(kind))
        } else if let Some(kind) = spatial::Kind::named(self.peek().s).filter(|kind| {
            matches!(
                kind,
                spatial::Kind::Vector
                    | spatial::Kind::Pose
                    | spatial::Kind::Color
                    | spatial::Kind::Hit
            ) || !(self.types.contains_key(self.peek().s)
                || self.aliases.contains_key(self.peek().s))
        }) {
            self.at += 1;
            self.features.has_engine = true;
            self.features.has_spatial = true;
            Ok(Type::Spatial(kind))
        } else if let Some(class) = HandleClass::named(self.peek().s).filter(|_| {
            // A declared record, alias or type parameter named e.g. Frame
            // must refer to the same type at construction and at use sites.
            !self.types.contains_key(self.peek().s) && !self.aliases.contains_key(self.peek().s)
        }) {
            self.at += 1;
            self.features.has_engine = true;
            self.features.has_client_engine |= class.is_client_only();
            Ok(Type::Engine(class))
        } else if self.take("int") {
            Ok(Type::Int)
        } else if self.take("number") {
            Ok(Type::Number)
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
                if alias.params == 0 {
                    return Ok(alias.body);
                }
                let (type_args, span) = self.type_args()?;
                if type_args.len() != alias.params as usize {
                    return Err(error(
                        "E0201",
                        span,
                        format!(
                            "type alias '{}' expects {} type argument(s), found {}",
                            n.text,
                            alias.params,
                            type_args.len()
                        ),
                    ));
                }
                let args: Vec<Type> = type_args.into_iter().map(|(ty, _)| ty).collect();
                let ty = generic::substitute(alias.body, &args, &mut self.applied, span)?;
                if !self.in_alias {
                    self.validate_alias_arguments(ty, span);
                }
                return Ok(ty);
            }
            self.types.get(&n.text).copied().ok_or_else(|| {
                const BUILTIN_TYPES: &[&str] = &[
                    "int",
                    "number",
                    "bool",
                    "string",
                    "bytes",
                    "u32",
                    "i32",
                    "Array",
                    "Map",
                    "Set",
                    "Option",
                    "Result",
                    "atom",
                    "Instance",
                    "Folder",
                    "Model",
                    "Player",
                    "AudioPlayer",
                    "BasePart",
                    "Part",
                    "MeshPart",
                    "Humanoid",
                    "Sound",
                    "ProximityPrompt",
                    "Highlight",
                    "Attachment",
                    "PointLight",
                    "SpotLight",
                    "SurfaceLight",
                    "ParticleEmitter",
                    "Camera",
                    "CameraSubject",
                    "GuiObject",
                    "GuiButton",
                    "Frame",
                    "ScreenGui",
                    "TextLabel",
                    "TextButton",
                    "ImageLabel",
                    "ImageButton",
                    "TextBox",
                    "CanvasGroup",
                    "ScrollingFrame",
                    "Vector2",
                    "Vector3",
                    "CFrame",
                    "Color3",
                    "UDim",
                    "UDim2",
                    "Font",
                    "SpatialHit",
                    "Connection",
                    "Scope",
                    "TaskScope",
                    "AppScope",
                    "UiBuilder",
                    "UiView",
                    "UiSurface",
                    "ImageAsset",
                    "SoundAsset",
                    "MeshAsset",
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
    source_file: Option<&project::SourceFile>,
) -> Result<(Module, Vec<(Name, Name)>)> {
    let tokens = lex(src)?;
    let mut types = std::collections::HashMap::new();
    let mut alias_positions = std::collections::HashMap::new();
    let mut depth = 0usize;
    for (i, w) in tokens.windows(2).enumerate() {
        match w[0].s {
            "{" => depth += 1,
            "}" => depth = depth.saturating_sub(1),
            "type" if depth == 0 && tokens.get(i + 2).is_some_and(|t| matches!(t.s, "=" | "<")) => {
                alias_positions.entry(w[1].s).or_insert(i);
            }
            _ => {}
        }
        let is_remote = w[0].s == "remote"
            && w[1]
                .s
                .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && tokens.get(i + 2).is_some_and(|t| t.s == "{");
        if !is_remote && !matches!(w[0].s, "record" | "enum") {
            continue;
        }
        if i > 0
            && tokens[i - 1].s == "resource"
            && tokens
                .get(i + 3)
                .is_some_and(|t| matches!(t.s, "deinit" | "async"))
        {
            continue;
        }
        let id = Type::Nominal(offset + types.len());
        let key = if is_remote {
            format!("{}.Request", w[1].s)
        } else {
            w[1].s.into()
        };
        if types.insert(key, id).is_some() {
            return Err(error("E0202", w[1].span, "duplicate type"));
        }
    }
    let mut declarations = Vec::new();
    let mut p = Parser {
        module_id,
        applied,
        types,
        alias_positions,
        tokens,
        ..Default::default()
    };
    let mut constants = Vec::new();
    let mut remotes = Vec::new();
    let mut imports = Vec::new();
    let mut alias_origins: std::collections::HashMap<String, (String, String, usize)> =
        Default::default();
    let mut remote_origins: std::collections::HashMap<String, (String, String, usize)> =
        Default::default();
    let mut functions = Vec::new();
    let mut test_features = engine::Features::default();
    let mut models = Vec::new();
    let mut tests = Vec::new();
    while !p.peek().s.is_empty() {
        if p.peek().s == "mod" {
            return Err(error(
                "E0401",
                p.peek().span,
                "module declarations require compiling from a file or package directory",
            ));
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
            let functions_list = if p.take("{") {
                let mut names = Vec::new();
                while p.peek().s != "}" {
                    names.push(p.name()?);
                    if !p.take(",") {
                        break;
                    }
                }
                p.expect("}")?;
                if names.is_empty() {
                    return Err(error("E0101", p.peek().span, "empty grouped import"));
                }
                names
            } else {
                vec![p.name()?]
            };
            p.expect(";")?;
            for function in functions_list {
                let file_id = source_file.map_or(0, |s| s.file_id_at(function.span.start));
                if let Some(alias_ty) =
                    available.get(&(alias.text.clone(), format!("{}.Request", function.text)))
                {
                    let key = format!("{}.Request", function.text);
                    if p.types.contains_key(&key) {
                        let same_from_other_file =
                            remote_origins.get(&key).is_some_and(|(a, n, f)| {
                                a == &alias.text && n == &function.text && *f != file_id
                            });
                        if !same_from_other_file {
                            return Err(error("E0202", function.span, "duplicate remote import"));
                        }
                    } else {
                        p.types.insert(key.clone(), alias_ty.body);
                        remote_origins.insert(key, (alias.text.clone(), function.text, file_id));
                    }
                } else if let Some(&ty) =
                    available.get(&(alias.text.clone(), function.text.clone()))
                {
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
                        alias_origins.insert(
                            function.text.clone(),
                            (alias.text.clone(), function.text, file_id),
                        );
                    }
                } else {
                    imports.push((alias.clone(), function));
                }
            }
        } else if p.take("model") {
            models.push(p.model()?);
        } else if matches!(p.peek().s, "test" | "property") {
            // The test runner includes the application's runtime, never the
            // reverse. Keep even the types of property parameters test-local.
            let production = std::mem::take(&mut p.features);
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
            } else {
                None
            };
            let (body, providers) = p.test_body(property)?;
            test_features.merge(std::mem::replace(&mut p.features, production));
            tests.push(Test {
                params,
                source: None,
                name: Name {
                    text: strings::literal(t.s, 0)?.0,
                    span: t.span,
                },
                body,
                providers,
            });
        } else {
            let public = p.take("pub");
            let keyword = p.peek().s;
            if matches!(keyword, "asset" | "scene") {
                p.at += 1;
                let name = p.name()?;
                functions.push(p.content_declaration(public, keyword, name)?);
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
                constants.push(constants::Constant {
                    name,
                    public,
                    ty,
                    value,
                });
                continue;
            }
            if p.take("derive") {
                p.derive_schema(public, &declarations, &mut functions)?;
                continue;
            }
            if p.take("remote") {
                let (remote, decl) = p.remote_declaration()?;
                declarations.push(decl);
                remotes.push(remote);
                continue;
            }
            if p.take("resource") {
                if p.peek().s == "record"
                    && p.tokens
                        .get(p.at + 1)
                        .is_some_and(|n| p.types.contains_key(n.s))
                {
                    p.features.has_scopes = true;
                    p.features.has_scheduler = true;
                    let mut declaration = p.declaration()?;
                    declaration.resource = true;
                    declarations.push(declaration);
                } else {
                    functions.push(p.resource_declaration()?);
                }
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
                declarations.push(d);
                continue;
            }
            p.expect("fn")?;
            let name = p.name()?;
            let (type_params, bounds) = p.function_parameters()?;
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
            let mut requires = Vec::new();
            while p.take("requires") {
                requires.push(p.expr(0)?);
            }
            let mut ensures = Vec::new();
            while p.take("ensures") {
                ensures.push(p.expr(0)?);
            }
            for (n, ty) in &params {
                if matches!(ty, Type::Owner(_)) {
                    p.scope_names.push(n.text.clone());
                }
            }
            let body = p.activation_block()?;
            p.scope_names.clear();
            for param in &type_params {
                p.types.remove(&param.text);
            }
            functions.push(Function {
                explicit_authority,
                bounds,
                data_bounds: std::mem::take(&mut p.data_bounds),
                type_params: type_params.len() as u8,
                requires,
                ensures,
                effects,
                public,
                params,
                inout,
                result,
                ..Function::new(name, body)
            });
        }
    }
    Ok((
        Module {
            constants,
            leading_minus_refs: p.leading_minus_refs,
            has_asset_types: p.has_asset_types,
            remotes,
            features: p.features,
            test_features,
            has_realm: p.has_realm,
            applied: p.applied,
            map_keys: p.map_keys,
            shared_types: p.shared_types,
            aliases: p.declared_aliases,
            declarations,
            functions,
            models,
            tests,
            ..Module::default()
        },
        imports,
    ))
}
