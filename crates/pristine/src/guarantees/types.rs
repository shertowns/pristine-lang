//! Resolve aliases and nominal fields without serializing interning IDs or byte offsets.
use super::*;
use serde_json::{json, Value};

pub(super) struct TypeSources {
    pub packages: Vec<(String, Option<Arc<SourceFile>>)>,
    pub nominal_files: BTreeMap<usize, String>,
}

impl TypeSources {
    pub fn signature(&self, module: &Module, f: &Function) -> Value {
        let mut definitions = BTreeMap::new();
        let mut render = |ty| self.render(module, ty, &mut definitions);
        let params = f.params.iter().map(|(_, t)| render(*t)).collect::<Vec<_>>();
        let result = render(f.result);
        let bound = f.bound.map(render);
        let mut signature = json!({"parameters":params,"result":result,"bound":bound,"definitions":definitions});
        if f.generic {
            signature["type_parameter_requires_dense_element"] = json!(f.dense);
        }
        signature
    }

    fn render(&self, m: &Module, ty: Type, defs: &mut BTreeMap<String, Value>) -> Value {
        match ty {
            Type::Nominal(id) => {
                let d = &m.declarations[id];
                let key = format!("{}::{}", self.nominal_files[&id], d.name.text);
                if !defs.contains_key(&key) {
                    defs.insert(key.clone(), Value::Null);
                    let mut fields = |fs: &nominal::Fields| {
                        fs.iter()
                            .map(|(n, t)| json!([n.text, self.render(m, *t, defs)]))
                            .collect::<Vec<_>>()
                    };
                    let shape = match &d.shape {
                        Shape::Record(fs) => json!({"record":fields(fs)}),
                        Shape::Enum(variants) => {
                            json!({"enum":variants.iter().map(|(n,fs)|json!([n.text,fields(fs)])).collect::<Vec<_>>()})
                        }
                    };
                    defs.insert(
                        key.clone(),
                        json!({"shape":shape,"resource":d.resource,"opaque":d.opaque}),
                    );
                }
                json!(key)
            }
            Type::Applied(id) => {
                let mut render = |ty| self.render(m, ty, defs);
                match &m.applied[id] {
                    Applied::Callable(c) => {
                        json!({"callable":c.params.iter().map(|t|render(*t)).collect::<Vec<_>>(),
                        "result":render(c.result),"invocation":c.effects.invocation.iter().map(ToString::to_string).collect::<Vec<_>>(),
                        "authority":c.effects.authority.iter().map(ToString::to_string).collect::<Vec<_>>(),"context":c.effects.context.name(),
                        "method":c.slot.as_ref().map(|(_,method)|method)})
                    }
                    Applied::Endpoint(kind, t, one) => {
                        json!([format!("{kind:?}"), render(*t), one])
                    }
                    Applied::Completion(t) => json!(["Completion", render(*t)]),
                    Applied::Admission(t) => json!(["Admission", render(*t)]),
                    Applied::Outcome(t) => json!(["Outcome", render(*t)]),
                    Applied::Deque(t) => json!(["Deque", render(*t)]),
                    Applied::Atom(t) => json!(["Atom", render(*t)]),
                    Applied::Set(t) => json!(["Set", render(*t)]),
                    Applied::Array(t) => json!(["Array", render(*t)]),
                    Applied::Option(t) => json!(["Option", render(*t)]),
                    Applied::Map(k, v) => json!(["Map", render(*k), render(*v)]),
                    Applied::Result(t, e) => json!(["Result", render(*t), render(*e)]),
                    Applied::Tuple(ts) => {
                        json!({"tuple":ts.iter().map(|t|render(*t)).collect::<Vec<_>>()})
                    }
                }
            }
            Type::Owner(OwnerKind::Token {
                module,
                declaration,
                asynchronous,
                effects,
                context,
            }) => {
                let (file, src) = &self.packages[module];
                let text =
                    &src.as_ref().expect("resource declaration has source").text[declaration..];
                let name = text
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap();
                json!({"resource":format!("{file}::{name}"),"asynchronous":asynchronous,"cleanup":effects,"context":context.name()})
            }
            Type::Refined(bounds) => json!({"number_interval":[bounds.lower(),bounds.upper()]}),
            Type::Measured(dim) => json!({"unit_exponents":dim}),
            _ => json!(format!("{ty:?}")),
        }
    }
}
