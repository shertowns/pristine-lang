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
    Closed(Span),
    Captured,
}

pub(super) fn require_open(scopes: &HashMap<String, ScopeState>, owner: &Name) -> Result<()> {
    let (message, issue, previous) = match scopes.get(&owner.text) {
        Some(ScopeState::Open) => return Ok(()),
        Some(ScopeState::Closed(span)) => {
            ("resource already consumed", "already_consumed", Some(*span))
        }
        Some(ScopeState::Captured) => ("task cannot capture a resource owner", "capture", None),
        None => ("expected an open resource owner", "not_open", None),
    };
    Err(error("E0230", owner.span, message).owner(owner, issue, previous))
}

pub(super) fn scope_contract() -> EffectContract {
    EffectContract {
        invocation: [Effect::Yields].into(),
        authority: [Effect::Yields].into(),
        context: Context::Serial,
    }
}

pub(super) enum Platform {
    Lune,
    Standalone,
    Roblox,
}

pub(super) fn embedded_host(platform: Platform) -> String {
    let source = LUAU
        .strip_prefix("--!strict\n")
        .unwrap_or(LUAU)
        .replace("export type ", "type ");
    let (clock, adapter) = match platform {
        Platform::Lune => ("", include_str!("virtual_host.luau")),
        Platform::Standalone | Platform::Roblox => {
            // Standalone modules may be imported before a native scheduler
            // exists. Resolve the host lazily on the first enqueue.
            let clock = if matches!(platform, Platform::Standalone) {
                "local task_clock = {delay = function(t: number, f: () -> ()) return getfenv().task.delay(t,f) end, cancel = function(thread: any) getfenv().task.cancel(thread) end}\nlocal task_state = task_runtime.host(function(work) getfenv().task.defer(work) end"
            } else {
                // Both the scheduler and the realm expect a void enqueue callback.
                "local task_clock = task\nlocal function task_enqueue(work: () -> ()) task_clock.defer(work) end\nlocal task_state = task_runtime.host(task_enqueue"
            };
            (
                clock,
                r#", nil, function(seconds, wake)
    local pending = true
    local function fire()
        pending = false
        wake()
    end
    local timer = task_clock.delay(seconds, fire)
    return function()
        if pending then
            pending = false
            task_clock.cancel(timer)
        end
    end
end)
"#,
            )
        }
    };
    format!("local task_runtime = (function()\n{source}\nend)()\n{clock}{adapter}")
}
