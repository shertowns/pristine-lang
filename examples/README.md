# Pristine examples

Run these examples from the repository root with [Pristine on your path](../README.md#install). To scaffold a project, see [Quick start](../README.md#quick-start).

## Roblox places

Build `.rbxlx` files in `target/` with [Rojo 7](../CONTRIBUTING.md#tool-setup). Open them locally in Studio or run offline scenarios with Lune. No cloud saves or purchases are required.

| Example | What to try |
|---|---|
| [Reef relay](reef-relay/README.md) | Two clients (immediate and queued delivery), prediction correction and reconnect |
| [Dive steering](dive-steering/README.md) | Bounded pose trail with simulated blockcast obstacle and targeted correction |
| [Native UI](native-ui/README.md) | Reactive HUD clicks, hover/press states and connection cleanup |
| [Keyed scoreboard](keyed-ui/README.md) | Keyed row reordering that retains UI instances |
| [Map content contracts](content-contracts/README.md) | Offline checks for `scene` paths, `assets.json` kinds and Rojo module placement |

## Game rules

Demos and reference tests use `pristine` alone. Release tests use [r-engine](../CONTRIBUTING.md#tool-setup).

```sh
pristine run examples/daily-rewards demo
pristine test examples/daily-rewards --root-only --fail-empty
pristine explore examples/treasure-haul --require-exhaustive
```

| Example | What to try |
|---|---|
| [Daily rewards](daily-rewards/README.md) | Daily claims, rate limits, weighted draws, save retries and [Roblox service links](daily-rewards/README.md#connecting-these-rules-to-roblox) |
| [Treasure haul](treasure-haul/README.md) | Retry-safe chest loot/XP with exhaustive recovery model |
| [Reef patrol](reef-patrol/README.md) | ECS entities, shared flow field and capped fixed-step clock |
| [Harbor ferry](harbor-ferry/README.md) | Weighted routes, stale-callback rejection and localized RichText signs |
| [Expense report](expense-report/README.md) | CSV/TSV parsing, grouping, refunds and checked totals |

## Single files

Try `pristine test examples/easing.pr`. Other single files include [damage-ledger.pr](damage-ledger.pr) and [scanner-hash.pr](scanner-hash.pr).
