use super::{error, Applied, Result, Span, Type, Value};
use std::fmt::Write;

#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    Concat,
    AsciiUpper,
    AsciiLowerStr,
    AsciiAlnum,
    ByteLen,
    TruncateBytes,
    IntText,
    BoolText,
    StrContains,
    StartsWith,
    EndsWith,
    StrTrim,
    StrSlice,
    StrSplit,
    StrReplace,
    StrJoin,
    AsBytes,
    BytesConcat,
    BytesLen,
    BytesContains,
    AsciiLower,
    BytesTrim,
}

impl Op {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "as_bytes" => Self::AsBytes,
            "bytes_concat" => Self::BytesConcat,
            "bytes_len" => Self::BytesLen,
            "bytes_contains" => Self::BytesContains,
            "ascii_lower" => Self::AsciiLower,
            "bytes_trim" => Self::BytesTrim,
            "concat" => Self::Concat,
            "ascii_upper" => Self::AsciiUpper,
            "ascii_alnum" => Self::AsciiAlnum,
            "byte_len" => Self::ByteLen,
            "truncate_bytes" => Self::TruncateBytes,
            "int_text" => Self::IntText,
            "bool_text" => Self::BoolText,
            "str_contains" => Self::StrContains,
            "starts_with" => Self::StartsWith,
            "ends_with" => Self::EndsWith,
            "str_trim" => Self::StrTrim,
            "str_slice" => Self::StrSlice,
            "str_split" => Self::StrSplit,
            "str_replace" => Self::StrReplace,
            "str_join" => Self::StrJoin,
            _ => return None,
        })
    }

    pub fn fixed_result(self) -> Option<Type> {
        use Type::{Bool, Bytes, Int, String};
        Some(match self {
            Self::AsBytes | Self::BytesConcat | Self::BytesTrim => Bytes,
            Self::BytesLen | Self::ByteLen => Int,
            Self::BytesContains | Self::StrContains | Self::StartsWith | Self::EndsWith => Bool,
            Self::Concat
            | Self::AsciiUpper
            | Self::AsciiLowerStr
            | Self::AsciiAlnum
            | Self::TruncateBytes
            | Self::IntText
            | Self::BoolText
            | Self::StrTrim
            | Self::StrSlice
            | Self::StrReplace
            | Self::StrJoin => String,
            Self::AsciiLower | Self::StrSplit => return None,
        })
    }

    pub fn signature(self, applied: &mut Vec<Applied>) -> (Vec<Type>, Type) {
        use Type::{Bool, Bytes, Int, String};
        match self {
            Self::AsBytes => (vec![String], Bytes),
            Self::BytesConcat => (vec![Bytes, Bytes], Bytes),
            Self::BytesLen => (vec![Bytes], Int),
            Self::BytesContains => (vec![Bytes, Bytes], Bool),
            Self::AsciiLower | Self::BytesTrim => (vec![Bytes], Bytes),
            Self::AsciiLowerStr | Self::AsciiUpper | Self::AsciiAlnum | Self::StrTrim => {
                (vec![String], String)
            }
            Self::Concat => (vec![String, String], String),
            Self::ByteLen => (vec![String], Int),
            Self::TruncateBytes => (vec![String, Int], String),
            Self::IntText => (vec![Int], String),
            Self::BoolText => (vec![Bool], String),
            Self::StrContains | Self::StartsWith | Self::EndsWith => (vec![String, String], Bool),
            Self::StrSlice => (vec![String, Int, Int], String),
            Self::StrSplit => {
                let arr = Applied::intern(applied, Applied::Array(String));
                (vec![String, String], arr)
            }
            Self::StrReplace => (vec![String, String, String], String),
            Self::StrJoin => {
                let arr = Applied::intern(applied, Applied::Array(String));
                (vec![arr, String], String)
            }
        }
    }

    pub fn apply(self, args: &[Value]) -> Value {
        match (self, args) {
            (Self::Concat, [Value::String(a), Value::String(b)]) => {
                Value::String(format!("{a}{b}"))
            }
            (Self::AsciiUpper, [Value::String(s)]) => Value::String(s.to_ascii_uppercase()),
            (Self::AsciiLowerStr, [Value::String(s)]) => Value::String(s.to_ascii_lowercase()),
            (Self::AsciiAlnum, [Value::String(s)]) => {
                Value::String(s.chars().filter(char::is_ascii_alphanumeric).collect())
            }
            (Self::ByteLen, [Value::String(s)]) => Value::Int(s.len() as i64),
            (Self::TruncateBytes, [Value::String(s), Value::Int(limit)]) => {
                let limit = usize::try_from((*limit).max(0)).unwrap_or(usize::MAX);
                let mut end = limit.min(s.len());
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                Value::String(s[..end].to_owned())
            }
            (Self::IntText, [Value::Int(i)]) => Value::String(i.to_string()),
            (Self::BoolText, [Value::Bool(b)]) => {
                Value::String(if *b { "true" } else { "false" }.into())
            }
            (Self::StrContains, [Value::String(a), Value::String(b)]) => {
                Value::Bool(a.contains(b.as_str()))
            }
            (Self::StartsWith, [Value::String(s), Value::String(p)]) => {
                Value::Bool(s.starts_with(p.as_str()))
            }
            (Self::EndsWith, [Value::String(s), Value::String(p)]) => {
                Value::Bool(s.ends_with(p.as_str()))
            }
            (Self::StrTrim, [Value::String(s)]) => {
                let trimmed = trim_bytes(s.as_bytes());
                Value::String(std::str::from_utf8(trimmed).unwrap().to_owned())
            }
            (Self::StrSlice, [Value::String(s), Value::Int(start), Value::Int(end)]) => {
                let len = s.len() as i64;
                let mut lo = (*start).clamp(0, len) as usize;
                let mut hi = (*end).clamp(0, len) as usize;
                while lo < s.len() && !s.is_char_boundary(lo) {
                    lo += 1;
                }
                while hi > 0 && !s.is_char_boundary(hi) {
                    hi -= 1;
                }
                Value::String(if lo < hi { s[lo..hi].to_owned() } else { String::new() })
            }
            (Self::StrSplit, [Value::String(s), Value::String(sep)]) => {
                let parts = if sep.is_empty() {
                    s.chars().map(|c| Value::String(c.to_string())).collect()
                } else {
                    s.split(sep.as_str())
                        .map(|part| Value::String(part.to_owned()))
                        .collect()
                };
                Value::Array(parts)
            }
            (Self::StrReplace, [Value::String(s), Value::String(from), Value::String(to)]) => {
                if from.is_empty() {
                    Value::String(s.clone())
                } else {
                    Value::String(s.replace(from.as_str(), to.as_str()))
                }
            }
            (Self::StrJoin, [Value::Array(parts), Value::String(sep)]) => {
                let joined: Vec<&str> = parts
                    .iter()
                    .map(|v| match v {
                        Value::String(s) => s.as_str(),
                        _ => unreachable!("checked string array"),
                    })
                    .collect();
                Value::String(joined.join(sep.as_str()))
            }
            (Self::AsBytes, [Value::String(s)]) => Value::Bytes(s.as_bytes().to_vec()),
            (Self::BytesConcat, [Value::Bytes(a), Value::Bytes(b)]) => {
                Value::Bytes([a.as_slice(), b.as_slice()].concat())
            }
            (Self::BytesLen, [Value::Bytes(b)]) => Value::Int(b.len() as i64),
            (Self::BytesContains, [Value::Bytes(haystack), Value::Bytes(needle)]) => {
                Value::Bool(memchr::memmem::find(haystack, needle).is_some())
            }
            (Self::AsciiLower, [Value::Bytes(s)]) => Value::Bytes(s.to_ascii_lowercase()),
            (Self::BytesTrim, [Value::Bytes(s)]) => Value::Bytes(trim_bytes(s).to_vec()),
            _ => unreachable!("checked string operation"),
        }
    }
}

