# Studio integration checks

## Local Play with real RemoteEvents

Build a new, unpublished place from the [purchase example](../../crates/pristine/tests/fixtures/transactions/linked) and the [Play hosts](play). Install Rojo 7 and use a release build of Pristine.

```sh
cargo build --locked --offline --release -p pristine
python3 tools/studio/prepare-play.py target/release/pristine -o target/transport.rbxlx
cargo test --locked --offline --test linked_runner local_studio_play
```

Open the generated file locally in Studio and start Play with one client. Keep it unpublished. The two test scripts require Studio and zero game and place IDs. They use synthetic accounts in memory and need no Studio API access. The early client waits for the linked endpoints, subscribes to receipts and sends two purchases, two duplicate IDs, an unaffordable purchase and an unknown item. The client checks every targeted receipt. The server independently checks the balance, inventory and accepted IDs. Look for this line in Output, then stop Play.

```text
[PRISTINE_TRANSPORT] 6 receipts passed, 2 coins, 2 purchases
```

To compare development emission, pass `--dev` and choose another new output path. The offline test builds both places, checks all emitted sources and runs the two-client scenario in Lune. Studio Play additionally exercises Roblox replication and startup order.

## Recovery across two server module instances

The [server fixture](recovery/src/lib.pr) writes the coin balance and the receipt in a single transform. Duplicate and conflicting attempts cancel. An acknowledgment is possible only after a fresh read finds the matching amount. The synthetic credit-only profile uses [std/receipts](../../std/receipts/src/lib.pr), rejects inconsistent amounts and stops admitting new entries at 4,096 receipts. It has no compaction or schema migration policy.

Run the offline suite from the repository root.

```sh
cargo test --locked --offline --test recovery
```

The test builds six linked variants, checks each under strict Luau analysis and runs a [host double](../../crates/pristine/tests/fixtures/recovery.luau) with competing proposals, an acknowledgment lost after a commit, a failed read, a stale cache, invalid data and metadata that changes between proposals. A separate [probe test](../../crates/pristine/tests/fixtures/recovery_probe.luau) runs the full generated chunk against a local store. It checks refusal outside the selected Studio Edit session, occupied keys, read failures, loss of a write response, a transient removal error and a removal that reports success while leaving a key behind. These deterministic faults do not exercise Roblox service availability.

### Optional DataStore integration

Use only a published, disposable test experience with Studio API access enabled and permission for DataStore entry reads, creation, updates and removal. Studio can access real player data. See [Roblox's access warning](https://create.roblox.com/docs/cloud-services/data-stores#enable-studio-access). Keep the game and universe IDs separate.

```sh
cargo build --locked --release -p pristine
python3 tools/studio/prepare-recovery.py target/release/pristine \
  --place-id "$PLACE_ID" --universe-id "$UNIVERSE_ID" -o target/probe.luau
```

Preparation runs locally and prints two unique keys and the SHA-256 of the linked module. Keep these until cleanup is verified. Run the generated chunk once in the designated Studio Edit environment. It checks both IDs and [Edit mode](https://create.roblox.com/docs/reference/engine/classes/RunService#IsEdit) before requesting the store, verifies absence of both keys, then invokes the generated server module twice with the actual DataStore service. Only shutdown registration is intercepted. No instances are added to the place. The fixture discards the first successful response, verifies the saved decision from a new module, retries, checks a conflicting amount and a second receipt, preserves metadata and refuses to replace damaged input. This simulates losing a response and reloading the application within one Studio process. It cannot certify cross-server behavior or service outages.

The probe attempts cleanup even on assertion failure. It checks each removal with [caching disabled](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#disable-caching). If Studio terminates mid-run or the probe reports residual keys, verify and remove only the printed keys from `PristineReadiness_v1` in the same experience. [Version history](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#versioning) and the store namespace can persist. Never include a generated probe in a published place.
