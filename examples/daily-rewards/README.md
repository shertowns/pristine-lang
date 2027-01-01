# Daily reward policies

Run from the repository root with [Pristine and r-engine](../../CONTRIBUTING.md#tool-setup) on `PATH`. The demo uses UTC seconds and monotonic milliseconds. Expect `Day 2 balance 1,150 coins, next claim in 00:01:30`.

```sh
pristine run examples/daily-rewards demo
pristine test examples/daily-rewards --json=v1 --root-only --fail-empty
pristine test examples/daily-rewards --release
pristine lint examples/daily-rewards
pristine fuzz examples/daily-rewards --seed 42 --runs 10 --backend both --release
```

| Rule | Source | Packages |
| --- | --- | --- |
| Daily claims (1/UTC day, 3 grace days, 7-day cycle) | [src/calendar.pr](src/calendar.pr) | `time`, `math`, `options` |
| Bursts of three draws per player, refilling one per second | [src/lib.pr](src/lib.pr) | `rate_limit`, `random`, `format` |
| Save retry confirmation & reconnect stream recovery | [src/delivery.pr](src/delivery.pr) | `retry`, `replication` |

A timed-out save may have committed. Check stored claims before retrying a grant.

## Connecting these rules to Roblox

Use [profiles](../../docs/roblox-profiles.md) for conditional saves and receipts. Check claim IDs [on rejoin](../../docs/roblox-profiles.md#recover-progress-during-admission). Post confirmed scores to [leaderboards](../../std/roblox/leaderboard/src/lib.pr).

Show confirmed balances with [owner replication](../../docs/roblox-replication.md). Keep [predictions](../../docs/roblox-prediction.md) cosmetic and use [scoped watchers](../../docs/roblox-lifecycle.md) for cleanup. The server authenticates players and controls grants.

Run the Roblox package tests offline with `r-engine`.

```sh
for pkg in profile commerce leaderboard lifecycle entities replica_server replica_client prediction_server prediction_client; do
  pristine test "std/roblox/$pkg" --root-only --fail-empty --release || exit 1
done
```