fn trim_bytes(bytes: &[u8]) -> &[u8] {
    // Luau %s includes vertical tab (0x0b).
    let keep = |b: &u8| !matches!(b, b' ' | b'\t'..=b'\r');
    let Some(first) = bytes.iter().position(keep) else {
        return &[];
    };
    let last = bytes
        .iter()
        .rposition(keep)
        .expect("first retained byte exists");
    &bytes[first..=last]
}

/// Decode one double-quoted literal and return the first byte after its closing quote.
pub(super) fn literal(src: &str, start: usize) -> Result<(String, usize)> {
    debug_assert_eq!(src.as_bytes()[start], b'"');
    let mut chars = src[start + 1..].char_indices();
    let mut value = String::new();
    while let Some((offset, c)) = chars.next() {
        let at = start + 1 + offset;
        match c {
            '"' => return Ok((value, at + 1)),
            '\n' | '\r' => {
                return Err(error(
                    "E0001",
                    Span { start, end: at },
                    "unterminated string literal",
                ))
            }
            '\\' => {
                let (_, escape) = chars.next().ok_or_else(|| {
                    error(
                        "E0001",
                        Span {
                            start: at,
                            end: at + 1,
                        },
                        "incomplete string escape",
                    )
                })?;
                value.push(match escape {
                    '"' | '\\' => escape,
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    '0' => '\0',
                    _ => {
                        return Err(error(
                            "E0001",
                            Span {
                                start: at,
                                end: at + 1 + escape.len_utf8(),
                            },
                            "unknown string escape",
                        ))
                    }
                });
            }
            _ => value.push(c),
        }
    }
    Err(error(
        "E0001",
        Span {
            start,
            end: src.len(),
        },
        "unterminated string literal",
    ))
}

// Fixed-width byte escapes also protect a zero byte followed by a digit.
pub(super) fn luau_contents(text: &str) -> String {
    escaped_bytes(text.as_bytes())
}

pub(super) fn luau_bytes_literal(bytes: &[u8]) -> String {
    format!("\"{}\"", escaped_bytes(bytes))
}

fn escaped_bytes(bytes: &[u8]) -> String {
    let mut out = String::new();
    for &byte in bytes {
        match byte {
            b' '..=b'~' if !matches!(byte, b'"' | b'\\') => out.push(char::from(byte)),
            _ => write!(out, "\\{byte:03}").unwrap(),
        }
    }
    out
}

pub(super) fn luau_literal(text: &str) -> String {
    format!("\"{}\"", luau_contents(text))
}

pub(super) fn luau_hex_display(value: &str) -> String {
    format!(
        r#"("0x" .. (string.gsub({value}, ".", function(c: string): string return string.format("%02x", string.byte(c)) end)))"#
    )
}
