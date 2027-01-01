//! Nominal identities and checked call sites for the opt-in Roblox namespace.
//! Unlike EngineHandle, these objects cross the native Luau boundary directly.
use super::api::{embedded, Access, Api, Class, Member, TypeRef};
use std::collections::BTreeSet;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct NativeType(u32);

impl std::fmt::Debug for NativeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Roblox.{}", self.name())
    }
}

pub(crate) const PHYSICAL_FIELDS: [&str; 6] = [
    "Density",
    "Friction",
    "Elasticity",
    "FrictionWeight",
    "ElasticityWeight",
    "AcousticAbsorption",
];
pub(crate) const PHYSICAL_ARITIES: [usize; 3] = [3, 5, 6];

fn references(m: &Member) -> impl Iterator<Item = &TypeRef> {
    m.parameters
        .iter()
        .map(|p| &p.ty)
        .chain(&m.returns)
        .chain(&m.value_type)
}

pub(crate) fn has_physical_properties(api: &Api) -> bool {
    api.class("PhysicalProperties").is_none()
        && api
            .classes
            .iter()
            .flat_map(|c| &c.members)
            .flat_map(references)
            .any(|ty| {
                ty.category == "DataType" && ty.name.trim_end_matches('?') == "PhysicalProperties"
            })
}

fn names() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = BTreeSet::from(["Tuple", "Variant", "Dictionary", "Array", "Function"]);
        for c in &embedded().classes {
            names.insert(c.name.as_str());
            for m in &c.members {
                for ty in references(m) {
                    if let super::signature::Form::Native(name) = ty.form() {
                        names.insert(name);
                    }
                }
            }
        }
        names.into_iter().collect()
    })
}

impl NativeType {
    pub(crate) fn physical_properties() -> Option<Self> {
        static TY: OnceLock<Option<NativeType>> = OnceLock::new();
        *TY.get_or_init(|| {
            Self::named("PhysicalProperties").filter(|_| has_physical_properties(embedded()))
        })
    }

    pub fn named(name: &str) -> Option<Self> {
        names().binary_search(&name).ok().map(|i| Self(i as u32))
    }
    pub fn name(self) -> &'static str {
        names()[self.0 as usize]
    }
    pub fn class(self) -> Option<&'static Class> {
        embedded().class(self.name())
    }
    pub fn is_a(self, expected: Self) -> bool {
        self == expected
            || embedded()
                .ancestors(self.name())
                .any(|c| c.name == expected.name())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Slot {
    owner: NativeType,
    index: u32,
}

impl Slot {
    pub fn lookup(receiver: NativeType, member: &str) -> Option<Self> {
        embedded().ancestors(receiver.name()).find_map(|owner| {
            let index = owner
                .members
                .binary_search_by_key(&member, |m| m.name.as_str())
                .ok()?;
            Some(Self {
                owner: NativeType::named(&owner.name)?,
                index: index as u32,
            })
        })
    }

    pub fn member(self) -> &'static Member {
        &self.owner.class().unwrap().members[self.index as usize]
    }
    pub fn owner(self) -> &'static str {
        self.owner.name()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Op {
    Game,
    GetService(NativeType),
    New(NativeType),
    PhysicalProperties,
    PhysicalField(&'static str),
    NewIn(NativeType),
    CloneIn,
    Cast(NativeType),
    FromHandle,
    Access(Slot, Access),
    Function,
    TypedFunction,
    SignalConnect,
    SignalWait,
    Connected,
    Disconnect,
    Pack(NativeType),
    Unbox,
    Get,
    Len,
}
