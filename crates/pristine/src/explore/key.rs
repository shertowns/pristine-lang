//! Exact keys at a fixed checked type. Unlike Display, this includes every
//! map entry and set member, quotes text, and preserves nested variant tags.
//! Map traversal is already sorted. Set storage is in insertion order, so
//! sort its members by their canonical spelling before comparing states.
use super::*;
use std::fmt::Write;

fn bytes(out: &mut String, b: &[u8]) {
    out.push_str("0x");
    for n in b {
        write!(out, "{n:02x}").unwrap();
    }
}

fn append(out: &mut String, v: &Value) -> Option<()> {
    match v {
        Value::Unit => out.push_str("()"),
        Value::Bool(v) => write!(out, "{v}").unwrap(),
        Value::Int(v) => write!(out, "{v}").unwrap(),
        Value::I32(v) => write!(out, "{v}i32").unwrap(),
        Value::U32(v) => write!(out, "{v}u32").unwrap(),
        // Shortest round-trip binary64, including a distinct negative zero.
        Value::Number(v) if v.is_finite() => write!(out, "{v:?}").unwrap(),
        Value::String(s) => write!(out, "{s:?}").unwrap(),
        Value::Bytes(b) => bytes(out, b),
        Value::Array(values) => {
            out.push('[');
            for (i, v) in values.iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                append(out, v)?;
            }
            out.push(']');
        }
        Value::Aggregate(a) => {
            out.push_str(a.name());
            if let Some(tag) = a.tag() {
                if !a.name().is_empty() {
                    out.push('.')
                }
                out.push_str(tag);
                if a.fields().is_empty() {
                    return Some(());
                }
            }
            out.push('{');
            for (i, (field, v)) in a.fields().iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                write!(out, "{field}:").unwrap();
                append(out, v)?;
            }
            out.push('}');
        }
        Value::Map(map) => {
            use maps::Component as C;
            out.push_str("Map{");
            for (i, (path, v)) in map.entries.iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                out.push('[');
                for (j, key) in path.iter().enumerate() {
                    if j != 0 {
                        out.push(',')
                    }
                    match key {
                        C::Text(s) => write!(out, "{s:?}").unwrap(),
                        C::Tag(tag) => write!(out, ".{tag}").unwrap(),
                        C::Bytes(b) => bytes(out, b),
                        C::Integer(n) => write!(out, "{n}").unwrap(),
                        C::Bool(b) => write!(out, "{b}").unwrap(),
                        C::Instance(_) => return None,
                    }
                }
                out.push_str("]:");
                append(out, v)?;
            }
            out.push('}');
        }
        Value::Set(set) => {
            let mut members = set.members().iter().map(key).collect::<Option<Vec<_>>>()?;
            members.sort_unstable();
            out.push_str("Set{");
            out.push_str(&members.join(","));
            out.push('}');
        }
        _ => return None,
    }
    Some(())
}

pub(super) fn key(v: &Value) -> Option<String> {
    let mut out = String::new();
    append(&mut out, v)?;
    Some(out)
}

// Never truncate the bytes compared in the visited set. Limit only the
// optional rendering attached to a witness.
pub(super) fn preview(v: &Value) -> Option<String> {
    let mut text = key(v)?;
    if text.len() > 512 {
        text.truncate(text.floor_char_boundary(512));
        text.push('…');
    }
    Some(text)
}
