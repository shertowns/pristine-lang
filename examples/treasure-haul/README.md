# Treasure haul

Open a chest, lose the reply and retry. Expect `Found shell, retry shell, XP 25, receipts 1`. Run offline from the repository root with [Pristine and r-engine](../../CONTRIBUTING.md#tool-setup).

```sh
pristine resolve examples/treasure-haul --offline
pristine run examples/treasure-haul demo --release
pristine test examples/treasure-haul --root-only --fail-empty --json=v1
pristine fuzz examples/treasure-haul --backend both --release --seed 91 --runs 10
pristine explore examples/treasure-haul "chest recovery" --require-exhaustive
```

[The recovery model](src/recovery.pr) checks 110 states and 472 transitions covering disconnects, lost replies and overlapping chests. See [model exploration](../../docs/models.md) for Luau replay.

## From a chest to a save

1. Call `launch(key)` with a server-private seed. Keep one save per player and expedition. The server decides chest eligibility.
2. Call [`open_saved(save, chest_id, site)`](src/lib.pr). Reusing an ID at a different site returns `Err("conflict")`.
3. Commit the proposed save conditionally before replying. On contention, recompute from the latest stored state. See [Studio recovery](../../tools/studio/README.md).
4. On error the input stays unchanged. Retrying a confirmed ID returns the same save and item even after 12 awards.

Replays reject duplicates, mismatched items and unexpected fields. Changing weights or rules requires a new schema or the old replay logic. For longer inventories, plan checkpoints and receipt retention.
