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
}

impl Op {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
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
        use Type::{Int, String};
        match self {
            Self::Concat => (&[String, String], String),
            Self::AsciiUpper | Self::AsciiAlnum => (&[String], String),
            Self::ByteLen => (&[String], Int),
            Self::TruncateBytes => (&[String, Int], String),
            Self::IntText => (&[Int], String),
        }
    }

    pub fn apply(self, args: &[Value]) -> Value {
        match (self, args) {
            (Self::Concat, [Value::String(a), Value::String(b)]) => Value::String(format!("{a}{b}")),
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
            (Self::IntText, [Value::Int(i)]) => Value::String(i.to_string()),
            _ => unreachable!("checked string operation"),
        }
    }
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
    let mut out = String::new();
    for byte in text.bytes() {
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
