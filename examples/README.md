# Pristine examples

[Create a small project](../README.md#start-a-roblox-project) to see how the two realms fit together. Run the commands in these guides from the repository root with [Pristine 0.6.0 on your path](../README.md#try-it).

## Roblox places

Use [Rojo 7 to build places and Lune to run offline scenarios](../README.md#tool-setup). Place builds write to `target/`. Open the generated `.rbxlx` files locally in Studio. The default examples work without cloud saves or purchases.

| Example | What to try |
|---|---|
| [Reef relay](reef-relay/README.md) | Run two clients with immediate and queued delivery. Watch the server correct a predicted move, then reconnect. |
| [Dive steering](dive-steering/README.md) | Send a trail of poses through a simulated obstacle and check that only the sender gets the correction. |
| [Native UI](native-ui/README.md) | Click a HUD button, inspect state changes and follow how the client releases event connections. |
| [Keyed scoreboard](keyed-ui/README.md) | Change the order of keyed player rows while retaining their UI instances. |
| [Map content contracts](content-contracts/README.md) | Check scene paths, asset kinds and module placement before opening Studio. |

## Game rules

Run a demo with the compiler alone. Use Lune for the guides' release tests and comparisons between backends.

```sh
pristine run examples/daily-rewards demo
pristine test examples/daily-rewards --root-only --fail-empty
pristine explore examples/treasure-haul --require-exhaustive
```

| Example | What to try |
|---|---|
| [daily rewards](daily-rewards/README.md) | Grant daily rewards, rate-limit requests and recover a saved balance. Compare the rules with the [Roblox services](daily-rewards/README.md#connecting-these-rules-to-roblox). |
| [Treasure haul](treasure-haul/README.md) | Retry a chest opening after losing the reply and check that loot and XP are awarded once. |
| [Reef patrol](reef-patrol/README.md) | Navigate around blocked cells with a shared flow field and a fixed-step clock. |
| [Harbor ferry](harbor-ferry/README.md) | Pick a weighted route, ignore stale animation callbacks and translate the arrival sign. |
| [Expense report](expense-report/README.md) | Parse CSV and tab-separated rows, handle refunds and report invalid input. |

## Single files

For a smaller change, edit a test in [easing curves](easing.pr), [damage attribution](damage-ledger.pr) or [seeded rarity selection](scanner-hash.pr). Run it directly, for example with `pristine test examples/easing.pr`.
