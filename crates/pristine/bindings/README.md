# Stage 2 Roblox binding catalog

Generate the reviewed catalog or inspect a single operation offline.

```sh
cargo run --locked --offline -- bindings generate
cargo run --locked --offline -- bindings inspect DataStore UpdateAsync call
cargo run --locked --offline -- bindings inspect AudioPlayer IsPlaying write
cargo test --locked --offline -p pristine --lib bindings::tests
cargo test --locked --offline -p pristine --test bindings
```

The catalog carries raw Studio parameter names and types alongside the checked signatures. Each overload lists every required argument and its ordered returns. The timeout overload requires finite, strictly positive seconds. A timeout produces an optional handle. Clone produces an optional owned handle. A native wrapper must check dynamic receiver classes, filter protected traversal results, and enforce ownership and protected-object restrictions for clones. The internal native WaitForChild helper validates the timeout before dispatch and applies the adapter’s handle predicate to both receiver and result. [Instance.WaitForChild](https://create.roblox.com/docs/reference/engine/classes/Instance#WaitForChild) and [Instance.Clone](https://create.roblox.com/docs/reference/engine/classes/Instance#Clone)

GlobalDataStore declares UpdateAsync and DataStore inherits it. A native call can yield and throw. The version-pinned store adapter handles engine errors, validates and copies stored values, and keeps raw key-info handles internal. Its transform receives the current value and key information on each attempt. A nil return cancels the write. A successful transform can also return user IDs and metadata. Pristine requires a pure, no-yield transform for retry safety. Optional tuple slots accommodate nil or absent results. [GlobalDataStore.UpdateAsync](https://create.roblox.com/docs/reference/engine/classes/GlobalDataStore#UpdateAsync) and [Creator Hub data stores](https://create.roblox.com/docs/cloud-services/data-stores)

AudioPlayer.IsPlaying has public read security and engine-only write security. The catalog preserves the dump's exact write label. Object.ClassName also denies writes through its ReadOnly tag. Instance.Name supplies a writable control. [AudioPlayer.IsPlaying](https://create.roblox.com/docs/reference/engine/classes/AudioPlayer#IsPlaying) and [Object.ClassName](https://create.roblox.com/docs/reference/engine/classes/Object#ClassName)

## Pin and reproduction

Studio for Windows 64-bit build `0.749.0.7491426`, deployment `version-7f4fdf0456f844a4`, was identified by Roblox's live channel response. The full API dump has SHA-256 `87d2254558b271f700130cceaf05d77486a7821c6b1c5504997eaa0253bbb50d`. The offline build embeds six class headers and the complete selected member records. [Roblox build endpoint](https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE) and [pinned official dump](https://setup.rbxcdn.com/version-7f4fdf0456f844a4-API-Dump.json)

```sh
curl -fsSL https://setup.rbxcdn.com/version-7f4fdf0456f844a4-API-Dump.json -o /tmp/pristine-api.json
python3 crates/pristine/bindings/extract.py /tmp/pristine-api.json --check
```

To review a new deployment, update the upstream identity in the extractor, reproduce the excerpt, check the selected member records and inheritance against the documentation, and update the review and its digest in the compiler. Every build of the catalog checks both input digests.

## Compiler interface and native admission

`pristine::bindings::lookup(receiver, member, access)` returns a reviewed description. Access is one of `call`, `read`, or `write`. Unknown classes and members fail lookup. `Binding::contract()` and `Callback::contract()` return the compiler's shared effect and context types. Callback authority contributes to the call's authority bound. `Binding::check_ordinary(realm)` checks static wrapper eligibility, including property security and the adapter requirement inherited by every operation on a protected receiver.

Raw members are internal to native implementations. A package name, an effect annotation, or a scalar Luau extern signature supplies no native authority. Using a datastore row requires a separately reviewed and pinned native store adapter. The catalog does not implement native dependency admission or expose raw calls as Pristine source functions.

## Validation scope

The offline Lune suite calls mock Instances and a mock store through the generated catalog. It covers timeout and clone nils, successful handles, input arity, rejected writes, successful scalar reads and writes, retried transforms and cancellation. The Rust suite checks metadata integrity, unknown members, inheritance, contexts and protected receivers.

Targeted Studio Edit-mode probes on temporary, unparented Folders found the existing child with a positive 0.02-second timeout, returned nil on timeout, and raised an error for zero even with an existing child. Clone returned nil with Archivable disabled and a distinct tree with it enabled. Play-mode client/server coverage and property-security validation under ordinary script identity remain separate. For UpdateAsync, use an explicitly authorized test universe and isolated key, exercise contention from independent servers, and capture the callback arguments and returned tuple. The offline suite makes no Studio or live DataStore calls.
