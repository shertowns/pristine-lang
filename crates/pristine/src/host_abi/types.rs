//! Luau values at each public boundary. The checker restricts factory,
//! decoder and constant schemas before their respective emitters run.
use crate::{Applied, Module, OwnerKind, RealmType, Shape, Type, MAX_INT};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum View {
    Input,
    Output,
    Factory,
    Config,
    Decoder,
    Decoded,
    Constant,
}

impl View {
    fn name(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Factory => "factory",
            Self::Config => "config",
            Self::Decoder => "decoder",
            Self::Decoded => "decoded",
            Self::Constant => "constant",
        }
    }

    fn ordinary(self) -> bool {
        matches!(self, Self::Input | Self::Output | Self::Decoded)
    }

    fn materialized(self) -> bool {
        matches!(self, Self::Factory | Self::Config)
    }
}

pub(super) struct Types<'a> {
    module: &'a Module,
    nominal_names: Vec<String>,
    source_files: Vec<PathBuf>,
    pub(super) definitions: BTreeMap<String, Value>,
}

impl<'a> Types<'a> {
    pub(super) fn new(
        module: &'a Module,
        nominal_names: Vec<String>,
        source_files: Vec<PathBuf>,
    ) -> Self {
        Self {
            module,
            nominal_names,
            source_files,
            definitions: BTreeMap::new(),
        }
    }

