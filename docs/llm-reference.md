# Pristine Complete Language & API Reference

Dense, authoritative reference for writing, checking, and building Pristine code targeting Roblox Luau (`--!strict`).

---

## 1. Hard Rules & Common Pitfalls (Not Rust / Not Luau / Not TS)

| Rule | Do This | Never Do This |
| --- | --- | --- |
| No `return` keyword | Block's trailing expression is its return value (`if c { 1 } else { 2 }`). Use `try expr` for early `Result::Err` return. | `return x` |
| No `while` / `loop` / recursion | Finite loops: `for x in arr`, `for i in range(a, b)`, `for (k, v) in map`, `for x in rx`, `for (k, v) in om.drain()`. Functions may call later declarations, never recursively. | `while cond {}`, self/mutual recursion |
| No `%` operator | `mod[a, b] ?? 0` and `div_floor[a, b] ?? 0` (bracket calls handle `fails`). | `a % b` |
| No implicit numeric casts | `int` (±(2⁵³−1)), `u32`, `i32`, `number` (finite f64) never coerce. Convert `int -> number` with `n / 1` (exact `int / int -> number`) or `number -> int` with `floor[x] ?? 0`, `round[x] ?? 0`, `trunc[x] ?? 0`. | Passing `int` to `number` param |
| Explicit `inout` at call sites | `fn inc(x: inout int)` called as `inc(inout count)` on a `var` binding. | `inc(count)` |
| Roblox property writes | `h.Prop` to read (`uses reads`), `h.setProp(v)` to write (`uses writes`). | `h.Prop = v` |
| No general lambdas | Inline closures ONLY in `atom.update(\|x\| e)`, `set.filter(\|x\| e)`, `view.on_click(\|\| { ... })` / `on_hover(\|b\| { ... })` / `on_press(\|b\| { ... })` / `on_input(\|\| { ... })` / `on_text_change(\|s\| { ... })` / `on_submit(\|b\| { ... })`, `view.keyed_rows(xs, \|x\| k, \|x\| v)`, `surface.mount_state(a, \|s\| v)`, `Sig.connect(\|...\| { ... })`. Elsewhere pass named functions. | `let f = \|x\| x + 1` |
| Affine resources | `Connection`, `Scope`, `TaskScope`, `Sender`, `Receiver`, `OneshotSender`, `OneshotReceiver`, `OwnedInstance`, `resource`, `resource record` must be consumed exactly once (`dispose`, `close`, `join`, `scope.own`, `parent_to`, `move`). | Ignoring/copying a resource or `let _ = conn` |
| Exhaustive `match` | Match every variant of `Option` (`Some(x)`, `None`), `Result` (`Ok(x)`, `Err(e)`), `Outcome` (`Done(x)`, `Cancelled`, `Panicked(p)`), or local `enum` (`E.Var(a)`). No catch-all `_ =>` arm; `_` is only a payload binder (`Ok(_)`). | `_ => default` |
| Snapshot values | Records, arrays, maps, and sets have value/snapshot semantics. Copying `let old = cur` never aliases later mutations to `cur`. Use `atom<T>` or `Deque<T>` for shared mutable state. | Assuming shared references on records |
| Trailing semicolons | Optional after statements and `const`. Required after `use`, `mod`, `type`, `signal`, `scene`, `asset`, `config`, `factory`, `decoder`, `native ... fn`, and `match ...;` in statement position. | Forgetting `;` on `use`/`mod`/`type` |

---

## 2. Syntax & Grammar

### Lexical Rules & Keywords
- Line comments: `// ...` (no block comments).
- Strings: `"..."` UTF-8 (escapes: `\\`, `\"`, `\n`, `\r`, `\t`, `\0`); equality is exact UTF-8 byte comparison.
- Numbers: decimal `42`, hex `0xff` (default `int`, inferred as `u32`/`i32`/`number` from context); floats require `.` or `e`/`E` (`0.5`, `1e-3`, finite `number`).
- Reserved keywords (cannot be identifiers): `record`, `enum`, `match`, `fn`, `pub`, `const`, `if`, `else`, `let`, `inout`, `var`, `option`, `uses`, `fails`, `test`, `assert`, `true`, `false`, `int`, `bool`, `string`, `number`, `u32`, `i32`.
- Contextual keywords: `mod` (top-level `mod name;` vs expression `mod[a, b]`), `use`, `type`, `trait`, `impl`, `signal`, `resource`, `opaque`, `remote`, `serve`, `scene`, `asset`, `config`, `factory`, `decoder`, `native`, `client`, `wait`, `net`, `property`, `requires`, `ensures`, `in`, `authority`, `where`, `for`, `range`, `break`, `continue`, `sync`, `race`, `branch`, `defer`, `deinit`, `async`, `close`, `join`, `dispose`, `move`, `spawn`, `detach`, `try`, `Some`, `None`, `Ok`, `Err`.

### Top-Level Declarations
```pristine
use dep::symbol;                         // import function, const, type, or remote from dependency
use "hyphen-dep"::symbol;                // quoted alias for hyphenated dependency name
mod submodule;                           // inline submodule.pr or submodule/mod.pr (multi-file crate)

pub const LIMIT: int = 100               // scalar or nested record literal only; pub exports frozen Luau value
pub type Alias = OtherType;              // or generic: pub type Boxed<T> = Option<T>;
pub type Health = number where 0 <= self && self <= 1000;  // refinement type (lower <= self && self <= upper)

record Point { x: int, y: int }          // nominal value record (private fields outside crate unless wire/const)
opaque record Handle {}                  // zero-field opaque nominal handle (for native/client wrappers)
resource record Session { conn: Connection, id: int } // affine record containing owned handles
enum Hit { Blocked, Damage(amount: int) } // nominal tagged union

pub trait Scorer { fn score(int) -> int uses reads in no_yield; } // single-method callable trait
signal OnScored: fn(int) -> () uses reads, writes in no_yield;    // package-private no_yield signal

resource Lease(id: int) { deinit uses writes { release(id) } }               // sync RAII resource
resource AsyncLease(id: int) { async close uses io(datastore) { end(id) } }  // async TaskScope resource
opaque resource Token { deinit {} }                                          // native-acquired resource

pub fn f<T>(a: T, b: inout int) -> int uses reads, writes in no_yield authority(reads, writes)
    requires b >= 0
    ensures result >= old(b)
{
    b = b + 1
    b
}

test "unit test" { assert 1 + 1 == 2 }
property "commutativity" (a: int, b: int) { assert a + b == b + a } // pure only; generated cases
```

