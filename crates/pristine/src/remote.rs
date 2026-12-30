//! Shared request schemas. The codec has no transport capability.
use super::*;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

mod compatibility;
mod reference;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Op {
    SendTo,
    OnServer,
    OnClient,
}

pub(super) struct Remote {
    pub source: Option<Arc<SourceFile>>,
    pub name: Name,
    pub request: Type,
    pub bytes: u32,
    pub bytes_span: Span,
    pub depth: u32,
    pub elements: u32,
    pub rate: u32,
    pub seconds: u32,
}

impl Remote {
    pub fn validate(
        &self,
        declarations: &HashMap<usize, Declaration>,
        applied: &[Applied],
    ) -> Result<HashSet<usize>> {
        let mut schema = WireSchema {
            declarations,
            applied,
            active: HashSet::new(),
            nominal_sizes: HashMap::new(),
            applied_sizes: HashMap::new(),
        };
        let reason = match schema.minimum_bytes(self.request, self.name.span)? {
            Minimum::Bytes(n) if n <= u64::from(self.bytes) => {
                return Ok(schema.nominal_sizes.into_keys().collect());
            }
            Minimum::Bytes(1) => "its smallest request requires 1 byte".into(),
            Minimum::Bytes(n) => format!("its smallest request requires {n} bytes"),
            Minimum::Overflow => "its smallest request exceeds every 32-bit byte limit".into(),
            Minimum::Uninhabited => {
                return Err(error(
                    "E0252",
                    self.name.span,
                    format!("remote `{}` has no encodable request value", self.name.text),
                ));
            }
        };
        Err(error(
            "E0252",
            self.bytes_span,
            format!(
                "remote `{}` has byte limit {}, but {reason}",
                self.name.text, self.bytes
            ),
        ))
    }
}

// Order matters for alternative encodings. An empty enum has no value, even
// compared to a shared subtree whose expanded size overflows u64.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Minimum {
    Bytes(u64),
    Overflow,
    Uninhabited,
}

impl Minimum {
    fn plus(self, other: Self) -> Self {
        match (self, other) {
            (Self::Bytes(a), Self::Bytes(b)) => {
                a.checked_add(b).map_or(Self::Overflow, Self::Bytes)
            }
            _ => self.max(other),
        }
    }
}

struct WireSchema<'a> {
    declarations: &'a HashMap<usize, Declaration>,
    applied: &'a [Applied],
    active: HashSet<usize>,
    nominal_sizes: HashMap<usize, Minimum>,
    applied_sizes: HashMap<usize, Minimum>,
}

