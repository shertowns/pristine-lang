//! Source signature and runtime state for checked callables. A trait object has one named dispatch slot.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Callable {
    pub params: Vec<Type>,
    pub result: Type,
    pub effects: EffectContract,
    pub slot: Option<(usize, String)>,
}

impl Callable {
    pub fn of(ty: Type, types: &[Applied]) -> Option<Self> {
        match Applied::of(ty, types)? {
            Applied::Callable(callable) => Some(callable),
            _ => None,
        }
    }

    pub fn fits(&self, target: &Self, span: Span) -> Result<()> {
        self.compatible(target)
            .map_err(|why| error("E0224", span, why))
    }

    pub fn compatible(&self, target: &Self) -> std::result::Result<(), String> {
        if self.params != target.params || self.result != target.result || self.slot != target.slot
        {
            return Err("incompatible callable signature".into());
        }
        self.effects.fits(&target.effects)
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) enum SignalOp {
    Connect,
    Emit,
    Disconnect,
}

#[derive(Debug, Default)]
pub(super) struct SignalState {
    pub firing: bool,
    pub next_id: i64,
    pub handlers: std::collections::BTreeMap<i64, Value>,
}
