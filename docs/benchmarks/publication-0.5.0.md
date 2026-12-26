# Publishing an unchanged inventory

**Keep the release optimization.** Updating a sibling field now traverses two edges at both 100 and 2,000 entries. The old update visited 302 and 6,002 edges respectively. No unchanged entries were traversed in either optimized run. In a linked two-client simulation with 100 items, median request time fell 52.5% and 52.3% in two sessions. No control had a p95 regression above 5% in both sessions.

The emitter recognizes string-keyed maps of integers and plain records with scalar fields (numbers, booleans, unit, strings or bytes). Construction, decoding and worker transfer seal records. The runtime checks the private brand and frozen root. Local map builders are frozen on escape. Mutable roots, arrays, nested containers and ineligible records retain recursive isolation. [Regression tests](../../crates/pristine/tests/fixtures/transactions/publication.luau) cover old versions, receipts from observers, rollback, changed entries, size, iteration, untrusted host values and decoded maps. One account update remains one publication.

## Reproduction

Follow the [benchmark commands](../../tools/benchmarks/README.md#paired-publication-measurement) with matched builds and alternate execution order between samples.
