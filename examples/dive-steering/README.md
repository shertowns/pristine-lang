# Dive steering across two realms

The client sends a bounded trail of local poses. The server sweeps the player's hull in world space up to the first obstruction or invalid sample, then corrects only that player.

Run the two-client scenario from the repository root with [Rojo 7 and Lune](../../CONTRIBUTING.md#tool-setup).

```sh
mkdir -p target
pristine build examples/dive-steering/server \
  --client examples/dive-steering/client \
  --rojo examples/dive-steering/dive.project.json \
  --release --optimize 2 -o target/dive.rbxlx
lune run tools/linked-runner.luau target/dive.rbxlx 2 \
  "$PWD/crates/pristine/tests/fixtures/steering/place.luau"
```

Expect four blockcasts. Player 17 stops at 2 before the wall at 5. Player 23 reaches 105. The [linked test](../../docs/linked-runner.md#run-the-steering-scenario) also checks for zero casts before hull dimensions arrive and cleanup on shutdown.

[The place](dive.project.json) puts the server in `ServerScriptService`, the client in `ReplicatedFirst` and `Trail` and `Correction` under `ReplicatedStorage.Remotes`. On the server, add a `DiveSession` folder to each character with numeric `HullX`, `HullY` and `HullZ` attributes and a `Vehicle` model inside the folder.

The sweep checks translation and endpoint rotation. Continuous rotational collisions and movement budgets need separate checks.
