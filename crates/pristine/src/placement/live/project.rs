//! Edit only generated child properties. Serializing the entire project would
//! rewrite authored whitespace, key order and potentially numeric literals.
use super::{io_error, Change, LinkedScript};
use crate::placement::{is_chunk_name, CHUNK_PREFIX};
use serde::de::{DeserializeOwned, IgnoredAny};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

struct Member {
    previous_end: usize,
    key_start: usize,
    value: Range<usize>,
}

fn read<T: DeserializeOwned>(source: &str, pos: &mut usize) -> Result<T, String> {
    let mut stream = serde_json::Deserializer::from_str(&source[*pos..]).into_iter::<T>();
    let result = stream
        .next()
        .ok_or("missing project value")?
        .map_err(|e| e.to_string())?;
    *pos += stream.byte_offset();
    Ok(result)
}

// serde_json supplies the byte ranges, including strings with escaped braces.
// Reject duplicate keys instead of guessing which instance Rojo selected.
fn members(source: &str, start: usize) -> Result<BTreeMap<String, Member>, String> {
    let skip = |pos: usize| source.len() - source[pos..].trim_start().len();
    let mut pos = skip(start);
    if !source[pos..].starts_with('{') {
        return Err("expected a Rojo project object".into());
    }
    pos += 1;
    let mut fields = BTreeMap::new();
    loop {
        let previous_end = pos;
        pos = skip(pos);
        if source[pos..].starts_with('}') {
            return Ok(fields);
        }
        if !fields.is_empty() {
            if !source[pos..].starts_with(',') {
                return Err("expected a comma between project properties".into());
            }
            pos = skip(pos + 1);
        }
        let key_start = pos;
        let key: String = read(source, &mut pos)?;
        pos = skip(pos);
        if !source[pos..].starts_with(':') {
            return Err(format!("expected a project value for {key:?}"));
        }
        pos = skip(pos + 1);
        let start = pos;
        read::<IgnoredAny>(source, &mut pos)?;
        let field = Member {
            previous_end,
            key_start,
            value: start..pos,
        };
        if fields.insert(key.clone(), field).is_some() {
            return Err(format!("ambiguous duplicate Rojo project property {key:?}"));
        }
    }
}

pub(super) struct Project {
    path: PathBuf,
    source: String,
    edits: Vec<(Range<usize>, String)>,
}

impl Project {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|e| io_error(path, e))?;
        Ok(Self {
            path: path.into(),
            source,
            edits: vec![],
        })
    }

    pub(super) fn children(
        &mut self,
        script: &LinkedScript,
        path: &Path,
    ) -> Result<BTreeMap<String, PathBuf>, String> {
        let mut files = BTreeMap::new();
        if !script.marker.starts_with("module ")
            || (script.children.is_empty()
                && script.previous_children.is_empty()
                && !self.source.contains(CHUNK_PREFIX))
        {
            return Ok(files);
        }
        let source = &self.source;
        let mut node = members(source, 0)?;
        for key in std::iter::once("tree").chain(script.ancestry.iter().map(String::as_str)) {
            let Some(field) = node.get(key) else {
                node.clear();
                break;
            };
            node = members(source, field.value.start)?;
        }
        let mut names: BTreeSet<_> = script.previous_children.keys().cloned().collect();
        let desired: BTreeSet<_> = script
            .children
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        names.extend(desired.iter().cloned());
        names.extend(node.keys().filter(|n| is_chunk_name(n)).cloned());
        if names.is_empty() {
            return Ok(files);
        }
        let parent = self.path.parent().unwrap();
        let mapping = node
            .get("$path")
            .map(|m| {
                let value: serde_json::Value =
                    serde_json::from_str(&source[m.value.clone()]).map_err(|e| e.to_string())?;
                if value.is_object() {
                    members(source, m.value.start)?;
                }
                value
                    .as_str()
                    .or_else(|| value["optional"].as_str())
                    .map(str::to_owned)
                    .ok_or("expected a file or directory $path".to_owned())
            })
            .transpose()?;
        let target = mapping
            .as_ref()
            .map(|p| fs::canonicalize(parent.join(p)).map_err(|e| io_error(Path::new(p), e)))
            .transpose()?;
        if target.as_deref() != Some(path) {
            // Rojo discovers siblings of an init script as its children.
            if !matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some("init.lua" | "init.luau")
            ) || target.as_deref().is_some_and(|p| Some(p) != path.parent())
                || names.iter().any(|name| node.contains_key(name))
            {
                return Err(io_error(path, "split modules require an explicit file $path or a directory mounted with init.luau"));
            }
            for name in names {
                files.insert(name.clone(), path.with_file_name(format!("{name}.luau")));
            }
            return Ok(files);
        }

        // Keep the authored path separators, including on Windows.
        let stem = mapping
            .as_deref()
            .and_then(|s| s.rsplit_once('.'))
            .filter(|(_, ext)| matches!(*ext, "lua" | "luau"))
            .map(|(stem, _)| stem)
            .ok_or("invalid module filename")?;
        let anchor = &node["$path"];
        let indent = source[anchor.previous_end..anchor.key_start]
            .rsplit(',')
            .next()
            .unwrap();
        let mut insert_at = anchor.value.end;
        let mut additions = String::new();
        for name in names {
            if !is_chunk_name(&name) {
                return Err(format!(
                    "reserved chunk name {name:?} in {:?}",
                    script.ancestry
                ));
            }
            let relative = format!("{stem}.{name}.luau");
            let expected = serde_json::json!({"$path":{"optional":relative}});
            files.insert(name.clone(), parent.join(relative));
            if let Some(field) = node.get(&name) {
                let value: serde_json::Value = serde_json::from_str(&source[field.value.clone()])
                    .map_err(|e| e.to_string())?;
                let props = members(source, field.value.start)?;
                if value != expected || field.previous_end < anchor.value.end {
                    return Err(format!(
                        "conflicting or edited generated mapping for {name} in {:?}",
                        script.ancestry
                    ));
                }
                members(source, props["$path"].value.start)?;
                if desired.contains(&name) {
                    insert_at = insert_at.max(field.value.end);
                } else {
                    self.edits
                        .push((field.previous_end..field.value.end, String::new()));
                }
            } else if script.previous_children.contains_key(&name) {
                return Err(format!(
                    "expected explicit generated mapping for {name} in {:?}",
                    script.ancestry
                ));
            } else {
                additions.push_str(&format!(",{indent}\"{name}\":{expected}"));
            }
        }
        if !additions.is_empty() {
            self.edits.push((insert_at..insert_at, additions));
        }
        Ok(files)
    }

    pub(super) fn finish(mut self) -> Result<Option<Change>, String> {
        if self.edits.is_empty() {
            return Ok(None);
        }
        self.edits.sort_by_key(|(span, _)| (span.start, span.end));
        let mut output = self.source.clone();
        for (span, new) in self.edits.into_iter().rev() {
            output.replace_range(span, &new);
        }
        let permissions = fs::metadata(&self.path)
            .map_err(|e| io_error(&self.path, e))?
            .permissions();
        Ok(Some(Change {
            path: self.path,
            original: Some(self.source),
            output: Some(output),
            permissions,
        }))
    }
}
