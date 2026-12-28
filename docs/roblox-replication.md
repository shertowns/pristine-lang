# Replicating an owner’s state

Send each player their own balance and title. Keep leases, receipts, secrets, other players' data and uncommitted purchases on the server. Clients request their own view. The server chooses recipients and values.

## Define the shared record

```toml
[crate]
name = "protocol"
version = "1.0.0"
realm = "shared"
capabilities = []

[dependencies]
syncing = { std = "roblox/replica" }
```

```pristine
use syncing::{Codec,replica};

record PublicWallet { balance:int, title:string }
pub type Wallet = PublicWallet
derive PublicWallet as wallet version 1

pub fn codec() -> Codec<Wallet> in no_yield {
    replica("wallet",wallet_version(),wallet_encode,wallet_decode,wallet_diff,wallet_patch)
}

pub fn wallet(balance:int) -> Wallet {
    PublicWallet { balance,title:"Diver" }
}

pub fn coins(value:Wallet) -> int { value.balance }
```

Use [derived codecs](roblox-schemas.md), a positive `u32` version and a topic of 1–64 UTF-8 bytes. The entire escaped snapshot must fit in 32,768 bytes even when deltas are small.

## Connect the endpoints

Create [RemoteEvents](https://create.roblox.com/docs/scripting/events/remote) named `PristineReady` and `PristineReplica` in `ReplicatedStorage.Remotes`.

| Realm | Package | Required capabilities (automatic driver) |
| --- | --- | --- |
| Server | `roblox/replica_server` | `reads`, `writes`, `remotes`, `yields` |
| Client | `roblox/replica_client` | `reads`, `writes`, `remotes`, `entropy`, `yields` |

1. On the [server](../crates/pristine/tests/fixtures/replica/server.pr), call `serve(app, codec())` once per topic. After loading a wallet, bind its `atom<Wallet>` with `bind_owner(server, player, source)`. The driver polls every 100 ms. Once bound and ready, it sends a snapshot, batches later writes and uses a delta only when smaller. Check `delivery_issue(server, player)` for encoding errors. The last valid revision stays active.
2. On the [client](../crates/pristine/tests/fixtures/replica/client.pr), call `subscribe(app, codec())`. While waiting, stale or closed, `latest(client)` returns `None`. Pass `replica_state(client)` to [`mount_ui`](roblox-ui.md) and render `current(view)`, `waiting(view)` and `problem(view)`.
3. End the binding lifetime to drop the view while the player stays connected. Rebinding requires a new snapshot. `owns_stream` confirms the server sent a snapshot for the active binding. It cannot confirm delivery.

`unsubscribe(client)` and `close_server(server)` stop packet handling immediately. Tasks exit on their next wake (within 100 ms on the server or 510 ms on the client) or at app shutdown.

For manual ticks without yields, pair `listen(parent, codec())` with `flush(server)` and `watch(parent, codec())` with `poll(client)`. Use one driver per topic and session.

## Loss, reconnection and limits

- Each packet carries `(topic, session, generation, version, revision)`. `restart(client)` bumps generation, clears local view and requests a snapshot.
- The server merges readiness requests and retains the last 8 replaced session IDs per player. It allows 4 recovery snapshots per second per stream and 32 `PristineReady` requests per second per sender across topics.
- Out-of-order deltas hide the view until a snapshot reaches the missing revision. The client wakes every 510 ms, requesting twice per second while waiting and checking the revision about every two seconds when current. Deploy matching versions on both ends.

Run `env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo test --locked --offline --test replica` to test [automatic](../crates/pristine/tests/fixtures/replica/auto.luau), [session replacement](../crates/pristine/tests/fixtures/replica/sessions.luau) and [queued](../crates/pristine/tests/fixtures/replica/queued.luau) scenarios via the [linked runner](linked-runner.md).
