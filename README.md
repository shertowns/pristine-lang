# Pristine

Pristine is a statically typed language that compiles to `--!strict` Luau for Roblox. The CLI can check a single `.pr` file, run its tests on a local reference interpreter or Lune, verify supported contracts with Z3, and link server and client packages into a Roblox place.

[What's new in 0.6.0](CHANGELOG.md) · [Validation and limits](docs/results-0.6.0.md)

## Try it

Build 0.6.0 from this checkout with Rust and a C toolchain.

```sh
cargo build --locked --release -p pristine
export PATH="$PWD/target/release:$PATH"
pristine --version
```

Use the matching source tag for projects pinned to 0.5.0.

## Write a function

Save this program as `debit.pr`. The last expression of each branch is its return value. The inline test checks that an exact balance pays the price and an insufficient balance is declined.

```pristine
pub fn debit(balance: int, price: int) -> int {
    if balance >= price { balance - price } else { -1 }
}

test "affordability" {
    assert debit(10, 10) == 0
    assert debit(9, 10) == -1
}
```

```sh
pristine check debit.pr
pristine test debit.pr
pristine run debit.pr debit 10 10
pristine emit debit.pr -o debit.luau
```

The call prints `0`. These commands work with the binary alone.

With Lune installed, run `pristine test debit.pr --release` to test the optimized Luau output. For automation, use `pristine test debit.pr --json=v1 --root-only --fail-empty`. The [v1 CLI guide](docs/cli-v1.md) covers structured diagnostics, replay and proof outcomes. See the [language and API reference](docs/llm-reference.md) ([llms.txt](llms.txt)) and [bindings guide](crates/pristine/bindings/README.md#converting-geometry-in-a-luau-host).

## Standard library

The CLI includes 53 [bundled packages](std/README.md). The 13 under `roblox/` cover Roblox services and the protocols shared by clients and servers. The other 40 provide portable game rules, data structures and utilities. Run `pristine std NAME` to inspect source and tests without a checkout.

| Building a Roblox system | Start here |
|---|---|
| Save data and developer products | [Schemas and migrations](docs/roblox-schemas.md), [server profiles and receipt decisions](docs/roblox-profiles.md), [ordered scores](std/README.md#server-persistence-and-purchases) |
| Player, character and tagged instance cleanup | [Lifetimes and entities](docs/roblox-lifecycle.md) |
| Multiplayer synchronization | [Owner-specific snapshots and patches](docs/roblox-replication.md), [input prediction and correction](docs/roblox-prediction.md) |
| Controls and screens | [Keyboard, controller and touch](docs/roblox-input.md), [reactive HUDs](docs/roblox-ui.md) |

Use these commands from the source checkout.

```sh
pristine std
pristine std roblox/profile
pristine std arrays
pristine run examples/expense-report demo
pristine test examples/daily-rewards --release
```

Add `seq = { std = "arrays" }` under `[dependencies]` in `pristine.toml`, run `pristine resolve .` and import `use seq::{filter, map};`. The [expense report](examples/expense-report/README.md) groups CSV and tab-separated amounts and checks totals. The [daily rewards](examples/daily-rewards/README.md) tests daily claims, request limits, retries and reconnects with injected times and saved snapshots.

[Reef patrol](examples/reef-patrol/README.md) moves two divers through a shared flow field with a fixed-step clock. [Treasure haul](examples/treasure-haul/README.md) shows how a chest award, XP, inventory and a retry receipt can commit together.

[Harbor ferry](examples/harbor-ferry/README.md) chooses a weighted route, handles late animation callbacks and localizes the arrival sign. [Reef relay](examples/reef-relay/README.md) reconciles two clients with server corrections after dropped or reordered input.

## Test, lint and fuzz

The [quality tools](docs/quality-tools.md) measure code size, cyclomatic complexity, nesting and parameter counts. Fuzz a project's pure properties or compare generated programs with development and release Luau. Failures include replay commands. Both tools support `--json=v1`.

```sh
pristine test examples/reef-relay/server --root-only --affected
pristine lint examples/daily-rewards
pristine fuzz examples/expense-report --seed 42 --runs 10
pristine fuzz --seed 20261204 --runs 1
pristine explore examples/treasure-haul --require-exhaustive
```

## Language and tools

- [Isolated Roblox tests](docs/quality-tools.md#test-roblox-services-in-isolation) — control time, players, input, saves and receipts in a test. Replay [task scheduling](docs/quality-tools.md#reproduce-timer-interleavings) or rerun [affected tests](docs/quality-tools.md#rerun-affected-tests).
- [Model exploration](docs/models.md) — check save and retry sequences, shrink failures and replay them in emitted Luau.
- [Two-client runner](docs/linked-runner.md) — exercise linked server and client modules with player-specific remote delivery and shutdown checks.
- [Release checks](docs/production-readiness.md) — reproduce the offline checks and run the Studio fixtures.
- [0.4.0 validation](docs/results-0.4.0.md) — release checks, evaluation controls and measured snapshot costs.
- [Language and API reference](docs/llm-reference.md) ([llms.txt](llms.txt)) — syntax, effects, builtins, package exports, engine APIs, remotes, Rojo linking and diagnostics.
- [Interactive native UI HUD](examples/native-ui/README.md) — build a styled, state-driven client HUD with `UiCore`, inline event closures, in-place `UIStroke` updates, and affine `Connection` cleanup.
- [Keyed client scoreboard](examples/keyed-ui/README.md) — keyed reactive reconciliation on `UiCore` with retryable mount handling.
- [Two-realm steering example](examples/dive-steering/README.md) — build a place where a client sends poses, the server checks collisions, and the same player receives a correction.

Install Lune 0.11.2 for `--backend lune`, Rojo 7 for place builds, or Z3 for contract verification. From a source checkout, [the Lune setup script](tools/setup-lune.sh) installs the pinned runner. The Roblox integration suite runs generated places under Lune with simulated services. For real RemoteEvents and a separate, optional DataStore recovery check, see [Studio integration checks](tools/studio/README.md).