### Statements & Expressions
- **Bindings**: `let x = e`, `let x: T = e`, `var x = e`, `var x: T = e`, `let _ = e` (discard non-affine result), `let Rec { a, b: alias } = owned_rec` (unpack `resource record`).
- **Assignment**: `x = e`, `rec.field = e`, `m[k] = v`, `arr[i] = v` (only on `var` or `inout` places; `arr[i] = v` traps `R0001` if out of bounds).
- **Conditionals**:
  - Expression: `if cond { a } else if cond2 { b } else { c }` (all branches same type; `else` required in value position).
  - Statement: `if cond { ... }` or `if cond { ... } else if cond2 { ... }` (trailing `else` optional in statement position).
  - Failure guard: `if let v = failable[x] { use(v) } else { fallback }`.
- **Match**: `match val { E.A(x) => expr, E.B => { stmts; expr } }` (comma optional after block `{ ... }` arms; multiple `_` binders allowed like `E.Hit(_, _)`). Add `;` after `match ... { ... };` in non-tail statement position.
- **Record construction & spread**: `Point { x: 1, y }`, leading spread `Point { ..base, x: 2 }`, trailing spread `Point { x: 2, ..base }`.
- **Enum construction**: `Hit.Blocked`, `Hit.Damage(10)`, `Some(v)`, `None`, `Ok(v)`, `Err(e)`.
- **Tuples & Arrays**: `(a, b)` (≥2 elements; index with `t.0`, `t.1`), `[a, b, c]`.
- **Loops**: `for x in arr { ... }`, `for i in range(start, end) { ... }` (`start..end`, 0 iterations if `start >= end`), `for (k, v) in map { ... }` (scalar, `Player`, or payload-free `enum` keys), `for item in rx { ... }` (channel receiver; requires `yields`), `for (k, item) in owner_map.drain() { ... }`. Supports `break` and `continue`.
- **Trait implementation**: `impl Scorer { score = my_fn }`.
- **Operator precedence** (lowest → highest, left-associative):
  1. `??` (fallback for `fails` expression, min prec only)
  2. `||`
  3. `&&`
  4. `==`, `!=`
  5. `<`, `<=`, `>`, `>=`
  6. `|` (bitwise OR on `u32`/`i32`)
  7. `^` (bitwise XOR on `u32`/`i32`)
  8. `&` (bitwise AND on `u32`/`i32`)
  9. `<<`, `>>` (shifts on `u32`/`i32`; RHS is `int` in `0..31`; arithmetic `>>` on `i32`, logical on `u32`)
  10. `+`, `-`
  11. `*`, `/` (note: `int / int -> number`, finite checked; `u32`/`i32` wrap on `+`, `-`, `*`)
  12. Prefix: `!`, `-`, `~` (bitwise NOT on `u32`/`i32`), `try` (propagates `Result::Err`)
  13. Postfix: `.field`, `.method(args)`, `(args)`, `[args]` (bracket call / map lookup / `opt[]` extract)

---

## 3. Types, Numerics, Units & Refinements

- **Scalars**: `bool`, `int` (exact integer in `[-9007199254740991, 9007199254740991]`, overflow raises `R0001`), `u32` (wrapping 0..2³²−1), `i32` (wrapping −2³¹..2³¹−1), `number` (finite binary64, NaN/±Inf raises `R0001`), `string` (UTF-8), `bytes` (raw opaque binary, hex `0x...` in CLI; supports `==`, `!=`, `<`, `<=`, `>`, `>=`), `()` (unit).
- **Measured units**: `number<studs>`, `number<s>`, `number<studs / s>`, `number<studs / s^2>` — checked dimensionally across `+`, `-`, `*`, `/`.
- **Refinements**: `type Health = number where 0 <= self && self <= 1000;` (also inline on record fields and params). Construct/check via bracket call `Health[x] ?? 0` (`uses fails`). Reading a refined value into `number` widens automatically; `inout` stays invariant.
- **Containers**: `Array<T>` (dense non-nullable elements; no `Array<Option<T>>`), `Map<K, V>` (`K` = `string`, `bytes`, `int`, `u32`, `i32`, `bool`, `Player`, payload-free `enum`, or tuples/records of key components; `Map` can store `Option<T>` and distinguishes absent key vs present `None`), `Set<T>` (immutable value set over map-key types), `Deque<T>` (mutable ring-buffer handle), `atom<T>` (shared mutable cell), `OwnerMap<K, V>` (affine map of owned resources).
- **Callables**: `fn(A, B) -> R uses ... in ... authority(...)`. Cannot declare `uses fails` directly as a first-class callable.
- **Generics**: Single type parameter `fn f<T>(x: T) -> T` or bounded `fn f<F: Trait>(cb: F)`. Monomorphized/checked cleanly; dense generic params reject `Option`.
- **Assets**: `ImageAsset`, `SoundAsset`, `MeshAsset`.
- **Roblox value types**: `Color3`, `Vector2`, `Vector3`, `CFrame`, `UDim`, `UDim2`, `Font`, `NumberSequenceKeypoint`, `NumberSequence`, `SpatialHit`, plus the 18 `Enum` types (see §6).
- **Roblox handle types**: `Instance`, `Folder`, `AudioPlayer`, `Model`, `Player`, `OwnedInstance` (affine clone owner), plus typed world handles `BasePart`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, `PointLight`, `SpotLight`, `SurfaceLight`, `ParticleEmitter` (shadowed automatically if `std/client` aliases are imported), `UiBuilder`, `UiView`, `UiSurface`.
- **Realm & task types**: `AppScope`, `Scope`, `TaskScope`, `TaskScope<io(...)>`, `Connection`, `Spawner<...>`, `Sender<T>`, `Receiver<T>`, `OneshotSender<T>`, `OneshotReceiver<T>`, `Completion<T>`, `Outcome<T>`, `Admission<T>`, `Panic`.

---

## 4. Effects, Call Contexts, Authority & Realms

- **All 12 effects / manifest capabilities**:
  - Core: `reads`, `writes`, `yields`, `fails`, `awaits`
  - I/O groups (written `io(group)` in source, `"group"` in `pristine.toml` `capabilities`): `analytics`, `datastore`, `http`, `messaging`, `marketplace`, `remotes`, `entropy`
- **Call contexts** (`in <ctx>`, ordered strictest → loosest):
  - `frame`: non-yielding, frame-safe (default for pure functions and `uses fails`-only functions).
  - `no_yield`: cannot suspend (`yields`/`awaits` forbidden).
  - `serial`: may suspend (default for effectful functions).
