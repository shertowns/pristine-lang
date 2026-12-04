# Durable purchase

Generate the strict Luau module from the repository root.

```sh
cargo run --offline -p pristine -- emit examples/durable-purchase -o /tmp/purchase.luau
cargo test --offline -p pristine --test store
```

The schema descriptor selects three pure source functions. The initializer provides an absent account, the migration converts a version-1 wallet, and the transition returns a replacement account and a reply. Returning `None` as the replacement finishes the read without a write. The compiler checks the function signatures and their transitive effects. A server project needs the `datastore` and `yields` capabilities.

The disk envelope contains `schema`, `version` and `fields`. Record fields and enum payload fields use decimal strings containing their stable IDs. An enum's `variant` contains its stable variant ID. String-keyed maps retain their own keys. Keep the IDs when reordering or renaming fields and variants. Each historical version names a pure migration from its historical source type to the current type. The codec preserves unknown fields on surviving records and enum payloads.

At trusted server startup, pass the DataStore handle to `purchase["$robloxStore"](dataStore)`. This returns the typed one-key update function. After decoding and rate admission, the server-owned task uses the authenticated player's UserId as the key.

```luau
local updateAccount = purchase["$robloxStore"](dataStore)

local function handle(player: Player, requestId: string, item: string)
    local result = updateAccount(tostring(player.UserId), purchase.request(requestId, item))
    if result.status == "Confirmed" then
        reply(player, requestId, result.outcome)
    end
end
```

`Pending` means the host could not confirm the operation. Retry with the same sender, request ID and payload. `NewerSchema` cancels an attempt that encounters a future version. `Invalid` cancels after a decoding, migration or transition failure. The offline factory `purchase["$store"](updateAsync)` accepts the same one-key operation as a function. Its contract tests inject callback retries, a lost confirmation and a newer server's competing write.

## Release baseline

The manifest selects the last released schema lock and the historical payload fixtures. With `[crate].release = true`, `check`, `emit`, place `build`, and `store-lock` all validate that baseline. At the current version the decoder must accept the locked layout. After a version bump, the migration input for each locked historical version must match its released wire layout in both directions. The check compares field and variant IDs, nested types, and numeric intervals. It also decodes each historical fixture, runs its migration, and compares the result with the expected payload. For example, the v1 fixture contains optional data at ID 99. A release that starts requiring ID 99 would reject other valid wallets, even if this fixture still passes.

The example ships a format-1 lock for version 1. It contains the entire released history at that point. To prepare the version-2 baseline, run `pristine store-lock examples/durable-purchase` and save stdout to a **new file**. The resulting format-2 lock contains separate layouts for versions 1 and 2. Review and promote it when releasing version 2. Subsequent builds read it without modifying it.

A format-1 lock for version 2 or later contains only that version’s layout. Release checks reject it because earlier decoder layouts are missing. To recover, use a separate checkout of the released source and descriptor, generate a candidate with `release = false`, and verify each layout against its released source or archived lock before promoting the baseline. Generating a snapshot in development mode also supports a first release. Its contents describe the selected source and require independent review wherever release evidence is missing.
