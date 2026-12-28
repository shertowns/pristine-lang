# Pristine

Pristine compiles statically typed game code to `--!strict` Luau for Roblox. Test game rules locally, call Roblox APIs with checked types and build a place with Rojo.

[0.7.0 release](../../releases/tag/0.7.0) · [Changelog](CHANGELOG.md) · [Examples](examples/README.md) · [Language reference](docs/llm-reference.md) · [llms.txt](llms.txt)

## Install

The downloads below are for **0.7.0**. Build from source to try the [0.8.0 changes](CHANGELOG.md#080--unreleased).

| System | x86-64 | ARM64 |
|---|---|---|
| Linux | [tar.gz](../../releases/download/0.7.0/pristine-0.7.0-x86_64-unknown-linux-gnu.tar.gz) | [tar.gz](../../releases/download/0.7.0/pristine-0.7.0-aarch64-unknown-linux-gnu.tar.gz) |
| macOS | [tar.gz](../../releases/download/0.7.0/pristine-0.7.0-x86_64-apple-darwin.tar.gz) | [tar.gz](../../releases/download/0.7.0/pristine-0.7.0-aarch64-apple-darwin.tar.gz) |
| Windows | [ZIP](../../releases/download/0.7.0/pristine-0.7.0-x86_64-pc-windows-msvc.zip) | [ZIP](../../releases/download/0.7.0/pristine-0.7.0-aarch64-pc-windows-msvc.zip) |

Compare your archive with [SHA256SUMS](../../releases/download/0.7.0/SHA256SUMS) using `sha256sum FILE`, `shasum -a 256 FILE` or PowerShell’s `Get-FileHash FILE -Algorithm SHA256`. Extract the executable, add its directory to `PATH` and run `pristine --version`. Expect `pristine 0.7.0`. Linux requires glibc 2.34 or newer. The builds have no verified publisher signature.

To build from source, install Rust and a C toolchain, then run `cargo build --locked --release -p pristine`. The executable lands in `target/release`. Set `PRISTINE_API_DUMP_OFFLINE=1` to build with the checked-in Roblox catalog.

## Write a function

Save this function and its test as `debit.pr`.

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

`run` prints `0`. The compiler runs these tests locally. With Lune installed, `pristine test debit.pr --release` runs them on optimized Luau.

## Roblox API bindings

The CLI includes an offline snapshot of Studio’s Full API dump. Inspect a method or generate a Luau module without opening Studio.

```sh
pristine bindings stats
pristine bindings inspect Model GetBoundingBox call
pristine bindings luau > RobloxAPI.luau
```

`GetBoundingBox` returns `(CFrame, Vector3)`. To call it from Pristine, declare `io(roblox)` and the required effects. Add `"roblox"` to your package’s capabilities. See [native calls](crates/pristine/bindings/README.md#native-calls-from-pristine) and [catalog selection](crates/pristine/bindings/README.md#choosing-a-catalog).

## Start a Roblox project

With Rojo 7 on `PATH`, create a project with a server, a client and a shared `Ping` remote. These commands use Bash or Zsh.

```sh
pristine init harbor --realm dual
pristine check harbor/server --client harbor/client --rojo harbor/default.project.json
for realm in shared server client; do
  pristine test "harbor/$realm" --root-only --fail-empty
done
pristine build harbor/server --client harbor/client \
  --rojo harbor/default.project.json --release -o harbor/game.rbxlx
```

Expect one passing test per package. Open `harbor/game.rbxlx` in Studio and commit each package's `pristine.lock` with its source. See [input actions](docs/roblox-input.md) and [reactive UI](docs/roblox-ui.md) to add controls and a HUD.

## Standard library

Run `pristine std` to list all [53 bundled packages](std/README.md) or `pristine std roblox/profile` to read one package’s source and tests.

| Roblox system | Guide |
|---|---|
| Save data, migrations, purchases, leaderboards | [Schemas](docs/roblox-schemas.md), [profiles & commerce](docs/roblox-profiles.md), [leaderboards](std/README.md#server-persistence-and-purchases) |
| Player, character and tagged instance cleanup | [Lifetimes & entities](docs/roblox-lifecycle.md) |
| Multiplayer state sync & prediction | [Replication](docs/roblox-replication.md), [prediction](docs/roblox-prediction.md) |
| Controls & HUDs | [Input](docs/roblox-input.md), [reactive UI](docs/roblox-ui.md) |

## Test, lint and fuzz

From the repository root, try [property tests](docs/quality-tools.md) or [model exploration](docs/models.md).

```sh
pristine test examples/daily-rewards --root-only --fail-empty
pristine lint examples/daily-rewards
pristine fuzz examples/expense-report --seed 42 --runs 10
pristine explore examples/treasure-haul --require-exhaustive
```

## Tool setup

| Task | Additional tools |
|---|---|
| Place builds and [Studio checks](tools/studio/README.md) | Rojo 7 |
| Emitted Luau tests and the [linked runner](docs/linked-runner.md) | Lune 0.11.2 |
| Contract verification | Z3 on `PATH`. In 0.8.0, `PRISTINE_Z3` can select an executable |
| Fetch the latest Roblox API dump | Python 3.9+ |
| Load a local Studio dump | Built into 0.8.0. The 0.7.0 release requires Python 3.9+ |
| [Release checks](docs/production-readiness.md#reproduce-the-local-checks) | Python 3.12+, pinned Luau tools and the tools above |

The [Lune](tools/setup-lune.sh) and [Luau](tools/setup-luau-analyze.sh) setup scripts install into `tools/.bin`. Add it to `PATH` with `export PATH="$PWD/tools/.bin:$PATH"`. For CI, request [machine-readable reports](docs/cli-v1.md) with `--json=v1`.
