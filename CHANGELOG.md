# Changelog

## Unreleased

- Generate typed Pristine and Luau bindings from the complete Roblox Studio Full API dump. The compiler checks inherited members, property access, methods, signals, callbacks and every enum family. Native calls require `io(roblox)`.
- Inspect the selected snapshot with `pristine bindings stats`. Use `--latest` or `--dump FILE` for binding commands, or set `PRISTINE_API_DUMP` for the compiler. `pristine bindings generate --reviewed` preserves the previous adapter catalog.
- Fix verified HTTPS downloads on Python installations with an empty default CA store. Builds warn when falling back to checked-in bindings. [Generation and offline use](crates/pristine/bindings/README.md)

## 0.6.0 · 2026-12-28

Pristine 0.6.0 adds 13 Roblox packages for player data, purchases, replication, input and UI. Test service failures offline, explore game state transitions and replay scheduling failures in Luau.

### Install

Choose the archive for your operating system and CPU from the 0.6.0 release. Download `SHA256SUMS` alongside it.

| System | x86-64 | ARM64 |
|---|---|---|
| Linux | `pristine-0.6.0-x86_64-unknown-linux-gnu.tar.gz` | `pristine-0.6.0-aarch64-unknown-linux-gnu.tar.gz` |
| macOS | `pristine-0.6.0-x86_64-apple-darwin.tar.gz` | `pristine-0.6.0-aarch64-apple-darwin.tar.gz` |
| Windows | `pristine-0.6.0-x86_64-pc-windows-msvc.zip` | `pristine-0.6.0-aarch64-pc-windows-msvc.zip` |

Compare the SHA-256 digest with the line for your download before extracting. On Linux and macOS, use `shasum -a 256 FILE` or `sha256sum FILE`, then `tar -xzf FILE`. On Windows, use `Get-FileHash FILE -Algorithm SHA256` and `Expand-Archive FILE -DestinationPath bin`. Replace `FILE` with the downloaded archive name.

Run `./pristine --version` or `.\bin\pristine.exe --version` and expect `pristine 0.6.0`. Add the executable directory to `PATH` to run `pristine` from other projects. The executables have no verified publisher signature. macOS uses ad hoc signing.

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

- For a source build, check out tag `0.6.0` and run `env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine` with Rust and a C toolchain. Use Lune 0.11.2 for emitted tests, Rojo 7 for place builds and Z3 for contract verification.
- The bundled sources for `ecs`, `leases` and `netcode` changed. If any appear in `pristine.lock`, run `pristine resolve .` in each affected project. Review the updated `source_sha256` entries, check with `pristine resolve . --offline` and commit the lockfile. The offline check alone keeps the old hashes and reports a mismatch.
- Review your package realms and capabilities. The compiler checks dependency initializers that run at startup as well as reachable calls.
- Keep the client and server on compatible schema and simulation versions. Write explicit migrations for old data. Regenerate test, trace and scheduling replays when their compiler or source fingerprint changes.

### Validation and limits

All 627 workspace tests passed in both debug and release. The installed compiler passed 23,328,000 differential comparisons across 1,000 seeds. All 214 emitted Luau sources passed strict analysis and compiled at three optimization levels.

Studio checks covered DataStore recovery with two modules in one process. Test real purchases, storage budgets, migrations and recovery across independent servers in the destination experience. Review [receipt decisions](docs/roblox-profiles.md#receipt-decisions) before enabling a live economy.

[Validation report](docs/results-0.6.0.md) · [Full diff from 0.5.0](../../compare/0.5.0...0.6.0)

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

[0.5.0 release and upgrade guide](../../releases/tag/0.5.0) · [Validation report](../../blob/0.5.0/docs/results-0.5.0.md) · [Full diff from 0.4.0](../../compare/0.4.0...0.5.0)
