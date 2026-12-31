use super::{class, is_chunk_name, live, prop_text, property, Element, LinkedScript, Result};
use roxmltree::Document;
use std::collections::{BTreeMap, HashSet};

/// Only a checksummed, correctly placed leaf belongs to the linker. Never remove
/// an authored descendant when a formerly split module shrinks.
pub(super) fn managed_children<'a>(
    item: Element<'a>,
    parent_marker: &str,
) -> Result<BTreeMap<&'a str, Element<'a>>> {
    let owner = parent_marker
        .strip_prefix("module ")
        .ok_or("expected module marker for chunks")?;
    let mut children = BTreeMap::new();
    for child in item.children().filter(|n| n.has_tag_name("Item")) {
        let name = prop_text(child, "Name").unwrap_or(class(child));
        let marker = live::marker(prop_text(child, "Source").unwrap_or_default())
            .map_err(|why| format!("{owner}/{name}: {why}"))?;
        let reserved = is_chunk_name(name);
        if !reserved && !marker.is_some_and(|s| s.starts_with("chunk ")) {
            continue;
        }
        if class(child) != "ModuleScript"
            || !property(child, "Name").is_some_and(|p| p.has_tag_name("string"))
            || !property(child, "Source")
                .is_some_and(|p| p.has_tag_name("string") || p.has_tag_name("ProtectedString"))
            || marker != Some(live::chunk_marker(parent_marker, name)?.as_str())
        {
            return Err(format!(
                "reserved chunk name collision or invalid generated child {owner}/{name}"
            ));
        }
        if child.children().any(|n| n.has_tag_name("Item")) {
            return Err(format!(
                "unexpected descendants under generated chunk {owner}/{name}"
            ));
        }
        for key in ["Sandboxed", "DefinesCapabilities"] {
            if property(child, key)
                .is_some_and(|p| !p.has_tag_name("bool") || p.text() != Some("false"))
            {
                return Err(format!("unsupported capability sandbox at {owner}/{name}"));
            }
        }
        if children.insert(name, child).is_some() {
            return Err(format!("duplicate generated chunk {owner}/{name}"));
        }
    }
    Ok(children)
}

pub(super) fn verify_live_children(item: Element<'_>, script: &LinkedScript) -> Result<()> {
    let children = managed_children(item, &script.marker)?;
    if class(item) != "ModuleScript" || children.len() != script.children.len() {
        return Err(format!(
            "Rojo did not map the expected generated children at {:?}",
            script.ancestry
        ));
    }
    for (name, code) in &script.children {
        let source = children
            .get(name.as_str())
            .and_then(|&node| prop_text(node, "Source"));
        if source != Some(live::render_chunk(&script.marker, name, code)?.as_str()) {
            return Err(format!(
                "Rojo did not use the generated chunk {name} at {:?}",
                script.ancestry
            ));
        }
    }
    Ok(())
}

fn source_property(code: &str) -> String {
    // XML character data must also escape '>' in the CDATA terminator.
    let escaped = code
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!("<string name=\"Source\">{escaped}</string>")
}

/// Edit the resolved XML by byte range, keeping all other properties,
/// authored siblings, and the referents of existing chunks intact.
pub(super) fn render_place(document: &Document<'_>, scripts: &[LinkedScript]) -> String {
    let mut edits = Vec::new();
    let mut split = BTreeMap::new();
    for script in scripts {
        edits.push((script.range.clone(), source_property(&script.code)));
        if !script.children.is_empty() || !script.previous_children.is_empty() {
            split.insert(script.range.start, script);
        }
    }
    if !split.is_empty() {
        let used: HashSet<_> = document
            .descendants()
            .filter_map(|n| {
                if n.has_tag_name("Ref") {
                    n.text()
                } else {
                    n.attribute("referent")
                }
            })
            .collect();
        let mut ids = (0usize..)
            .map(|id| id.to_string())
            .filter(|id| !used.contains(id.as_str()));
        for parent in document.descendants().filter(|n| n.has_tag_name("Item")) {
            let Some(source) = property(parent, "Source") else {
                continue;
            };
            let Some(script) = split.get(&source.range().start) else {
                continue;
            };
            let mut previous: BTreeMap<_, _> = parent
                .children()
                .filter(|n| n.has_tag_name("Item"))
                .filter_map(|child| {
                    let name = prop_text(child, "Name")?;
                    script
                        .previous_children
                        .contains_key(name)
                        .then_some((name, child))
                })
                .collect();
            let mut insert_at = source.parent().unwrap().range().end;
            for (name, code) in &script.children {
                let source = source_property(code);
                if let Some(child) = previous.remove(name.as_str()) {
                    edits.push((property(child, "Source").unwrap().range(), source));
                    insert_at = child.range().end;
                } else {
                    let id = ids.next().unwrap();
                    let added = format!(
                        "<Item class=\"ModuleScript\" referent=\"{id}\"><Properties>\
                         <string name=\"Name\">{name}</string>{source}</Properties></Item>"
                    );
                    edits.push((insert_at..insert_at, added));
                }
            }
            for child in previous.values() {
                edits.push((child.range(), String::new()));
            }
        }
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let xml = document.input_text();
    let mut output = String::with_capacity(xml.len());
    let mut cursor = 0;
    for (range, replacement) in edits {
        output.push_str(&xml[cursor..range.start]);
        output.push_str(&replacement);
        cursor = range.end;
    }
    output.push_str(&xml[cursor..]);
    output
}
