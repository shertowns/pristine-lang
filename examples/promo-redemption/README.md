# Recoverable promo redemption

This server example coordinates two separately persisted keys. `campaign:<code>` owns a campaign's two slots. `player:<userId>` owns the player's 50-coin grant. The campaign code and authenticated player ID identify one operation across retries and server restarts. The source transition implements each one-key operation. The Luau library sequences the generated store calls.

```luau
local promos = redeem.open(compiledPromo, compiledPromo["$robloxStore"](dataStore), "dive")
local outcome = promos.redeem(player.UserId)
local status, cursor, deferred = promos.reconcile(nil, 20)
```

The game server selects a registered campaign, owns both store handles and supplies the player's authenticated ID. `Granted` and `Refused` are sticky for that player and campaign. `Full` takes no reservation. One of these updates may return `Pending` after its write committed:

1. Reserve a slot and add the player to the campaign's durable list.
2. On the player key, record either the coin grant or a permanent refusal in the same write as the balance change.
3. On the campaign key, mark the reservation with the confirmed player decision. A confirmed refusal releases the slot once. An uncertain player outcome keeps it charged.

A later call with the same player repeats the unfinished work. A separate worker can discover unfinished reservations after a crash even if the player never retries. Have it scan each registered campaign with `reconcile(nil, budget)`. On `Continue` pass the returned cursor to the next batch; on a failed campaign read retry the returned cursor. Each batch returns any deferred player decisions with their reason. Schedule a fresh pass starting at the head after completion or `Retry`. A new pass also finds claims inserted during a previous scan. The library processes at most 1,024 entries per call. Distinct workers may scan concurrently.

The model assumes atomic, conflict-retried updates per key, retained decisions, and eventual service of reconciliation for each campaign. A crash can leave a slot held until recovery. The demo retains its reservation list and player receipts for the campaign lifetime; size campaigns to fit the underlying DataStore limits and use new campaign IDs for new award policies.

Run `cargo test --locked --offline -p pristine --test payments` to compile the transition and run the two-key schedules against a versioned offline store.
