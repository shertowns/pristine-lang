use super::api::{self, Access, Api, Class, Kind, Member, TypeRef};
use super::native::{has_physical_properties, PHYSICAL_ARITIES, PHYSICAL_FIELDS};
use super::source::Input;
use super::{catalog, lookup, Result, REVIEW_SHA256};
use serde::Serialize;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::io::Write;

fn row(api: &Api, receiver: &str, owner: &Class, m: &Member, access: Access) -> Value {
    // Preserve reviewed overloads and adapters only on their exact audited input.
    let audit = super::index()
        .ok()
        .filter(|idx| Some(&idx.api_sha256) == api.reviewed_api_sha256.as_ref())
        .and_then(|_| lookup(receiver, &m.name, access.name()).ok())
        .filter(|b| b.declared_on == owner.name);
    let params: Vec<_> = m.parameters.iter().map(|p| p.ty.display()).collect();
    let results: Vec<_> = m
        .returns
        .iter()
        .filter(|ty| !ty.void())
        .map(TypeRef::display)
        .collect();
    let value = m.value_type.as_ref().map(TypeRef::display);
    let mut result = if let Some(binding) = audit {
        json!(binding)
    } else {
        let (arguments, returns) = match access {
            Access::Read => (Vec::new(), value.into_iter().collect()),
            Access::Write => (value.into_iter().collect(), Vec::new()),
            Access::Connect => (vec!["callback".into()], vec!["RBXScriptConnection".into()]),
            Access::Install => (vec!["callback".into()], Vec::new()),
            Access::Call => (params.clone(), results.clone()),
        };
        let callback = matches!(access, Access::Connect | Access::Install)
            .then(|| json!({"arguments":params,"returns":results}));
        let engine_type = match m.kind {
            Kind::Property => json!(m.value_type),
            Kind::Event => json!({"category":"DataType","name":"RBXScriptSignal"}),
            _ if m.returns.len() == 1 => json!(m.returns[0]),
            _ => json!(m.returns),
        };
        json!({
            "receiver": receiver, "declared_on": owner.name, "member": m.name, "access": access,
            "security": m.security(access), "thread_safety": m.thread_safety,
            "read_only": m.tags.iter().any(|tag| tag == "ReadOnly"),
            "engine_capabilities": m.access_capabilities(access), "engine_type": engine_type,
            "adapter": "roblox", "overloads": [{"arguments": arguments, "returns": returns}],
            "callback":callback,
        })
    };
    result["reviewed"] = json!(audit.is_some());
    result["kind"] = json!(m.kind);
    result["engine_parameters"] = json!(m.parameters);
    result["engine_returns"] = json!(m.returns);
    result["scriptable"] = json!(m.restriction(access).is_none());
    result["plugin_scriptable"] = json!(m.plugin_restriction(access).is_none());
    let mut native = m.signature(receiver, &owner.name, access);
    native.restriction = native
        .restriction
        .or_else(|| api.adapter_restriction(receiver, &owner.name, m, access));
    result["native"] = json!(native);
    result["restriction"] = json!(m.restriction(access));
    result["tags"] = json!(m.tags);
    if !m.tag_metadata.is_empty() {
        result["tag_metadata"] = json!(m.tag_metadata);
    }
    if !m.default.is_null() {
        result["default"] = m.default.clone();
    }
    result["yields"] = json!(m.yields());
    if !m.simulation_access.is_null() {
        result["simulation_access"] = m.simulation_access.clone();
    }
    if !m.category.is_null() {
        result["category"] = m.category.clone();
    }
    if !m.serialization.is_null() {
        result["serialization"] = m.serialization.clone();
    }
    if m.kind == Kind::Function {
        result["required_arguments"] = json!(m.required_args(&owner.name));
        result["variadic"] = json!(m.variadic());
    }
    if !m.release_state.is_null() {
        result["release_state"] = m.release_state.clone();
    }
    result
}