    pub(super) fn render(&mut self, ty: Type, view: View) -> Value {
        match ty {
            Type::Nominal(id) => self.nominal(id, view),
            Type::Applied(id) => self.applied(&self.module.applied[id], view),
            Type::Bool => primitive("bool", "boolean"),
            Type::Unit => {
                json!({"kind":"unit","representation":"boolean","scope":"public","value":true})
            }
            Type::String => {
                json!({"kind":"string","representation":"string","scope":"public","encoding":"utf-8"})
            }
            Type::Bytes => primitive("bytes", "string"),
            Type::Int => integer("int", -MAX_INT, MAX_INT),
            Type::I32 => integer("i32", i32::MIN.into(), i32::MAX.into()),
            Type::U32 => integer("u32", 0, u32::MAX.into()),
            Type::Number => {
                json!({"kind":"number","representation":"number","scope":"public","finite":true})
            }
            Type::Refined(bounds) => {
                json!({"kind":"refined","representation":"number","scope":"public",
                "minimum":bounds.lower(),"maximum":bounds.upper()})
            }
            Type::Measured(dimension) => {
                json!({"kind":"measured","representation":"number","scope":"public",
                "finite":true,"dimension":crate::quantity::UNITS.into_iter().zip(dimension).collect::<BTreeMap<_,_>>()})
            }
            Type::Asset(kind) => {
                json!({"kind":"asset","name":kind.name(),"representation":"string",
                "scope":"public","constraint":"allowlisted-asset-uri"})
            }
            Type::Spatial(kind) if view.materialized() => match kind.factory_type() {
                Some(name) => {
                    let host_type = if crate::spatial::Kind::enum_family(name).is_some() {
                        "EnumItem"
                    } else {
                        name
                    };
                    json!({"kind":"roblox-datatype","name":name,"representation":"native","scope":"public","typeof":host_type})
                }
                None => unsupported(kind.name()),
            },
            Type::Spatial(kind) => opaque(kind.name()),
            Type::Engine(class) => opaque(class.name()),
            Type::Ui(kind) => opaque(&format!("Ui{kind:?}")),
            Type::Realm(RealmType::AppScope) => opaque("AppScope"),
            Type::Realm(RealmType::Spawner(mask)) => {
                let mut handle = opaque("Spawner");
                handle["authority"] = json!(crate::Effect::ALL
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| mask & (1 << index) != 0)
                    .map(|(_, effect)| effect.to_string())
                    .collect::<Vec<_>>());
                handle
            }
            Type::Realm(kind @ (RealmType::Work | RealmType::Panic)) => {
                let name = if kind == RealmType::Work {
                    "Work"
                } else {
                    "Panic"
                };
                if view == View::Output {
                    json!({"kind":"opaque","name":name,"representation":"opaque","scope":"runtime"})
                } else {
                    unsupported(name)
                }
            }
            Type::Owner(kind) => self.owner(kind),
            Type::Param => {
                json!({"kind":"type-parameter","representation":"depends-on-instantiation"})
            }
        }
    }

    fn owner(&self, kind: OwnerKind) -> Value {
        let mut handle = opaque(match kind {
            OwnerKind::Scope => "Scope",
            OwnerKind::Connection => "Connection",
            OwnerKind::Task(_) => "TaskScope",
            OwnerKind::Token { .. } => "Token",
        });
        handle["cleanup"] = super::effects(&kind.contract());
        if let OwnerKind::Token {
            module,
            declaration,
            asynchronous,
            ..
        } = kind
        {
            let path = &self.source_files[module];
            let source = self
                .module
                .functions
                .iter()
                .filter_map(|f| f.source.as_ref())
                .find(|src| &src.path == path)
                .expect("resource destructor has source");
            let name = source.text[declaration..]
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap();
            let route = self
                .module
                .source_routes
                .get(path)
                .map(|name| name.as_str().into())
                .unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy());
            handle["resource"] = json!(format!("{route}::{name}"));
            handle["asynchronous"] = json!(asynchronous);
        }
        handle
    }

    fn nominal(&mut self, id: usize, view: View) -> Value {
        let name = &self.nominal_names[id];
        let key = format!("{name}@{}", view.name());
        let reference = json!({"ref":key});
        if self.definitions.contains_key(&key) {
            return reference;
        }
        // Reserve before following fields, including indirect recursion through containers.
        self.definitions.insert(key.clone(), Value::Null);
        let declaration = &self.module.declarations[id];
        let mut shape = if declaration.opaque
            || declaration.resource
            || self.module.is_owned_record(Type::Nominal(id))
        {
            opaque(name)
        } else {
            match &declaration.shape {
                Shape::Record(fields) => {
                    let mut fields: Vec<_> = fields.iter().collect();
                    fields.sort_by_key(|(name, _)| &name.text);
                    let fields = fields
                        .into_iter()
                        .map(|(name, ty)| self.record_field(&name.text, *ty, view))
                        .collect::<Vec<_>>();
                    let mut record = json!({"kind":"record","fields":fields});
                    table(&mut record, view, view.ordinary());
                    if view == View::Decoder {
                        record["extraFields"] = json!("ignored");
                    }
                    record
                }
                Shape::Enum(variants) if view.ordinary() => {
                    let mut variants: Vec<_> = variants.iter().collect();
                    variants.sort_by_key(|(name, _)| &name.text);
                    let variants = variants.into_iter().map(|(variant, fields)| {
                        let fields = fields.iter().enumerate().map(|(i, (name, ty))|
                            json!({"name":name.text,"key":format!("p_{i}"),"type":self.render(*ty,view)})
                        ).collect::<Vec<_>>();
                        json!({"tag":variant.text,"fields":fields})
                    }).collect::<Vec<_>>();
                    let mut enumeration = json!({"kind":"enum","tagKey":"tag","variants":variants});
                    table(&mut enumeration, view, true);
                    enumeration
                }
                Shape::Enum(_) => unsupported("enum"),
            }
        };
        shape["name"] = json!(self.nominal_names[id]);
        self.definitions.insert(key, shape);
        reference
    }

    fn record_field(&mut self, name: &str, ty: Type, view: View) -> Value {
        let key = if view.ordinary() {
            format!("f_{name}")
        } else {
            name.to_owned()
        };
        if view.materialized() {
            if let Some(Applied::Option(inner)) = Applied::of(ty, &self.module.applied) {
                return json!({"name":name, "key":key, "type":self.render(inner, view),
                    "optional":true, "absent":"omitted"});
            }
        }
        json!({"name":name, "key":key, "type":self.render(ty, view)})
    }

    fn applied(&mut self, shape: &Applied, view: View) -> Value {
        match shape {
            Applied::Array(item) => {
                let mut array = json!({"kind":"array","indexBase":1,"dense":true,"item":self.render(*item,view)});
                table(&mut array, view, false);
                // Emitted literals are tables, while snapshots and decoder copies are frozen.
                if view == View::Output {
                    array["mutability"] = json!("mutable-or-frozen");
                }
                array
            }
            Applied::Map(key, value) => {
                let mut map = json!({"kind":"map","key":self.render(*key,view),"value":self.render(*value,view)});
                if view == View::Decoded {
                    // Decoders only accept string-keyed maps of non-optional values.
                    table(&mut map, view, true);
                } else if view.ordinary() {
                    // Composite keys and present-but-nil values use private representations.
                    map["representation"] = json!("opaque");
                    map["scope"] = json!("module-instance");
                    map["brand"] = json!("module-instance");
                } else {
                    table(&mut map, view, false);
                    if view == View::Decoder {
                        map["maxEntries"] = json!(crate::DEFAULT_DECODER_MAP_ENTRIES);
                    }
                }
                map
            }
            Applied::Option(item) => {
                let boxed = shape.boxed(&self.module.applied);
                let value = if boxed {
                    let mut boxed = json!({"kind":"box","payloadKey":"p_0","type":self.render(*item,view),
                        "nilPayload":"omitted"});
                    table(&mut boxed, view, true);
                    boxed
                } else {
                    self.render(*item, view)
                };
                json!({"kind":"optional","none":"nil","boxed":boxed,"value":value})
            }
            Applied::Result(ok, err) => {
                let mut result = json!({"kind":"result","tagKey":"tag","payloadKey":"p_0",
                    "variants":[{"tag":"Ok","type":self.render(*ok,view)},{"tag":"Err","type":self.render(*err,view)}]});
                table(&mut result, view, true);
                result
            }
            Applied::Tuple(items) => {
                let fields = items
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| json!({"key":format!("f_{i}"),"type":self.render(*ty,view)}))
                    .collect::<Vec<_>>();
                let mut tuple = json!({"kind":"tuple","fields":fields});
                table(&mut tuple, view, true);
                tuple
            }
            Applied::Atom(item)
            | Applied::Deque(item)
            | Applied::Set(item)
            | Applied::Completion(item) => {
                let name = match shape {
                    Applied::Atom(_) => "Atom",
                    Applied::Deque(_) => "Deque",
                    Applied::Set(_) => "Set",
                    _ => "Completion",
                };
                let mut handle = opaque(name);
                handle["item"] = self.render(*item, view);
                if matches!(shape, Applied::Completion(Type::Unit)) {
                    handle["acceptsHostCompletion"] = json!(true);
                }
                handle
            }
            Applied::Endpoint(kind, item, one) => {
                let mut handle = opaque(&format!("{kind:?}"));
                handle["item"] = self.render(*item, view);
                handle["oneShot"] = json!(one);
                handle
            }
            Applied::Callable(callable) => {
                let mut handle = opaque("Callable");
                handle["parameters"] = callable
                    .params
                    .iter()
                    .map(|t| self.render(*t, View::Input))
                    .collect();
                handle["result"] = self.render(callable.result, View::Output);
                handle["effects"] = super::effects(&callable.effects);
                if let Some((_, name)) = &callable.slot {
                    handle["slot"] = json!(name);
                }
                handle
            }
            Applied::Admission(completion) => {
                let completion = self.render(*completion, View::Output);
                let mut admission = unsupported("Admission");
                if view == View::Output {
                    let work = self.render(Type::Realm(RealmType::Work), view);
                    admission = task_sum(
                        "admission",
                        json!([
                            {"tag":"Ok","fields":[{"key":"completion","type":completion}]},
                            {"tag":"Err","fields":[{"key":"work","type":work}]}
                        ]),
                    );
                } else {
                    admission["completion"] = completion;
                }
                admission
            }
            Applied::Outcome(item) => {
                let item = self.render(*item, View::Output);
                let mut outcome = unsupported("Outcome");
                if view == View::Output {
                    let panic = self.render(Type::Realm(RealmType::Panic), view);
                    outcome = task_sum(
                        "outcome",
                        json!([
                            {"tag":"Done","fields":[{"key":"value","type":item}]},
                            {"tag":"Cancelled","fields":[]},
                            {"tag":"Panicked","fields":[{"key":"panic","type":panic}]}
                        ]),
                    );
                } else {
                    outcome["item"] = item;
                }
                outcome
            }
        }
    }
}

