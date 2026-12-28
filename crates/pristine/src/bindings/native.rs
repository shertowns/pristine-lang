//! Nominal identities and checked call sites for the opt-in Roblox namespace.
//! Unlike EngineHandle, these objects cross the native Luau boundary directly.
use super::api::{embedded, Access, Class, Member};
use std::collections::BTreeSet;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct NativeType(u32);

impl std::fmt::Debug for NativeType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Roblox.{}", self.name())
    }
}

fn names() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = BTreeSet::from(["Tuple", "Variant", "Dictionary", "Array", "Function"]);
        for c in &embedded().classes {
            names.insert(c.name.as_str());
            for m in &c.members {
                for ty in m
                    .parameters
                    .iter()
                    .map(|p| &p.ty)
                    .chain(&m.returns)
                    .chain(&m.value_type)
                {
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
