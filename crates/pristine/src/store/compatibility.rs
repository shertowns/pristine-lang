//! Release compatibility uses a graph of disk types. Node numbers and source
//! declaration order are local to each graph and carry no persistence meaning.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    id: u32,
    node: usize,
}

type Fields = BTreeMap<String, Member>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    id: u32,
    fields: Fields,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Layout {
    Bool,
    String,
    Int,
    I32,
    U32,
    Number,
    Refined { lo: f64, hi: f64 },
    Map { item: usize },
    Record { fields: Fields },
    Enum { variants: BTreeMap<String, Variant> },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    format: u32,
    schema: String,
    version: u32,
    layouts: BTreeMap<u32, Snapshot>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    root: usize,
    nodes: Vec<Layout>,
}

struct Graph<'a> {
    m: &'a Module,
    schema: &'a Schema,
    types: Vec<Type>,
    nodes: Vec<Layout>,
}

impl Graph<'_> {
    fn fields(&mut self, path: &str, fields: &nominal::Fields) -> Fields {
        let mut ordered: Vec<_> = fields.iter().collect();
        ordered.sort_by_key(|(name, _)| self.schema.ids[&format!("{path}.{}", name.text)]);
        ordered
            .into_iter()
            .map(|(n, t)| {
                (
                    n.text.clone(),
                    Member {
                        id: self.schema.ids[&format!("{path}.{}", n.text)],
                        node: self.node(*t),
                    },
                )
            })
            .collect()
    }

    // bind_store has already checked the supported types, all IDs and acyclicity.
    fn node(&mut self, ty: Type) -> usize {
        if let Some(index) = self.types.iter().position(|t| *t == ty) {
            return index;
        }
        let layout = match ty {
            Type::Nominal(id) => {
                let d = &self.m.declarations[id];
                match &d.shape {
                    Shape::Record(fields) => Layout::Record {
                        fields: self.fields(&d.name.text, fields),
                    },
                    Shape::Enum(variants) => {
                        let mut ordered: Vec<_> = variants.iter().collect();
                        ordered.sort_by_key(|(name, _)| {
                            self.schema.ids[&format!("{}.{}", d.name.text, name.text)]
                        });
                        let variants = ordered
                            .into_iter()
                            .map(|(n, fields)| {
                                let path = format!("{}.{}", d.name.text, n.text);
                                (
                                    n.text.clone(),
                                    Variant {
                                        id: self.schema.ids[&path],
                                        fields: self.fields(&path, fields),
                                    },
                                )
                            })
                            .collect();
                        Layout::Enum { variants }
                    }
                }
            }
            Type::String => Layout::String,
            Type::Bool => Layout::Bool,
            Type::Int => Layout::Int,
            Type::I32 => Layout::I32,
            Type::U32 => Layout::U32,
            Type::Number => Layout::Number,
            Type::Refined(bounds) => Layout::Refined {
                lo: bounds.lower(),
                hi: bounds.upper(),
            },
            Type::Applied(id) => {
                let Applied::Map(_, value) = self.m.applied[id] else {
                    unreachable!()
                };
                Layout::Map {
                    item: self.node(value),
                }
            }
            _ => unreachable!(),
        };
        let index = self.nodes.len();
        self.types.push(ty);
        self.nodes.push(layout);
        index
    }

    fn snapshot(m: &Module, schema: &Schema, ty: Type) -> Snapshot {
        let mut g = Graph {
            m,
            schema,
            types: vec![],
            nodes: vec![],
        };
        let root = g.node(ty);
        Snapshot {
            root,
            nodes: g.nodes,
        }
    }
}

