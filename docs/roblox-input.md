# Cross-device input

Bind keyboard, gamepad and [touch buttons](https://create.roblox.com/docs/reference/engine/classes/InputBinding#UIButton) in a client crate with `roblox/input`. Each action owns a named [InputContext](https://create.roblox.com/docs/input/input-action-system) in `ReplicatedStorage`.

```toml
[crate]
name = "diving"
version = "1.0.0"
realm = "client"
capabilities = ["reads", "writes"]

[dependencies]
actions = { std = "roblox/input" }
```

```pristine
use actions::{action_context, bind_button, bind_direction};

pub fn dive(parent: Lifetime, touch: Option<GuiButton>, diving: atom<bool>)
    -> Result<Lifetime,string> uses reads,writes in no_yield
{
    let context = action_context("dive",2000,true)
    bind_button(parent,context,[Enum.KeyCode.E,Enum.KeyCode.ButtonX],touch,|down| {
        diving.set(down)
    })
}

pub fn swim(parent: Lifetime, movement: atom<(number,number)>)
    -> Result<Lifetime,string> uses reads,writes in no_yield
{
    let context = action_context("swim",1000,false)
    let keys = [Enum.KeyCode.W,Enum.KeyCode.S,Enum.KeyCode.A,Enum.KeyCode.D]
    bind_direction(parent,context,keys,Some(Enum.KeyCode.Thumbstick1),0.15,|position| {
        movement.set(position)
    })
}

test "losing focus clears a held dive" {
    provide { Input.simulated() } {
        let scope = Scope.new()
        let root = Engine.lifetime(scope)
        let down = atom(false)
        let binding = dive(root,None,down)
        assert match binding { Ok(_) => true, Err(_) => false }
        Input.press("dive")
        assert down.get()
        Input.blur()
        assert !down.get()
        dispose(scope)
    }
}
```

| Setting | Constraint |
|---|---|
| `action_context(name, priority_i32, sink)` | Use 1–100 bytes without NUL. `sink` consumes input before lower priorities. |
| Button | Bind up to 16 distinct keys. Supply at least one key or `GuiButton`. |
| Direction | Use four keys `[up, down, left, right]`, a thumbstick with `[]`, or both. Dead zone is in `[0, 1)`. |
| Axes | The callback receives a vector of length at most one with +Y down. `Engine.bindDirection` uses +Y up. |

End the binding with `Engine.endLifetime(binding)` before rebinding. Setup failures clean up partial work. Focus loss, text entry or controller disconnect resets held state. External removal ends the child lifetime and frees its name before the neutral callback, even when idle.

Direct `Engine.bindAction` and `bindDirection` callers can supply a final `fn() uses reads,writes in no_yield` for detachment. It owns the final neutral transition.

An early `return` in an inline event block passed directly to `Engine.bindAction` fails with `E0201`. Guard the work with `if down { ... }`. If you need an early return, pass a typed local closure. For `flag: atom<bool>`, define `let press: fn(bool) uses writes in no_yield = |down| { if !down { return } flag.set(true) }` and pass `press` as the handler.

Test with `Input.simulated()` using `press`, `release`, `detach`, `move(name, x, y)` (Roblox axes), `blur` and `focus`. Check [native wiring](../crates/pristine/tests/fixtures/roblox_client/actions.luau) and try the controls on real devices.
