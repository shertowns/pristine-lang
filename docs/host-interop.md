# Luau host interop, ABI, configs, and decoders

Back to the [CLI and guide index](compiler-cli.md).

## Using an initialized Luau library

A server or client game script can pass an existing library instance to a linked Pristine package. Its root `native-review.json` pins the package's Pristine interface and Luau adapters. Add a `host_library` entry to that package's review, naming the instance, its realm and the capability each native operation requires. For ProfileStore the entry is `{"name":"ProfileStore","realm":"server","capability":"datastore"}`. Every native function in that adapter must declare `io(datastore)`. A client UI adapter can instead declare the `writes` capability. The checker propagates the declared effects and authority to callers. [Complete server review](../examples/profile-store-interop/native-review.json)

Use `pristine build` or `pristine emit-tree` with the game's Rojo layout. When a realm contains an injected adapter, requiring the generated root returns a binder. The game script that already initializes its libraries calls it once. A successful bind runs dependency initializers, the root initializer and then `start`, and returns the ordinary exported functions.

```luau
local root = game:GetService("ServerStorage"):WaitForChild("Profiles")
local profiles = require(root)["$bindHost"]({ProfileStore = existingStore})
local session = profiles.open_profile("Player_42")
profiles.close_profile(session)
```

Supply a plain table with exactly the reviewed names. Each value may be a library table with methods and a metatable. The binder snapshots the name-to-object mapping and keeps each object's identity. Invalid inputs can be corrected before startup. Once initialization begins, the binder rejects further calls. A startup panic drains app-owned work and resources before propagating the failure.

The adapter receives the supplied object as the first argument of each native operation. Its module factory has no access to that object at load time. Application code calls typed functions. A callback parameter can accept a zero-argument, nonyielding Pristine function returning `bool` or unit. The native operation must cover its effects and latent authority. The acquisition bridge can pair a borrowed opaque handle with an affine resource delivered through a oneshot. The adapter supplies the resource's release operation and receives a cancellation predicate valid across a yielding library call. The ProfileStore example passes that predicate into `StartSessionAsync` and disconnects its listener on release or external session loss. [Checked interface](../examples/profile-store-interop/src/lib.pr) · [Reviewed adapter](../examples/profile-store-interop/adapter.luau)

The game owns library loading, version selection and the behavior of the supplied object. Pin the external package in the game's lockfile. Pristine checks the adapter interface and pins its implementation. `pristine guarantees` identifies this trust boundary. For UI migration, the game can supply a small table containing its existing reactive state and the library operations the adapter needs. [Linked Charm example](../crates/pristine/tests/fixtures/host_libraries/game.client.luau)

A reviewed server adapter can also acquire host closures for one session. The ability example snapshots two numeric callbacks behind a sealed handle, revokes both when the lease closes, and detects attempted yields during synchronous reentry. [AbilityContext integration](../examples/ability-context/README.md)

### Returning one observation from a native call

Use a record result when several host reads belong to one nonyielding call.

```pristine
record Observation { hp: number, floor: number }
native fn observe() -> Observation uses writes;

pub fn margin() -> number uses writes {
    let sample = observe()
    sample.hp - sample.floor
}
```

In a linked adapter, return an ordinary Luau table such as `{ hp = 12.5, floor = 3 }`. Pristine calls the adapter once, reads the required source-named fields, and copies them into a frozen typed record before the caller resumes. Extra keys are ignored. A missing field, a metatable, or an invalid value such as an infinite `hp` raises `invalid native result`. The reviewed adapter is responsible for taking both readings without yielding. The example uses the injected library’s `writes` capability.