impl Lock {
    fn read(raw: &str) -> Build<Self> {
        #[derive(Deserialize)]
        struct Header {
            format: u32,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Legacy {
            format: u32,
            schema: String,
            version: u32,
            root: usize,
            nodes: Vec<Layout>,
        }
        let invalid = |e| format!("invalid schema lock: {e}");
        let header: Header = serde_json::from_str(raw).map_err(invalid)?;
        let lock: Self = match header.format {
            1 => {
                let old: Legacy = serde_json::from_str(raw).map_err(invalid)?;
                if old.version != 1 {
                    return Err(format!(
                        "format {} lock for version {} lacks historical layout evidence; reconstruct the baseline from reviewed released sources",
                        old.format, old.version
                    ));
                }
                Self {
                    format: 2,
                    schema: old.schema,
                    version: 1,
                    layouts: BTreeMap::from([(
                        1,
                        Snapshot {
                            root: old.root,
                            nodes: old.nodes,
                        },
                    )]),
                }
            }
            2 => serde_json::from_str(raw).map_err(invalid)?,
            n => return Err(format!("unsupported schema lock format {n}")),
        };
        if lock.version == 0 || !lock.layouts.keys().copied().eq(1..=lock.version) {
            return Err("schema lock requires a layout for every released version".into());
        }
        for snapshot in lock.layouts.values() {
            snapshot.validate()?;
        }
        Ok(lock)
    }
}

impl Snapshot {
    fn validate(&self) -> Build<()> {
        if self.root >= self.nodes.len() {
            return Err("invalid persisted schema lock root".into());
        }
        // The serialized graph is bottom-up. This also rejects recursion.
        for (index, node) in self.nodes.iter().enumerate() {
            let valid_fields = |fields: &Fields| {
                let mut ids = HashSet::new();
                fields
                    .values()
                    .all(|f| f.id > 0 && ids.insert(f.id) && f.node < index)
            };
            let valid = match node {
                Layout::Record { fields } => valid_fields(fields),
                Layout::Enum { variants } => {
                    let mut ids = HashSet::new();
                    variants
                        .values()
                        .all(|v| v.id > 0 && ids.insert(v.id) && valid_fields(&v.fields))
                }
                Layout::Refined { lo, hi } => lo.is_finite() && hi.is_finite() && lo <= hi,
                Layout::Map { item } => *item < index,
                _ => true,
            };
            if !valid {
                return Err(format!("invalid persisted schema lock node {index}"));
            }
        }
        Ok(())
    }

