//! Closed, root-reviewed Luau modules. The review pins both the declared ABI
//! and the bytes emitted, including dependencies and module initialization.
pub(super) mod client;
use super::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    interface_sha256: String,
    modules: Vec<ReviewedModule>,
    net_modules_sha256: Option<String>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct ReviewedModule {
    path: String,
    sha256: String,
    // Empty initialization authority is the only supported form.
    init_authority: Vec<String>,
    imports: BTreeMap<String, String>,
}

fn scalar(t: Type) -> bool {
    t.dimension().is_some() || matches!(t, Type::Bool | Type::Int | Type::String)
}
fn sink(t: Type, types: &[Applied]) -> Option<OwnerKind> {
    match Applied::of(t, types) {
        Some(Applied::Endpoint(
            channels::Kind::Sender,
            Type::Owner(
                k @ OwnerKind::Token {
                    asynchronous: true, ..
                },
            ),
            true,
        )) => Some(k),
        _ => None,
    }
}
pub(super) fn check_signature(
    f: &Function,
    types: &[Applied],
    declarations: &std::collections::HashMap<usize, Declaration>,
) -> Result<()> {
    let input = |t: Type| scalar(t) || matches!(t,Type::Nominal(id) if declarations[&id].opaque);
    let bad = || error("E0240", f.name.span, "unsupported native signature");
    if f.public
        || f.generic
        || f.inout.contains(&true)
        || !f.requires.is_empty()
        || !f.ensures.is_empty()
        || f.effects.invocation.contains(&Effect::Fails)
        || f.effects.invocation.contains(&Effect::Awaits)
        || matches!(f.name.text.as_str(), "init" | "start")
    {
        return Err(bad());
    }
    if f.native_wait
        && (!f.effects.invocation.contains(&Effect::Yields)
            || f.params.iter().any(|(_, t)| !input(*t)))
    {
        return Err(bad());
    }
    if let Some((_, request)) = &f.native_net {
        let Type::Nominal(id) = request else { return Err(bad()); };
        let declaration = &declarations[id];
        let Shape::Record(fields) = &declaration.shape else { return Err(bad()); };
        let parameters_match = fields.len() == f.params.len()
            && fields.iter().zip(&f.params).all(|((field, ty), (param, arg))| {
                field.text == param.text && ty == arg
                    && (scalar(*ty) || matches!(ty, Type::U32 | Type::I32))
            });
        if !declaration.wire_fields || !parameters_match || f.native_wait || f.result != Type::Unit
            || f.effects.invocation != Effects::from([Effect::Io("remotes")])
            || f.effects.authority != f.effects.invocation
        {
            return Err(error("E0240", f.name.span,
                "native net requires matching scalar request fields and io(remotes)"));
        }
        // The wire record declaration has already checked field uniqueness.
        return Ok(());
    }
    let mut names = std::collections::HashSet::new();
    for (i, (n, t)) in f.params.iter().enumerate() {
        if !names.insert(&n.text) {
            return Err(bad());
        }
        if let Type::Owner(
            k @ OwnerKind::Token {
                asynchronous: true, ..
            },
        ) = *t
        {
            if i != 0
                || !k.contract().invocation.is_subset(&f.effects.invocation)
                || f.params.iter().skip(1).any(|(_, t)| !scalar(*t))
            {
                return Err(bad());
            }
            continue;
        }
        if *t == Type::Realm(RealmType::Panic) || input(*t) || matches!(Applied::of(*t,types),Some(Applied::Option(t)) if scalar(t)) {
            continue;
        }
        let kind = sink(*t, types).ok_or_else(bad)?;
        if i + 1 != f.params.len()
            || !kind.contract().invocation.is_subset(&f.effects.invocation)
            || !f.effects.invocation.contains(&Effect::Writes)
            || !matches!(Applied::of(f.result,types),Some(Applied::Option(t)) if input(t))
        {
            return Err(bad());
        }
    }
    if f.result != Type::Unit
        && !scalar(f.result)
        && !(matches!(Applied::of(f.result,types),Some(Applied::Option(t)) if input(t))
            && f.params
                .last()
                .is_some_and(|(_, t)| sink(*t, types).is_some()))
        && !matches!(Applied::of(f.result,types),Some(Applied::Option(t)) if scalar(t))
    {
        return Err(bad());
    }
    Ok(())
}

pub(super) struct Reviewed {
    pub client_catalog: bool,
    pub code: String,
    pub modules: BTreeMap<String,String>,
}

