//! Link an authenticated request to one transaction. Host handles stay in the server bootstrap.
use super::*;
use std::fmt::Write;

pub(super) struct Binding {
    pub endpoint: Name,
    pub request: Type,
    pub backend: Backend,
    pub requires: Vec<Expr>,
    pub ensures: Vec<Expr>,
}

// Source identifiers cannot start with a digit. Dependency prefixes use a
// canonical decimal index and therefore never start with two zeroes.
pub(super) const TRANSITION_PREFIX: &str = "00_serve_";

impl Binding {
    pub fn callback(&self) -> &Name {
        match &self.backend {
            Backend::Atom { authorize, .. } => authorize,
            Backend::Store { transition, .. } => transition,
        }
    }

    pub fn transition(&self) -> Option<String> {
        matches!(self.backend, Backend::Atom { .. })
            .then(|| format!("{TRANSITION_PREFIX}{}", self.endpoint.text))
    }
}

pub(super) enum Backend {
    Atom {
        state: Name,
        authorize: Name,
        commit: Name,
    },
    Store {
        store: Name,
        transition: Name,
    },
}

pub(super) fn emit(module: &Module, out: &mut String) {
    if module.serves.is_empty() {
        return;
    }
    out.push_str(include_str!("serve_host.luau"));
    if module
        .serves
        .iter()
        .any(|b| matches!(b.backend, Backend::Atom { .. }))
    {
        out.push_str(include_str!("serve_atom.luau"));
    }
    if module
        .serves
        .iter()
        .any(|b| matches!(b.backend, Backend::Store { .. }))
    {
        out.push_str(include_str!("serve_store.luau"));
    }
    let mut states = std::collections::BTreeSet::new();
    for b in &module.serves {
        let endpoint = strings::luau_literal(&b.endpoint.text);
        let handler = match &b.backend {
            Backend::Atom { state, .. } => {
                let factory = &state.text;
                if states.insert(factory) {
                    writeln!(
                        out,
                        "local served_state_{factory} = functions.f_{factory}()"
                    )
                    .unwrap();
                }
                let transition = b.transition().expect("atom transition");
                format!("serve_atom(served_state_{factory}, functions.f_{transition})")
            }
            Backend::Store { store, .. } => {
                format!("serve_store({})", strings::luau_literal(&store.text))
            }
        };
        writeln!(
            out,
            "serve_event({endpoint}, remote_endpoints[{endpoint}].receiver, {handler})"
        )
        .unwrap();
    }
}
