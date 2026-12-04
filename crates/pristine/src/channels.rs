//! Lexical endpoints carry the payload type independently of value storage.
use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Op {
    Send,
    Receive,
    Finish,
    Dispose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Sender,
    Receiver,
    Drained,
    Payload,
}

#[derive(Clone, Copy)]
pub(super) struct Endpoint {
    pub kind: Kind,
    pub item: Type,
    pub one: bool,
    pub consumed: bool,
}
impl Endpoint {
    pub fn copyable(self) -> bool {
        self.kind == Kind::Sender && !self.one
    }
    pub fn obligation(self) -> bool {
        !self.consumed && !self.copyable() && self.kind != Kind::Drained
    }
}

pub(super) fn mutation_contract() -> EffectContract {
    EffectContract {
        invocation: [Effect::Writes].into(),
        authority: [Effect::Writes].into(),
        context: Context::NoYield,
    }
}
