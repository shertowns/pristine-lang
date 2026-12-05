//! Host-visible representations of the checked root module's authored exports.
mod types;

use crate::{
    packages, project, Applied, DecoderLimit, Effect, EffectContract, Function, Materialization, Module,
    DEFAULT_DECODER_MAP_ENTRIES,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::{
    fs,
    path::{Path, PathBuf},
};
use types::{Types, View};

const FORMAT: &str = "pristine-host-abi-v1";

/// Compile the input with its normal package settings and describe its public Luau ABI.
pub fn generate(path: &Path) -> Result<Value, project::InputError> {
    if path.is_dir() {
        let graph = packages::resolve(path, false).map_err(project::InputError::Load)?;
        let id = graph.packages[&graph.root].logical_id();
        let (module, ranges) = project::compile_graph(&graph)?;
        let mut sources = Vec::new();
        crate::guarantees::source_names(
            &graph,
            &graph.root,
            String::new(),
            &mut BTreeMap::new(),
            &mut sources,
        );
        let mut names = vec![String::new(); module.declarations.len()];
        for (dir, range) in ranges {
            let route = &module.source_routes[&dir.join("src/lib.pr")];
            for index in range {
                names[index] = format!("{id}/{route}::{}", module.declarations[index].name.text);
            }
        }
        Ok(describe(&module, &id, names, sources))
    } else {
        let module = project::compile_input(path)?;
        let id = path.file_name().unwrap_or_default().to_string_lossy();
        let names = module
            .declarations
            .iter()
            .map(|d| format!("{id}::{}", d.name.text))
            .collect();
        Ok(describe(&module, &id, names, vec![path.to_owned()]))
    }
}

fn effects(contract: &EffectContract) -> Value {
    json!({
        "invocation": contract.invocation.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "authority": contract.authority.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "context": contract.context.name(),
    })
}

fn function(f: &Function, types: &mut Types<'_>) -> Value {
    let mut parameters = Vec::new();
    for ((name, ty), inout) in f.params.iter().zip(&f.inout) {
        let input = types.render(*ty, View::Input);
        let ty = if *inout {
            json!({"kind":"inout","representation":"table","getResult":input,"setParameter":types.render(*ty, View::Output)})
        } else {
            input
        };
        parameters.push(json!({"name":name.text,"type":ty}));
    }
    let mut entry = json!({
        "kind":"function","parameters":parameters,"result":types.render(f.result, View::Output),
        "returns":if f.effects.invocation.contains(&Effect::Fails) { "failure-pair" } else { "single" },
        "effects": effects(&f.effects),
    });
    if f.generic {
        entry["typeParameter"] =
            json!({"bound":f.bound.map(|t| types.render(t, View::Input)),"requiresNonNil":f.dense});
    }
    entry
}

fn describe(module: &Module, id: &str, names: Vec<String>, sources: Vec<PathBuf>) -> Value {
    let mut types = Types::new(module, names, sources);
    let mut exports = BTreeMap::new();
    for f in module.functions.iter().filter(|f| f.public) {
        exports.insert(&f.name.text, function(f, &mut types));
    }
    for c in module.constants.iter().filter(|c| c.public) {
        exports.insert(
            &c.name.text,
            json!({"kind":"constant","type":types.render(c.ty, View::Constant)}),
        );
    }
    for export in &module.materialized_exports {
        let ty = export.checked_producer(module).result;
        let entry = match export.mode {
            Materialization::Factory => json!({"kind":"factory","parameters":[],"result":types.render(ty, View::Factory)}),
            Materialization::Config => json!({"kind":"config","initialization":"module","type":types.render(ty, View::Config)}),
        };
        exports.insert(&export.name.text, entry);
    }
    for decoder in &module.decoders {
        let mut input = types.render(decoder.ty, View::Decoder);
        if matches!(
            Applied::of(decoder.ty, &module.applied),
            Some(Applied::Map(..))
        ) {
            input["maxEntries"] = json!(match &decoder.max_entries {
                Some(DecoderLimit::Count(n)) => *n,
                Some(DecoderLimit::Constant(_)) => unreachable!("checked decoder limit"),
                None => DEFAULT_DECODER_MAP_ENTRIES,
            });
        }
        exports.insert(&decoder.name.text, json!({
            "kind":"decoder","parameters":[{"name":"raw","type":input}],
            "result":{"kind":"optional","none":"nil","value":types.render(decoder.ty, View::Decoded)}
        }));
    }
    let host_libraries: BTreeSet<_> = module
        .native_modules
        .values()
        .filter_map(|m| m.host_library.as_ref().map(|library| &library.name))
        .collect();
    let binding = if host_libraries.is_empty() {
        json!({"access":"direct"})
    } else {
        json!({"access":"$bindHost","libraries":host_libraries})
    };
    json!({
        "format":FORMAT,"module":id,"scope":"authored_exports","binding":binding,
        "exports":exports,"definitions":types.definitions,
    })
}

/// Compare parsed JSON so indentation and object-key order do not affect a CI check.
pub fn check_snapshot(current: &Value, path: &Path) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let saved: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if saved["format"] != FORMAT {
        return Err(format!("{}: expected {FORMAT} snapshot", path.display()));
    }
    let mut changes = Vec::new();
    for section in ["exports", "definitions"] {
        let old = saved[section]
            .as_object()
            .ok_or_else(|| format!("{}: invalid ABI {section}", path.display()))?;
        let new = current[section]
            .as_object()
            .ok_or_else(|| format!("invalid current ABI {section}"))?;
        for name in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            if old.get(name) != new.get(name) {
                changes.push(format!("{section}.{name}"));
            }
        }
    }
    if saved["binding"] != current["binding"] {
        changes.push("binding".to_owned());
    }
    if saved == *current {
        return Ok(());
    }
    if changes.is_empty() {
        changes.push("module metadata".to_owned());
    }
    Err(format!(
        "host ABI differs from {}: {}",
        path.display(),
        changes.join(", ")
    ))
}
