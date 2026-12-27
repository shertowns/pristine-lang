# Pristine

Pristine is a statically typed language that compiles to `--!strict` Luau for Roblox. The CLI can check a single `.pr` file, run its tests on a local reference interpreter or Lune, verify supported contracts with Z3, and link server and client packages into a Roblox place.

[Changelog](CHANGELOG.md) · [Validation and limits](docs/results-0.5.0.md)

## Try it

Version 0.5.0 is available as source.

For a source build, use Rust and a C toolchain from the repository root.

```sh
cargo build --locked --release -p pristine
export PATH="$PWD/target/release:$PATH"
pristine --version
```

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

With Lune installed, run `pristine test debit.pr --release` to test the optimized Luau output. For automation, use `pristine test debit.pr --json=v1 --root-only --fail-empty`. The [v1 CLI guide](docs/cli-v1.md) covers structured diagnostics, replay and proof outcomes. See the [complete language & API reference](docs/llm-reference.md) ([llms.txt](llms.txt)) and [bindings guide](crates/pristine/bindings/README.md#converting-geometry-in-a-luau-host).

## Standard library

The CLI includes 40 [bundled packages](std/README.md). List them or inspect a package’s source with the binary alone. Run the example commands from the source checkout.

```sh
pristine std
pristine std arrays
pristine run examples/expense-report demo
pristine test examples/daily-rewards --release
```

Add `seq = { std = "arrays" }` under `[dependencies]` in `pristine.toml`, run `pristine resolve .` and import `use seq::{filter, map};`. The [expense report](examples/expense-report/README.md) groups CSV and tab-separated amounts and checks totals. The [daily rewards](examples/daily-rewards/README.md) tests daily claims, request limits, retries and reconnects with injected times and saved snapshots.

[Reef patrol](examples/reef-patrol/README.md) moves two divers through a shared flow field with a fixed-step clock. [Treasure haul](examples/treasure-haul/README.md) shows how a chest award, XP, inventory and a retry receipt can commit together.

[Harbor ferry](examples/harbor-ferry/README.md) chooses a weighted route, handles late animation callbacks and localizes the arrival sign. [Reef relay](examples/reef-relay/README.md) reconciles two clients with server corrections after dropped or reordered input.

## Lint and fuzz

The [quality tools](docs/quality-tools.md) measure code size, cyclomatic complexity, nesting and parameter counts. Fuzz a project's pure properties or compare generated programs with development and release Luau. Failures include replay commands. Both tools support `--json=v1`.

```sh
pristine lint examples/daily-rewards
pristine fuzz examples/expense-report --seed 42 --runs 10
pristine fuzz --seed 20261204 --runs 1
pristine explore examples/treasure-haul --require-exhaustive
```

## Language and tools

- [Model exploration](docs/models.md) — check save and retry sequences, shrink failures and replay them in emitted Luau.
- [Two-client runner](docs/linked-runner.md) — exercise linked server and client modules with player-specific remote delivery and shutdown checks.
- [Release checks](docs/production-readiness.md) — reproduce the offline checks and run the Studio fixtures.
- [0.4.0 validation](docs/results-0.4.0.md) — release checks, evaluation controls and measured snapshot costs.
- [Complete language & API reference](docs/llm-reference.md) ([llms.txt](llms.txt)) — single context-window-sized specification covering all syntax, types, effects, builtins, `std/` libraries, unified Roblox Engine/Client/UI APIs, remotes, Rojo linking, contracts, CLI commands, and diagnostic codes.
- [Interactive native UI HUD](examples/native-ui/README.md) — build a styled, state-driven client HUD with `UiCore`, inline event closures, in-place `UIStroke` updates, and affine `Connection` cleanup.
- [Keyed client scoreboard](examples/keyed-ui/README.md) — keyed reactive reconciliation on `UiCore` with retryable mount handling.
- [Two-realm steering example](examples/dive-steering/README.md) — build a place where a client sends poses, the server checks collisions, and the same player receives a correction.

Install Lune 0.11.2 for `--backend lune`, Rojo 7 for place builds, or Z3 for contract verification. From a source checkout, [the Lune setup script](tools/setup-lune.sh) installs the pinned runner. The Roblox integration suite runs generated places under Lune with simulated services. For real RemoteEvents and a separate, optional DataStore recovery check, see [Studio integration checks](tools/studio/README.md).
