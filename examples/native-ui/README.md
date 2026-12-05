# Interactive native UI HUD

From the repository root, build the client place with Rojo on PATH or run the offline smoke test in Lune:

```sh
cargo run -p pristine -- build examples/native-ui --rojo examples/native-ui/hud.project.json -o /tmp/native-ui.rbxlx
cargo run -p pristine -- run examples/native-ui scoped_demo --backend lune
cargo test -p pristine --test ui
```

This example demonstrates Pristine's native `std/ui` package with no third-party UI runtime:

- **Named surfaces & screen config**: `builder().surface_named("QuestHud").display_order(20).reset_on_spawn(false)`.
- **Widgets & layout**: `box`, `column`, `row`, `scroll`, `text`, `button`, `spacer`, `padding_xy`, `padding_edges`, `gap`, `size`, `position`, `anchor`, `visible`, `z_index`, and `clips`.
- **Styling & in-place `UIStroke`**: `background`, `corner`, `ui::rim` (named `UIStroke` with `ApplyStrokeMode.Border` and `BorderStrokePosition.Inner`), `font`, `text_color`, `text_size`, `text_align`, `text_wrapped`, and `text_transparency`.
- **Inline event closures**: zero-argument `on_click(|| { ... })` and boolean `on_hover(|over| { ... })` / `on_press(|down| { ... })` closures capturing immutable state atoms without global registries.
- **Reactive state mounting**: `surface.mount_state(state, |s| render_hud(state, s))` reconciles synchronously whenever `state` changes, updates `UIStroke` properties in place without recreating instances, and releases all instances, connections, and atom watchers when the returned `Connection` is disposed.
