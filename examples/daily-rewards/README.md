# Daily reward policies

This standalone example uses [bundled packages](../../std/README.md), a simulated clock and synthetic player data.

```sh
cargo build --locked -p pristine
target/debug/pristine run examples/daily-rewards demo
target/debug/pristine test examples/daily-rewards --json=v1 --root-only --fail-empty
target/debug/pristine test examples/daily-rewards --release
target/debug/pristine lint examples/daily-rewards
target/debug/pristine fuzz examples/daily-rewards --seed 42 --runs 10 --backend both --release
```

The preview prints `Day 2 balance 1,150 coins, next claim in 00:01:30`. The release test requires Lune.

| Game rule | Pristine example | Packages |
| --- | --- | --- |
| Daily claims | [Calendar](src/calendar.pr) allows one claim per UTC date, preserves progress for three grace dates and starts a fresh week after seven claims | `time`, `math`, `options` |
| Rate limiting | [Player allowances](src/lib.pr) keep a separate burst of three requests per player and refill one request per second | `rate_limit` |
| Weighted rewards | [Preview and draw](src/lib.pr) skip disabled weights, replay a seed and group coin digits | `random`, `format` |
| Save retries | [Confirmation](src/delivery.pr) checks the saved profile and attempt ticket before acknowledging a grant | `retry` |
| State synchronization | [Reconnect test](src/delivery.pr) rejects previous-session updates and requests a snapshot after a revision gap | `replication` |

The example uses a sample reward schedule and illustrative weights. It takes UTC seconds for the calendar and monotonic milliseconds for request and save timing. The tests supply saved JSON, delays and dropped replies. A game adapter still owns authentication, serialized or conditional writes, durable deduplication, session lifetime and transport. A timed-out save can still reach storage. Reconcile the saved state before applying another grant.

## Connecting these rules to Roblox

Keep the calendar and reward calculation pure. The server chooses the player, time and reward and commits the result.

| Responsibility | Pristine integration | Failure to exercise |
|---|---|---|
| Profile storage | Acquire a [profile](../../docs/roblox-profiles.md) for the connected player. Save each reward with its claim ID. Submit [scores](../../std/roblox/leaderboard/src/lib.pr) after confirmation. | A player leaves while a write is in flight. On rejoin, [check the saved claim](../../docs/roblox-profiles.md#recover-progress-during-admission) before retrying. |
| Purchase receipts | Resolve the current session, then commit the purchase ID and grant together. See [receipt decisions](../../docs/roblox-profiles.md#receipt-decisions). | Deliver before load, lose the first successful reply and redeliver the same purchase. The player gets one grant. |
| Player state | Use [owner replication](../../docs/roblox-replication.md) for a private balance. Use [prediction](../../docs/roblox-prediction.md) for moves that need immediate feedback. | The client signals readiness before loading completes. A later update from the old session must leave the new one unchanged. |
| Tagged areas | Track tagged instances with [scoped watchers](../../docs/roblox-lifecycle.md). Keep animation and reward policy separate from the instance lifetime. | Remove and retag a chest while a callback still holds its old entity ID. |

Run the relevant service tests offline from the repository root with Lune installed. Use the [Reef Relay scenarios](../reef-relay/README.md) to test delivery between client and server modules under Lune.

```sh
for pkg in profile commerce leaderboard lifecycle entities replica_server replica_client prediction_server prediction_client; do
  target/debug/pristine test "std/roblox/$pkg" --root-only --fail-empty --release || exit 1
done
```
