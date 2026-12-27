# Changelog

## 0.6.0 · 2026-12-28

Pristine 0.6.0 adds 13 Roblox packages for player data, purchases, replication, input and UI. Test service failures offline, explore game state transitions and replay scheduling failures in Luau.

### Roblox packages

The compiler bundles [53 packages](std/README.md), including 13 under `roblox/`. Inspect any package and its tests with `pristine std NAME`.

- [Profiles and commerce](docs/roblox-profiles.md) support exclusive sessions, migration, autosave, release, purchase prompts, pass queries and receipt redelivery. A grant and its receipt share one confirmed update. [Leaderboards](std/README.md#server-persistence-and-purchases) submit server scores to an OrderedDataStore.
- [Replication](docs/roblox-replication.md) sends each player a versioned projection, coalesces updates and repairs missing state. [Prediction](docs/roblox-prediction.md) tracks pending inputs and reconciles them against server corrections.
- [Lifetimes](docs/roblox-lifecycle.md) own cleanup for connected players, characters, tagged instances and ECS entities. [Input actions](docs/roblox-input.md) support keyboard, gamepad and touch. [Reactive UI](docs/roblox-ui.md) adds responsive mounting, keyed lists and fading rows.

### Language and testing

- [Derive](docs/roblox-schemas.md) bounded encode, decode, restore, diff and patch functions from records. Use `json_decode_strict<T>` at storage and wire boundaries. Use `T: data` for generic atom payloads.
- [Provide](docs/quality-tools.md#test-roblox-services-in-isolation) a fresh clock, player list, input system, store or marketplace to a test. Simulate a lost save response or a receipt delivered before the player finishes loading.
- [Explore](docs/models.md) finite gameplay models or fuzz action sequences with a seed. Reports distinguish full exploration, cutoffs and samples. Reduce failures and replay the trace in release Luau.
- Use [seeded schedules](docs/quality-tools.md#reproduce-timer-interleavings) to reproduce timer races and [affected tests](docs/quality-tools.md#rerun-affected-tests) to skip unchanged passing cases. The [linked runner](docs/linked-runner.md) supports virtual service latency, player departure and rejoin, and deterministic delivery across two clients.
- An opt-in [Studio recovery check](tools/studio/README.md#session-and-purchase-recovery) exercises a disposable DataStore with a synthetic profile and lost save replies.
- Queued Luau scenarios can set `scheduleLimit` for up to 4,096 actions. Exceeding it still fails the test if a callback catches the error.
- Generated Luau preserves source positions in parallel workers and nested callbacks. Standalone modules omit unused UI helpers. Strict checks cover unused writebacks, multiline expressions, specialized JSON helpers and script placement.
- The compiler validates each reviewed Roblox declaration once and expands inherited bindings on demand. See the [build measurements](docs/results-0.6.0.md#build-measurements).
- Every command accepts `-h` and `--help`. Misplaced flags can no longer create projects, write lockfiles or become output filenames. Prefix a path that starts with a dash with `./`, as in `pristine check ./-demo` or `pristine emit game.pr -o ./-game.luau`.

### Upgrading from 0.5.0

- Build with `cargo build --locked --release -p pristine`. Use Lune 0.11.2 for emitted tests, Rojo 7 for place builds and Z3 for contract verification.
- Review your package realms and capabilities. The compiler checks dependency initializers that run at startup as well as reachable calls. Run `pristine resolve .` and review `pristine.lock` after adding a bundled dependency.
- Keep the client and server on compatible schema and simulation versions. Write explicit migrations for old data. Regenerate test, trace and scheduling replays when their compiler or source fingerprint changes.
- Read [validation and limits](docs/results-0.6.0.md) before deploying. Real product configuration, storage budgets, purchase capacity and independent-server recovery require testing in the destination experience.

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