- **Authority**: `authority(...)` publishes the upper bound on transitive + latent (callback/registered) effects. Without `authority(...)`, the compiler computes it from the body. Every crate checks its functions and tests against `capabilities = [...]` in `pristine.toml` (omitted `capabilities` defaults to `["fails"]`).
- **Realms**: `shared` (default), `server`, `client`, `plugin`. `server` and `client` may depend on `shared`; cross-realm dependencies are rejected.

---

## 5. Built-in Operations, Containers & Concurrency

### Failable Bracket Primitives (`uses fails`; handle with `??`, `if let`, or `option { ... }`)
| Call | Signature | Failure condition |
| --- | --- | --- |
| `div_floor[a, b]` | `(int, int) -> int` | `b == 0` or overflow |
| `mod[a, b]` | `(int, int) -> int` | `b == 0` (floored remainder, same sign as `b`) |
| `checked_mul[a, b]` | `(number, number) -> number` | non-finite result |
| `pow[a, b]` | `(number, number) -> number` | non-finite result (e.g. `(-1)^0.5`) |
| `sqrt[x]`, `ln[x]`, `log10[x]`, `exp[x]` | `(number) -> number` | domain error (`x < 0` / `x <= 0`) or non-finite |
| `asin[x]`, `acos[x]`, `tan[x]`, `deg[x]` | `(number) -> number` | `\|x\| > 1` or non-finite |
| `lerp[a, b, t]` | `(number, number, number) -> number` | non-finite result (`a + (b - a) * t`) |
| `floor[x]`, `round[x]`, `trunc[x]` | `(number) -> int` | outside safe `int` range |
| `parse_number[s]` | `(string) -> number` | invalid decimal/scientific syntax or non-finite |
| `format_fixed[x, digits]` | `(number, int) -> string` | `digits` outside `0..=17` or non-finite |
| `number_text[x]` | `(number) -> string` | non-finite |
| `RefinedType[x]` | `(number) -> RefinedType` | `x` outside declared `where` bounds |
| `m[k]` | `(Map<K, V>, K) -> V` | key absent |
| `arr[i]` | `(Array<T>, int) -> T` | 0-based `i < 0` or `i >= arr.len()` |
| `opt[]` | `(Option<T>) -> T` | `None` |
| `failable_fn[args]` | bracket call to `fn ... uses fails` | callee fails |

- Speculative handling: `expr ?? fallback`, `if let v = expr { ... } else { ... }`, `option { ... }` (converts `fails` block to `Option<T>`). No outer mutable places or irreversible effects may be mutated inside speculative failure expressions.

### Pure Math, Word, String & Bytes Builtins (`in frame`)
- **Math & word conversions**: `abs(x)`, `sign(x)`, `min(a, b)`, `max(a, b)`, `clamp(x, lo, hi)` (overloaded on `int` or `number`), `sin(x)`, `cos(x)`, `atan(x)`, `atan2(y, x)`, `rad(x)`, `pi() -> number`, `low_u32(int) -> u32`, `u32_to_int(u32) -> int`, `low_i32(int) -> i32`, `i32_to_int(i32) -> int`.
- **`string`**: `concat(a, b)`, `ascii_upper(s)`, `ascii_lower(s)`, `ascii_alnum(s)`, `byte_len(s) -> int`, `truncate_bytes(s, max_bytes)` (UTF-8 boundary safe), `int_text(n)`, `bool_text(b)`, `str_contains(haystack, needle) -> bool`, `starts_with(s, prefix) -> bool`, `ends_with(s, suffix) -> bool`, `str_trim(s)`, `str_slice(s, start, end)` (0-based UTF-8-safe byte range), `str_split(s, sep) -> Array<string>` (literal sep; `""` splits chars), `str_replace(s, from, to)` (literal), `str_join(parts: Array<string>, sep) -> string`.
- **`bytes` & JSON (`in frame`)**: `as_bytes(s)`, `bytes_concat(a, b)`, `bytes_len(b)`, `bytes_contains(haystack, needle)`, `ascii_lower(b)`, `bytes_trim(b)`; `json_encode(val) -> string`, `json_decode<T>(s: string) -> Result<T, string>` (scalars, `Refined`, `Option`, `Array`, `Map<string, V>`, plain records/enums; canonical sorted keys; ignores unknown extra record fields).

### Containers & Shared State
- **`Array<T>`** (0-based, snapshot values): `arr.len() -> int`, `arr.get(i) -> Option<T>`, `arr[i]` (`uses fails`), `arr.set(i, v) -> Option<Array<T>>`, `arr[i] = v` (on `var`/`inout`), `arr.push(v)`, `arr.concat(other)`, `arr.slice(start, end)`, `arr.sort()` (scalars), `arr.sort_by(cmp)` (stable sort with `cmp: fn(T, T) -> int`, pure/`reads`).
- **`Map<K, V>`**: `let m: Map<K, V> = Map.new()` (or `Map()`), pure reads `m.len() -> int`, `m.contains(k) -> bool`, `m[k]` (`uses fails`), mutable place writes `m[k] = v` / `m.set(k, v)` and `m.remove(k)` (on `var`/`inout`), `for (k, v) in m` (scalar, `Player`, or payload-free `enum` keys).
- **`Set`**: `let s: Set<T> = Set.new()`, pure value methods: `s.contains(v) -> bool`, `s.insert(v) -> Set<T>`, `s.remove(v) -> Set<T>`, `s.remove_all(other) -> Set<T>`, `s.filter(|x| pred) -> Set<T>`.
- **`Deque`**: `let q: Deque<T> = Deque.new()` (`uses writes`), `q.len() -> int` (`reads`), `q.toArray() -> Array<T>` (`reads`), `q.get(i) -> Option<T>` (`reads`, 0-based), `q.append(v)` (`writes`), `q.replace(i, v) -> bool` (`writes`), `q.popFront() -> Option<T>` (`writes`).
- **`atom<T>`**: `let a = atom(init)` or `atom<T>(init)` (`writes`), `a.get() -> T` (`reads`), `a.set(v)` (`writes`), `a.update(|cur| next)` or `a.update(pure_inout_fn)` (`writes`), `a.transact(transition_fn [, req]) -> Result<R, E>` (`writes`; `transition_fn` is a pure concrete `fn(inout T [, Q]) -> Result<R, E>`; commits atomically on `Ok`, discards draft on `Err` or panic).
- **`OwnerMap<K, V>`**: `let om: OwnerMap<K, V> = OwnerMap.new()` (`writes`), `om.contains(k) -> bool`, `om.insert(k, v)` / `om.remove(k)` / `for (k, v) in om.drain() { ... }` (affine resource map).