pub(super) fn review(
    root: &Path,
    directory: &Path,
    source: &SourceFile,
    realm: packages::Realm,
    functions: &[Function],
) -> std::result::Result<Reviewed, String> {
    if functions.iter().any(|f| f.native_client) {
        if realm != packages::Realm::Client || functions.iter().any(|f| f.native && !f.native_client) {
            return Err("native client bindings require a client package with only catalog externs".into());
        }
        return Ok(Reviewed { client_catalog: true, code: include_str!("native/client.luau").into(), modules: BTreeMap::new() });
    }
    let client_net = functions.iter().any(|f| f.native_net.is_some());
    if client_net {
        if realm != packages::Realm::Client || functions.iter().any(|f| f.native && f.native_net.is_none()) {
            return Err("native net requires a client package with only reviewed net externs".into());
        }
    } else if realm != packages::Realm::Server {
        return Err("native module requires server realm".into());
    }
    let manifest = std::fs::read(root.join("native-review.json"))
        .map_err(|e| format!("missing root native review: {e}"))?;
    let reviews: BTreeMap<String, Review> =
        serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
    let key = directory
        .strip_prefix(root)
        .map_err(|_| "native package must be inside root")?
        .to_str()
        .ok_or("invalid path")?;
    let review = reviews
        .get(if key.is_empty() { "." } else { key })
        .ok_or("package has no root native review")?;
    if format!("{:x}", Sha256::digest(source.text.as_bytes())) != review.interface_sha256 {
        return Err("native interface digest mismatch".into());
    }
    if client_net {
        // Canonical JSON also binds edges between two otherwise reviewed modules.
        let graph = serde_json::to_value(&review.modules).map_err(|e| e.to_string())?;
        let digest = format!("{:x}", Sha256::digest(graph.to_string()));
        if review.net_modules_sha256.as_ref() != Some(&digest) {
            return Err("native net module graph digest mismatch".into());
        }
    }
    let mut code = String::from("local native_factories: {any} = {\n");
    let mut initialize = String::from("local native_env = table.freeze({assert=assert,error=error,type=type,tostring=tostring,tonumber=tonumber,math=math,string=string,table=table,coroutine=coroutine,pairs=pairs,ipairs=ipairs,pcall=pcall,select=select})\nlocal reviewed: {any} = {}\n");
    let mut ids = BTreeMap::new();
    for (i, m) in review.modules.iter().enumerate() {
        if !m.init_authority.is_empty() {
            return Err("effectful native initialization is unsupported".into());
        }
        let path = root.join(&m.path);
        let body =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if format!("{:x}", Sha256::digest(body.as_bytes())) != m.sha256 {
            return Err(format!("native digest mismatch: {}", m.path));
        }
        let mut imports = m.imports.clone();
        code.push_str("function(imports: {any}): any\n");
        let mut args = Vec::new();
        for line in body.lines() {
            let words: Vec<_> = line
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .collect();
            // The restricted form admits a literal module import on its own
            // line. Deliberately reject indirect loading and environment APIs.
            if let Some(word) = words.iter().find(|w| {
                matches!(
                    **w,
                    "game"
                        | "workspace"
                        | "script"
                        | "getfenv"
                        | "setfenv"
                        | "loadstring"
                        | "_G"
                        | "shared"
                        | "debug"
                        | "plugin"
                        | "Game"
                        | "Workspace"
                        | "Instance"
                        | "FireServer"
                        | "FireClient"
                        | "FireAllClients"
                        | "InvokeServer"
                        | "InvokeClient"
                )
            }) {
                return Err(format!("unsupported native global {word}"));
            }
            if words.contains(&"require") {
                let (name, literal) = line
                    .trim()
                    .strip_prefix("local ")
                    .and_then(|s| s.split_once(" = require("))
                    .ok_or("dynamic native load")?;
                let literal = literal.strip_suffix(')').ok_or("dynamic native load")?;
                if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    || literal.len() < 2
                    || !matches!(literal.as_bytes()[0], b'\'' | b'"')
                    || literal.as_bytes().first() != literal.as_bytes().last()
                {
                    return Err("dynamic native load".into());
                }
                let dep = imports
                    .remove(&literal[1..literal.len() - 1])
                    .ok_or("undeclared native dependency")?;
                let id = ids.get(&dep).ok_or("native dependency missing or cyclic")?;
                args.push(format!("reviewed[{}]", id + 1));
                code.push_str(&format!("local {name} = imports[{}]\n", args.len()));
            } else {
                code.push_str(line);
                code.push('\n');
            }
        }
        if !imports.is_empty() || ids.insert(m.path.clone(), i).is_some() {
            return Err("unused import or duplicate native module".into());
        }
        code.push_str("end,\n");
        initialize.push_str(&format!(
            "reviewed[{}] = assert(setfenv(native_factories[{}], native_env))({{{}}})\n",
            i + 1,
            i + 1,
            args.join(", ")
        ));
    }
    let index = review
        .modules
        .len()
        .checked_sub(1)
        .ok_or("empty native review")?;
    code.push_str("}\n");
    code.push_str(&initialize);
    code.push_str(&format!(
        "local native_api: any = reviewed[{}]\n",
        index + 1
    ));
    code.push_str("local native_values: {[any]: any} = setmetatable({}, {__mode='k'}) :: any\n");
    Ok(Reviewed { client_catalog: false, code, modules: review.modules.iter().map(|m|(m.path.clone(),m.sha256.clone())).collect() })
}

