# Reactive Roblox HUDs

Install `std/roblox/ui` in a client crate to mount reactive screens over an `atom<T>`. Keep rewards and purchase authority on the server.

```toml
[crate]
name = "cargo"
version = "1.0.0"
realm = "client"
capabilities = ["reads", "writes"]

[dependencies]
hud = { std = "roblox/ui" }
```

```pristine
use hud::{screen, mount_ui, counter, meter, action_button, fade_row, keyed_list, panel, ocean};

pub record Cargo { coins:int, oxygen:int, items:Array<string>, selected:Option<string> }

pub fn open(parent: Lifetime, state: atom<Cargo>) -> Lifetime uses reads,writes in no_yield {
    let layer = screen("Cargo", 10)
    let style = ocean()
    mount_ui(parent,layer,state,|data| {
        let list = keyed_list(data.items,|item| item,|item| {
            let enabled = data.selected != Some(item)
            let button = action_button(style,item,enabled,|| {
                state.update(|s| Cargo { ..s, selected:Some(item) })
            })
            fade_row(button,44,0.18)
        },Engine.udim2(1.0,0,0.0,148),6)
        let content = UiCore.column().size(Engine.fill()).gap(8)
            .child(counter(style,"Coins",data.coins))
            .child(meter(style,"Oxygen",data.oxygen,100))
            .child(list)
        panel(style,Engine.px(280,260),content)
    })
}
```

Group fields that change together in one atom. `keyed_list` retains an instance when its key and widget kind match. `action_button` detaches its click handler when disabled.

## Mounting and recovery

- `mount_ui` returns a child `Lifetime`. A second mount returns an ended child and leaves the active owner in place.
- `screen` persists across respawns unless you set `.reset_on_spawn(true)`. Reactive mounts wait for `LocalPlayer` and `PlayerGui` and redraw after replacement. Imperative mounts require `surface.update(view)`.
- `is_mounted()` checks ownership. `is_current()` also requires an attached screen and a valid frame.
- Duplicate sibling keys, more than 8,192 views, depth above 96 or `.fade(...)` on a non-canvas reject the frame. The previous tree stays visible with handlers suspended.
- Renderers and key selectors cannot yield or call services. Consume local resources with effect-free cleanup before returning. Properties and atom transforms forbid those resources. Put mutations in event handlers.

## Resize a HUD

`mount_responsive(parent, layer, model, |snapshot, width, height| ...)` renders once [AbsoluteSize](https://create.roblox.com/docs/reference/engine/classes/GuiBase2d#AbsoluteSize) is positive. It coalesces resizes and resubscribes on screen replacement. Use `layer.mount_sized(model, render)` for a raw `Connection`.

Surfaces respect safe-area insets. Keep decorative backgrounds on a lower layer with `.full_bleed(true)`.

## Transitions

`fade_row` wraps a fixed-height child in a [CanvasGroup](https://create.roblox.com/docs/reference/engine/classes/CanvasGroup). Keep it small to limit texture memory. Set `.fade(seconds)` on `UiCore.canvas()` to tween entry and `group_transparency`. Duration clamps to 0–10 seconds. Zero disables the transition.

Removing a key disconnects handlers before fade-out. Restoring it reverses the fade from current opacity. A stale completion cannot destroy the restored row. Above 64 retiring rows or 2,048 combined views, excess rows are destroyed immediately.

Run `cargo test --locked --test ui --test roblox_client` for offline clock and Luau host tests (native rendering runs in the Luau client runtime only).

## Responsive sizing

```pristine
fn board() -> UiView {
    let title = UiCore.text("Inventory").text_scaled(true).text_limits(10,26)
        .size(Engine.udim2(1.0,0,0.12,0))
    let grid = UiCore.box().size(Engine.fill()).aspect_ratio(1.0)
        .anchor(Engine.center()).position(Engine.udim2(0.5,0,0.5,0)).child(title)
    UiCore.box().size(Engine.fill()).max_size(780,780).child(grid)
}
```

| Setting | Valid range |
|---|---|
| `aspect_ratio(w / h)` | 0.001 to 1,000. Use 1.0 for a square. |
| `max_size(w, h)` | Positive integer pixels |
| `text_limits(min, max)` | Ordered integers from 1 to 100 with `text_scaled(true)` |

Invalid constraints reject the whole frame before the mounted tree changes.
