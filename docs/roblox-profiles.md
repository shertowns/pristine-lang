# Server profiles

Use one `Profiles` service per store per server. It owns a set of exclusive sessions and a receipt log in each user's document. This package follows Roblox's [player data and purchases](https://create.roblox.com/docs/cloud-services/data-stores/player-data-purchasing) and [cache guidance](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching). Test in a dedicated store before rolling out a new schema.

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

Run `pristine resolve` and commit the lock. Read the [schema rules](roblox-schemas.md) before adding migrations. The pure restore function takes the stored payload version and JSON text, validates them, and returns a canonical payload at the current version. It must accept its own output. A missing key starts with validated defaults. Read errors, unrecognized versions and malformed documents stop loading. Never overwrite them with defaults.

## Session lifecycle

1. Call `open_profile(service,user_id)` for a positive Roblox user ID. Recheck that the same player is still connected after the call yields. Release any session acquired for a player who left. Keep the returned `Profile` with that player's session. Old tickets stop working on release or takeover.
2. Use `profile_data(service,ticket)` for the last accepted payload. Apply an edit with `stage_profile` and inspect the result. A staged change is local until `save_profile`, autosave or release confirms it. Editing is excluded during writes. Retry a busy edit by recomputing from current data.
3. Call `autosave_due(service)` from a single server task about once per second. It renews due leases, even for clean profiles, in parallel across users. A renewal is due one third of the way through the TTL (3000..86400000 ms). Choose a TTL comfortably longer than the worst expected request delay and the poll interval. Record failed counts and stop gameplay for any lost session. An expired idle session is removed and counted once. For a retiring session the scanner reclaims expired state silently. The release caller owns that failure report.
4. On removal call `release_profile(service,ticket)`. On server close, call `shutdown_profiles(service)` in `game.bind_to_close`. This closes admission, allows up to ten seconds for opening sessions to settle, and joins parallel releases. The result counts failed releases and outstanding loads at the cutoff. A concurrent release waits for an in-flight save and reports the terminal outcome of that ticket, including a conflicting or unconfirmed write. The host's shutdown deadline can still interrupt I/O.

## Recover progress during admission

When a previous write lost its reply, the next successful claim may read a version that includes the change. To settle an outstanding obligation as part of the claim, use `open_profile_with_edit(service,user_id,edit)`. Its pure `LoadEdit` callback receives the restored payload under the current schema. Return `Ok(new_payload)` to persist the edit and lease together, `Ok(raw)` to keep the restored payload, or `Err(reason)` to refuse admission before writing. A changed value is validated again and checked for renewal headroom.

Make this operation idempotent. The transform compares the exact previously read bytes, but a fresh attempt can run the edit again after a lost reply. For a pending reward, store the claim ID alongside the grant. Reapply the change only if the stored revision still matches its expected predecessor. A player disconnecting during the claim can no longer separate a successful claim from that edit. Recheck presence before enabling gameplay and release the ticket on departure.

An obligation held only in server memory can still be lost before the next successful claim, including during an outage, disconnect or crash. Use a durable record when the event itself must survive process loss.

## Final edits during release

For progress that can arrive during a yielding save, use `profiles_with_final_save(name,version,initial,restore,ttl_ms,finish)`. On release the service closes admission for the ticket, waits for an in-flight write, then calls `finish(ticket,raw)` with the latest authorized payload. Use the ticket to look up pending edits. The callback may read state, but it cannot write, yield or perform service calls. A session that finished loading after shutdown began might never have acquired game state. Return `Ok(raw)` when there is no matching work.

Return `Ok(updated)` to include a validated replacement in the same commit that releases the lease. A validated final value is sealed across retries. A rejected edit leaves the session closed to gameplay and reports failure, so an explicit release retry can try the callback again. Retain the pending state until release completes. Handle a busy timeout, expired lease or unconfirmed write as a failure and recover from durable state. An edit that exists only in memory can still be lost in a process crash.

## Recovery and receipts

The key is `User_<id>`. Writes associate the Roblox user ID and preserve existing metadata and associations. Use this key and any separate leaderboard keys in your [deletion procedure](https://create.roblox.com/docs/cloud-services/data-stores/right-to-be-forgotten). A proposal contains a generation, owner, lease times and revision. The atomic transform accepts only the exact expected bytes. An uncertain reply triggers an uncached read and at most one retry of the same proposal. A confirmed old value permits a later retry. A conflicting value or unresolved result retires the session. A crashed owner eventually loses its lease. Clock samples up to five seconds behind the last recorded observation use that observation as a floor. Larger reversals fail closed. Do not mix external writers or independent clocks with this protocol.

`commit_purchase` writes the validated grant, purchase ID, product ID and amount spent in the same update. Only a confirmed grant becomes visible. `Ok(true)` means granted now and `Ok(false)` means the exact sale was already saved. Both allow acknowledgment. Defer on every error. Keep grant functions pure and deterministic.

For a pure [model](models.md), start a `PurchaseLog` with `Map.new()` and call `propose_purchase(log,id,product,spent)`. This is the decision used by `commit_purchase`. For a new purchase, apply the grant and use the proposed log from `Ok(Some(log))` together. A matching replay yields `Ok(None)` and skips the grant. The caller must model the storage outcome separately. Only the live commit path validates the replacement against the profile schema, checks the encoded document size, and confirms a write. Never acknowledge a purchase on the strength of a proposal alone.

The entire encoded document, including the escaped payload, fits within the strict JSON limits. Purchase IDs are nonempty and at most 128 bytes. The log stops at 1024 entries or the document limit, whichever is reached first. No entry is silently evicted. Use `purchase_usage(service,ticket)` for the receipt count and encoded byte count, including staged edits. Edits and grants reserve 64 bytes for numeric field growth. `purchase_ready` and `prompt_product` require a writable session, an unused receipt slot and at least 1 KiB of space. Reserve more in game policy for larger rewards, simultaneous purchases and purchases initiated outside the game. Plan a storage migration before hitting the limit. There is no cross-key transaction with a leaderboard or an external grant.

Run `pristine test std/roblox/profile` and `pristine test std/roblox/profile --release` from a checkout for executable recovery cases. These use simulated services and never require Studio credentials. To test the generated server module against an actual DataStore, follow the [isolated Studio recovery procedure](../tools/studio/README.md#session-and-purchase-recovery). It requires a disposable experience and writes a temporary synthetic profile.

## Receipt decisions

Add `shop = { std = "roblox/commerce" }` and the `marketplace` capability. Create `products(service,resolve,grant,saved)` on the server. Resolve takes the current Player handle and returns that exact player's loaded ticket if available. Grant is a pure function from payload, product ID and actual currency spent to a validated replacement payload. Reject any unrecognized ID. Saved takes the player, ticket, product ID and a boolean indicating whether this is a fresh commit. Refresh the replicated view here. The callback runs only while the same player and session are still active after the write. Keep this callback idempotent and perform all durable changes in Grant.

Call `install_products(app,shop)` once during startup and handle registration failure before enabling prompts. This registers the [developer product catch-all](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#BindReceiptHandler) for this server. `install_legacy_products` uses the single [ProcessReceipt](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#ProcessReceipt) slot instead. Select one. Coordinate ownership with any external scripts or filtered handlers. Pristine cannot detect or preserve a separately installed write-only legacy callback. A closed owner cannot register. After successful legacy registration the adapter stays installed for that server and defers deliveries when no policy is active. No automatic fallback occurs on registration failure.

When the player is absent, session resolution fails, a save is in flight, the product is unknown, or the write cannot be confirmed, the handler defers to Roblox. If the owner closes during a commit, the reply is deferred. A later delivery can recover the same persisted grant. An identical prior sale is acknowledged even if a previous reply was lost. Prompts are UI requests. Authorize a pass only after `has_pass` returns `Ok(true)` for a player who is still present. Pass ownership uses [Roblox's cached ownership query](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService#UserOwnsGamePassAsync).

For custom policies, `Engine.bindReceiptHandler` and `Engine.processReceipt` take a Scope or AppScope and a serial `fn(int,int,string,int) -> bool` for user, product, purchase ID and currency spent. The callback may read, write and yield on storage. Both registrations return `Result<(),string>`. Return true only after durable confirmation. The adapter checks positive user and product IDs, nonnegative integer spend, and nonempty UTF-8 purchase IDs up to 128 bytes.