fn table(shape: &mut Value, view: View, branded: bool) {
    shape["representation"] = json!("table");
    shape["brand"] = json!(if branded { "module-instance" } else { "none" });
    shape["scope"] = json!(if branded { "module-instance" } else { "public" });
    shape["mutability"] = json!(match view {
        View::Factory | View::Config => "writable",
        View::Decoder => "mutable-or-frozen",
        View::Input if !branded => "mutable-or-frozen",
        _ => "readonly",
    });
    if !branded {
        shape["metatable"] = json!("none");
    }
    if view == View::Factory {
        shape["fresh"] = json!(true);
    }
}

// Task admissions and outcomes come directly from the runtime, without seal().
fn task_sum(kind: &str, variants: Value) -> Value {
    json!({"kind":kind,"representation":"table","brand":"none","scope":"runtime",
        "tagKey":"tag","variants":variants})
}

fn primitive(kind: &str, representation: &str) -> Value {
    json!({"kind":kind,"representation":representation,"scope":"public"})
}

fn integer(kind: &str, minimum: i64, maximum: i64) -> Value {
    json!({"kind":kind,"representation":"number","scope":"public","integer":true,
        "minimum":minimum,"maximum":maximum})
}

fn opaque(name: &str) -> Value {
    json!({"kind":"opaque","name":name,"representation":"opaque","scope":"module-instance","brand":"module-instance"})
}

fn unsupported(name: &str) -> Value {
    json!({"kind":"unsupported","name":name})
}
