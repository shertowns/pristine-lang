# Contributing

## Verify and install

Download a [release archive](README.md#install) and compare its digest against [SHA256SUMS](../../releases/download/0.8.0/SHA256SUMS) using `sha256sum FILE`, `shasum -a 256 FILE` or PowerShell's `Get-FileHash FILE -Algorithm SHA256`. Extract the executable, add its directory to `PATH` and run `pristine --version`. Expect `pristine 0.8.0`. Linux requires glibc 2.34 or newer. The release archives carry no verified publisher signature.

## Build from source

Install Rust and a C toolchain, then run the release build from the repository root.

```sh
cargo build --locked --release -p pristine
```

The executable lands in `target/release`. Set `PRISTINE_API_DUMP_OFFLINE=1` to build against the [checked-in Roblox catalog](crates/pristine/bindings/README.md#choosing-a-catalog).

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
| Contract verification | Z3 on `PATH` or a solver executable in `PRISTINE_Z3` |
| Fetch the latest Roblox API dump (`--latest`, `PRISTINE_API_DUMP=latest`) | Python 3.9+ and network access |
| Load a local Studio API dump (`--dump FILE`, `PRISTINE_API_DUMP`) | None. Parsed in Rust |
| [Release checks](docs/production-readiness.md#reproduce-the-local-checks) | Python 3.12+, pinned Luau tools and the tools above |

The [Lune](tools/setup-lune.sh) and [Luau](tools/setup-luau-analyze.sh) setup scripts install into `tools/.bin`. Add that directory to `PATH` with `export PATH="$PWD/tools/.bin:$PATH"`. For CI, request [machine-readable reports](docs/cli-v1.md) with `--json=v1`.

### Luau analyzer

Pristine targets only Luau Solver V2. The `--!strict` directive sets the checking mode. Select the solver separately when running the pinned analyzer.

```sh
luau-analyze -j1 --mode=strict --fflags=LuauSolverV2=true FILE.luau
```

The pinned CLI does not supply Studio's Roblox types. New dual-realm projects (`pristine init --realm dual`) and the bundled example places set `Workspace.UseNewLuauTypeSolver` to `Enabled`. Existing projects keep their settings and should enable Solver V2 for generated Luau.

### Split packages

Keep one Rojo slot per package. In `build` and `emit-tree`, Pristine uses the size and line count of generated Luau to estimate how much work Solver V2 will do. For large packages, it groups whole functions into child ModuleScripts named `__Pristine_001`, `__Pristine_002` and so on. The package keeps its entry point, runtime state and initialization order.

Small modules and single-file `emit`, including its sourcemap, are unchanged. A single large function can still exceed the analyzer’s limits.

For `emit-tree`, use an explicit file `$path` or a directory with `init.luau` or `init.lua`. For an explicit file, Pristine adds optional child mappings to the Rojo project. In both layouts it checks the generated files’ checksums before updating or removing them as the package changes. Leave generated files and mappings untouched.
