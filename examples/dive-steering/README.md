# Dive steering across two realms

The client sends a bounded trail of local poses. The server resolves the current hull and its dimensions from the authenticated player’s session, converts each pose into world coordinates, and sweeps a box from the last accepted pose. The first obstructed or out-of-range sample ends the scan. The server applies the accepted pose and sends that player's revision, accepted count and position back to the same session. The client's subscription records the correction in an atom for rendering.

From the repository root, build the place with [Pristine and Rojo 7](../../README.md#tool-setup). Run the two-client scenario with Lune.

```sh
mkdir -p target
pristine build examples/dive-steering/server \
  --client examples/dive-steering/client \
  --rojo examples/dive-steering/dive.project.json \
  --release --optimize 2 -o target/dive.rbxlx
lune run tools/linked-runner.luau target/dive.rbxlx 2 \
  "$PWD/crates/pristine/tests/fixtures/steering/place.luau"
```

The layout puts the server bootstrap and modules in ServerScriptService and the early client bootstrap and modules in ReplicatedFirst. Both graphs import the same protocol and bind the two RemoteEvents under ReplicatedStorage. Each client owns its subscription, and the server owns its listener for the lifetime of the realm. See [the linked runner](../../docs/linked-runner.md#run-the-steering-scenario) for the corresponding integration tests.

The test loads the emitted scripts for two clients and one server in Lune with a simulated obstacle. A client submits offsets 2, 6 and 8. The wall at 5 stops the second cast, the hull moves to 2, and only that client gets the correction. The other player starts at 100 and completes a separate trail at 105. Before the hull dimensions arrive, the server performs zero casts and sends zero corrections. The fixture also checks malformed input and disconnect on shutdown.

The game server owns a `DiveSession` folder under the player's character. Its `Vehicle` child must be a Model in Workspace. Set the numeric `HullX`, `HullY` and `HullZ` attributes on the folder to the dimensions of the collision box. Sampled rotation is applied at accepted endpoints. The example uses a translational box sweep and does not model continuous rotational collision, session revision policy, or the game's full movement budget.
