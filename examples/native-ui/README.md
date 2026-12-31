# Interactive native UI HUD

Build with [Rojo 7](../../CONTRIBUTING.md#tool-setup), then open `target/native-ui.rbxlx` in Studio. Press Play, select a quest and close the panel. The last command checks cleanup in Lune.

```sh
mkdir -p target
pristine build examples/native-ui --rojo examples/native-ui/hud.project.json -o target/native-ui.rbxlx
pristine run examples/native-ui scoped_demo --backend lune
```

## Follow a click

1. [The client](src/lib.pr) mounts `QuestHud` on an `atom<HudState>`. It keeps the surface across respawns.
2. Each `quest_row` captures its ID. Clicking updates `selected_id`. Closing clears hover and pressed state.
3. `render_hud` updates retained controls in place. Disposing the mount releases instances, listeners and the atom watcher.

See [responsive layouts](../../docs/roblox-ui.md), [keyed rows](../keyed-ui/README.md) and [UI integration tests](../../crates/pristine/tests/ui.rs).