Result fields can be booleans, strings, bytes, finite numeric types, or nested plain records. The record schema must be nonrecursive. For standalone modules, declare `pub decoder decodeObservation: Observation;` and call it from the host with the sampled table. It returns a typed snapshot on success or `nil` for malformed data. [Linked observation test](../crates/pristine/tests/fixtures/adapters/observation.pr) · [Host decoder syntax](#decoding-ordinary-luau-data)


## Checking the public Luau ABI

`pristine host-abi FILE_OR_PROJECT` prints a versioned JSON description of the root module’s authored public functions, constants, configs, factories and decoders. Use it when maintaining a Luau wrapper or a roblox-ts declaration. For example, compare the first manifest with the wrapper, check it into your project, and run the second command in CI.

```sh
module=crates/pristine/tests/fixtures/host_abi/hold.pr
pristine host-abi "$module" > hold.abi.json
pristine host-abi "$module" --check hold.abi.json
```

`--check` exits zero on a match. It exits nonzero and names the changed exports or definitions on drift, including additions. Whitespace and JSON object-key order are ignored. Project type names use the realm, root package and dependency route. Standalone files use their basename. Moving a checkout preserves its manifest.

Look up a name in `exports`, then follow each `ref` into `definitions`. For `held(hold: Hold) -> Array<Find>`, the row definition is at `definitions[exports.held.result.item.ref]`. Each field gives its Pristine `name`, actual Luau `key` and `type`. The definition’s suffix identifies which boundary produced it.

| Boundary | What the host sees |
| --- | --- |
| Ordinary function | A checked `Find` row has frozen fields such as `f_asset` and a runtime brand. An ordinary array result is dense and one-based. Its producer may return a frozen snapshot or an unfrozen table. A read-only array type works for consumers of either. |
| Mutable factory | Each call creates fresh, writable tables with keys such as `asset`. An absent optional field is omitted. Supported Roblox datatypes materialize as native values, preserving shared leaf identity within a single call. |
| Module config | The host reads a writable value directly by name. Its layout and per-materialization native leaf identity follow factory rules. The manifest records `kind: "config"` and `initialization: "module"`. |
| Decoder | The parameter describes the accepted raw shape, with source field names. Invalid input returns `nil`. Successful record and collection results are checked snapshots. |
| Record constant | The exported value is a frozen table with source field names. The manifest tracks its type and layout. |

`brand: "module-instance"` requires the relevant runtime registry. Loading a standalone module twice creates separate registries. A JSON definition identifies a type for tooling and cannot manufacture a branded value. For a linked root that expects injected libraries, `binding` names the required inputs to `$bindHost`. The `exports` inventory covers authored names. The runtime supplies its own reserved `$` helpers.

A function with `returns: "failure-pair"` returns two Luau values, `true, payload` on success or `false, nil` on ordinary failure. An optional result instead uses `nil` for `None`. Nested options can wrap the payload to distinguish `Some(None)` from `None`.

The comparison reads compiler manifests. A handwritten `.d.ts` still needs its initial review, and edits made solely in TypeScript require a TypeScript-side check. A declaration generator can consume the same JSON. [Executable boundary fixture](../crates/pristine/tests/fixtures/host_abi/hold.pr) · [Luau consumer](../crates/pristine/tests/fixtures/host_abi/driver.luau)

## Exporting mutable Luau config tables

`pub config ENGINE_CONFIG = defaults;` runs the producer once when the module constructs its host API. Two scripts requiring the same ModuleScript in the same realm see the same catalog, including edits made by either script. A separately loaded module or realm gets its own catalog. A linked root with injected libraries constructs its API during `$bindHost`.

```pristine
record EngineDefinition { steeringSpeed: number }
record Engines { unequipped: EngineDefinition, assets: Map<string,EngineDefinition> }

fn defaults() -> Engines {
    Engines { unequipped: EngineDefinition { steeringSpeed: 40.0 }, assets: Map() }
}
pub factory newEngineConfig = defaults;
pub config ENGINE_CONFIG = defaults;
```

```luau
local config = require(engineModule).ENGINE_CONFIG
config.assets.TestEngine = {steeringSpeed = 65}
assert(require(engineModule).ENGINE_CONFIG.assets.TestEngine.steeringSpeed == 65)
assert(require(engineModule).newEngineConfig().assets.TestEngine == nil)
config.assets.TestEngine = nil
```

Records use their source field names. Arrays use one-based indices. Maps support string, byte-string, integer and boolean keys. These shapes may nest and must be nonrecursive. Numeric, string and boolean leaves retain their values. `Vector3`, `CFrame` and `Color3` leaves become native datatypes. For example, a producer can set `fallbackSize: Engine.vector(4, 1, 1)` and `fallbackColor: Engine.rgb(112, 128, 121)`. Standalone Lune hosts supply the corresponding constructors in the module environment. [Geometry and color conversions](../crates/pristine/bindings/README.md#converting-geometry-in-a-luau-host)

Both declarations take a pure nongeneric local source function with no parameters. Pristine callers read authored defaults through that function. Only host callers can access the shared writable export. Each call to the optional factory creates fresh tables throughout the result. Public record constants export frozen defaults. Within a single materialization of a factory or module config, reusing the same constructed native value (such as `let c = Engine.rgb(1, 2, 3)` across multiple fields, nested records, optional fields, arrays or maps) converts it once so host `rawequal` and raw table keys match. Separately constructed equal values and separate factory calls produce independent native values, while every record, array and map table stays fresh. [Two-consumer example](../crates/pristine/tests/fixtures/host_config/driver.luau) · [Native leaf identity tests](../crates/pristine/tests/factory_identity.rs)

Factories can also supply native Roblox property values for UI and particles.

| Pristine expression | Luau factory result |
|---|---|
| `Engine.vector2(0.17, 0.11)` | A `Vector2` suitable for `GuiObject.AnchorPoint` |
| `Engine.udim(0.5, 0)`, `Engine.udim2(1, -8, 0, 24)` | A `UDim` for `UICorner.CornerRadius` and a `UDim2` for `GuiObject.Size` |
| `Enum.EasingStyle.Quad`, `Enum.EasingDirection.Out`, `[Enum.KeyCode.W]` | Native enum items of the declared families, including items inside arrays |
| `Enum.Material.ForceField`, `Enum.Material.Neon`, `Enum.Material.SmoothPlastic` | Native `Material` items for `BasePart.Material` |
| `Enum.HighlightDepthMode.Occluded` | A `HighlightDepthMode` item for `Highlight.DepthMode` |
| `Enum.TextXAlignment.Center`, `Enum.TextXAlignment.Left` | Native `TextXAlignment` items for `TextLabel.TextXAlignment` |
| `Enum.ApplyStrokeMode.Border`, `Enum.BorderStrokePosition.Inner` | Native `ApplyStrokeMode` and `BorderStrokePosition` items for `UIStroke` properties |
| `Engine.font(family, Enum.FontWeight.Bold, Enum.FontStyle.Italic)` | A `Font` for `TextLabel.FontFace`, with the supplied family URI, weight, and style |
| `Engine.numberKeypoint(time, value, envelope)`, `Engine.numberSequence(points)` | A `NumberSequenceKeypoint` or a `NumberSequence` suitable for `ParticleEmitter.Size` |

Dimension offsets are signed 32-bit integers. Vector2 components and dimension scales must fit the finite binary32 range. Each of the ten enum families in the table has its own checked type. The [pinned item catalog](../crates/pristine/bindings/enum_items.txt) lists all accepted spellings. Particle curves accept 2–20 keypoints with nondecreasing times, finite values, and nonnegative envelopes. After binary32 rounding the endpoint times must be exactly zero and one.

Run the [factory fixture](../examples/native-ui-defaults/defaults.pr) and its [property-assignment smoke test](../examples/native-ui-defaults/smoke.luau) from the repository root.

```sh
cargo run --locked -p pristine -- emit examples/native-ui-defaults/defaults.pr -o /tmp/ui-defaults.luau
tools/.bin/lune run examples/native-ui-defaults/smoke.luau /tmp/ui-defaults.luau
```

A record field of type `Option<T>` lets a writable row omit a key. For example, one schedule can contain both coin days and token days.

```pristine
record Reward { kind: string, coins: Option<int>, tokens: Option<int> }
fn rewardDays() -> Array<Reward> {
    [
        Reward { kind: "coins", coins: Some(5), tokens: None },
        Reward { kind: "tokens", coins: None, tokens: Some(1) }
    ]
}
pub factory newSchedule = rewardDays;
```

`api.newSchedule()` returns `{{kind="coins", coins=5}, {kind="tokens", tokens=1}}`. Each call creates a fresh array and fresh rows. `None` omits the field, and `Some(value)` materializes its payload, including `false`, zero, and mutable copies of nested tables. The producer chooses which fields go with each `kind`. Optional fields accept one option layer around any supported required field type. Factory roots, array elements, and map values must have a required type.

## Decoding ordinary Luau data

Declare a public host decoder in the root module to import saved data or other ordinary Luau values. The exported function returns a typed snapshot on success and `nil` for malformed input.

```pristine
record DailyRewards { claimedCount: int, lastClaimDay: int }
pub decoder decodeDaily: DailyRewards;
pub decoder decodeNames: Array<string>;
pub decoder decodeInventory: Map<string,int>;
pub const MAX_TREASURE_STACKS: int = 2000
pub decoder decodeLegacyCounts: Map<bytes,int> max_entries MAX_TREASURE_STACKS;
pub fn count(d: DailyRewards) -> int { d.claimedCount }
```

In Luau, `api.count(assert(api.decodeDaily({claimedCount=1, lastClaimDay=20000})))` returns `1`. Record decoding reads required fields by their source names and ignores extra fields. Arrays require exactly the integer keys from 1 through their length. Records, arrays and dictionaries accept ordinary tables without metatables. The decoder copies nested data before freezing it. Decoder schemas must be nonrecursive. Supported leaf types are booleans, UTF-8 strings, byte strings, finite numbers, checked numeric refinements, measured numbers, and exact integers. Application rules such as a seven-day claim limit belong in Pristine, after decoding. [Reward example and rejection cases](../crates/pristine/tests/fixtures/decoders/daily.luau)

Each dictionary accepts up to 2000 entries by default. A top-level map can set its inclusive limit with a decimal literal or an `int`, `i32`, or `u32` constant in the range `0..=4294967295`. A limit of zero accepts only an empty dictionary. To share the cap across packages, export the constant from its defining package, import it with `use config::MAX_TREASURE_STACKS;`, and use the imported name after `max_entries`. The compiler embeds its value in the decoder. Nested maps each use the default limit. The decoder checks the key set and count before copying values. A malformed key or value rejects the whole dictionary.

Use `Map<string,T>` for UTF-8 keys and `Map<bytes,T>` for arbitrary Luau string keys, including legacy identifiers containing invalid UTF-8. Both preserve embedded NULs and compare keys by their exact bytes. For example, `api.decodeInventory({Pearl=3})` returns a frozen Pristine map that can be passed directly to a function expecting `Map<string,int>`.
