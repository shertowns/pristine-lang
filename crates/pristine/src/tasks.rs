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
    Roblox,
}

pub(super) fn embedded_host(platform: Platform) -> String {
    let source = LUAU
        .strip_prefix("--!strict\n")
        .unwrap_or(LUAU)
        .replace("export type ", "type ");
    let (task, schedule) = match platform {
        Platform::Roblox => ("task", "task_clock.delay(seconds, fire)"),
        // Start the timer worker before exposing its cancellation handle.
        // Cancelling a queued Lune delay can leave a closed thread in its scheduler.
        Platform::Lune => (
            "(require :: any)('@lune/task')",
            "task_clock.spawn(function() task_clock.wait(seconds); fire() end)",
        ),
    };
    format!(
        r#"local task_runtime = (function()
{source}
end)()
local task_clock = {task}
local task_state = task_runtime.host(task_clock.defer, nil, function(seconds, wake)
    local pending = true
    local function fire()
        pending = false
        wake()
    end
    local timer = {schedule}
    return function()
        if pending then
            pending = false
            task_clock.cancel(timer)
        end
    end
end)
"#
    )
}
