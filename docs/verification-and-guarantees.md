# Verification, release check reports, and guarantees

Back to the [CLI and guide index](compiler-cli.md).

## Release integer check report

Run `pristine check-report FILE_OR_PROJECT` to list integer and binary64 arithmetic
checks emitted for a module. Add `--json` for an array of decisions. Each
row gives the function, source file, half-open byte span, operation, and
`retained` or `elided` status. An elided integer row includes the input and result
intervals and the spans of the entry type check, branch comparisons or checked
preconditions that justify the direct Luau operation. For example, in
`tests/fixtures/contracts/increment.pr` under the compiler crate, the true arm
of `x < 9007199254740991` admits a largest input of 9007199254740990 and
emits `(v_x + 1)`. The advisory-only increment retains its overflow check.

The analysis handles addition and subtraction of integer literals from a
by-value integer parameter with an emitted entry type guard. It follows
simple comparisons in either arm of an `if`. Verified entry preconditions
can contribute a bound when the function enforces them in release. An
advisory clause, cast, mutable place or alias supplies no evidence. Analysis
stops at intervening statements and does not carry branch facts through a
join. The reference interpreter continues to evaluate checked arithmetic.

Library users can call `Module::emit_with_check_report(target, optimize)` to
receive the generated source and its `Vec<release_checks::CheckSite>` in
one pass. In-memory compilation leaves the optional file path empty.

### Bounded binary64 arithmetic in Luau

The [easing example](../examples/easing.pr) includes two versions of linear interpolation. `lerp` accepts finite endpoints of either sign. Subtracting them can overflow. `lerpUI` checks endpoints in `[-16384, 16384]` and alpha in `[-2, 2]` at entry. Its difference is within `[-32768, 32768]`, and the scaled difference is within `[-65536, 65536]`. The emitter uses ordinary Luau subtraction, multiplication and addition for that function. Alpha can still overshoot. `smoothstep` accepts any finite input and obtains its tighter operand bounds from the body of `clamp01`.

The pass follows immutable scalar locals, comparison branches and direct calls to eligible pure scalar helpers. It takes entry bounds from emitted guards and computes inclusive binary64 endpoints for each operation in source order. Division requires a denominator interval entirely above or below zero. Unknown or overflowing operations keep their runtime checks. A successful runtime check itself establishes finiteness for the next operation. Mutable places, advisory clauses and native function declarations supply no bounds. The JSON report records `float_proof.left_range`, `right_range` and `result_range` for each binary64 check removed. The reference interpreter continues to check the arithmetic directly.

Use `pow[tail, 3.0] ?? 0.0` for a clamped cubic that should round like Luau's `math.pow`. Two multiplications can round differently. The checked power also accepts fractional exponents, for example `pow[level, 1.5]` when `level` is a `number`. Non-finite results take the failure path.

To time a million helper calls on the local Lune installation, run the commands below from the repository root. The [driver](../evaluation/easing/bench.luau) alternates stock Luau and generated code for six pairs and checks their accumulated results. The second run selects the bounded UI entry points. Frame timing requires measuring the calling game.

```sh
pristine check-report examples/easing.pr
pristine emit examples/easing.pr --optimize 2 -o target/easing.luau
tools/.bin/lune run evaluation/easing/bench.luau
tools/.bin/lune run evaluation/easing/bench.luau ../../target/easing bounded
```

### Binary64 contract verification

`pristine verify FILE --json` checks finite `number` inputs, measured numbers and interval aliases with Z3's IEEE-754 binary64 theory. Addition, subtraction, multiplication and division round to nearest with ties to even. Every reached arithmetic result must remain finite. Comparisons follow IEEE rules for signed zero. Direct interval constructors in `if let` and `??` select the success or fallback path using their inclusive representable endpoints.

A refutation includes the input model and the failing source span. The verifier decodes the solver's 64-bit input patterns and replays them in the reference interpreter. For example, the smallest positive subnormal, `5e-324`, multiplied by `0.5` rounds to zero. [Numeric fixtures](../crates/pristine/tests/fixtures/contracts/binary64)

Pure functions can accept plain records with scalar leaves and return records, nominal enum constructors and tuples. The verifier follows immutable bindings, record updates, projections and conditional returns. A computed number used in a refined constructor field must satisfy the field interval on every path reaching that constructor. An explicit interval cast in a failure context can instead take its fallback path. For finite operand intervals, the verifier can bound a binary64 product by its rounded corner products. A refutation must still replay in the reference interpreter. In the fighting example, full armor yields zero damage, and the diagnostic points to `Hit.Damage(taken)` with `f.hp` and `f.armor` in the input model. Returning `Hit.Blocked` for zero damage proves the control. [Fighting fixtures](../crates/pristine/tests/fixtures/contracts/aggregate)

Source `sin(x)` uses Rust's binary64 sine during replay and `math.sin` in emitted Luau. Its solver model is a deterministic function bounded by −1 and 1. If a candidate counterexample fails replay, the verifier excludes that input and abstract-output combination and tries up to two further models. A restricted search can produce a replayed refutation or an inconclusive outcome. For `sin(0.0) == 0.0`, it reports `unknown`. A package with `verify = true` rejects unknowns, timeouts and refutations. Signed native implementations remain a separate trust boundary and receive no numeric proof from their signature.

