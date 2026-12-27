# Interactive native UI HUD

Build the client place from the repository root with [Rojo 7](../../README.md#tool-setup). Open `target/native-ui.rbxlx` in Studio, press Play, select a different quest and close the panel. The last command checks selection and cleanup offline with Lune.

```sh
mkdir -p target
pristine build examples/native-ui --rojo examples/native-ui/hud.project.json -o target/native-ui.rbxlx
pristine run examples/native-ui scoped_demo --backend lune
```

## Follow a click

1. In [the client](src/lib.pr), `make_surface` creates `QuestHud` with display order 20 and keeps it across respawns. `mount_hud` connects the surface to an `atom<HudState>`.
2. Each `quest_row` captures its quest ID. Clicking the row changes `selected_id`. The close button tracks hover and press separately, then clears both flags when it closes the panel.
3. `render_hud` reads the new state. The runtime updates retained controls and their `UIStroke` properties in place. Disposing the mount connection releases the UI instances, event listeners and atom watcher.

See [the UI guide](../../docs/roblox-ui.md) for responsive layouts and [the scoreboard](../keyed-ui/README.md) for keyed rows. The [UI integration tests](../../crates/pristine/tests/ui.rs) exercise both places with simulated Roblox services.