### Concurrency, Scopes, Channels & Profiling
- **Scopes & resources**:
  - `let s = Scope.new()` (sync owners, disposed LIFO via `dispose(s)` or lexical exit).
  - `let t = TaskScope.new()` or `TaskScope<io(datastore)>.new()` (async owners & tasks; drain with `join(t)` or cancel+drain with `close(t)`).
  - Transfer: `s.own(handle)`, `let next = move handle`, `dispose(handle)` (sync), `close(handle)` (async).
  - Scoped cleanup: `defer { ... }` and `resource { deinit { ... } }`.
- **Structured concurrency**:
  - `let (a, b) = sync { expr1 } { expr2 }` (or wrapped `sync { { expr1 } { expr2 } }` — NO commas between arms; runs arms concurrently, returns results in source order).
  - `let winner = race { expr1 } { expr2 }` (first finished wins; tie-breaks by source order; cancels & drains losers).
  - `branch { ... }` (structured child branch inside a task scope).
  - `sleep(seconds)` (`uses yields`, rejects negative/non-finite).
  - `profile.scope("label", expr)` (MicroProfiler marker).
- **Channels & oneshots**:
  - `let (tx, rx) = channel<T>()` (`tx: Sender<T>` is copyable, `rx: Receiver<T>` is affine) / `let (tx, rx) = oneshot<T>()` (both `OneshotSender<T>` and `OneshotReceiver<T>` are affine).
  - Bind/execute endpoint ops directly as statements (`let res = tx.send(v)`, `tx.send(v);`, `let item = rx.receive()`, `let rem = rx.finish()`, `dispose(tx)`), NOT nested inside `match tx.send(...)`.
  - `rx.receive() -> Option<T>` (`writes, yields`) reads without closing; ALWAYS consume `rx` with `rx.finish()` (or pass `rx` to a consuming helper/arm). `rx.finish()` returns drained items (`Receiver<T>`) or `Option<T>` (`OneshotReceiver<T>`). `for item in rx { ... }` iterates until closed (`writes, yields`).
- **AppScope & Spawners** (in linked realm `fn init(app: AppScope)`):
  - `let sp = scope.spawner()`, `match spawn(owner) { ... } { Ok(completion) => ..., Err(work) => dispose(work) }`, `match detach(owner) { ... } { Ok(_) => ..., Err(work) => dispose(work) }`.
  - `completion.await() -> Outcome<T>` (`uses awaits`; variants `Done(v)`, `Cancelled`, `Panicked(p)`).
  - `game.bind_to_close(|| { ... }) -> Result<(), ()>` (registers shutdown hook).
- **Signals**: `signal Tick: fn(int) -> () uses reads, writes in no_yield;`, `let c = Tick.connect(handler)` (or `Tick.connect(|n| { ... })`, optional second arg `scope`), `Tick.emit(42)`.

---

## 6. Roblox Engine, Spatial, Enums, Dump-Driven Properties & UI

### Pure Datatype & Geometry Constructors (`Engine.*`, pure / `in frame`)
- **UI & Color**: `Engine.rgb(r: int, g: int, b: int) -> Color3` (`0..=255`), `Engine.vector2(x: number, y: number) -> Vector2`, `Engine.udim(scale: number, offset: int) -> UDim`, `Engine.udim2(xs: number, xo: int, ys: number, yo: int) -> UDim2`, `Engine.font(family: string, weight: FontWeight, style: FontStyle) -> Font`.
- **Particles**: `Engine.numberKeypoint(time: number, value: number, envelope: number) -> NumberSequenceKeypoint`, `Engine.numberSequence(points: Array<NumberSequenceKeypoint>) -> NumberSequence` (2..20 keypoints, times `0..=1`, nondecreasing, starts at 0, ends at 1).
- **3D Spatial**: `Engine.vector(x, y, z) -> Vector3`, `Engine.pose(pos: Vector3, rx, ry, rz) -> CFrame`, `Engine.position(cf) -> Vector3`, `Engine.delta(a, b)` / `Engine.add(a, b)` / `Engine.cross(a, b) -> Vector3`, `Engine.scale(v, s) -> Vector3`, `Engine.dot(a, b)` / `Engine.magnitude(v)` / `Engine.distance(a, b) -> number`, `Engine.unit(v) -> Option<Vector3>`, `Engine.lerpVector(a, b, t) -> Vector3`, `Engine.lookAt(pos, target) -> Option<CFrame>`, `Engine.lerpPose(a, b, t) -> CFrame`, `Engine.rightVector(cf)` / `Engine.upVector(cf)` / `Engine.lookVector(cf) -> Vector3`, `Engine.x(v)` / `Engine.y(v)` / `Engine.z(v) -> number`, `Engine.toWorld(base, local)` / `Engine.toLocal(base, world) -> CFrame`, `Engine.pointToWorld(cf, v)` / `Engine.directionToWorld(cf, v)` / `Engine.pointToLocal(cf, v)` / `Engine.nativePointToLocal(cf, v)` / `Engine.directionToLocal(cf, v) -> Vector3`, `Engine.hitDistance(h: SpatialHit) -> number`, `Engine.hitPosition(h)` / `Engine.hitNormal(h) -> Vector3`.