fn inspect_physical_properties(api: &Api, member: &str, mode: &str) -> Result<String> {
    let (access, returns) = match member {
        "new" => (Access::Call, "Roblox.PhysicalProperties"),
        field if PHYSICAL_FIELDS.contains(&field) => (Access::Read, "number"),
        _ => return Err(format!("unknown Roblox member PhysicalProperties.{member}")),
    };
    if mode != access.name() {
        return Err(format!(
            "PhysicalProperties.{member} does not support {mode}"
        ));
    }
    let mut overloads = Vec::new();
    let mut native = json!({
        "returns": [returns], "context": "frame", "realm": "any",
    });
    if access == Access::Call {
        native["name"] = json!("Roblox.physicalProperties");
        native["effects"] = json!(["io(roblox)"]);
        if api.family("Material").is_some() {
            overloads.push(json!({"arguments": ["Enum.Material"], "returns": [returns]}));
        }
        for n in PHYSICAL_ARITIES {
            overloads.push(json!({
                "arguments": vec!["number"; n], "fields": PHYSICAL_FIELDS[..n], "returns": [returns]
            }));
        }
    } else {
        native["arguments"] = json!([]);
        native["effects"] = json!(["reads", "io(roblox)"]);
        overloads.push(json!({"arguments": [], "returns": [returns]}));
    }
    json_text(&json!({
        "receiver": "PhysicalProperties", "member": member, "access": mode,
        "origin": "native_datatype", "adapter": "roblox", "reviewed": false,
        "kind": if access == Access::Call { "Constructor" } else { "Property" },
        "read_only": access == Access::Read, "native": native, "overloads": overloads,
    }))
}

fn json_text(value: &impl Serialize) -> Result<String> {
    serde_json::to_string_pretty(value).map_err(|e| e.to_string())
}

fn generate(api: &Api, filter: Option<&str>) -> Result<String> {
    let selected = filter.map(|name| api.require_class(name)).transpose()?;
    let mut text = String::new();
    let classes: Vec<_> = api
        .classes
        .iter()
        .filter(|c| filter.is_none_or(|name| name == c.name))
        .map(|c| {
            json!({
                "name": c.name,
                "superclass": c.superclass,
                "tags": c.tags,
                "tag_metadata": c.tag_metadata,
                "memory_category": c.memory_category,
                "service": c.service(),
                "creatable": c.creatable(),
            })
        })
        .collect();
    let header = json!({
        "build": api.build,
        "api_sha256": api.api_sha256,
        "version": api.version,
        "review_sha256": REVIEW_SHA256,
        "reviewed_api_sha256": api.reviewed_api_sha256,
        "classes": classes,
        "enums": api.enums,
    });
    let mut header = header.to_string();
    header.pop();
    writeln!(text, "{header},\"bindings\":[").unwrap();
    // Bound memory to the serialized result plus a single row. The full catalog
    // stores declarations once and relies on superclass links for inheritance.
    let mut add = |receiver: &str, owner: &Class, m: &Member, access: Access| {
        writeln!(text, "{},", row(api, receiver, owner, m, access)).unwrap();
    };
    if let Some(class) = selected {
        for (owner, member) in api.members(&class.name).values() {
            for access in member.accesses() {
                add(&class.name, owner, member, *access);
            }
        }
    } else {
        for class in &api.classes {
            for member in &class.members {
                for access in member.accesses() {
                    add(&class.name, class, member, *access);
                }
            }
        }
        // Keep 0.6 consumers that find receiver-specific adapters in this array working.
        if Some(&super::index()?.api_sha256) == api.reviewed_api_sha256.as_ref() {
            for binding in &catalog()?.bindings {
                if binding.receiver == binding.declared_on {
                    continue;
                }
                if let Some((owner, m)) = api.lookup(&binding.receiver, &binding.member) {
                    if let Some(a) = m.accesses().iter().find(|a| a.name() == binding.access) {
                        add(&binding.receiver, owner, m, *a);
                    }
                }
            }
        }
    }
    if text.ends_with(",\n") {
        text.truncate(text.len() - 2);
    }
    text.push_str("\n]}");
    Ok(text)
}

fn list_props(api: &Api, receiver: &str, json: bool) -> Result<String> {
    api.require_class(receiver)?;
    let mut rows = Vec::new();
    let mut text = String::new();
    for (owner, m) in api.members(receiver).values() {
        let Some(ty) = m.value_type.as_ref() else {
            continue;
        };
        let readable = m.restriction(Access::Read).is_none();
        let writable = m.restriction(Access::Write).is_none();
        let display = match ty.name.as_str() {
            "float" | "double" => "number".to_string(),
            "int64" => "int".to_string(),
            _ => ty.display(),
        };
        if json {
            rows.push(json!({
                "name": m.name,
                "type": display,
                "engine_type": ty,
                "native_type": ty.source_type(m.nullable_property()),
                "readable": readable,
                "writable": writable,
                "declared_on": owner.name,
                "security": m.security,
                "tags": m.tags,
                "capabilities": m.capabilities,
                "default": m.default,
                "tag_metadata": m.tag_metadata,
            }));
        } else {
            let mode = match (readable, writable) {
                (true, true) => "rw",
                (true, false) => "ro",
                (false, true) => "wo",
                _ => "restricted",
            };
            writeln!(text, "{}: {} ({}, {})", m.name, display, mode, owner.name).unwrap();
        }
    }
    if json {
        json_text(&json!({"class":receiver,"properties":rows}))
    } else {
        Ok(text)
    }
}

