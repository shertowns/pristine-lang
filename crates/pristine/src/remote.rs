//! Shared request schemas. The codec has no transport capability.
use super::*;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

mod reference;

pub(super) struct Remote {
    pub source: Option<Arc<SourceFile>>,
    pub declaration: Span,
    pub name: Name,
    pub request: Type,
    pub bytes: u32,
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
        fn visit(
            ty: Type,
            span: Span,
            decls: &HashMap<usize, Declaration>,
            applied: &[Applied],
            active: &mut HashSet<usize>,
            done: &mut HashSet<usize>,
        ) -> Result<()> {
            match ty {
                Type::Bool
                | Type::String
                | Type::I32
                | Type::U32
                | Type::Int
                | Type::Measured(_)
                | Type::Refined(_)
                | Type::Number => Ok(()),
                Type::Applied(id) if matches!(applied[id], Applied::Array(_)) => {
                    let Applied::Array(item) = applied[id] else {
                        unreachable!()
                    };
                    visit(item, span, decls, applied, active, done)
                }
                Type::Nominal(id) if !decls[&id].resource && !decls[&id].opaque => {
                    if done.contains(&id) {
                        return Ok(());
                    }
                    if !active.insert(id) {
                        return Err(error("E0252", span, "recursive wire schema"));
                    }
                    let Shape::Record(fields) = &decls[&id].shape else {
                        return Err(error("E0252", span, "expected wire record"));
                    };
                    for (n, t) in fields {
                        visit(*t, n.span, decls, applied, active, done)?;
                    }
                    active.remove(&id);
                    done.insert(id);
                    Ok(())
                }
                _ => Err(error("E0252", span, "unsupported remote field type")),
            }
        }
        let mut records = HashSet::new();
        visit(
            self.request,
            self.name.span,
            declarations,
            applied,
            &mut HashSet::new(),
            &mut records,
        )?;
        Ok(records)
    }
}

pub(super) fn emit(m: &Module, out: &mut String, linked: bool, model: bool) {
    // Emit each reachable schema node once, even for diamond-shaped record types.
    fn schema(ty: Type, m: &Module, out: &mut String, types: &mut Vec<Type>) -> usize {
        if let Some(id) = types.iter().position(|t| *t == ty) {
            return id + 1;
        }
        let body = match ty {
            Type::Nominal(id) => {
                let Shape::Record(fields) = &m.declarations[id].shape else {
                    unreachable!()
                };
                let members = fields
                    .iter()
                    .map(|(n, t)| {
                        let child = schema(*t, m, out, types);
                        format!("{{key='f_{}', schema=wire_types[{child}]}}", n.text)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("kind='record', id={id}, fields={{{members}}}")
            }
            Type::Applied(id) => {
                let Applied::Array(t) = m.applied[id] else {
                    unreachable!()
                };
                format!(
                    "kind='array', item=wire_types[{}]",
                    schema(t, m, out, types)
                )
            }
            Type::Refined(b) => format!("kind='number', lo={:e}, hi={:e}", b.lower(), b.upper()),
            Type::Number | Type::Measured(_) => "kind='number'".into(),
            Type::Int => "kind='int'".into(),
            Type::U32 => "kind='u32'".into(),
            Type::I32 => "kind='i32'".into(),
            Type::Bool => "kind='bool'".into(),
            Type::String => "kind='string'".into(),
            _ => unreachable!(),
        };
        types.push(ty);
        writeln!(out, "wire_types[{}] = {{{body}}}", types.len()).unwrap();
        types.len()
    }
    out.push_str("local wire_senders: {[string]: (any) -> true} = {}\n");
    if linked {
        out.push_str("state.wireSenders = wire_senders\n");
    }
    out.push_str(include_str!("remote.luau"));
    match m.transport_realm {
        Some(packages::Realm::Client) if !model => {
            out.push_str(include_str!("remote_sender.luau"));
            if linked {
                out.push_str(include_str!("remote_lookup.luau"));
            }
        }
        Some(packages::Realm::Server) => out.push_str(include_str!("remote_receiver.luau")),
        _ => {}
    }
    out.push_str("local wire_types: {any} = {}\nlocal remote_endpoints = {}\n");
    if linked && !m.serves.is_empty() {
        out.push_str("local served_receivers: {[string]: any} = {}\n");
    }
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
            writeln!(out,"wire_senders[{name:?}] = function(req: {ty}): true local _ = encode(req); return true end").unwrap();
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
                writeln!(out, "local receive = wire_receiver(decode, {}, {}, {})", r.bytes, r.rate, r.seconds).unwrap();
                if linked && !m.serves.is_empty() {
                    writeln!(out, "served_receivers[{name:?}] = receive").unwrap();
                }
                format!(", receiver = function(event: any, clock: () -> number, accept: (number, {ty}) -> ()) return receive(event, clock, function(id, req, _) accept(id, req) end) end")
            }
            _ => String::new(),
        };
        writeln!(
            out,
            "remote_endpoints[{:?}] = table.freeze({{encode=encode, decode=decode{hook}}})\nend",
            r.name.text
        )
        .unwrap();
    }
}