pub(super) fn body(f: &Function, types: &[Applied], guard: String) -> String {
    if f.native_client { return client::body(f,types); }
    let mut args = f
        .params
        .iter()
        .map(|(n, t)| {
            if *t == Type::Realm(RealmType::Panic) {format!("state.formatPanic(v_{})",n.text)} else if matches!(t, Type::Nominal(_)) {
                format!("assert(native_values[v_{}])", n.text)
            } else {
                format!("v_{}", n.text)
            }
        })
        .collect::<Vec<_>>();
    let acquire = f
        .params
        .last()
        .is_some_and(|(_, t)| sink(*t, types).is_some());
    let out = if acquire { args.pop() } else { None };
    let name = f
        .name
        .text
        .split_once('_')
        .filter(|(index, _)| !index.is_empty() && index.bytes().all(|c| c.is_ascii_digit()))
        .map_or(f.name.text.as_str(), |(_, name)| name);
    if let Some((endpoint, _)) = &f.native_net {
        // A retained callback can only set this invocation's local flag. It never
        // carries a sender or an engine handle into another native invocation.
        args.push("function() requested = true end".into());
        let fields = f.params.iter().map(|(n,_)| format!("f_{0}=v_{0}", n.text)).collect::<Vec<_>>().join(", ");
        return format!("    local requested = false\n    native_api.{name}({})\n    if requested then wire_senders[{:?}]({{{fields}}}) end\n    return true\n", args.join(", "), endpoint.text);
    }
    if f.native_wait {
        args.push("task_state.wait".into());
    }
    let consume = f.params.first().and_then(|(n, t)| {
        if let Type::Owner(k) = t {
            Some((format!("v_{}", n.text), k.abi_tag()))
        } else {
            None
        }
    });
    if consume.is_some() {
        args[0] = "resource".into();
    }
    let call = format!("native_api.{name}({})", args.join(", "));
    if let Some(tx) = out {
        let kind = sink(f.params.last().unwrap().1, types).unwrap().abi_tag();
        let marshal = if let Some(Applied::Option(Type::Nominal(id))) = Applied::of(f.result, types)
        {
            format!("local value = seal({id}, {{identity=newproxy(false)}})\n    native_values[value] = entry.value")
        } else {
            "local value = entry.value".into()
        };
        return format!("    local entry = task_state.engine(function() return {call} end, function(v: any) if v then v.close() end end)\n    if entry == nil then {tx}.dispose(); return nil end\n    if entry.value == nil or entry.resource == nil then entry.close(); error('invalid native acquisition') end\n    {marshal}\n    if not ({guard}) then entry.close(); error('invalid native acquisition value') end\n    local item = {tx}.transfer({{take = function() return entry.close end}})\n    task_state.brandNative(item, {kind}, entry.resource)\n    local accepted = {tx}.send(item)\n    if not accepted then item.close(); return nil end\n    return value\n");
    }
    let call = if !f.native_wait && f.effects.invocation.contains(&Effect::Yields) {
        format!("task_state.engine(function() return {call} end, function() end)")
    } else {
        call
    };
    let call = if let Some((token, kind)) = consume {
        format!(
            "task_state.consumeNative({token}, {kind}, function(resource: any) return {call} end)"
        )
    } else {
        call
    };
    if f.result == Type::Unit {
        format!("    {call}\n    return true\n")
    } else {
        format!("    local value = {call}\n    assert({guard}, 'invalid native result')\n    return value\n")
    }
}
