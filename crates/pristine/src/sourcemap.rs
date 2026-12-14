//! Maps emitted Luau line numbers back to Pristine source locations for
//! runtime error reporting and build-pipeline stack trace symbolication.
use crate::project::SourceFile;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceEntry {
    pub luau_start_line: usize,
    pub luau_end_line: usize,
    pub file: String,
    pub pr_line: usize,
    pub pr_col: usize,
    pub symbol: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceMap {
    pub entries: Vec<SourceEntry>,
}

#[derive(Clone, Debug)]
pub(crate) struct RawEntry {
    pub start_byte: usize,
    pub end_byte: usize,
    pub file: String,
    pub pr_line: usize,
    pub pr_col: usize,
    pub symbol: String,
}

pub(crate) fn resolve_location(
    source: &Option<Arc<SourceFile>>,
    generated: Option<&crate::project::GeneratedSource>,
    span: Span,
) -> (String, usize, usize) {
    if let Some(gen) = generated {
        return gen.location_parts(span.start);
    }
    let Some(file) = source else {
        return ("<source>".into(), 1, 1);
    };
    let (actual, resolved, route) = match file.resolve_with_route(span) {
        Some((actual, resolved, route)) => (actual, resolved, Some(route)),
        None => (file.clone(), span, None),
    };
    let offset = resolved.start.min(actual.text.len());
    let before = &actual.text[..offset];
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let col = before
        .rsplit('\n')
        .next()
        .map_or(1, |s| s.chars().count() + 1);
    let display = route.unwrap_or_else(|| {
        actual
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| actual.path.to_string_lossy().into_owned())
    });
    (display, line, col)
}

impl SourceMap {
    pub(crate) fn from_raw(emitted: &str, shift: usize, raw: Vec<RawEntry>) -> Self {
        let mut line_starts = vec![0usize];
        for (idx, b) in emitted.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        let line_of = |byte: usize| -> usize {
            let clamped = byte.min(emitted.len());
            line_starts.partition_point(|&start| start <= clamped)
        };
        let entries = raw
            .into_iter()
            .map(|r| {
                let start = line_of(r.start_byte + shift);
                let end_byte = r.end_byte.saturating_sub(1).max(r.start_byte);
                let end = line_of(end_byte + shift).max(start);
                SourceEntry {
                    luau_start_line: start,
                    luau_end_line: end,
                    file: r.file,
                    pr_line: r.pr_line,
                    pr_col: r.pr_col,
                    symbol: r.symbol,
                }
            })
            .collect();
        Self { entries }
    }

    /// Look up the narrowest Pristine source location covering a 1-based Luau line.
    pub fn lookup(&self, luau_line: usize) -> Option<&SourceEntry> {
        let mut best: Option<&SourceEntry> = None;
        for entry in &self.entries {
            if entry.luau_start_line <= luau_line && luau_line <= entry.luau_end_line {
                let span = entry.luau_end_line - entry.luau_start_line;
                let replace = match best {
                    None => true,
                    Some(prev) => span <= prev.luau_end_line - prev.luau_start_line,
                };
                if replace {
                    best = Some(entry);
                }
            }
        }
        best
    }

    /// Structured form of the same mappings used by annotate_stack.
    pub fn frames<'a>(
        &'a self,
        output: &'a str,
    ) -> impl Iterator<Item = (usize, &'a SourceEntry)> + 'a {
        output.lines().filter_map(|line| {
            let line = extract_luau_line(line)?;
            Some((line, self.lookup(line)?))
        })
    }

    /// Annotate Lune or Roblox Luau runtime error output with Pristine file:line:col locations.
    pub fn annotate_stack(&self, output: &str) -> String {
        if self.entries.is_empty() {
            return output.to_owned();
        }
        let mut out = String::with_capacity(output.len() + 128);
        for line in output.split_inclusive('\n') {
            let trimmed = line.trim_end_matches(['\r', '\n']);
            let ending = &line[trimmed.len()..];
            out.push_str(trimmed);
            if let Some(luau_line) = extract_luau_line(trimmed) {
                if let Some(entry) = self.lookup(luau_line) {
                    out.push_str(&format!(
                        "  --> {}:{}:{} (in {})",
                        entry.file, entry.pr_line, entry.pr_col, entry.symbol
                    ));
                }
            }
            out.push_str(ending);
        }
        out
    }
}

fn extract_luau_line(line: &str) -> Option<usize> {
    // Match Roblox / Lune stack frame format: ", Line 123"
    if let Some((_, rest)) = line.split_once(", Line ") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<usize>() {
            if n > 0 {
                return Some(n);
            }
        }
    }
    // Match error header format: "[string \"...\"]:123: message" or "file.luau:123: message"
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start && (end == bytes.len() || bytes[end] == b':' || bytes[end] == b' ') {
                if let Ok(n) = line[start..end].parse::<usize>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
        }
        i += 1;
    }
    None
}
