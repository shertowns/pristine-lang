# Pristine

Pristine is a statically typed language that compiles to `--!strict` Luau for Roblox. The CLI can check a single `.pr` file, run its tests on a local reference interpreter or Lune, verify supported contracts with Z3, and link server and client packages into a Roblox place.

[Downloads](../../releases/tag/0.6.0) · [Changelog](CHANGELOG.md) · [All examples](examples/README.md) · [Validation and limits](docs/results-0.6.0.md)

## Try it

Choose a Linux, Windows or macOS build for x86-64 or ARM64. Follow the [installation steps](CHANGELOG.md#install) to check the download and run the compiler.

To build from source, run these commands from the repository root with Rust and a C toolchain. The build script uses Python 3.9 or newer to refresh the Roblox bindings from Studio LIVE. If the refresh fails, the build warns and uses the [checked-in catalogs](crates/pristine/bindings/README.md#choosing-a-catalog). Set `PRISTINE_API_DUMP_OFFLINE=1` to skip the refresh. The shell examples use Bash or Zsh.

```sh
cargo build --locked --release -p pristine
export PATH="$PWD/target/release:$PATH"
pristine --version
pristine init --help
```

Check for `pristine 0.6.0`. Each command accepts `--help` or `-h`. For a file or directory name that starts with a dash, use an explicit path such as `./-demo`.

The compiler alone can [run your first function](#write-a-function), test game rules and explore finite models. See [tool setup](#tool-setup) for Luau, Studio builds and verification.

## Start a Roblox project

Run these commands in a directory where you want to create a new `harbor` folder. The dual template creates a shared `Ping` remote, a server listener, a client sender and a Rojo project. It starts without a game screen.

```sh
pristine init harbor --realm dual
pristine check harbor/server --client harbor/client --rojo harbor/default.project.json
for realm in shared server client; do
  pristine test "harbor/$realm" --root-only --fail-empty
done
pristine build harbor/server --client harbor/client \
  --rojo harbor/default.project.json --release -o harbor/game.rbxlx
```

Expect one passing test in each package. Open `harbor/game.rbxlx` in Studio. Edit `shared/src/lib.pr` for the protocol, `server/src/lib.pr` for authority and `client/src/lib.pr` for input and UI. Commit each package's `pristine.lock` with its source. See [input actions](docs/roblox-input.md) and [reactive UI](docs/roblox-ui.md) for client controls and a HUD.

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

## Roblox API bindings

The current source build generates [native Roblox bindings](crates/pristine/bindings/README.md) from Studio's Full API dump. Use `Roblox.Part`, `Roblox.getService("Lighting")` and `Enum.Material.Neon` directly in Pristine. Trusted packages declare the `roblox` capability and use `io(roblox)` for native access. The reviewed `Engine` adapters remain available for narrower permissions and reference tests.

```sh
pristine bindings stats
pristine bindings inspect Model GetBoundingBox call
pristine bindings luau --latest > RobloxAPI.luau
PRISTINE_API_DUMP=latest pristine check harbor/server
```

Online Cargo builds refresh the catalogs when the build script runs. The installed CLI uses its embedded snapshot by default. To select a newer API without rebuilding, set `PRISTINE_API_DUMP` to `latest` or to a local dump path. See [choosing a catalog](crates/pristine/bindings/README.md#choosing-a-catalog) for offline builds and TLS configuration.

## Standard library

The CLI includes 53 [bundled packages](std/README.md). The 13 under `roblox/` cover Roblox services and the protocols shared by clients and servers. The other 40 provide portable game rules, data structures and utilities. Run `pristine std NAME` to inspect source and tests without a checkout.

| Building a Roblox system | Start here |
|---|---|
| Save data and developer products | [Schemas and migrations](docs/roblox-schemas.md), [server profiles and receipt decisions](docs/roblox-profiles.md), [ordered scores](std/README.md#server-persistence-and-purchases) |
| Player, character and tagged instance cleanup | [Lifetimes and entities](docs/roblox-lifecycle.md) |
| Multiplayer synchronization | [Owner-specific snapshots and patches](docs/roblox-replication.md), [input prediction and correction](docs/roblox-prediction.md) |
| Controls and screens | [Keyboard, controller and touch](docs/roblox-input.md), [reactive HUDs](docs/roblox-ui.md) |

Run these commands from the repository root. The release test uses Lune.

```sh
pristine std
pristine std roblox/profile
pristine std arrays
pristine run examples/expense-report demo
pristine test examples/daily-rewards --release
```

Add `seq = { std = "arrays" }` under `[dependencies]` in `pristine.toml`, run `pristine resolve .` and import `use seq::{filter, map};`. The [expense report](examples/expense-report/README.md) groups CSV and tab-separated amounts and checks totals. The [daily rewards](examples/daily-rewards/README.md) tests daily claims, request limits, retries and reconnects with injected times and saved snapshots.

See the [example index](examples/README.md) for pathfinding, inventory, two-client prediction, UI, collision checks and map validation.

## Test, lint and fuzz

The [quality tools](docs/quality-tools.md) measure code size, cyclomatic complexity, nesting and parameter counts. Fuzz a project's pure properties or compare generated programs with development and release Luau. The compiler comparison uses Lune. Failures include replay commands. Both tools support `--json=v1`.

```sh
pristine test examples/reef-relay/server --root-only --affected
pristine lint examples/daily-rewards
pristine fuzz examples/expense-report --seed 42 --runs 10
pristine fuzz --seed 20261204 --runs 1
pristine explore examples/treasure-haul --require-exhaustive
```

## Tool setup

| Task | Additional tools |
|---|---|
| Build a place with `pristine build` | Rojo 7 on `PATH`. Open the resulting `.rbxlx` in Roblox Studio. |
| Run emitted code, compare backends or run linked scenarios | Lune 0.11.2. Run [`tools/setup-lune.sh`](tools/setup-lune.sh) from the repository root. |
| Verify contracts with `pristine verify` | Z3 on `PATH`. |
| Run the full repository checks | The tools above, Python 3.10+ and the [pinned Luau analyzer and bytecode compiler](tools/setup-luau-analyze.sh). See [release checks](docs/production-readiness.md#reproduce-the-local-checks). |

Both setup scripts install into `tools/.bin`. After installation, run `export PATH="$PWD/tools/.bin:$PATH"` from the repository root. See [Studio integration checks](tools/studio/README.md) for real RemoteEvents and the separate, optional DataStore recovery test.

## Language and tools

- [Isolated Roblox tests](docs/quality-tools.md#test-roblox-services-in-isolation) — control time, players, input, saves and receipts in a test. Replay [task scheduling](docs/quality-tools.md#reproduce-timer-interleavings) or rerun [affected tests](docs/quality-tools.md#rerun-affected-tests).
- [Model exploration](docs/models.md) — check save and retry sequences, shrink failures and replay them in emitted Luau.
- [Two-client runner](docs/linked-runner.md) — exercise linked server and client modules with player-specific remote delivery and shutdown checks.
- [0.6.0 validation](docs/results-0.6.0.md) — game scenarios, Studio coverage, performance and deployment limits.
- [Language and API reference](docs/llm-reference.md) ([llms.txt](llms.txt)) — syntax, effects, builtins, package exports, engine APIs, remotes, Rojo linking and diagnostics.
