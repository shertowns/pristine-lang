# Keyed client scoreboard

Build with [Rojo 7](../../CONTRIBUTING.md#tool-setup) from the repository root. Open `target/keyed-ui.rbxlx` in Studio and press Play. Expect Lin (7) above Ada (5). Run `scoped` to check updates offline with Lune.

```sh
mkdir -p target
pristine build examples/keyed-ui --rojo examples/keyed-ui/scores.project.json -o target/keyed-ui.rbxlx
pristine run examples/keyed-ui scoped --backend lune
```

The scoreboard uses the built-in `keyed_rows` and `on_input` helpers. If `PlayerGui` is missing on the first update, it retries at 0.1, 0.5, 2 and 5 seconds. See [keyed updates](../../docs/roblox-ui.md) and [offline host tests](../../crates/pristine/tests/ui.rs). The reference interpreter has no GUI host.
