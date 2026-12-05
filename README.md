# Pristine

Pristine is an experimental, statically typed language that compiles to Luau for Roblox. The CLI can check a single `.pr` file, run its tests on a local interpreter, verify supported contracts with Z3, and link server and client packages into a Roblox place.

## Try it

Build the source for tag `0.1.0` with Rust and a C toolchain. Run the following in the repository root.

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

Build the current checkout for features added after the `0.1.0` binary, including the client adapter, native client UI, native geometry and UI/enum defaults, public constants, writable module configs and factories, host decoders, public Luau ABI checks, binary byte search/ordering, binary64 formatting, and fixed-width bitwise operators. [Client integration](docs/roblox-integration.md#native-camera-subjects-and-authored-client-objects) · [Native UI](docs/roblox-integration.md#native-client-ui) · [Native geometry](crates/pristine/bindings/README.md#converting-geometry-in-a-luau-host) · [Typed constants](docs/language-design.md#typed-constants) · [Writable configs and factories](docs/host-interop.md#exporting-mutable-luau-config-tables) · [Public Luau ABI](docs/host-interop.md#checking-the-public-luau-abi) · [Host decoders](docs/host-interop.md#decoding-ordinary-luau-data) · [Numeric operations](docs/language-reference.md#numeric-expressions)

## Language and tools

- [Language and CLI guide](docs/compiler-cli.md) — CLI commands, package manifests, guide index, and runnable examples. Start with the [language reference](docs/language-reference.md#source-subset).
- [Language design](docs/language-design.md) — why snapshots preserve earlier values, how task cancellation interacts with engine calls, and which contracts the verifier can prove.
- [Two-realm steering example](examples/dive-steering/README.md) — build a place where a client sends poses, the server checks collisions, and the same player receives a correction.
- [Live sync with Rojo](docs/roblox-integration.md#live-sync-into-an-existing-studio-place) — build the current source checkout and use `pristine emit-tree` to update linked scripts in an existing Studio place.
- [Interactive native UI HUD](examples/native-ui/README.md) — build a styled, state-driven client HUD with `std/ui`, inline event closures, in-place `UIStroke` updates, and affine `Connection` cleanup.
- [Use an existing Luau library](docs/host-interop.md#using-an-initialized-luau-library) — bind a server or client library during game startup. The [ProfileStore example](examples/profile-store-interop/README.md) keeps the existing key, profile object and save layout.
- [Acceptance tests](docs/acceptance-tests.md) — commands to reproduce the release checks or run a single case. The [formal model](formal/README.md) lists the Lean theorems and their assumptions.

Install Lune 0.11.2 for `--backend lune`, Rojo 7 for place builds, or Z3 for contract verification. From a source checkout, [the Lune setup script](tools/setup-lune.sh) installs the pinned runner. The Roblox integration suite runs generated places under Lune with simulated services. Live Studio and production DataStore behavior need separate validation.
