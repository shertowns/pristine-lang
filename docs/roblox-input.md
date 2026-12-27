# Cross-device input

Install `std/roblox/input` in a client crate. Bind the same action to a keyboard key, a controller button and an optional `GuiButton` in the local player's GUI. The package uses the [Input Action System](https://create.roblox.com/docs/input/input-action-system). The client owns a named `InputContext` in `ReplicatedStorage` for each live action. Pick a distinct name per action.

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

The context arguments are the action name, signed 32-bit priority and sink flag. Sinking consumes bound inputs before lower-priority contexts handle them. Be selective with keys used by standard character controls. Keep the name between 1 and 100 bytes, without a zero byte. Setup failures release any partially installed objects and listeners. The result carries either a child `Lifetime` or an error string.

- A button takes up to 16 distinct digital keys. Provide at least one key or a touch target. Roblox aggregates the bindings into a single [boolean action](https://create.roblox.com/docs/reference/engine/classes/InputBinding#UIButton).
- A movement action takes four keys in up, down, left, right order, a thumbstick, or both. Pass `[]` to omit the keys. The callback receives a unit-bounded pair in screen coordinates, with positive Y pointing down. The radial dead zone must be in `[0,1)`. Low-level `Engine.bindDirection` delivers the original positive-up axes.
- Call `Engine.endLifetime(binding)` before rebinding. Closing the parent releases every child. Losing window focus, focusing a text box or disconnecting a controller resets held state. Removing a touch button, binding, action or context ends that binding's child lifetime, including when idle. Its name is free before the final neutral callback, so a held action can immediately install a fallback. The parent stays open.
- `Input.simulated()` operates on logical actions. `Input.press(name)`, `Input.release(name)`, `Input.detach(name)`, `Input.move(name,x,y)`, `Input.blur()` and `Input.focus()` drive the same callbacks without a device. `move` accepts the original Roblox axes. The [linked fixture](../crates/pristine/tests/fixtures/roblox_client/actions.luau) checks native object wiring and cleanup with service doubles. Use Studio and physical devices to confirm actual routing, platform defaults and ergonomics.

When calling `Engine.bindAction` or `Engine.bindDirection` directly, the optional final `fn() uses reads,writes in no_yield` handles external detach. Without it, a held action receives its neutral edge. With it, this callback owns the final state transition. The library uses the callback to close a dedicated child lifetime. Use a separate child if other registrations share the parent.
