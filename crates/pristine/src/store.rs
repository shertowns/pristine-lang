//! Generate the codec and typed callback wiring from a checked module and explicit disk IDs.
use super::*;
mod compatibility;
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Schema {
    schema: String,
    version: u32,
    initial: String,
    transition: String,
    /// Version N has its own decoder and a direct migration to the current state.
    migrations: BTreeMap<u32, String>,
    marketplace_receipts: Option<MarketplaceReceipts>,
    ids: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MarketplaceReceipts {
    datastore: String,
    request: String,
}

type Build<T> = std::result::Result<T, String>;

struct Generator<'a> {
    module: &'a Module,
    schema: &'a Schema,
    nodes: Vec<Type>,
    active: Vec<Type>,
    source: String,
}

impl Generator<'_> {
    fn id(&self, path: &str, used: &mut HashSet<u32>) -> Build<u32> {
        let id = *self
            .schema
            .ids
            .get(path)
            .ok_or_else(|| format!("missing store ID for {path}"))?;
        if id == 0 || !used.insert(id) {
            return Err(format!("invalid or duplicate store ID {id} at {path}"));
        }
        Ok(id)
    }

    fn fields(&mut self, path: &str, fields: &nominal::Fields, positional: bool) -> Build<String> {
        let mut used = HashSet::new();
        let mut rows = Vec::new();
        for (i, (name, ty)) in fields.iter().enumerate() {
            let id = self.id(&format!("{path}.{}", name.text), &mut used)?;
            let child = self.node(*ty)?;
            let key = if positional {
                format!("p_{i}")
            } else {
                format!("f_{}", name.text)
            };
            rows.push(format!("{{id='{id}',key='{key}',node=nodes[{child}]}}"));
        }
        Ok(format!("{{{}}}", rows.join(",")))
    }

    fn node(&mut self, ty: Type) -> Build<usize> {
        if let Some(i) = self.nodes.iter().position(|t| *t == ty) {
            return Ok(i + 1);
        }
        if self.active.contains(&ty) {
            return Err("recursive store schema".into());
        }
        self.active.push(ty);
        let mut variants = Vec::new();
        let shape = match ty {
            Type::Nominal(id) => {
                let d = &self.module.declarations[id];
                if d.opaque || d.resource {
                    return Err("store requires transparent value data".into());
                }
                match &d.shape {
                    Shape::Record(fields) => format!(
                        "kind='record',id={id},fields={}",
                        self.fields(&d.name.text, fields, false)?
                    ),
                    Shape::Enum(cases) => {
                        let mut used = HashSet::new();
                        for (name, fields) in cases {
                            let path = format!("{}.{}", d.name.text, name.text);
                            variants.push((
                                self.id(&path, &mut used)?,
                                &name.text,
                                self.fields(&path, fields, true)?,
                            ));
                        }
                        format!("kind='enum',id={id},names={{}},variants={{}}")
                    }
                }
            }
            Type::Applied(id)
                if matches!(self.module.applied[id], Applied::Map(Type::String, _)) =>
            {
                let Applied::Map(_, value) = self.module.applied[id] else {
                    unreachable!()
                };
                let child = self.node(value)?;
                format!("kind='map',item=nodes[{child}],finish=function(v:any,n:number):any map_sizes[v]=n; return seal(-{},v) end", id + 1)
            }
            Type::String => "kind='string'".into(),
            Type::Bool => "kind='bool'".into(),
            Type::Int | Type::U32 | Type::I32 | Type::Number | Type::Refined(_) => {
                let (lo, hi, integer) = match ty {
                    Type::Int => (-(MAX_INT as f64), MAX_INT as f64, true),
                    Type::I32 => (i32::MIN as f64, i32::MAX as f64, true),
                    Type::U32 => (0., u32::MAX as f64, true),
                    Type::Refined(b) => (b.lower(), b.upper(), false),
                    _ => (-f64::MAX, f64::MAX, false),
                };
                format!("kind='number',lo={lo:e},hi={hi:e},integer={integer}")
            }
            _ => return Err(format!("unsupported persisted type {ty:?}")),
        };
        self.active.pop();
        self.nodes.push(ty);
        let i = self.nodes.len();
        writeln!(self.source, "nodes[{i}]={{{shape}}}").unwrap();
        for (id, name, fields) in variants {
            writeln!(self.source, "nodes[{i}].names['{name}']={{id='{id}',name='{name}',fields={fields}}}\nnodes[{i}].variants['{id}']=nodes[{i}].names['{name}']").unwrap();
        }
        Ok(i)
    }
}