### Engine World, Instance, Player, Frame & Service Operations (`Engine.*`)
- **Instance / Hierarchy / Creation** (`shared`; ordinary classes: `Folder`, `AudioPlayer`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `Highlight`, `ProximityPrompt`, `Attachment`, `PointLight`, `SpotLight`, `SurfaceLight`, `ParticleEmitter`):
  - `Engine.name(h)`, `Engine.setName(h, name)`, `Engine.className(h)`, `Engine.isAudioPlayer(h)` (narrows `Instance` -> `AudioPlayer`), `Engine.isPlaying(audio)`, `Engine.asInstance(h) -> Instance`.
  - **Narrowing & lookup (`reads`)**: `Engine.findChild(parent, name) -> Option<Instance>`, `Engine.asBasePart` / `asPart` / `asMeshPart` / `asFolder` / `asAudioPlayer` / `asModel` / `asHumanoid` / `asSound` / `asProximityPrompt` / `asHighlight` / `asAttachment` / `asPointLight` / `asSpotLight` / `asSurfaceLight` / `asParticleEmitter(h) -> Option<Class>`.
  - `Engine.create(className, parent) -> Option<Instance>` (`writes`), `Engine.destroy(h)` (`writes`).
  - `Engine.under(h, ancestor) -> bool` (`reads`), `Engine.renameUnder(h, ancestor, name)` (`writes`, requires fresh `Engine.under` proof).
  - `Engine.waitForChild(h, name: string, timeout: number) -> Option<Instance>` (`reads, yields`, `timeout > 0`).
  - `Engine.clone(h) -> Option<OwnedInstance>` (`reads, writes`; match `Some(o)` MUST immediately consume `o` via `dispose(o)` or `parent_to(o, parent) -> Instance`).
  - **Attributes & Tags**: `Engine.getAttrString(h, name) -> Option<string>`, `Engine.getAttrNumber(h, name) -> Option<number>`, `Engine.getAttrBool(h, name) -> Option<bool>` (`reads`); `Engine.setAttrString`/`Number`/`Bool(h, name, v)`, `Engine.clearAttr(h, name)` (`writes`); `Engine.hasTag(h, tag) -> bool` / `Engine.getTagged(tag) -> Array<Instance>` (`reads`), `Engine.addTag(h, tag)` / `Engine.removeTag(h, tag)` (`writes`).
  - **Tweens** (`writes`): `Engine.tweenNumber` / `tweenColor` / `tweenVector3` / `tweenCFrame` / `tweenUDim2(h, prop: string, target, duration: number, EasingStyle, EasingDirection)` (literal `prop` validated at compile time against writable catalog).
  - **Spatial & Events**: `Engine.pivot(m: Model) -> CFrame` (`reads`), `Engine.pivotTo(m: Model, cf: CFrame)` (`writes`), `Engine.blockcast(origin: CFrame, size: Vector3, dir: Vector3, ignore: Model) -> Option<SpatialHit>`, `Engine.raycast(origin: Vector3, dir: Vector3, ignore: Model) -> Option<SpatialHit>`, `Engine.raycastAll(origin: Vector3, dir: Vector3) -> Option<SpatialHit>`, `Engine.partsInBox(center: CFrame, size: Vector3) -> Array<Instance>`, `Engine.partsInRadius(center: Vector3, radius: number) -> Array<Instance>` (`reads`). `Engine.onTouched(scope_or_app, part, fn(Instance) ...)` (`writes`), `Engine.onPromptTriggered(scope_or_app, prompt, fn(Player) ...)` (`server`, `writes`).
  - `Engine.findModel(root, path: Array<string>) -> Option<Model>`, `Engine.findFolder(root, path) -> Option<Folder>`, `Engine.findModelRef(root, path) -> Option<Model>`, `Engine.hullSize(root) -> Option<Vector3>` (`reads`; `root` is `Folder` or `Model`).
- **Players (`server` realm only)**:
  - `Engine.getPlayers() -> Array<Player>` (`reads`), `Engine.userId(p) -> int` (`reads`), `Engine.underPlayers(p) -> bool` (`reads`), `Engine.character(p) -> Option<Model>` (`reads`), `Engine.currentCharacter(p, m) -> bool` (`reads`), `Engine.renameCharacter(p, m, name)` (`writes`, requires fresh `currentCharacter` proof), `Engine.kick(p, msg)` (`writes`).
  - `Engine.playerAdded(scope_or_app, handler: fn(Player) ...)` / `Engine.playerRemoving(scope_or_app, handler)` (`writes`).
- **Frame & Camera**:
  - `Engine.heartbeat(scope_or_app, fn(dt: number) ... in frame)` (`writes`).
  - `Engine.renderStep(scope_or_app, priority: int, fn(dt: number) ... in frame)` (`client` only, `writes`).
  - `Engine.cameraOverride(scope_or_app, priority: int, fn(dt: number) -> CFrame ... in frame)` (`client` only, `reads, writes`).
- **Services**:
  - `Engine.gameplaySeed() -> int uses io(entropy) in no_yield` (fresh `1..=2147483646` from `Random.new()`).
  - `Engine.logCustomEvent(p: Player, name: string, value: number) uses io(analytics) in no_yield` (`server`).
  - `Engine.httpGet(url) -> Result<string, string>`, `Engine.httpPost(url, body, contentType) -> Result<string, string>` (`server`, `io(http), yields`).
  - `Engine.messagingPublish(topic, msg) -> Result<(), string>` (`server`, `io(messaging), yields`), `Engine.messagingSubscribe(scope_or_app, topic, fn(string) ...) -> Result<(), string>` (`server`, `io(messaging), writes, yields`).
  - `Engine.datastoreGet(store, key) -> Result<Option<string>, string>`, `Engine.datastoreSet(store, key, val) -> Result<(), string>`, `Engine.datastoreRemove(store, key) -> Result<(), string>` (`server`, `io(datastore), yields`).
  - `Engine.userOwnsGamePass(userId: int, passId: int) -> Result<bool, string>` (`server`, `io(marketplace), yields`), `Engine.promptProductPurchase(p: Player, productId: int)`, `Engine.promptGamePassPurchase(p: Player, passId: int)` (`server`, `io(marketplace)`).

### Supported `Enum.<Family>.<Item>` Families (18 families, validated from Roblox API dump)
`EasingStyle`, `EasingDirection`, `KeyCode`, `FontWeight`, `FontStyle`, `Material`, `HighlightDepthMode`, `TextXAlignment`, `TextYAlignment`, `HorizontalAlignment`, `VerticalAlignment`, `FillDirection`, `ScaleType`, `AutomaticSize`, `PartType`, `HumanoidStateType`, `ApplyStrokeMode`, `BorderStrokePosition`.

- **Unified Dump-Driven Roblox Properties (`h.<Prop>` / `h.set<Prop>(v)`)**: Available on ALL typed **Engine handles** (`Instance`, `Folder`, `AudioPlayer`, `Model`, `BasePart`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, `PointLight`, `SpotLight`, `SurfaceLight`, `ParticleEmitter`) AND **`std/client` handles** (`ClientNode`, `BasePart`, `Humanoid`, `Camera`, `GuiObject`, `GuiButton`, `TextLabel`, `TextButton`, `ImageLabel`, `ImageButton`, `TextBox`, `CanvasGroup`, `ScrollingFrame`, `Highlight`, `ProximityPrompt`, `Sound`).
  - Read `h.<Prop>` (`reads`), write `h.set<Prop>(value)` (`writes`). Validated against 54 classes / 400+ properties (query via `pristine bindings props [CLASS] [--json]`); emulated in-memory in `pristine test` alongside in-memory DataStore/Messaging/Marketplace mocks.

### Native Client UI (`UiBuilder`, `UiView`, `UiSurface`)
- **`UiCore`** (builtin `UiBuilder`, wrapped by `std/ui`):
  - Containers/widgets (pure): `.box()`, `.row()`, `.column()`, `.scroll()`, `.canvas()`, `.text(label: string)`, `.button(label: string)`, `.text_input(placeholder: string)`, `.image(asset: ImageAsset)`, `.image_url(url: string)`, `.image_button(asset: ImageAsset)`, `.spacer(w: int, h: int)` → `UiView`.
  - Surfaces (`writes`): `.surface()`, `.surface_named(name: string)` → `UiSurface`.
