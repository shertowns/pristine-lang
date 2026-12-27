# Changelog

## 0.5.0 · 2026-12-27

Pristine 0.5.0 bundles 40 standard packages and adds linting, seeded fuzzing and replayable two-client tests. Start with `pristine std` to list the packages or `pristine std inventory` to read a package’s source and tests.

### What changed

- **[Standard library](std/README.md)** — Build game systems with fixed-step simulation, ECS, pathfinding, combat, projectiles, inventory, loot, progression, persistence helpers, client prediction and UI layout. General-purpose packages cover collections, CSV, formatting, statistics and more. Bundled dependencies resolve offline.
- **[Lint and fuzz](docs/quality-tools.md)** — Measure file and function LOC, cyclomatic complexity, nesting and parameter counts. Run seeded property tests or compare generated programs across the interpreter and six Luau configurations. Both commands support `--json=v1`.
- **[Linked testing](docs/linked-runner.md)** — Delay, drop, duplicate and reorder messages in scripted scenarios. Replay checks the inputs and identifies the first divergent event. Linked clients wait for required RemoteEvents before initialization.
- **[DataStore recovery](tools/studio/README.md)** — Use `Engine.datastoreGetFresh` to confirm a write without the read cache. Updates preserve metadata and user IDs across retries. A failed transform assertion stays visible to the caller.
- **[Contract verification](docs/cli-v1.md#guarded-updates-and-collection-witnesses)** — Verify more guarded writes and collection transitions with text and tuple keys. The frozen corpus now has 10 proofs, 6 reproduced counterexamples and 2 explicit unknowns for maps of records.
- **Compiler fixes** — Preserve evaluation order, isolate retained snapshots and align JSON handling between backends. Split large Luau expressions to stay within register and capture limits. Correct type inference for matches on inlined enum constructors.
- **[Snapshot performance](../../blob/0.5.0/docs/benchmarks/publication-0.5.0.md)** — Reuse eligible immutable string-keyed maps when a sibling field changes. Median request latency fell by over 52% in two local, matched 100-entry Lune benchmark sessions.

### Build from source

This release is source-only. Download the source archive for tag `0.5.0` and run the following from the extracted directory with Rust and a C toolchain.

```sh
cargo build --locked --release -p pristine
./target/release/pristine --version
```

On Windows the executable is `target\release\pristine.exe`.

### Upgrading from 0.4.0

- For a source build, check out tag `0.5.0` and run `cargo build --locked --release -p pristine`. Install a C toolchain alongside Rust. Use Lune to execute Luau, Rojo to build places and Z3 to verify contracts.
- Add a bundled dependency such as `seq = { std = "arrays" }` under `[dependencies]`. Run `pristine resolve .`, review the lockfile changes and commit `pristine.lock`.
- Try [treasure haul](examples/treasure-haul/README.md) for retry-safe rewards or [reef relay](examples/reef-relay/README.md) for two-client prediction and reconciliation. The examples and Studio fixtures are in the source archive.

### Validation and limits

All 495 workspace tests passed in both debug and release. The installed CLI passed 11,664,000 differential comparisons across 500 seeds. All 182 emitted Luau sources passed strict analysis and compiled at three optimization levels.

Studio checks covered real RemoteEvents and DataStore recovery in a disposable experience. Recovery used two module instances in one Studio process. Validate independent servers, service limits and migrations in staging before launching a live economy.

[Validation report](../../blob/0.5.0/docs/results-0.5.0.md) · [Full diff from 0.4.0](../../compare/0.4.0...0.5.0)