impl Module {
    /// Select pure source functions and generate a one-key store factory in the emitted module.
    pub fn bind_store(&mut self, json: &str) -> Build<()> {
        if self.store_schema.as_deref() == Some(json) {
            return Ok(());
        }
        if self.release || self.store_schema.is_some() {
            return Err("select the store schema in the project manifest".into());
        }
        if self.project && !self.store_authorized {
            return Err(
                "store binding requires a server project with datastore and yields capabilities"
                    .into(),
            );
        }
        let schema: Schema = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if schema.schema.is_empty()
            || !schema
                .schema
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("invalid persisted schema identifier".into());
        }
        if schema.version == 0 || !schema.migrations.keys().copied().eq(1..schema.version) {
            return Err("provide a migration for each historical store version".into());
        }
        let callback = |name: &str| {
            let f = self
                .functions
                .iter()
                .find(|f| f.name.text == name && f.public)
                .ok_or_else(|| format!("missing public store callback {name}"))?;
            if !f.effects.invocation.is_empty()
                || !f.effects.authority.is_empty()
                || f.generic
                || f.native
                || f.inout.contains(&true)
            {
                return Err(format!(
                    "store callback {name} must be a pure concrete function with value parameters"
                ));
            }
            Ok(f)
        };
        let initial = callback(&schema.initial)?;
        if !initial.params.is_empty() {
            return Err("store initializer takes no arguments".into());
        }
        let state = initial.result;
        let change = callback(&schema.transition)?;
        for binding in &self.serves {
            if let serve::Backend::Store { transition, .. } = &binding.backend {
                if schema.transition != transition.text
                    || change.params.get(1).map(|p| p.1) != Some(binding.request)
                {
                    return Err(
                        "served store transition must match schema and remote request type".into(),
                    );
                }
            }
        }
        let Some(Applied::Tuple(items)) = Applied::of(change.result, &self.applied) else {
            return Err("store transition returns (Option<State>, Outcome)".into());
        };
        if change.params.len() != 2
            || change.params[0].1 != state
            || items.len() != 2
            || Applied::of(items[0], &self.applied) != Some(Applied::Option(state))
        {
            return Err(
                "store transition requires (State, Request) -> (Option<State>, Outcome)".into(),
            );
        }
        let marketplace_binding = if let Some(receipts) = &schema.marketplace_receipts {
            let member = bindings::lookup("MarketplaceService", "ProcessReceipt", "install")?;
            if !self.project
                || !self.marketplace_authorized
                || member.adapter.as_deref() != Some("marketplace")
            {
                return Err("ProcessReceipt requires a server project with marketplace, datastore and yields capabilities".into());
            }
            if receipts.datastore.is_empty()
                || receipts.datastore.len() > 50
                || !receipts
                    .datastore
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err("invalid marketplace datastore name".into());
            }
            let request = callback(&receipts.request)?;
            if !request
                .params
                .iter()
                .map(|p| p.1)
                .eq([Type::String, Type::Int])
                || request.result != change.params[1].1
                || items[1] != Type::Bool
            {
                return Err("ProcessReceipt requires a pure (purchase_id: string, product_id: int) -> Request constructor and bool grant outcome".into());
            }
            Some(format!(
                "{}\ninstall_receipts('{}', functions.f_{})\n",
                include_str!("marketplace_receipts.luau"),
                receipts.datastore,
                request.name.text
            ))
        } else {
            None
        };
        let mut g = Generator {
            module: self,
            schema: &schema,
            nodes: vec![],
            active: vec![],
            source: "local nodes: {any} = {}\n".into(),
        };
        let current = g.node(state)?;
        let mut versions = vec![format!(
            "[{}]=function(raw:any):any return store_value(nodes[{current}],raw,nil,false) end",
            schema.version
        )];
        for (version, name) in &schema.migrations {
            let f = callback(name)?;
            if f.params.len() != 1 || f.result != state {
                return Err(format!(
                    "migration {name} requires (HistoricalState) -> State"
                ));
            }
            let old = g.node(f.params[0].1)?;
            versions.push(format!("[{version}]=function(raw:any):any return functions.f_{name}(store_value(nodes[{old}],raw,nil,false)) end"));
        }
        let state = state.luau();
        let request = change.params[1].1.luau();
        let outcome = items[1].luau();
        let binding = format!(
            r#"{adapter}
{codec}
{nodes}
local versions: {{[number]: (any) -> any}} = {{{versions}}}
local function store_factory(update: StoreUpdate, policy: StorePolicy<{outcome}>?): (string, {request}) -> StoreResult<{outcome}>
    local codec: StoreCodec<{state}> = {{
        schema = '{schema}', version = {version}, initial = functions.f_{initial},
        decode = function(v: number, raw: any): {state}
            return versions[v](raw)
        end,
        encode = function(value: {state}, old: any): any
            return store_value(nodes[{current}], value, old, true)
        end,
    }}
    return store_bind(update, codec, function(state: {state}, request: {request}): ({state}?, {outcome})
        local decision = functions.f_{transition}(state, request)
        return decision.f_0, decision.f_1
    end, policy)
end
local function bind_store(update: StoreUpdate): (string, {request}) -> StoreResult<{outcome}>
    return store_factory(update, nil)
end
local function bind_roblox_store(dataStore: any): (string, {request}) -> StoreResult<{outcome}>
    return bind_store(function(key, transform)
        return dataStore:UpdateAsync(key, transform)
    end)
end
"#,
            adapter = include_str!("store_v1.luau"),
            codec = include_str!("store_codec.luau"),
            nodes = g.source,
            versions = versions.join(","),
            schema = schema.schema,
            version = schema.version,
            initial = schema.initial,
            transition = schema.transition,
        );
        self.marketplace_binding = marketplace_binding;
        self.store_binding = Some(binding);
        self.store_schema = Some(json.to_owned());
        Ok(())
    }
}