impl WireSchema<'_> {
    // Visit every branch for validation and wire field marking, even when the
    // smallest encoding omits it. Shared subtrees can expand past any u32 cap.
    fn minimum_bytes(&mut self, ty: Type, span: Span) -> Result<Minimum> {
        use spatial::Kind::*;
        use Minimum::Bytes;
        match ty {
            Type::Bool | Type::Unit => Ok(Bytes(1)),
            Type::String | Type::Bytes | Type::I32 | Type::U32 => Ok(Bytes(4)),
            Type::Int | Type::Refined(_) | Type::Number => Ok(Bytes(8)),
            Type::Spatial(Vector | UDim2) => Ok(Bytes(24)),
            Type::Spatial(Pose) => Ok(Bytes(96)),
            Type::Spatial(Color) => Ok(Bytes(3)),
            Type::Spatial(Vector2) => Ok(Bytes(16)),
            Type::Spatial(UDim) => Ok(Bytes(12)),
            Type::Spatial(kind) if kind.is_enum() => Ok(Bytes(4)),
            Type::Applied(id) => {
                if let Some(&size) = self.applied_sizes.get(&id) {
                    return Ok(size);
                }
                let size = match &self.applied[id] {
                    Applied::Array(t)
                    | Applied::Map(
                        Type::String | Type::Bytes | Type::Int | Type::Bool | Type::I32 | Type::U32,
                        t,
                    ) => {
                        self.minimum_bytes(*t, span)?;
                        Bytes(4)
                    }
                    Applied::Option(t) => {
                        self.minimum_bytes(*t, span)?;
                        Bytes(1)
                    }
                    Applied::Result(a, b) => {
                        let ok = self.minimum_bytes(*a, span)?;
                        let err = self.minimum_bytes(*b, span)?;
                        Bytes(1).plus(ok.min(err))
                    }
                    Applied::Tuple(ts) => {
                        let mut size = Minimum::Bytes(0);
                        for t in ts {
                            size = size.plus(self.minimum_bytes(*t, span)?);
                        }
                        size
                    }
                    _ => {
                        return Err(error(
                            "E0252",
                            span,
                            "unsupported remote field type or map key",
                        ))
                    }
                };
                self.applied_sizes.insert(id, size);
                Ok(size)
            }
            Type::Nominal(id) if !self.declarations[&id].resource => {
                if let Some(&size) = self.nominal_sizes.get(&id) {
                    return Ok(size);
                }
                if !self.active.insert(id) {
                    return Err(error("E0252", span, "recursive wire schema"));
                }
                let size = match &self.declarations[&id].shape {
                    Shape::Record(fields) => self.fields(fields)?,
                    Shape::Enum(variants) => {
                        let mut payload = Minimum::Uninhabited;
                        for (_, fields) in variants {
                            payload = payload.min(self.fields(fields)?);
                        }
                        Bytes(4).plus(payload)
                    }
                };
                self.active.remove(&id);
                self.nominal_sizes.insert(id, size);
                Ok(size)
            }
            _ => Err(error("E0252", span, "unsupported remote field type")),
        }
    }

    fn fields(&mut self, fields: &nominal::Fields) -> Result<Minimum> {
        let mut size = Minimum::Bytes(0);
        for (name, ty) in fields {
            size = size.plus(self.minimum_bytes(*ty, name.span)?);
        }
        Ok(size)
    }
}

