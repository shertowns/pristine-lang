# Checked source replay

From the repository root, run the replay with Elan or the pinned Lean 4.24.0 and Lake binaries on PATH. It also requires the offline Cargo cache, Python 3, and the repository’s Lune binary.

```sh
./formal/check-projection.py
```

To inspect a translation or run it independently, use

```sh
cargo run --offline -p pristine --example sequential -- formal/fixtures/projection.pr drain > /tmp/drain.json
(cd formal && lake build Pristine.Examples && lake env lean --run SequentialReplay.lean < /tmp/drain.json)
```

The example calls the production standalone compiler before walking its resolved AST. Version 1 JSON carries the declared invocation effects, authority, context, and nested kernel instructions. The translator requires equal invocation and authority sets and accepts reads, writes and yields declarations. The runner maps frame to the kernel's noYield guarantee. The source checker checks the broad Scope cleanup bound. The kernel checks each concrete token's destructor effect.

Supported entries are public, parameterless unit functions with closed Boolean and integer literals, integer addition and equality, assertions, tail-position statement branches, one plain scope and one live named token at a time. Scope construction initializes the kernel's implicit scope. A tail disposal of the named scope becomes the kernel's draining return. Token acquisition, direct disposal and transfer retain their source order. The resolved synchronous, fieldless destructor must be valid in frame context, declare at most one cleanup effect (reads or writes), and have an empty body or one literal Boolean assertion. Frame is the strongest source context guarantee. Version 1 omits destructor context, so translation rejects serial-only and no_yield-only destructors even in callers that could legally run them. Unsupported constructs, including overlapping local owners, non-tail scope disposal, helper calls and async cleanup, stop translation with a diagnostic. Both branch arms undergo translation. The executable kernel also has an abstract call instruction that this source translator does not produce.

The runner decides the existing kernel checking proposition and executes accepted programs using the kernel step function. A well-formed rejected program reports an unexecuted disposition. Invalid wire instructions raise decoding errors. For executed programs, release IDs are acquisition ordinals, assertion causes carry source byte offsets, and integer overflow carries its kernel cause. Replay flattens nested diagnostic attachments in encounter order.

The offline check compares final disposition and panic causes, Rust acquisition/release totals by resource class, and the Luau host's observed resource-class order against kernel release ordinals. The order cases use distinct resource classes so that a swapped release is visible. The script changes a source integer, recompiles all three paths and compares the resulting branch and cleanup outcomes. It also replays a standalone assertion without a task host, checks private and unsupported entries, and requires Lean to reject an under-budget wire program. The unwind control changes a frame-safe destructor to serial-only and requires the compiler to reject acquisition in the frame caller. These finite observations exercise the translation and backends. Compiler refinement, equivalence for all inputs, implicit scope authority accounting in Lean, and properties of the scheduler remain outside this comparison.
