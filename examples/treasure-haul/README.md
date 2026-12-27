# Treasure haul

A diver opens a chest and loses the reply. The next request for that chest should return the same item, with one XP grant. Run the [example](src/lib.pr) offline from the repository root with [Pristine and Lune](../../README.md#tool-setup) on `PATH`.

```sh
pristine resolve examples/treasure-haul --offline
pristine run examples/treasure-haul demo --release
pristine test examples/treasure-haul --root-only --fail-empty --json=v1
pristine fuzz examples/treasure-haul --backend both --release --seed 91 --runs 10
pristine explore examples/treasure-haul "chest recovery" --require-exhaustive
```

The demo prints `Found shell, retry shell, XP 25, receipts 1`.

The [recovery model](src/recovery.pr) explores 110 reachable states and 472 transitions, including a write that finishes after disconnect and a second chest that commits before the first. [Replay a path](../../docs/models.md) to check the same sequence in Luau.

## From a chest to a save

1. Start a short expedition with `launch(key)`. The host supplies a private gameplay seed and keeps one authoritative save per player and expedition.
2. Pass the latest save, a stable chest ID and the server-validated site to `open_saved`. The two sites have different weights. A pearl is guaranteed by the third consecutive opening. Retrying an ID with a different site returns `Err("conflict")`.
3. On success the pair contains a proposed save and an item name. Commit the new save with a conditional update and confirm it before sending the reward notification. If storage retries the transform, recompute from the latest value. The [server recovery fixture](../../tools/studio/README.md) shows that host boundary with a simpler credit transaction.
4. A rejected operation leaves the input intact. Retry a lost reply using the same chest ID. A previously recorded award returns the unchanged save, even at capacity.

This example stores at most twelve awards. It replays them from a versioned seed and initial cargo, deriving the bag, XP, streak, stream and receipt log together. A duplicate entry or an item inconsistent with the replay stops loading. The decoder accepts only the example's canonical JSON, so unexpected fields cannot be silently discarded by a later write. Changing weights or game rules requires a new schema or the old replay logic.

Replay detects inconsistent state. A client can fabricate a self-consistent history, so never accept the save, seed or chest eligibility from a client. For long-running inventories, use checkpoints and a deliberate receipt retention policy.