    fn compatible_with(&self, next: &Self) -> bool {
        let mut memo = BTreeMap::new();
        compatible(&self.nodes, self.root, &next.nodes, next.root, &mut memo)
    }
}

fn compatible(
    old: &[Layout],
    a: usize,
    new: &[Layout],
    b: usize,
    memo: &mut BTreeMap<(usize, usize), bool>,
) -> bool {
    if let Some(result) = memo.get(&(a, b)) {
        return *result;
    }
    let mut fields_match = |before: &Fields, after: &Fields| {
        // Every stored field must survive, and the decoder requires every declared field.
        before.len() == after.len()
            && before.iter().all(|(name, f)| {
                after.get(name).is_none_or(|same| same.id == f.id)
                    && after
                        .values()
                        .find(|next| next.id == f.id)
                        .is_some_and(|next| compatible(old, f.node, new, next.node, memo))
            })
    };
    let result = match (&old[a], &new[b]) {
        (Layout::Refined { lo: a, hi: b }, Layout::Refined { lo: c, hi: d }) => c <= a && b <= d,
        (Layout::Refined { .. }, Layout::Number) => true,
        (Layout::Map { item: i }, Layout::Map { item: j }) => compatible(old, *i, new, *j, memo),
        (Layout::Record { fields: a }, Layout::Record { fields: b }) => fields_match(a, b),
        (Layout::Enum { variants: a }, Layout::Enum { variants: b }) => {
            a.iter().all(|(name, v)| {
                b.get(name).is_none_or(|same| same.id == v.id)
                    && b.values()
                        .find(|n| n.id == v.id)
                        .is_some_and(|n| fields_match(&v.fields, &n.fields))
            })
        }
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
    };
    memo.insert((a, b), result);
    result
}

#[derive(Deserialize)]
struct Envelope {
    schema: String,
    version: u32,
    fields: Json,
    #[serde(flatten)]
    extra: BTreeMap<String, Json>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    input: Envelope,
    expected: Envelope,
}

fn contents(base: &Path, file: &Path) -> Build<String> {
    let path = base.join(file);
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

// Typed migration results account for all known fields. Compare the remaining
// disk fields to the input at the same record or surviving map key.
fn preserves_unknowns(nodes: &[Layout], index: usize, old: &Json, expected: &Json) -> bool {
    let (fields, old, tagged) = match &nodes[index] {
        Layout::Map { item } => {
            return expected.as_object().is_some_and(|map| {
                map.iter()
                    .all(|(key, value)| preserves_unknowns(nodes, *item, &old[key], value))
            });
        }
        Layout::Record { fields } => (fields, old, false),
        Layout::Enum { variants } => {
            let tag = &expected["variant"];
            let Some(v) = variants
                .values()
                .find(|v| tag.as_str() == Some(&v.id.to_string()))
            else {
                return false;
            };
            (
                &v.fields,
                if &old["variant"] == tag {
                    old
                } else {
                    &Json::Null
                },
                true,
            )
        }
        _ => return true,
    };
    let keys: HashSet<_> = fields.values().map(|f| f.id.to_string()).collect();
    let unknown = |k: &String| !keys.contains(k) && !(tagged && k == "variant");
    let Some(want) = expected.as_object() else {
        return false;
    };
    let old = old.as_object();
    want.iter()
        .filter(|(k, _)| unknown(k))
        .all(|(k, v)| old.and_then(|m| m.get(k)) == Some(v))
        && old
            .into_iter()
            .flatten()
            .filter(|(k, _)| unknown(k))
            .all(|(k, v)| want.get(k) == Some(v))
        && fields.values().all(|f| {
            let k = f.id.to_string();
            preserves_unknowns(
                nodes,
                f.node,
                old.and_then(|m| m.get(&k)).unwrap_or(&Json::Null),
                &expected[k],
            )
        })
}

impl Module {
    fn store_function(&self, name: &str) -> &Function {
        self.functions
            .iter()
            .find(|f| f.public && f.name.text == name)
            .expect("checked store function")
    }
    /// Print a candidate baseline. Building a project never writes its schema lock.
    pub fn store_lock(&self) -> Build<String> {
        let schema: Schema =
            serde_json::from_str(self.store_schema.as_deref().ok_or("no configured store")?)
                .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&self.store_layouts(&schema)).map_err(|e| e.to_string())
    }

    fn store_layouts(&self, schema: &Schema) -> Lock {
        let mut layouts: BTreeMap<_, _> = schema
            .migrations
            .iter()
            .map(|(&version, name)| {
                (
                    version,
                    Graph::snapshot(self, schema, self.store_function(name).params[0].1),
                )
            })
            .collect();
        layouts.insert(
            schema.version,
            Graph::snapshot(self, schema, self.store_function(&schema.initial).result),
        );
        Lock {
            format: 2,
            schema: schema.schema.clone(),
            version: schema.version,
            layouts,
        }
    }

    pub(crate) fn configure_store(
        &mut self,
        base: &Path,
        config: &packages::StoreConfig,
        release: bool,
    ) -> Build<()> {
        let descriptor = contents(base, &config.schema)?;
        self.bind_store(&descriptor)?;
        if !release {
            return Ok(());
        }
        let schema: Schema = serde_json::from_str(&descriptor).map_err(|e| e.to_string())?;
        let baseline = config
            .lock
            .as_ref()
            .ok_or("release store requires a schema lock")?;
        let old = Lock::read(&contents(base, baseline)?)?;
        if old.schema != schema.schema || old.version > schema.version {
            return Err("store schema identity changed or version regressed".into());
        }
        let state = self.store_function(&schema.initial).result;
        let next = self.store_layouts(&schema);
        for (version, released) in &old.layouts {
            let candidate = &next.layouts[version];
            if *version == schema.version {
                if !released.compatible_with(candidate) {
                    return Err("incompatible persisted schema requires a version bump and tested migration".into());
                }
            } else if !released.compatible_with(candidate) || !candidate.compatible_with(released) {
                return Err(format!(
                    "historical migration input for version {version} differs from locked schema"
                ));
            }
        }
        let current = &next.layouts[&schema.version];
        let mut tested = HashSet::new();
        for path in &config.fixtures {
            let fixture: Fixture = serde_json::from_str(&contents(base, path)?)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            self.check_store_fixture(&schema, current, state, &fixture)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            tested.insert(fixture.input.version);
        }
        for version in schema.migrations.keys() {
            if !tested.contains(version) {
                return Err(format!(
                    "missing passing historical payload fixture for version {version}"
                ));
            }
        }
        Ok(())
    }

    fn check_store_fixture(
        &self,
        schema: &Schema,
        current: &Snapshot,
        state: Type,
        fixture: &Fixture,
    ) -> Build<()> {
        let input = &fixture.input;
        if input.schema != schema.schema
            || fixture.expected.schema != schema.schema
            || fixture.expected.version != schema.version
        {
            return Err("fixture envelope does not match the store schema".into());
        }
        let migration = schema
            .migrations
            .get(&input.version)
            .ok_or("fixture requires a historical input version")?;
        let f = self.store_function(migration);
        let before = self.disk_value(schema, f.params[0].1, &input.fields)?;
        let expected = self.disk_value(schema, state, &fixture.expected.fields)?;
        let actual = self
            .run(migration, &[before])
            .map_err(|e| format!("migration failed: {}", e.message))?;
        let unknowns_match = input.extra == fixture.expected.extra
            && preserves_unknowns(
                &current.nodes,
                current.root,
                &input.fields,
                &fixture.expected.fields,
            );
        if actual != expected || !unknowns_match {
            return Err("migration produced a different value from fixture expectation".into());
        }
        Ok(())
    }

    fn disk_value(&self, schema: &Schema, ty: Type, raw: &Json) -> Build<Value> {
        let invalid = || format!("invalid fixture value for {ty:?}");
        Ok(match ty {
            Type::Int | Type::I32 | Type::U32 => {
                let n = raw
                    .as_f64()
                    .filter(|n| n.fract() == 0.0 && n.abs() <= MAX_INT as f64)
                    .ok_or_else(invalid)? as i64;
                match ty {
                    Type::Int => Value::Int(n),
                    Type::I32 => Value::I32(n.try_into().map_err(|_| invalid())?),
                    _ => Value::U32(n.try_into().map_err(|_| invalid())?),
                }
            }
            Type::Number | Type::Refined(_) => {
                let n = raw.as_f64().filter(|n| n.is_finite()).ok_or_else(invalid)?;
                if matches!(ty,Type::Refined(b) if !b.contains(n)) {
                    return Err(invalid());
                }
                Value::Number(n)
            }
            Type::String => Value::String(raw.as_str().ok_or_else(invalid)?.into()),
            Type::Bool => Value::Bool(raw.as_bool().ok_or_else(invalid)?),
            Type::Applied(id) => {
                let Applied::Map(Type::String, t) = self.applied[id] else {
                    unreachable!()
                };
                #[allow(clippy::mutable_key_type)] // PlayerKey orders by immutable Arc pointer identity.
                let mut entries = BTreeMap::new();
                for (key, value) in raw.as_object().ok_or_else(invalid)? {
                    entries.insert(
                        vec![maps::Component::Text(key.clone())],
                        self.disk_value(schema, t, value)?,
                    );
                }
                Value::Map(std::rc::Rc::new(maps::MapValue {
                    ty,
                    module: self.identity.clone(),
                    entries,
                }))
            }
            Type::Nominal(id) => {
                let d = &self.declarations[id];
                let data = raw.as_object().ok_or_else(invalid)?;
                let (path, tag, fields) = match &d.shape {
                    Shape::Record(fields) => (d.name.text.clone(), None, fields),
                    Shape::Enum(variants) => {
                        let variant = data
                            .get("variant")
                            .and_then(Json::as_str)
                            .ok_or_else(invalid)?;
                        let (n, fields) = variants
                            .iter()
                            .find(|(n, _)| {
                                schema.ids[&format!("{}.{}", d.name.text, n.text)].to_string()
                                    == variant
                            })
                            .ok_or_else(invalid)?;
                        (
                            format!("{}.{}", d.name.text, n.text),
                            Some(n.text.clone()),
                            fields,
                        )
                    }
                };
                let mut decoded = Vec::new();
                for (i, (name, t)) in fields.iter().enumerate() {
                    let key = schema.ids[&format!("{path}.{}", name.text)].to_string();
                    let value = self.disk_value(schema, *t, data.get(&key).ok_or_else(invalid)?)?;
                    decoded.push((
                        if tag.is_some() {
                            i.to_string()
                        } else {
                            name.text.clone()
                        },
                        value,
                    ));
                }
                self.model_nominal(d, tag, decoded)
            }
            _ => unreachable!(),
        })
    }
}