- **`UiView` fluent modifiers** (all return `UiView`, pure except handlers carry callback authority):
  - Tree: `.child(view)`, `.keyed_rows(items: Array<T>, |x| key_int_or_str, |x| view)`.
  - Identity/layout: `.name(s)`, `.size(UDim2)`, `.position(UDim2)`, `.anchor(Vector2)`, `.padding(px: int)`, `.padding_xy(x: int, y: int)`, `.padding_edges(t, r, b, l: int)`, `.gap(px: int)`, `.align_h(HorizontalAlignment)`, `.align_v(VerticalAlignment)`, `.z_index(z: int)`, `.visible(bool)`, `.clips(bool)`.
  - Styling: `.background(Color3, transparency: number)`, `.group_transparency(number)`, `.corner(UDim)`, `.stroke(Color3, thickness: number, transparency: number, ApplyStrokeMode, BorderStrokePosition)`, `.stroke_name(s)`, `.text_color(Color3)`, `.text_size(int)`, `.font(Font)`, `.text_align(TextXAlignment)`, `.text_y_align(TextYAlignment)`, `.text_wrapped(bool)`, `.text_scaled(bool)`, `.text_transparency(number)`, `.image_color(Color3)`, `.image_transparency(number)`, `.scale_type(ScaleType)`, `.value(string)`, `.clear_on_focus(bool)`.
  - Events (`no_yield`, `reads, writes`): `.on_click(|| { ... })`, `.on_input(|| { ... })`, `.on_hover(|over: bool| { ... })`, `.on_press(|down: bool| { ... })`, `.on_text_change(|text: string| { ... })`, `.on_submit(|enter: bool| { ... })` (also accept named functions).
- **`UiSurface`**:
  - `.display_order(int) -> UiSurface` (`writes`), `.reset_on_spawn(bool) -> UiSurface` (`writes`), `.is_mounted() -> bool` (`reads`), `.mount() -> Connection` (`writes`), `.update(UiView) -> bool` (`writes`), `.mount_state(state: atom<T>, |snap| view) -> Connection` (`reads, writes`; synchronous reactive reconciliation + automatic cleanup on `dispose`).

---

## 7. Standard Library (`std/`) API Summary

Add under `[dependencies]` in `pristine.toml` (e.g., `ui = { path = "../../std/ui" }`).

### `std/ui` (realm: `client`, `capabilities = []`)
- Widgets: `builder() -> UiBuilder`, `box()`, `row()`, `column()`, `scroll()`, `canvas()`, `text(string)`, `button(string)`, `text_input(string)`, `image(ImageAsset)`, `image_url(string)`, `image_button(ImageAsset)`, `spacer(int, int)` → `UiView`.
- Helpers: `rgb(r, g, b) -> Color3`, `udim(scale, offset) -> UDim`, `udim2(xs, xo, ys, yo) -> UDim2`, `px(w, h) -> UDim2`, `fill() -> UDim2`, `radius(px) -> UDim`, `anchor(x, y) -> Vector2`, `center() -> Vector2`, `font(family, FontWeight, FontStyle) -> Font`, `rim(view, name, color, thickness, transparency) -> UiView`.

### `std/client` (realm: `client`, `capabilities = ["reads", "writes"]`)
- Opaque handle types (all support dump-driven `h.Prop` / `h.setProp(v)`): `ClientNode`, `Camera`, `BasePart`, `Humanoid`, `CameraSubject`, `GuiObject`, `GuiButton`, `TextLabel`, `TextButton`, `ImageLabel`, `ImageButton`, `TextBox`, `CanvasGroup`, `ScrollingFrame`, `Highlight`, `ProximityPrompt`, `Sound`.
- Lookup (`reads in no_yield`): `workspaceRoot() -> ClientNode`, `localGui() -> Option<ClientNode>`, `localCharacter() -> Option<ClientNode>`, `localHumanoid() -> Option<Humanoid>`, `currentCamera() -> Option<Camera>`, `child(parent, name) -> Option<ClientNode>`, `childPath(parent, path: Array<string>) -> Option<ClientNode>`, `findGui(path)`, `findButton(path)`, `findTextLabel(path)`, `findTextButton(path)`, `findImageLabel(path)`, `findImageButton(path)`, `findTextBox(path)`, `findScrollingFrame(path)`, `findPart(path)`, `findHighlight(path)`, `findProximityPrompt(path)`, `findSound(path)`.
- Narrowing (`reads in no_yield`): `asPart`, `asHumanoid`, `asGui`, `asButton`, `asTextLabel`, `asTextButton`, `asImageLabel`, `asImageButton`, `asTextBox`, `asCanvasGroup`, `asScrollingFrame`, `asHighlight`, `asProximityPrompt`, `asSound`.
- Camera: `cameraSubject(cam) -> Option<CameraSubject>`, `partSubject(part) -> CameraSubject`, `humanoidSubject(h) -> CameraSubject`, `setCameraSubject(cam, subj)` (`writes`), `followCameraSubject(subj) -> Connection` (`reads, writes`).
- Events (`reads, writes in no_yield`, all return `Connection`): `onActivated(GuiButton, fn())`, `onMouseEnter(GuiObject, fn())`, `onMouseLeave(GuiObject, fn())`, `onMouseButton1Down(GuiButton, fn())`, `onMouseButton1Up(GuiButton, fn())`, `onTextChanged(TextBox, fn(string))`, `onFocusLost(TextBox, fn(bool))`, `onCameraChanged(fn())`, `onChildrenChanged(ClientNode, fn())`, `onInputBegan(fn(kind: string, key: string, processed: bool))`, `onInputEnded(fn(kind: string, key: string, processed: bool))`.

### `std/random` (realm: `shared`, pure)
- Type: `Random`.
- Pure/inout ops: `seed(value: int) -> Random`, `state(Random) -> int`, `next(inout Random) -> int`, `unit(inout Random) -> number` (`[0, 1)`), `index(inout Random, count: int) -> int`, `next_bool(inout Random) -> bool`, `chance(inout Random, probability: number) -> bool`, `range_int(inout Random, min: int, max: int) -> int` (inclusive), `range_number(inout Random, min: number, max: number) -> number`, `weighted_index(inout Random, weights: Array<int>) -> Option<int>`, `fork(inout Random) -> Random`, `derive(Random, salt: int) -> Random`.

