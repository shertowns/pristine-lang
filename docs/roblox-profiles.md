# Server profiles

Create one `Profiles` service per DataStore per server. It holds an exclusive session and a [purchase log](https://create.roblox.com/docs/cloud-services/data-stores/player-data-purchasing) for each user. Test schema changes in a dedicated store.

```toml
[crate]
name = "salvage"
version = "0.1.0"
realm = "server"
capabilities = ["reads", "writes", "yields", "datastore", "entropy"]

[dependencies]
profiles = { std = "roblox/profile" }
```

```pristine
use profiles::{Profiles, profiles, open_profile, profile_data, stage_profile, release_profile};

record Wallet { coins: int }
derive Wallet as wallet version 1

fn restore(version: int, raw: string) -> Result<string,string> in no_yield {
    if version != 1 { return Err("unsupported wallet") }
    let wallet = try wallet_decode(raw)
    if wallet.coins < 0 { return Err("negative balance") }
    wallet_encode(wallet)
}

pub fn create_profiles() -> Result<Profiles,string> uses writes in no_yield {
    let initial = try wallet_encode(Wallet { coins:0 })
    profiles("Wallets",1,initial,restore,90000)
}
```

Only a missing key gets the initial wallet. If a read fails or [validation](roblox-schemas.md) rejects the document, admission stops before any overwrite. Keep `restore` pure, accept its own output and reject unknown versions.

## Session lifecycle

1. Call `open_profile(service, user_id)` with a positive user ID. After it yields, check that the same `Player` is present. Release the ticket if they left. Release or takeover invalidates old tickets.
2. Read `profile_data(service, ticket)` and call `stage_profile` with local edits. If a write is in flight, recompute from current data and retry. Changes stay local until `save_profile`, autosave or release confirms them.
3. Run `autosave_due(service)` once a second from one task. It renews leases in parallel every third of their lifetime (3,000–86,400,000 ms), including clean profiles. Stop play on session loss. Expired idle sessions count once.
4. Call `release_profile(service, ticket)` on departure. In `game.bind_to_close` call `shutdown_profiles(service)` and check the failed and outstanding counts. It closes admission, waits up to 10 seconds for opens and joins parallel releases. Roblox may interrupt I/O at shutdown.

## Recover progress during admission

Call `open_profile_with_edit(service, user_id, edit)` to settle a grant while claiming the lease. A pure `LoadEdit` can return `Ok(new_payload)` for validation and size checks, `Ok(raw)` to keep the restored state or `Err(reason)` to refuse admission.

The edit can run again after a lost reply. Store claim IDs with grants and check the expected prior revision to avoid double payment. Persist pending events that must survive a crash. Recheck player presence after admission.

## Final edits during release

Use `profiles_with_final_save(..., finish)` for edits queued during a save. After admission closes and writes finish, `finish(ticket, raw)` can read state. It cannot write, yield or call services. Return `Ok(raw)` if nothing is pending.

Retries reuse a validated replacement. A rejected edit keeps gameplay closed and reports failure. Keep pending state until release succeeds.

## Recovery and receipts

Store profiles under `User_<id>`. Updates preserve metadata and associate the user. Include profile and leaderboard keys in [deletion templates](https://create.roblox.com/docs/cloud-services/data-stores/right-to-be-forgotten).

- Use one writer and clock. Updates compare exact bytes. After an uncertain reply, the service [bypasses the cache](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching) and retries the same proposal at most once. Conflicts and unresolved writes retire the session. Clock rollback up to 5 seconds uses the last observed time. Larger rollbacks stop the operation.
- Keep grants pure and deterministic. `commit_purchase` saves the grant, purchase ID (1–128 bytes), product ID and spend in one update. Acknowledge `Ok(true)` for a new grant and `Ok(false)` for an exact replay. Defer errors. Leaderboards and external grants have no shared transaction.
- In [models](models.md), `propose_purchase(log, id, product, spent)` returns `Ok(Some(log))` for a new proposal or `Ok(None)` for a replay. Only `commit_purchase` confirms storage.

Monitor `purchase_usage(service, ticket)`. Migrate before reaching 1,024 receipts or the JSON size limit. The service never evicts receipts. Edits reserve 64 bytes for numeric growth. `purchase_ready` and `prompt_product` require a writable session, a free slot and at least 1 KiB of space.

Run `pristine test std/roblox/profile --release` offline. For live checks use a [disposable Studio experience](../tools/studio/README.md#session-and-purchase-recovery).

## Receipt decisions

Add `shop = { std = "roblox/commerce" }` and the `"marketplace"` capability. Create `products(service, resolve, grant, saved)` on the server.

- `resolve(player)` returns that player's loaded ticket.
- `grant(payload, product_id, spent)` makes all durable changes in a pure function. Reject unknown IDs.
- `saved(player, ticket, product_id, is_fresh)` runs if the same player and session remain after commit. Use it for idempotent UI or replica updates.

Install one handler at startup. Check for errors before enabling prompts. There is no automatic fallback.

| Function | Registration |
|---|---|
| `install_products(app, shop)` | Catch-all [`BindReceiptHandler`](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#BindReceiptHandler) |
| `install_legacy_products(app, shop)` | Sole [`ProcessReceipt`](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#ProcessReceipt) slot for the server lifetime. Defers with no active policy. Cannot detect or preserve another write-only callback. |

The handler defers for absent players, missing sessions, active saves, closure during commit, unknown products or unconfirmed writes. It acknowledges identical redeliveries. For game passes require `Ok(true)` from [`has_pass`](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#UserOwnsGamePassAsync) and check the player is still present.

Custom `Engine.bindReceiptHandler` and `Engine.processReceipt` policies take a `Scope` or `AppScope` and a serial `fn(user: int, product: int, purchase_id: string, spent: int) -> bool`. IDs must be positive, spend nonnegative and the purchase ID 1–128 UTF-8 bytes. Return `true` only after durable confirmation.
