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