pub(super) fn emit(
    m: &Module,
    features: engine::Features,
    out: &mut String,
    linked: bool,
    model: bool,
) {
    // Emit each reachable schema node once, even for diamond-shaped record types.
    fn schema(ty: Type, m: &Module, out: &mut String, types: &mut Vec<Type>) -> usize {
        if let Some(id) = types.iter().position(|t| *t == ty) {
            return id + 1;
        }
        let body = match ty {
            Type::Nominal(id) => {
                let mut members = |fields: &nominal::Fields, positional: bool| {
                    fields
                        .iter()
                        .enumerate()
                        .map(|(i, (n, t))| {
                            let child = schema(*t, m, out, types);
                            let key = if positional {
                                format!("p_{i}")
                            } else {
                                format!("f_{}", n.text)
                            };
                            format!("{{key='{key}',schema=wire_types[{child}]}}")
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                };
                match &m.declarations[id].shape {
                    Shape::Record(fields) => format!(
                        "kind='record', id={id}, fields={{{}}}",
                        members(fields, false)
                    ),
                    Shape::Enum(variants) => {
                        let arms = variants
                            .iter()
                            .map(|(tag, fs)| {
                                format!("{{tag='{}',fields={{{}}}}}", tag.text, members(fs, true))
                            })
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("kind='enum',id={id},variants={{{arms}}}")
                    }
                }
            }
            Type::Applied(id) => match &m.applied[id] {
                Applied::Array(t) => {
                    let opt = if crate::emit::array_uses_sentinel(*t, &m.applied) {
                        ",none=present_none"
                    } else {
                        ""
                    };
                    format!(
                        "kind='array',item=wire_types[{}]{opt}",
                        schema(*t, m, out, types)
                    )
                }
                Applied::Option(t) => format!(
                    "kind='option',boxed={},id=-{},item=wire_types[{}]",
                    m.applied[id].boxed(&m.applied),
                    id + 1,
                    schema(*t, m, out, types)
                ),
                Applied::Result(a, b) => {
                    let a = schema(*a, m, out, types);
                    let b = schema(*b, m, out, types);
                    format!("kind='result',id=-{},variants={{{{tag='Ok',fields={{{{key='p_0',schema=wire_types[{a}]}}}}}},{{tag='Err',fields={{{{key='p_0',schema=wire_types[{b}]}}}}}}}}",id+1)
                }
                Applied::Tuple(ts) => {
                    let fs = ts
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            let child = schema(*t, m, out, types);
                            format!("{{key='f_{i}',schema=wire_types[{child}]}}")
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    format!("kind='record', id=-{}, fields={{{fs}}}", id + 1)
                }
                Applied::Map(k, v) => {
                    let k = schema(*k, m, out, types);
                    let v = schema(*v, m, out, types);
                    format!("kind='map',key=wire_types[{k}],item=wire_types[{v}],none=present_none,finish=function(t: any,n: number): any local m=seal(-{},t); map_sizes[m]=n; return m end",id+1)
                }
                _ => unreachable!(),
            },
            Type::Spatial(kind) => match kind {
                spatial::Kind::Vector => "kind='vector3'".into(),
                spatial::Kind::Pose => "kind='cframe'".into(),
                spatial::Kind::Color => "kind='color3'".into(),
                spatial::Kind::Vector2 => "kind='vector2'".into(),
                spatial::Kind::UDim => "kind='udim'".into(),
                spatial::Kind::UDim2 => "kind='udim2'".into(),
                enum_kind if enum_kind.is_enum() => {
                    let valid = enum_kind
                        .enum_codes()
                        .into_iter()
                        .map(|code| format!("[{code}]=true"))
                        .collect::<Vec<_>>()
                        .join(",");
                    format!(
                        "kind='roblox_enum',family='{}',valid={{{valid}}}",
                        enum_kind.name()
                    )
                }
                _ => unreachable!(),
            },
            Type::Unit => "kind='unit'".into(),
            Type::Refined(b) => format!("kind='number', lo={:e}, hi={:e}", b.lower(), b.upper()),
            Type::Number => "kind='number'".into(),
            Type::Int => "kind='int'".into(),
            Type::U32 => "kind='u32'".into(),
            Type::I32 => "kind='i32'".into(),
            Type::Bool => "kind='bool'".into(),
            Type::String => "kind='string'".into(),
            Type::Bytes => "kind='bytes'".into(),
            _ => unreachable!(),
        };
        types.push(ty);
        writeln!(out, "wire_types[{}] = {{{body}}}", types.len()).unwrap();
        types.len()
    }
    if linked || model || m.transport_realm == Some(packages::Realm::Client) {
        out.push_str("local wire_senders: {[string]: (any) -> true} = {}\n");
    }
    let server = m.transport_realm == Some(packages::Realm::Server);
    let events =
        m.transport_realm == Some(packages::Realm::Client) || server && features.has_engine;
    if linked || events {
        out.push_str("local wire_transport: {[string]: any} = {}\n");
    }
    if linked {
        out.push_str("state.wireSenders = wire_senders\nstate.wireTransport = wire_transport\n");
    }
    out.push_str(if features.has_spatial {
        "local wire_spatial: any = engine.spatial\n"
    } else {
        "local wire_spatial: any = nil\n"
    });
    out.push_str(include_str!("remote.luau"));
    if model && events {
        out.push_str(include_str!("remote_model_events.luau"));
    } else if m.transport_realm == Some(packages::Realm::Client) {
        out.push_str(include_str!("remote_client_events.luau"));
    }
    match m.transport_realm {
        Some(packages::Realm::Client) if !model => {
            out.push_str(include_str!("remote_sender.luau"));
            if linked {
                out.push_str(include_str!("remote_lookup.luau"));
                // Use the exact endpoint set validated by the place linker.
                // Shared schemas can declare other, unplaced events.
                if !m.remote_uses.is_empty() {
                    let names = m
                        .remote_uses
                        .iter()
                        .map(|name| strings::luau_literal(name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    out.push_str("do\n");
                    out.push_str(include_str!("remote_client_ready.luau"));
                    writeln!(out, "wire_ready({{{names}}})\nend").unwrap();
                }
            }
        }
        Some(packages::Realm::Server) => {
            out.push_str(include_str!("remote_receiver.luau"));
            if events && !model {
                out.push('\n');
                out.push_str(include_str!("remote_server_events.luau"));
            }
            if linked && events {
                out.push_str(include_str!("remote_lookup.luau"));
            }
        }
        _ => {}
    }
    out.push_str("local wire_types: {any} = {}\nlocal remote_endpoints = {}\n");
    let mut types = Vec::new();
    for r in &m.remotes {
        let index = schema(r.request, m, out, &mut types);
        let ty = r.request.luau();
        writeln!(
            out,
            "do\nlocal codec = wire_codec(wire_types[{index}], {}, {}, {})",
            r.bytes, r.depth, r.elements
        )
        .unwrap();
        writeln!(out,"local function encode(req: {ty}): buffer return codec.encode(req) end\nlocal function decode(data: buffer): {ty} return codec.decode(data) end").unwrap();
        let name = &r.name.text;
        if model {
            writeln!(out,"wire_senders[{name:?}] = function(req: {ty}): true local ok, issue = pcall(encode, req); if not ok then error('R0025: ' .. tostring(issue), 2) end; return true end").unwrap();
        } else if m.transport_realm == Some(packages::Realm::Client) {
            let lookup = if linked { "wire_lookup" } else { "nil" };
            writeln!(
                out,
                "local installSender = wire_install(wire_senders, {name:?}, encode, {lookup})"
            )
            .unwrap();
        }
        let hook = match m.transport_realm {
            Some(packages::Realm::Client) if !model => {
                ", sender = wire_sender(encode), installSender = installSender".to_owned()
            }
            Some(packages::Realm::Server) => {
                writeln!(
                    out,
                    "local receive = wire_receiver(decode, {}, {}, {})",
                    r.bytes, r.rate, r.seconds
                )
                .unwrap();
                format!(", receiver = function(event: any, clock: () -> number, accept: (number, {ty}) -> ()) return receive(event, clock, function(id, req, _) accept(id, req) end) end")
            }
            _ => String::new(),
        };
        let hook = if events && model {
            writeln!(
                out,
                "wire_transport[{name:?}] = wire_model_events(wire_senders[{name:?}])"
            )
            .unwrap();
            hook
        } else if events {
            let resolve = if linked {
                format!("return wire_lookup({name:?})")
            } else {
                "error('remote event has not been installed')".into()
            };
            writeln!(out,"local event: any = nil\nlocal function endpoint(): any if event then return event end; {resolve} end").unwrap();
            let methods = if m.transport_realm == Some(packages::Realm::Client) {
                "wire_client_events(endpoint, decode)"
            } else {
                "wire_server_events(endpoint, encode, receive, engine)"
            };
            writeln!(out, "wire_transport[{name:?}] = {methods}").unwrap();
            let bind_sender = if m.transport_realm == Some(packages::Realm::Client) && !model {
                "; installSender(e)"
            } else {
                ""
            };
            format!("{hook}, installEvent = function(e: any) event = e{bind_sender} end")
        } else if server {
            // A schema-only host attaches the receiver directly. Preserve
            // the installation API without retaining an unreachable event.
            format!("{hook}, installEvent = function(_event: any) end")
        } else {
            hook
        };
        writeln!(
            out,
            "remote_endpoints[{:?}] = table.freeze({{encode=encode, decode=decode{hook}}})\nend",
            r.name.text
        )
        .unwrap();
    }
}
