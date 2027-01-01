# Contributing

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
| Emitted Luau (`run`, `test`, generated `fuzz`, `--release`, `--confirm-r-engine` and native Roblox code) | r-engine 0.41.0 via `tools/setup-r-engine.sh`, `PRISTINE_R_ENGINE` or `PATH` |
| [Linked runner](docs/linked-runner.md), direct low-level compiler tests and explicit `--backend lune` / `--confirm-lune` compatibility | Lune 0.11.2 via `tools/setup-lune.sh`, `PRISTINE_LUNE` or `PATH` |
| Contract verification | Z3 on `PATH` or a solver executable in `PRISTINE_Z3` |
| Fetch the latest Roblox API dump (`--latest`, `PRISTINE_API_DUMP=latest`) | Python 3.9+ and network access |
| Load a local Studio API dump (`--dump FILE`, `PRISTINE_API_DUMP`) | None. Parsed in Rust |
| [Release checks](docs/production-readiness.md#reproduce-the-local-checks) | Python 3.12+, pinned Luau tools and the tools above |

The [r-engine](tools/setup-r-engine.sh), [Lune](tools/setup-lune.sh) and [Luau](tools/setup-luau-analyze.sh) setup scripts install into `tools/.bin`. Pinned prebuilt `r-engine` 0.41.0 archives cover macOS arm64, Linux x86_64 and Windows x86_64. On other hosts, supply `r-engine` via `PRISTINE_R_ENGINE` or `PATH`. Add `tools/.bin` to `PATH` with `export PATH="$PWD/tools/.bin:$PATH"`. In a source checkout, `pristine` checks `PRISTINE_R_ENGINE` or `PRISTINE_LUNE`, then `tools/.bin`, then `PATH`. For CI, request [machine-readable reports](docs/cli-v1.md) with `--json=v1`.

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