### `std/replication` (realm: `shared`, pure)
- Types: `Cursor`, `Decision`.
- Ops: `cursor() -> Cursor`, `restart(inout Cursor) -> int`, `snapshot(inout Cursor, gen: int, rev: int) -> Decision`, `patch(inout Cursor, gen: int, rev: int) -> Decision`, `generation(Cursor) -> int`, `revision(Cursor) -> int`, `is_waiting(Cursor) -> bool`, `mark_stale(inout Cursor)`, `should_apply(Decision) -> bool`, `needs_snapshot(Decision) -> bool`, `is_ignored(Decision) -> bool`.

### `std/analytics` (realm: `server`, `capabilities = ["analytics"]`)
- Ops (all `uses io(analytics) in no_yield`): `emit(Player, name: string, value: number)`, `emit_unit(Player, name: string)`, `emit_count(Player, name: string, count: int)`, `emit_flag(Player, name: string, flag: bool)`, `emit_if(bool, Player, name: string, value: number)`.

---

## 8. Remotes, `serve`, Durable `[store]`, Content & Host Interop

### Remotes & Server Bindings
```pristine
// Shared crate:
remote Move {
    request: { x: number, y: number },
    limits: { depth: 4, elements: 16, bytes: 256, rate: 20 per 1 s }
}
// Client crate (capabilities = ["remotes", ...]):
Move.send(Move.Request { x: 1.0, y: 2.0 })           // uses io(remotes)
let c = Move.onClient(handler)                       // Connection, receives Move.Request

// Server crate (capabilities = ["remotes", ...]):
Move.sendTo(player, Move.Request { x: 1.0, y: 2.0 }) // targeted send to one Player
let c = Move.onServer(handler)                       // receives (Player, Move.Request)

// Declarative serve binding (server root):
serve Move { state: state_atom, authorize: can_move, commit: apply_move }
    ensures ...
// Or durable DataStore-backed (requires [store] + datastore, yields):
serve Buy { store: player_store, key: sender.user_id, transition: apply_buy }
```

### Content Contracts & Host Exports
- `scene lobby: Folder = "Workspace/Lobby";` → `lobby() -> Option<Folder> uses reads` (any concrete ordinary class: `Folder`, `AudioPlayer`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, lights, `ParticleEmitter`).
- `asset icon: ImageAsset = "logo";` → `icon() -> ImageAsset` (resolved via `assets.json`; `ImageAsset | SoundAsset | MeshAsset`).
- `config radius: number<studs> where 1 <= self && self <= 50 = 10<studs> doc "Pickup radius";` → `radius() -> number<studs>`.
- `pub factory makeDefaults = build_defaults;` — exports Luau function returning fresh mutable deep-converted native table.
- `pub config DEFAULTS = build_defaults;` — exports writable module-level native Luau table initialized once.
- `pub decoder decodeSave: SaveRecord max_entries 64;` — exports Luau validator returning sealed Pristine snapshot or `nil` on malformed data.
- **Native host interop**:
  - `native fn ...;`, `native wait fn ...;`, `native net(Endpoint) fn ...;`, `native client fn ...;` — reviewed via root `native-review.json` (SHA-256 pinned).
  - Host-library crates export `$bindHost({ libName = instance })`; standalone modules expose `$clientHandle(class, inst)`, `$engineHandle(inst)`, `$engineCounts()`, `$fromVector3`, `$toVector3`, `$fromCFrame`, `$toCFrame`, `$toColor3`, `$setTaskHost(host)`, `$profileCalls(label)`, `$profileEvents`, `$uiHost`.

---

## 9. Contracts & Verification

- Attach `requires <pure_bool_expr>` and `ensures <pure_bool_expr>` clauses to `fn` (and `ensures` to atom-backed `serve`).
- Inside `ensures`, `result` names the return value and `old(expr)` captures entry values of `inout` parameters/fields.
- `pristine verify` encodes arithmetic, `abs`/`sign`/`min`/`max`/`clamp`, `var` + assignments, `if`/`else if`, bounded constant `for i in range(a, b)` (≤32 iters), records, enums, maps, and binary64 contracts to Z3 (`V0000` proved, `V0001` refuted with counterexample, `V0002` unchecked dependency, `V0003` unknown/timeout).
- Set `verify = true` in `pristine.toml` to fail compilation if any contract is unproved; set `release = true` to elide proved integer/float overflow checks (inspect with `pristine check-report`).

---

## 10. Manifest (`pristine.toml`), Rojo Linking, CLI & Diagnostics

### `pristine.toml`
```toml
[crate]
name = "my_game"
version = "0.1.0"
realm = "client"                          # "shared" (default) | "server" | "client" | "plugin"
capabilities = ["reads", "writes"]        # subset of the 12 capabilities; omitted => ["fails"]
verify = false                            # true => Z3 must prove all contracts on build
release = false                           # true => elide proved numeric checks

[store]                                   # optional, server realm with datastore + yields
schema = "store.schema.json"
lock = "store.lock.json"
fixtures = ["fixtures/v1.json"]

[dependencies]
ui = { path = "../../std/ui" }
lib = { git = "https://...", tag = "v1.0.0" } # supports tag | branch | rev
```

### Rojo Place Markers
In any Rojo `.project.json` script or mapped `.luau` file:
- `-- pristine:module <crate_name>` (or `-- pristine:module server/<crate>` / `client/<crate>` in two-realm builds) — replaced with that crate's linked `ModuleScript`.
- `-- pristine:bootstrap` (or `-- pristine:bootstrap server` / `client` in two-realm builds) — replaced with the realm startup script (runs each package's optional `fn init(app: AppScope)` in dependency order, then root's optional `pub fn start()`). Server packages cannot be placed under `ReplicatedStorage`/`ReplicatedFirst`.

### CLI Commands
```sh
pristine init DIR [--realm shared|server|client|dual]
pristine check FILE_OR_PROJECT [--json]
pristine check PROJECT [--client CLIENT_PROJECT] --rojo FILE.project.json
pristine build PROJECT [--client CLIENT_PROJECT] --rojo FILE.project.json -o PLACE.rbxlx
pristine emit-tree PROJECT [--client CLIENT_PROJECT] --rojo FILE.project.json
pristine emit FILE_OR_PROJECT [--store SCHEMA.json] [--copy-report] [--sourcemap MAP.json] [-o OUT.luau] [--optimize 0|1|2]
pristine run FILE_OR_PROJECT FN [ARG ...] [--backend reference|lune] [--optimize 0|1|2]
pristine test FILE_OR_PROJECT [--seed U64] [--filter SUBSTR] [--json] [--backend reference|lune] [--optimize 0|1|2]
pristine verify FILE_OR_PROJECT [--json]
pristine resolve PROJECT [--offline]
pristine store-lock PROJECT
pristine host-abi FILE_OR_PROJECT [--json] [--check SNAPSHOT.json]
pristine guarantees FILE_OR_PROJECT [--json]
pristine guarantee-diff OLD NEW [--json]
pristine check-report FILE_OR_PROJECT [--json]
pristine bindings generate | inspect CLASS MEMBER call|read|write|connect|install | props [CLASS] [--json]
```
`pristine check` reports all independent errors across functions/tests in one pass (with source snippets + "did you mean?" hints, or NDJSON under `--json`). `pristine test` runs all matching tests on both reference and Lune backends (with `.pr` source-mapped stack traces on Lune).

