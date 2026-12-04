//! Structured concurrency ABI for generated modules and host adapters.
//! Install this source as a shared Luau module and inject a FIFO enqueue function
//! which runs callbacks on a later turn. The host owns yielding engine calls.
//! Source scopes lower to host.owned; each host shares one runtime instance.
pub const LUAU: &str = include_str!("tasks.luau");

use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ScopeState {
    Open,
    Closed,
    Captured,
}

pub(super) fn require_open(scopes: &HashMap<String, ScopeState>, owner: &Name) -> Result<()> {
    let message = match scopes.get(&owner.text) {
        Some(ScopeState::Open) => return Ok(()),
        Some(ScopeState::Closed) => "resource already consumed",
        Some(ScopeState::Captured) => "task cannot capture a resource owner",
        None => "expected an open resource owner",
    };
    Err(error("E0230", owner.span, message))
}

pub(super) fn scope_contract() -> EffectContract {
    EffectContract {
        invocation: [Effect::Yields].into(),
        authority: [Effect::Yields].into(),
        context: Context::Serial,
    }
}

pub(super) fn embedded_host(enqueue: &str) -> String {
    let source = LUAU.replace("export type ", "type ");
    format!("local task_runtime = (function()\n{source}\nend)()\nlocal task_state = task_runtime.host({enqueue})\n")
}
