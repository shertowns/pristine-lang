use super::{error, Result, Span, Type, Value};
use std::fmt::Write;

#[derive(Clone, Copy, Debug)]
pub(super) enum Op {
    Concat,
    AsciiUpper,
    AsciiAlnum,
    ByteLen,
    TruncateBytes,
    IntText,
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
            _ => return None,
        })
    }

    pub fn signature(self) -> (&'static [Type], Type) {
        use Type::{Bool, Bytes, Int, String};
        match self {
            Self::AsBytes => (&[String], Bytes),
            Self::BytesConcat => (&[Bytes, Bytes], Bytes),
            Self::BytesLen => (&[Bytes], Int),
            Self::BytesContains => (&[Bytes, Bytes], Bool),
            Self::AsciiLower | Self::BytesTrim => (&[Bytes], Bytes),
            Self::Concat => (&[String, String], String),
            Self::AsciiUpper | Self::AsciiAlnum => (&[String], String),
            Self::ByteLen => (&[String], Int),
            Self::TruncateBytes => (&[String, Int], String),
            Self::IntText => (&[Int], String),
        }
    }

    pub fn apply(self, args: &[Value]) -> Value {
        match (self, args) {
            (Self::Concat, [Value::String(a), Value::String(b)]) => {
                Value::String(format!("{a}{b}"))
            }
            (Self::AsciiUpper, [Value::String(s)]) => Value::String(s.to_ascii_uppercase()),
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
            (Self::IntText, [Value::Int(i)]) => Value::String(i.to_string()),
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
