# Reactive Roblox HUDs

Install `std/roblox/ui` in a client crate. The HUD below shows a diver's oxygen, coins and cargo. Pressing a row selects it locally. Keep rewards and purchase decisions on the server.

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

Use one atom for fields that change together. Pass a stable unique ID to `keyed_list` if two items can have the same title. Children with the same key and widget kind keep their instances through reorder and state updates. `action_button` removes the click handler when disabled. Choose colors with `theme` or start with `ocean`.

## Mounting and recovery

- `mount_ui` creates a child lifetime. Call `Engine.endLifetime` to close it or let the parent close it. Reusing an already mounted surface returns an ended child and leaves the original owner in charge.
- `screen` persists through respawns by default. `.reset_on_spawn(true)` permits a fresh screen. A reactive mount waits for `LocalPlayer` and `PlayerGui` without blocking and redraws from the latest atom if Roblox replaces its screen. An imperative `surface.mount()` needs an explicit `surface.update(view)`.
- `is_mounted()` checks ownership. `is_current()` additionally requires an attached screen and a valid latest frame. Duplicate sibling keys, more than 8,192 views, depth above 96 or a fade on a non-canvas view reject the whole frame. The previous attached tree stays visible with handlers suspended until a valid update.

Render functions and key selectors must run without yielding or performing service effects. Named functions, local aliases and inline callbacks follow the same rules. A callback can create a local resource with effect-free cleanup if it consumes the resource before returning. Calling it still counts as acquisition, so a property or an atom transform cannot use that callback. Put gameplay changes in event handlers.

## Resize a HUD

Use `mount_responsive(parent,layer,model,|snapshot,width,height| ...)` when the same model needs a different layout on a phone. The renderer gets integer dimensions from the mounted [ScreenGui](https://create.roblox.com/docs/reference/engine/classes/ScreenGui) and runs on a state change or a change to [AbsoluteSize](https://create.roblox.com/docs/reference/engine/classes/GuiBase2d#AbsoluteSize). The runtime waits for a positive size and coalesces resize notifications. A replacement screen gets a new size subscription. Ending the lifetime also cancels a queued redraw. Use `layer.mount_sized(model,render)` for a connection you own directly.

Keep controls on the default surface, which respects Roblox’s safe area. For decorative backgrounds, use a separate lower layer with `.full_bleed(true)`. Its screen extends behind the top bar and camera cutouts. Calling `.full_bleed(false)` restores the core UI insets and device clipping.

## Transitions

`fade_row` wraps a fixed-height child in a [CanvasGroup](https://create.roblox.com/docs/reference/engine/classes/CanvasGroup). Use small groups because they clip descendants and use texture memory. Screens use sibling Z ordering. On a custom `UiCore.canvas()`, set `.fade(seconds)` to animate entry and changes to `.group_transparency(number)`. Durations clamp to 0–10 seconds. Zero disables animation.

A removed keyed canvas disconnects its event handlers immediately, then fades out via [TweenService](https://create.roblox.com/docs/reference/engine/classes/TweenService). Reintroducing the key during exit reverses the fade from the current opacity. A surface retains at most 64 retiring rows with 2,048 views combined. Excess removals and unmounts destroy their views immediately. Stale [completion events](https://create.roblox.com/docs/reference/engine/classes/TweenBase#Completed) cannot destroy a reclaimed row.

Run `cargo test --locked --test ui --test roblox_client` for deterministic clock tests and linked Luau tests with Roblox datatypes and simulated services. Native view rendering requires the Luau client runtime. Test pure formatting and game decisions on either backend.

## Responsive sizing

Use [Roblox size constraints](https://create.roblox.com/docs/ui/size-modifiers) to fit a board and its labels inside a scrolling or resizable view.

```pristine
fn board() -> UiView {
    let title = UiCore.text("Inventory").text_scaled(true).text_limits(10,26)
        .size(Engine.udim2(1.0,0,0.12,0))
    let grid = UiCore.box().size(Engine.fill()).aspect_ratio(1.0)
        .anchor(Engine.center()).position(Engine.udim2(0.5,0,0.5,0)).child(title)
    UiCore.box().size(Engine.fill()).max_size(780,780).child(grid)
}
```

- `aspect_ratio(width / height)` fits a rectangle inside the object's requested size. The accepted ratio is 0.001 through 1,000. Use 1.0 for a square.
- `max_size(width,height)` sets a ceiling in positive integer pixels.
- `text_limits(min,max)` bounds scaled text on a label, button or text input. Set `text_scaled(true)` and use ordered integer sizes from 1 through 100. Roblox clamps both ends of a `UITextSizeConstraint` to this range. Pristine rejects out-of-range frames before modifying the mounted tree.

Invalid constraints reject the whole frame before any live properties change. A later valid frame can change or remove a constraint on the same widget.
