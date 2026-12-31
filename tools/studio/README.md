# Studio integration checks

Start at the repository root with [the required tools](../../CONTRIBUTING.md#tool-setup) and [checked-in catalogs](../../crates/pristine/bindings/README.md#choosing-a-catalog).

```sh
unset PRISTINE_API_DUMP
export PRISTINE_API_DUMP_OFFLINE=1
```

## Local Play with real RemoteEvents

Build an unpublished place from the [purchase fixture](../../crates/pristine/tests/fixtures/transactions/linked) and [Play hosts](play) with Rojo 7. Use `--dev` and a separate output path for a development build.

```sh
cargo build --locked --offline --release -p pristine
python3 tools/studio/prepare-play.py target/release/pristine -o target/transport.rbxlx
cargo test --locked --offline --test linked_runner local_studio_play
```

Keep `target/transport.rbxlx` unpublished. Open it locally with Studio API access disabled and both `GameId` and `PlaceId` equal to zero. Press Play with one client. Look for this line in Output, then stop Play.

```text
[PRISTINE_TRANSPORT] 6 receipts passed, 2 coins, 2 purchases
```

## Recovery across two server module instances

[The recovery module](recovery/src/lib.pr) writes the coin balance and [receipt](../../std/receipts/src/lib.pr) together. It rejects conflicts and confirms the amount with an uncached read before acknowledging. It holds up to 4,096 receipts without compaction or migration.

Run the simulated-service and probe tests offline.

```sh
cargo test --locked --offline --test recovery
```

Covers six linked variants under strict Luau analysis, the [recovery host double](../../crates/pristine/tests/fixtures/recovery.luau), the [credit probe](../../crates/pristine/tests/fixtures/recovery_probe.luau) and the [profile probe](../../crates/pristine/tests/fixtures/profile_recovery_probe.luau) without contacting Roblox.

### Optional DataStore integration

> Use only a **disposable published test experience** with Studio API access and DataStore read, create, update and remove permissions. [Studio can access real player data](https://create.roblox.com/docs/cloud-services/data-stores#enable-studio-access). Keep place and universe IDs separate. Never publish a generated probe.

```sh
cargo build --locked --release -p pristine
python3 tools/studio/prepare-recovery.py target/release/pristine \
  --place-id "$PLACE_ID" --universe-id "$UNIVERSE_ID" -o target/probe.luau
```

Save the printed keys and module SHA-256. Run the generated chunk once in Studio Edit mode for that experience.

1. The probe checks both IDs, [`IsEdit()`](https://create.roblox.com/docs/reference/engine/classes/RunService#IsEdit) and key absence.
2. Two module instances in one Studio process exercise a lost reply, reload, retry, conflict, metadata preservation and corrupt input against real `DataStoreService`. This leaves cross-server failover untested.
3. The probe removes its keys and verifies absence with [caching disabled](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#disable-caching). After interruption or a cleanup error, remove only the printed keys from `PristineReadiness_v1`. The namespace and [version history](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#versioning) may remain.

### Session and purchase recovery

Use the same disposable experience rules for [profile recovery](profile-recovery/src/lib.pr). Pass `--profile` and use a fresh output file. This tests [server profiles](../../docs/roblox-profiles.md) without Marketplace calls.

```sh
python3 tools/studio/prepare-recovery.py target/release/pristine --profile \
  --place-id "$PLACE_ID" --universe-id "$UNIVERSE_ID" -o target/profile-probe.luau
```

Save the printed `p_…` scope, synthetic `User_…` key and module digest. Run once in Edit mode.

1. The first instance checks key absence, claims the profile, rejects an overlapping claim, commits a 9-credit purchase and releases. An uncached read confirms the dropped reply.
2. The second claims with a pending 3-credit edit, confirms another dropped reply, recognizes the replay, rejects a conflicting price and releases.
3. Expect 5 revisions, 2 generations, 1 purchase and a balance of `12`. The probe checks user association, shutdown callbacks and `pristine_probe` metadata, then deletes and checks uncached absence.

Use one writer because removal has no compare-and-delete. If interrupted or `CHECK CLEANUP` appears, inspect the printed scope and key. Delete only if `pristine_probe` matches the token after `p_`. Version history may remain.