### Diagnostic Code Quick-Map
- `E0001`–`E0002`: Lexer / syntax error.
- `E0101`: Numeric literal out of range / non-finite.
- `E0201`–`E0214`: Type mismatch, duplicate name, missing return, unknown field/type/method, arity, non-exhaustive/duplicate match, invalid assignment/inout/unit/refinement.
- `E0220`–`E0225`: Unknown/undeclared effect, invalid context (`frame`/`no_yield`), authority/capability violation, callable/trait/signal mismatch.
- `E0230`–`E0232`: Affine resource/endpoint leak, double-move, invalid Roblox handle/property/read-only write.
- `E0240`–`E0241`: Native/opaque/factory/decoder boundary violation.
- `E0250`–`E0252`: Property test, `serve`, or `remote` schema violation.
- `E0260`–`E0262`: Placement, `scene`, `asset`, or `config` error.
- `E0301`–`E0302`: Runtime/CLI entry argument or host error.
- `E0401`–`E0402`: Missing/ambiguous/cyclic `mod`, unknown or private `use` import.
- `R0001`–`R0006`: Runtime numeric overflow/non-finite (`R0001`), `assert`/refinement/bounds failure (`R0002`), division/unreachable (`R0003`), unhandled `fails` (`R0004`), recursive signal (`R0005`), postcondition violation (`R0006`).
- `V0000`–`V0004`: Z3 proved (`V0000`), refuted (`V0001`), dependency assumption (`V0002`), unknown/timeout (`V0003`), unsupported (`V0004`).

---

## 11. Verified Canonical Examples

### Pure Logic, Contracts, Ergonomics & Tests
```pristine
record Stats { hp: int, max_hp: int, shield: int }

pub fn take_damage(s: Stats, dmg: int) -> Stats
    requires s.hp >= 0 && s.max_hp >= s.hp && s.shield >= 0 && dmg >= 0
    ensures result.hp >= 0 && result.hp <= s.hp
{
    if dmg == 0 {
        s
    } else if dmg <= s.shield {
        Stats { ..s, shield: s.shield - dmg }
    } else {
        let rem = dmg - s.shield
        let next_hp = if rem >= s.hp { 0 } else { s.hp - rem }
        Stats { ..s, hp: next_hp, shield: 0 }
    }
}

pub fn bucket(n: int) -> int {
    var total = 0
    for i in range(0, n) {
        if (mod[i, 2] ?? 0) == 0 {
            total = total + i
        }
    }
    total
}

test "damage and bucket" {
    let s = Stats { hp: 100, max_hp: 100, shield: 20 }
    let s1 = take_damage(s, 15)
    assert s1.hp == 100 && s1.shield == 5
    let s2 = take_damage(s1, 30)
    assert s2.hp == 75 && s2.shield == 0
    assert bucket(6) == 6
}
```

### Atomic State & Transactional Update
```pristine
record Wallet { coins: int, receipts: Set<string> }

fn debit_tx(w: inout Wallet, cost: int) -> Result<int, string> {
    if cost < 0 {
        Err("negative")
    } else if w.coins < cost {
        Err("insufficient")
    } else {
        w.coins = w.coins - cost
        Ok(w.coins)
    }
}

pub fn spend(wallet: atom<Wallet>, cost: int) -> Result<int, string> uses writes {
    wallet.transact(debit_tx, cost)
}

test "transact commits or rolls back" {
    let w = atom(Wallet { coins: 50, receipts: Set.new() })
    assert match spend(w, 20) { Ok(rem) => rem == 30, Err(_) => false }
    assert match spend(w, 40) { Ok(_) => false, Err(why) => why == "insufficient" }
    assert w.get().coins == 30
}
```

### Structured Concurrency, Channels & Affine Cleanup
```pristine
fn send_one(tx: OneshotSender<int>, value: int) uses writes in no_yield {
    let sent = tx.send(value)
    match sent {
        Ok(_) => (),
        Err(_) => (),
    }
}

pub fn parallel_sum() -> int uses writes, yields {
    let (tx, rx) = oneshot<int>()
    let (a, b) = sync {
        send_one(tx, 10)
        32
    } {
        let got = rx.receive()
        rx.finish();
        match got { Some(v) => v, None => 0 }
    }
    a + b
}

test "sync channels" {
    assert parallel_sum() == 42
}
```

### Client Crate: `std/ui`, `std/client` & Dump-Driven Properties (`realm = "client"`)
```pristine
use ui::builder;
use ui::button;
use ui::column;
use ui::px;
use ui::radius;
use ui::rgb;
use client::BasePart;
use client::Humanoid;

record Hud { open: bool, clicks: int }

pub fn audio_active(inst: Instance) -> bool uses reads {
    match Engine.asAudioPlayer(inst) { Some(a) => a.IsPlaying, None => false }
}

pub fn rename_folder(folder: Folder, title: string) uses writes {
    folder.setName(title)
}

pub fn boost_humanoid(h: Humanoid, part: BasePart) -> bool uses reads, writes {
    h.setWalkSpeed(24.0)
    part.setMaterial(Enum.Material.Neon)
    h.FloorMaterial == Enum.Material.Metal && part.Anchored
}

fn render_hud(state: atom<Hud>, s: Hud) -> UiView in no_yield authority(reads, writes) {
    let bg = if s.open { rgb(30, 36, 48) } else { rgb(20, 22, 28) }
    column()
        .name("Panel")
        .size(px(240, 120))
        .background(bg, 0.1)
        .corner(radius(8))
        .child(
            button(concat("Clicks: ", int_text(s.clicks)))
                .size(px(240, 40))
                .on_click(|| { state.update(|cur| Hud { ..cur, clicks: cur.clicks + 1 }) })
        )
}

pub fn mount_panel(state: atom<Hud>) -> Connection uses reads, writes {
    let surface = builder().surface_named("DemoHud").reset_on_spawn(false)
    surface.mount_state(state, |s| render_hud(state, s))
}
```
