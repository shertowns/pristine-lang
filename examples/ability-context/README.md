# Session-owned ability callbacks

Bind the server module once, then hand each session its own pair of closures. The host owns the pending table. Use a fresh ticket for each handoff and remove an unused ticket when its session ends.

```luau
local pending = {}
local abilities = require(game.ServerStorage.Abilities)["$bindHost"]({
    AbilityContext = {
        take = function(ticket)
            local pair = pending[ticket]
            pending[ticket] = nil
            return pair
        end,
    },
})

local function open(ticket, abilityContext)
    pending[ticket] = {
        grantMovement = abilityContext.grantMovement,
        onOverdrive = abilityContext.onOverdrive,
    }
    local slot = abilities.new_slot()
    local lifetime = abilities.open_session(ticket, slot)
    return lifetime, abilities.current(slot)
end
```

Keep the returned lifetime with the server session and call `abilities.close_session(lifetime)` on its close path, including when opening an unknown ticket returns an empty view. Each successful open snapshots the closures. A sealed view carries that session's context and state together. Closing its affine lifetime clears both closures, so even a retained view stops dispatching. Other sessions keep their own bindings.

`abilities.grant(view, distance, seconds)` commits distance before calling the host. The host may synchronously call `abilities.enable_overdrive(view, endsAt)`, which commits the deadline before notifying `onOverdrive`. On return, `grant` reads the current deadline, or returns nil if the session closed during the call. A grant on a closed view returns nil and an Overdrive update on it has no effect.

Both operations declare `uses reads, writes in no_yield`. Public entry points check the sealed handle and finite numeric arguments before changing state. The adapter runs each host closure in a fresh coroutine, requires zero return values, propagates errors, and closes a callback suspended at its first yield. A callback failure leaves already committed state in place. The game supplies trusted code and is responsible for respecting the declared read/write authority, including work a closure schedules independently. Opening and closing use the existing yielding lease API.

Run `cargo test -p pristine --test ability_context` to build the reviewed Rojo place, strictly analyze the generated scripts and exercise them under Lune.