fn stats(api: &Api) -> Result<String> {
    let mut counts = std::collections::BTreeMap::new();
    let mut accesses = 0;
    let mut scriptable = 0;
    let mut plugin = 0;
    for m in api.classes.iter().flat_map(|c| &c.members) {
        *counts.entry(format!("{:?}", m.kind)).or_insert(0) += 1;
        for &mode in m.accesses() {
            accesses += 1;
            if m.restriction(mode).is_none() {
                scriptable += 1;
            } else if m.plugin_restriction(mode).is_none() {
                plugin += 1;
            }
        }
    }
    json_text(&json!({
        "build": api.build,
        "api_sha256": api.api_sha256,
        "classes": api.classes.len(),
        "enums": api.enums.len(),
        "items": api.enums.iter().map(|e| e.items.len()).sum::<usize>(),
        "members": counts,
        "declarations": api.classes.iter().map(|c| c.members.len()).sum::<usize>(),
        "accesses": {
            "total": accesses,
            "scriptable": scriptable,
            "plugin_only": plugin,
            "restricted": accesses - scriptable - plugin,
        },
        "reviewed_build": super::index()?.build,
    }))
}

fn render(args: &[String]) -> Result<String> {
    let mut json = false;
    let mut plugin = false;
    let mut source = None;
    let mut positional = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--json" => json = true,
            "--plugin" => plugin = true,
            "--latest" | "--dump" => {
                if source.is_some() {
                    return Err("select only one of --latest or --dump FILE".into());
                }
                source = Some(if arg == "--latest" {
                    Input::Latest
                } else {
                    Input::File(
                        args.next()
                            .filter(|v| !v.starts_with('-'))
                            .ok_or("--dump requires a file path")?,
                    )
                });
            }
            _ => positional.push(arg),
        }
    }
    if plugin
        && !matches!(
            positional.as_slice(),
            ["luau", ..] | ["generate", "--luau", ..]
        )
    {
        return Err("--plugin is only available for bindings luau".into());
    }
    if positional.as_slice() == ["generate", "--reviewed"] {
        if source.is_some() {
            return Err("reviewed adapters are pinned to their audited dump".into());
        }
        return json_text(catalog()?);
    }
    if source.is_none() {
        super::source::configure_from_env()?;
    }
    let external = source.map(super::source::load).transpose()?;
    let api = match &external {
        Some(snapshot) => &snapshot.api,
        None => api::embedded(),
    };
    let list = |names: Vec<&str>| {
        if json {
            json_text(&names)
        } else {
            Ok(names.join("\n"))
        }
    };
    match positional.as_slice() {
        ["generate"] => generate(api, None),
        ["generate", "--luau"] | ["luau"] if !json => {
            super::luau::generate_for(api, None, plugin)
        }
        ["generate", "--luau", class] | ["luau", class] if !json => {
            super::luau::generate_for(api, Some(class), plugin)
        }
        ["generate", class] if !class.starts_with('-') => generate(api, Some(class)),
        ["inspect", receiver, member, mode] => {
            if *receiver == "PhysicalProperties" && has_physical_properties(api) {
                return inspect_physical_properties(api, member, mode);
            }
            api.require_class(receiver)?;
            let (owner, m) = api.lookup(receiver, member)
                .ok_or_else(|| format!("unknown Roblox member {receiver}.{member}"))?;
            let a = m.accesses().iter().find(|a| a.name() == *mode)
                .ok_or_else(|| format!("{receiver}.{member} does not support {mode}"))?;
            json_text(&row(api, receiver, owner, m, *a))
        }
        ["props"] => list(api.classes.iter().map(|c| c.name.as_str()).collect()),
        ["props", class] => list_props(api, class, json),
        ["enums"] => list(api.enums.iter().map(|e| e.name.as_str()).collect()),
        ["enums", family] => {
            let family = api.family(family).ok_or_else(|| format!("unknown Roblox enum {family:?}"))?;
            json_text(family)
        }
        ["stats"] => stats(api),
        _ => Err("expected bindings generate, inspect, props, enums, luau or stats. See pristine bindings --help".into()),
    }
}

pub fn cli(args: Vec<String>) -> Result<()> {
    let text = render(&args)?;
    match writeln!(std::io::stdout().lock(), "{}", text.trim_end()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        result => result.map_err(|e| e.to_string()),
    }
}