## Public guarantee summaries and version comparisons

`pristine guarantees FILE_OR_PROJECT` lists the root crate’s exported functions, their declared signatures, invocation effects, context, effective authority, preconditions and normal-return obligations. Use `--json` to save a versioned snapshot. The examples below work from the repository root.

```sh
versions=crates/pristine/tests/fixtures/contracts/versions
pristine guarantees "$versions/old" --json > old-public.json
pristine guarantee-diff old-public.json "$versions/new"
pristine guarantee-diff "$versions/old" "$versions/new" --json
```

Each side of `guarantee-diff OLD NEW` accepts a source file, project directory or saved `.json` snapshot. Project inputs use normal package resolution and compilation, including native review and mandatory verification. A successful comparison exits zero even when it reports an incompatibility. Consumers can inspect `compatibility` by function name. Invalid inputs and unknown snapshot formats fail the command.

Each clause carries its normalized source text, evidence and half-open byte span. Project files use logical paths through dependency aliases. For example, `ledger/src/lib.pr` identifies the package reached through the root’s `ledger` dependency. Positions appear in snapshots and are ignored by the diff. The JSON also includes resolved parameter and return types, including referenced record fields and refinement bounds. Checked-entry preconditions apply at function entry. Verified postconditions use the proof accepted during package compilation. A conditional proof names the callee and the exact clauses its wrapper checks on normal return from a direct verified call. Compiling that dependency as the root can therefore show advisory declarations for its ordinary export. An unverified declaration by itself supplies no execution evidence. The compiler currently emits no development-only assertion for ordinary advisory `requires` or `ensures` clauses.

Snapshots include the source definitions of helpers reached from public clauses, including through other helpers. Changing one of those definitions makes compatibility unestablished. Generic signatures also record whether the type argument must be a valid dense array element. Adding this restriction to a previously unconstrained parameter is incompatible because callers using `Option<T>` cease to compile. To compare two releases using these fields, generate each snapshot from its release sources with the updated compiler.

The summary also lists elided release integer checks with their entry, guard or checked-precondition premises. The separate `trusted_native` section names reviewed native bindings in the resolved graph and records each reviewed Luau module’s path and pinned SHA-256, together with a fingerprint of the linked native code. This inventory does not imply that each export calls every listed binding.

For changed linear `int` and `bool` clauses, the diff checks two implications using Z3. Every previously admitted input must satisfy the new preconditions. For those inputs, every typed normal return satisfying the new postconditions must satisfy the old ones. Arithmetic uses the language’s checked integer range and short-circuit evaluation. A reported witness is replayed against the clauses. A postcondition witness includes a hypothetical result permitted by the new contract. Termination and the actual result of a particular implementation are separate questions.

In the fixture, `restrict` rejects the formerly admitted input zero, `weaken` allows a return unequal to its input, and `equivalent` changes the integer lower bound from `result >= 0` to `result > -1`. The diff proves the last change compatible. Nonlinear products of variables, floating-point, mutable record contracts, opaque calls, changed callable interfaces, and solver timeouts can yield `unestablished`. A changed evidence source is reported even when the declaration is identical. The comparisons cover function contracts, not package-wide binary compatibility, native behavior, or Stage 4 publication counts.

### Proof-result cache

`pristine verify` and every command that compiles a package with `verify = true` reuse successful source-declaration proofs. Cached evidence assumes a trusted local build cache. By default the CLI uses `pristine/proofs` under an absolute `XDG_CACHE_HOME`, or under the user cache directory (`~/Library/Caches` on macOS, `~/.cache` on other Unix systems, `LOCALAPPDATA` on Windows). If no absolute user cache directory is available, verification runs cold. Set `PRISTINE_PROOF_CACHE` to a trusted local directory to isolate a run. An empty directory starts cold. Set it to `off` to bypass both reads and writes, or set `PRISTINE_PROOF_CACHE_TRACE=1` to print each lookup's hit or miss on stderr. Trace output shares stderr with failure diagnostics, including JSON diagnostics.

The key covers the target declaration, exact source bytes of packages processed so far, resolved package configuration and import paths, active checked-entry and checked-return boundaries, the compiler executable (including the verifier and embedded numeric/runtime model), and the Z3 executable, version and settings. `PRISTINE_Z3_TIMEOUT_MS` sets the positive per-query timeout in milliseconds (default 3000). Z3 also has a five-second process deadline. Changing either the timeout or compiler build selects a new key. Formatting and unrelated source edits can cause misses.

Only complete proved entries are reused. The compiler constructs diagnostics and conditional normal-return assumptions from the current module and still installs release checks. Cache I/O failures fall back to ordinary verification. Modules containing reviewed native implementations, named-predicate library queries, and effect checking run without proof-result reuse. For cold CI verification, run `PRISTINE_PROOF_CACHE=off pristine check PROJECT` on a verified package or `PRISTINE_PROOF_CACHE=off pristine verify INPUT` for declared contracts. Effect checks run afresh in both modes. Remote proof files remain deferred.

