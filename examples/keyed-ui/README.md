# Keyed client scoreboard

From the repository root, build the client place with [Rojo 7](../../README.md#tool-setup). Open `target/keyed-ui.rbxlx` in Roblox Studio and press Play. The board renders Lin with 7 points above Ada with 5. The last command exercises the scoped UI in Lune.

```sh
mkdir -p target
pristine build examples/keyed-ui --rojo examples/keyed-ui/scores.project.json -o target/keyed-ui.rbxlx
pristine run examples/keyed-ui scoped --backend lune
```

The client uses `UiCore`, a built-in expression of type `UiBuilder` available in any client package with no extra dependencies. Creating a surface, mounting it, and updating it require `writes`. The compiled runtime owns the raw Roblox GUI handles.

`column`, `row`, `text`, `child` and `padding` build immutable views. Padding takes integer pixels clamped to 0–1024. `keyed_rows` takes an array and two checked callbacks. Keys are strings or integers and must be unique among siblings. A no-yield view callback can attach an `on_input` handler. Its signature is `fn() uses writes in no_yield`. Roblox input objects stay in the adapter.

A `UiSurface` is the update address. Its `mount()` returns an affine `Connection` that a lexical `Scope` or the client `AppScope` can own. A surface supports one active mount. Present each new view with `surface.update(view)`. A retained key with the same view kind keeps its instance and input connection while its label, order, padding and handler update. Changing the view kind replaces its subtree. Removing a key or disposing the mount releases its subtree.

Mounting reserves the surface. The first valid update looks up the local player's GUI without yielding and creates the screen. An unmounted surface, unavailable player GUI or duplicate sibling key returns `false` before changing the tree. The example tries immediately and retries from app-owned work after 0.1, 0.5, 2 and 5 seconds if the GUI is still unavailable. Subsequent updates can retry at any time.

The UI runtime executes in generated Luau. The [UI integration tests](../../crates/pristine/tests/ui.rs) exercise a local fake host with disposal counters and the linked place bootstrap with simulated Roblox services. The reference interpreter has no GUI host.
