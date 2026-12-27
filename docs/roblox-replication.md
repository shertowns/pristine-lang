# Replicating an owner’s state

Replicate a small, public projection of the player’s game state. Keep leases, receipt IDs, secrets, other players’ data and uncommitted purchases in server code. A client requests the current version of its own projection. It never names the recipient or supplies a new balance.

## Define the shared record

A shared protocol package can export its codec to both realms. Use one stable topic per projection. Add the bundled dependency to the package manifest.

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

[Generated codecs](roblox-schemas.md) validate JSON before exposing values to the application. The codec version must be positive and fit in a `u32`. The topic takes 1–64 UTF-8 bytes. Choose a projection that always fits in a 32,768-byte JSON snapshot, including escaped characters. A small delta cannot rescue an oversized projection for a new client.

## Connect the endpoints

Place two [RemoteEvents](https://create.roblox.com/docs/scripting/events/remote) named `PristineReady` and `PristineReplica` in `ReplicatedStorage.Remotes`. The client and server both depend on the protocol. Each imports its own transport.

| Realm | Bundled transport | Required capabilities for the automatic driver |
| --- | --- | --- |
| Server | `roblox/replica_server` | `reads`, `writes`, `remotes`, `yields` |
| Client | `roblox/replica_client` | `reads`, `writes`, `remotes`, `entropy`, `yields` |

1. On the [server](../crates/pristine/tests/fixtures/replica/server.pr), call `serve(app,codec())` once for the topic. After loading a player’s data, create an `atom<Wallet>` and call `bind_owner(server,player,source)`. Handle both results. Only one binding may exist for a given Player on that distributor.
2. Update the atom when the authoritative state changes. The driver samples the latest projection every 100 ms. It sends a snapshot after both readiness and loading, then chooses a delta only when it is smaller. Rapid writes coalesce. Check `delivery_issue(server,player)` for an encoding error. The last sent revision stays intact until a valid value is available. A throttled pass preserves a delivery error until the projection is current again.
3. On the [client](../crates/pristine/tests/fixtures/replica/client.pr), call `subscribe(app,codec())`. `latest(client)` returns `None` while loading, stale or closed. Pass `replica_state(client)` to [mount_ui](roblox-ui.md) and render `current(view)`. The shared package also exposes `waiting(view)` and `problem(view)` for status indicators.
4. End the binding’s lifetime to remove the projection while the player remains connected. A later binding can reuse the same topic. `owns_stream` accepts only a connected player with a live binding after the server has sent a snapshot for that binding and controller. Even a replacement with identical data requires a new snapshot. This does not establish receipt by the client. Player removal drops the entire slot. `unsubscribe(client)` and `close_server(server)` stop their respective subscriptions. Closed subscriptions stop processing packets immediately. A detached driver returns on its next timer wake, normally within 100 ms on the server or 510 ms on the client. App shutdown cancels the drivers.

For a game with its own clock, use `listen(parent,codec())` and `watch(parent,codec())` with a `Lifetime`. Call `flush(server)` and `poll(client)` regularly. These operations do not yield. A flush returns the count of streams with encoding failures. Avoid running two drivers for the same topic and session.

## Loss, reconnection and limits

A fresh controller sends a GUID after installing its listener. `restart(client)` advances its generation, clears the visible value and requests a snapshot. The server coalesces requests, retains eight recently replaced session IDs per player and sends recovery snapshots at most four times per second per stream. The readiness transport accepts 32 requests per second per sender, shared across topics. Keep that budget in mind when splitting state.

Each packet includes topic, session, generation, version and revision. An out-of-order delta hides the stale view and establishes a minimum revision for the next snapshot. A matching full snapshot repairs the gap. A periodic revision check detects loss of the very last update. The automatic client polls every 510 ms to leave a little room for frame jitter. It retries about twice a second while waiting and checks about every two seconds when current. A version mismatch requires compatible application code.

Run `env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo test --locked --offline --test replica` to build and execute the [automatic](../crates/pristine/tests/fixtures/replica/auto.luau), [session replacement](../crates/pristine/tests/fixtures/replica/sessions.luau) and [queued](../crates/pristine/tests/fixtures/replica/queued.luau) scenarios. They exercise linked builds with normal and release emission at optimization levels 0, 1 and 2, using the [local two-client runner](linked-runner.md).
