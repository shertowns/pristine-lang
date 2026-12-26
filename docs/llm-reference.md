# Pristine Complete Language & API Reference

## 1. Rules and common pitfalls

| Rule | Do This | Never Do This |
| --- | --- | --- |
| Early `return` | A trailing expression returns its value. `return expr` / `return` runs cleanup and `inout` write-back. Forbidden in speculative blocks and for affine results. | Returning with open `TaskScope` |
| Bounded loops only | Finite loops: `for x in arr`/`set`/`map`/`rx`, `for i in range(a, b)`, `for (k, v) in om.drain()`, and `while cond max(bound) { ... }`. No recursion. | Unbounded `while`, recursion |
| No `%` operator | `mod[a, b] ?? 0`, `div_floor[a, b] ?? 0` (bracket calls handle `fails`). | `a % b` |
| No implicit numeric casts | `int` (±(2⁵³−1)), `u32`, `i32`, `number` (finite f64) never coerce. Use `to_number(n)` (`in frame`, Z3-verified) or `floor[x]`/`round[x]`/`trunc[x]`. | Passing `int` to `number` |
| Explicit `inout` | `fn inc(x: inout int)` called as `inc(inout count)` on a `var` binding. Binary operands evaluate left to right. `&&` and `||` short-circuit. | `inc(count)` |
| Roblox property writes | `h.Prop` to read (`uses reads`), `h.setProp(v)` to write (`uses writes`). | `h.Prop = v` |
| Non-escaping inline closures | `\|x\| expr`, `\|a, b\| { ... }`, `\|\| expr` need an expected `fn(...)` type. Capture immutable `let`s only. | Untyped closure |
| Affine resources | `Connection`, `Scope`, `TaskScope`, `Sender`, `Receiver`, `OneshotSender`, `OneshotReceiver`, `OwnedInstance`, `resource`, `resource record` must be consumed once (`dispose`, `close`, `join`, `scope.own`, `parent_to`, `move`). | Ignoring/copying or `let _ = conn` |
| Exhaustive `match` + `_ =>` | Match `Option`, `Result`, `Outcome`, or local `enum`. Last-arm `_ =>` wildcard allowed if uncovered variants hold no affine payloads (`_` also binds payloads like `Ok(_)`). | `_ =>` not last / dropping affine |
| Snapshot values | Records, arrays, maps, sets have snapshot semantics (never alias later mutations). Use `atom<T>` for shared mutable state. | Assuming shared refs |
| Trailing semicolons | Optional after statements and `const`. Required after `use`, `mod`, `type`, `signal`, `scene`, `asset`. | Missing `;` on `use`/`mod`/`type` |

---

## 2. Syntax & Grammar

### Lexical Rules & Keywords
- Line comments: `// ...` (no block comments).
- Strings: `"..."` UTF-8 (escapes: `\\`, `\"`, `\n`, `\r`, `\t`, `\0`); equality is exact UTF-8 byte comparison.
- Numbers: decimal `42`, hex `0xff` (default `int`, inferred as `u32`/`i32`/`number` from context); floats require `.` or `e`/`E` (`0.5`, `1e-3`, finite `number`).
- Reserved keywords: `record`, `enum`, `match`, `fn`, `pub`, `const`, `if`, `else`, `let`, `inout`, `var`, `option`, `uses`, `fails`, `test`, `assert`, `true`, `false`, `int`, `bool`, `string`, `number`, `u32`, `i32`.
- Contextual keywords: `mod` (top-level `mod name;` vs expression `mod[a, b]`), `use`, `type`, `signal`, `resource`, `remote`, `scene`, `asset`, `property`, `requires`, `ensures`, `in`, `authority`, `where`, `for`, `range`, `while`, `max`, `return`, `break`, `continue`, `sync`, `race`, `branch`, `defer`, `deinit`, `async`, `close`, `join`, `dispose`, `move`, `spawn`, `detach`, `try`, `Some`, `None`, `Ok`, `Err`.

### Top-Level Declarations
```pristine
use dep::symbol;  // import a function, const, type or remote
use dep::{a, b, c};  // grouped import (trailing comma optional)
use "hyphen-dep"::{Score, add};  // quote hyphenated aliases
mod submodule;  // inline submodule.pr or submodule/mod.pr

pub const LIMIT: int = 100  // scalar or nested record literal only; pub exports frozen Luau value
pub type Alias = OtherType;  // pub type Pair<A, B> = (A, B);
pub type Health = number where 0 <= self && self <= 1000;

record Point { x: int, y: int }  // nominal value record (private fields outside crate unless wire/const)
resource record Session { conn: Connection, id: int } // affine record containing owned handles
enum Hit { Blocked, Damage(amount: int) } // nominal tagged union

signal OnScored: fn(int) -> () uses reads, writes in no_yield;  // package-private no_yield signal

resource Lease(id: int) { deinit uses writes { release(id) } }  // sync RAII resource
resource AsyncLease(id: int) { async close uses io(datastore) { end(id) } }  // async TaskScope resource

pub fn f<A, B>(a: A, b: inout int, g: fn(A) -> B) -> B uses reads, writes in no_yield authority(reads, writes)
    requires b >= 0
    ensures old(b) <= b
{
    b = b + 1
    g(a)
}

test "unit test" { assert 1 + 1 == 2 }
property "commutativity" (a: int, b: int) { assert a + b == b + a } // pure only; generated cases
```

### Statements & Expressions
- **Bindings**: `let x = e`, `let x: T = e`, `var x = e`, `var x: T = e`, `let _ = e` (discard non-affine result), `let (a, _, b) = tuple_expr` (tuple destructuring with `_` discard), `let Rec { a, b: alias } = owned_rec` (unpack `resource record`).
- **Assignment**: `x = e`, `rec.field = e`, `m[k] = v`, `arr[i] = v` (only on `var` or `inout` places; `arr[i] = v` traps `R0001` if out of bounds).
- **Conditionals**:
  - Expression: `if cond { a } else if cond2 { b } else { c }` (all branches same type; `else` required in value position).
  - Statement: `if cond { ... }` or `if cond { ... } else if cond2 { ... }` (trailing `else` optional in statement position).
  - Failure guard: `if let v = failable[x] { use(v) } else { fallback }`.
- **Early return**: `return expr` / `return` exits the enclosing function or closure after `defer`/affine cleanup and `inout` write-back; guard clauses (`if d == 0 { return 0 }`) narrow `d != 0`.
- **Match**: `match val { E.A(x) => expr, _ => { stmts; expr } }` (comma optional after `{ ... }` arms; multiple `_` binders like `E.Hit(_, _)`; last-arm `_ =>` allowed if uncovered variants hold no affine payloads; statement-only arms evaluate to `()`).
- **Inline closures**: `|x| expr`, `|a, b| { ... }`, `|| expr` at any expected `fn(...)` site (`arr.sort_by`, generic HOFs, `Parallel.*`, callbacks).
- **Record construction & spread**: `Point { x: 1, y }`, `Point { ..base, x: 2 }`, `Point { x: 2, ..base }`.
- **Enum / Tuple / Array**: `Hit.Blocked`, `Hit.Damage(10)`, `Some(v)`, `None`, `Ok(v)`, `Err(e)`, `(a, b)` (≥2 elems; `t.0`, `let (a, b) = t`), `[a, b, c]`.
- **Loops**: `for x in arr`, `for x in set`, `for i in range(start, end)`, `while cond max(bound) { ... }`, `for (k, v) in map`, `for item in rx` (`yields`), `for (k, item) in owner_map.drain()`. Supports `break`, `continue`, `return`.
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
  11. `*`, `/` (note: `int / int -> number`, finite checked; `u32`/`i32` wrap on `+`, `-`, `*`; `/` accepts any dominating nonzero proof such as `x != 0`, `x > 1e-6`, `abs(x) >= 1e-8`, `max(1.0, x)`, `clamp(x, 1.0, 10.0)`, or immutable `let` bindings of nonzero expressions)
  12. Prefix: `!`, `-`, `~` (bitwise NOT on `u32`/`i32`), `try` (propagates `Result::Err`)
  13. Postfix: `.field`, `.method(args)`, `(args)`, `[args]` (bracket call / map lookup / `opt[]` extract)

---

## 3. Types, Numerics & Refinements

- **Scalars**: `bool`, `int` (exact integer in `[-9007199254740991, 9007199254740991]`, overflow raises `R0001`), `u32` (wrapping 0..2³²−1), `i32` (wrapping −2³¹..2³¹−1), `number` (finite binary64, NaN/±Inf raises `R0001`), `string` (UTF-8), `bytes` (raw opaque binary, hex `0x...` in CLI; supports `==`, `!=`, `<`, `<=`, `>`, `>=`), `()` (unit).
- **Refinements**: `type Health = number where 0 <= self && self <= 1000;` (also inline on record fields and params). Construct/check via bracket call `Health[x] ?? 0` (`uses fails`). Reading a refined value into `number` widens automatically; `inout` stays invariant.
- **Containers**: `Array<T>` (dense 0-based arrays including `Array<Option<T>>` with compiler-managed sentinel so `None` never creates Luau table holes), `Map<K, V>` (`K` = `string`, `bytes`, `int`, `u32`, `i32`, `bool`, `Player`, payload-free `enum`, or tuples/records of key components; `Map` stores `Option<T>` and distinguishes absent key vs present `None`), `Set<T>` (immutable value set over scalar, handle, or composite map-key types), `atom<T>` (shared mutable cell), `OwnerMap<K, V>` (affine map of owned resources).
- **Callables**: `fn(A, B) -> R uses ... in ... authority(...)`. Cannot declare `uses fails` directly as a first-class callable.
- **Generics**: Up to 8 parameters on functions (`fn map<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B>`, `fn apply<A, B, F: fn(A) -> B>(x: A, f: F) -> B`) and type aliases (`type Pair<A, B> = (A, B);`, `type Lookup<K, V> = Map<K, Option<V>>;`). Type arguments are inferred from arguments, inline closures, callable bounds, and expected return type, or supplied explicitly (`map<int, string>(xs, f)`). Generic options, results, tuples and map values specialize at Pristine call sites. Export a concrete wrapper to Luau.
- **Assets**: `ImageAsset`, `SoundAsset`, `MeshAsset`.
- **Roblox value types**: `Color3`, `Vector2`, `Vector3`, `CFrame`, `UDim`, `UDim2`, `Font`, `NumberSequenceKeypoint`, `NumberSequence`, `SpatialHit`, plus the 18 `Enum` types (see §6).
- **Roblox handle types**:
  - Cross-realm / world handles: `Instance`, `Folder`, `AudioPlayer`, `Model`, `Player`, `OwnedInstance` (affine clone owner), `BasePart`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, `PointLight`, `SpotLight`, `SurfaceLight`, `ParticleEmitter`.
  - Client handles (built-in, `realm = "client"`): `Camera`, `CameraSubject`, `GuiObject`, `GuiButton`, `Frame`, `ScreenGui`, `TextLabel`, `TextButton`, `ImageLabel`, `ImageButton`, `TextBox`, `CanvasGroup`, `ScrollingFrame`, plus native UI types `UiBuilder`, `UiView`, `UiSurface`.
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
- **Math & numeric conversions**: `to_number(int) -> number` (exact `int -> number`, Z3-verified), `abs(x)`, `sign(x)`, `min(a, b)`, `max(a, b)`, `clamp(x, lo, hi)` (overloaded on `int` or `number`), `sin(x)`, `cos(x)`, `atan(x)`, `atan2(y, x)`, `rad(x)`, `pi() -> number`, `noise(x, y, z) -> number`, `low_u32(int) -> u32`, `u32_to_int(u32) -> int`, `low_i32(int) -> i32`, `i32_to_int(i32) -> int`.
- **`string`**: `concat(a, b)`, `ascii_upper(s)`, `ascii_lower(s)`, `ascii_alnum(s)`, `byte_len(s) -> int`, `truncate_bytes(s, max_bytes)` (UTF-8 boundary safe), `int_text(n)`, `bool_text(b)`, `str_contains(haystack, needle) -> bool`, `starts_with(s, prefix) -> bool`, `ends_with(s, suffix) -> bool`, `str_trim(s)`, `str_slice(s, start, end)` (0-based UTF-8-safe byte range), `str_split(s, sep) -> Array<string>` (literal sep; `""` splits chars), `str_replace(s, from, to)` (literal), `str_join(parts: Array<string>, sep) -> string`.
- **`bytes` & JSON (`in frame`)**: `as_bytes(s)`, `bytes_concat(a, b)`, `bytes_len(b)`, `bytes_contains(haystack, needle)`, `ascii_lower(b)`, `bytes_trim(b)`; `json_encode(val) -> string`, `json_decode<T>(s: string) -> Result<T, string>` (scalars, `Refined`, `Option`, `Array`, `Map<string, V>`, plain records/enums; sorted keys even in enum payloads, shortest round-tripping number digits; ignores unknown extra record fields).

### Containers & Shared State
- **`Array<T>`** (0-based, snapshot values): `Array.repeat(v, n) -> Array<T>`, `arr.len() -> int`, `arr.get(i) -> Option<T>`, `arr[i]` (`uses fails`), `arr.set(i, v) -> Option<Array<T>>`, `arr[i] = v` (on `var`/`inout`), `arr.push(v)`, `arr.concat(other)`, `arr.slice(start, end)`, `arr.sort()` (scalars), `arr.sort_by(cmp)` (stable sort with `cmp: fn(T, T) -> int`, pure/`reads`).
- **`Map<K, V>`**: `let m: Map<K, V> = Map.new()`, pure reads `m.len() -> int`, `m.get(k) -> Option<V>` (distinguishes absent `None` vs present `Some(None)` on `Map<K, Option<T>>`), `m.contains(k) -> bool`, `m[k]` (`uses fails`), mutable place writes `m[k] = v` / `m.set(k, v)` and `m.remove(k)` (on `var`/`inout`), `for (k, v) in m` (scalar, `Player`, or payload-free `enum` keys).
- **`Set<T>`**: `let s: Set<T> = Set.new()` (type hints propagate through chained `.insert(...)`/`.remove(...)`), pure value methods: `s.len() -> int`, `s.contains(v) -> bool`, `s.insert(v) -> Set<T>`, `s.remove(v) -> Set<T>`, `s.remove_all(other) -> Set<T>`, `s.filter(|x| pred) -> Set<T>`, and deterministic sorted iteration `for x in s { ... }` (supports scalar and composite record/tuple/enum sets with `break`/`continue`).
- **`atom<T>`**: `let a = atom(init)` or `atom<T>(init)` (`writes`), `a.get() -> T` (`reads`), `a.set(v)` (`writes`), `a.update(|cur| next)` or `a.update(pure_inout_fn)` (`writes`), `a.transact(transition_fn [, req]) -> Result<R, E>` (`writes`; `transition_fn` is a pure concrete `fn(inout T [, Q]) -> Result<R, E>`; commits atomically on `Ok`, discards draft on `Err` or panic).
- **`OwnerMap<K, V>`**: `let om: OwnerMap<K, V> = OwnerMap.new()` (`writes`), `om.contains(k) -> bool`, `om.insert(k, v)` / `om.remove(k)` / `for (k, v) in om.drain() { ... }` (affine resource map).

### Concurrency, Scopes, Channels & Profiling
- **Scopes & resources**:
  - `let s = Scope.new()` (sync owners, disposed LIFO via `dispose(s)` or lexical exit).
  - `let t = TaskScope.new()` or `TaskScope<io(datastore)>.new()` (async owners & tasks; drain with `join(t)` or cancel+drain with `close(t)`).
  - Transfer: `s.own(handle)`, `let next = move handle`, `dispose(handle)` (sync), `close(handle)` (async).
  - Scoped cleanup: `defer { ... }` (runs LIFO on block exit or unwind).
- **Structured concurrency**:
  - `let (a, b) = sync { expr1 } { expr2 }` (or wrapped `sync { { expr1 } { expr2 } }` — NO commas between arms; runs arms concurrently, returns results in source order).
  - `let winner = race { expr1 } { expr2 }` (first finished wins; tie-breaks by source order; cancels & drains losers).
  - `branch { ... }` (structured child branch inside a task scope).
  - `sleep(seconds)` (`uses yields`, rejects negative/non-finite).
  - `profile.scope("label", || expr)` or `profile.scope("label", || { ... })` (MicroProfiler marker).
- **Channels & oneshots**:
  - `let (tx, rx) = channel<T>()` (`tx: Sender<T>` is copyable, `rx: Receiver<T>` is affine) / `let (tx, rx) = oneshot<T>()` (both `OneshotSender<T>` and `OneshotReceiver<T>` are affine).
  - Endpoint ops work in statements, assignments, and unconditional expressions including `match tx.send(v) { Ok(_) => ..., Err(v) => ... }`, `match rx.receive() { Some(v) => ..., None => ... }`, and (for oneshots) `match rx.finish() { Some(v) => ..., None => ... }` — for both copyable and affine token payloads (returning any non-affine value).
  - `rx.receive() -> Option<T>` (`writes, yields`) reads without closing; ALWAYS consume `rx` with `rx.finish()` (or `for item in rx { ... }` / consuming helper). `rx.finish()` returns a `Drained` queue (`Receiver<T>`) or `Option<T>` (`OneshotReceiver<T>`). `dispose(tx)` abandons an `OneshotSender<T>`.
- **AppScope & Spawners** (in linked realm `fn init(app: AppScope)`):
  - `let sp = scope.spawner()`, `match spawn(owner) { ... } { Ok(completion) => ..., Err(work) => dispose(work) }`, `match detach(owner) { ... } { Ok(_) => ..., Err(work) => dispose(work) }`.
  - `completion.await() -> Outcome<T>` (`uses awaits`; variants `Done(v)`, `Cancelled`, `Panicked(p)`).
  - `game.bind_to_close(|| { ... }) -> Result<(), ()>` (registers shutdown hook).
- **Safe Parallel Workers (`Parallel.*`, `uses yields in serial`)**: `Parallel.map(items, worker)`, `Parallel.map_with(items, shared, worker)`, `Parallel.range(count, worker)`, `Parallel.range_with(count, shared, worker)` -> `Array<R>`. Workers must be direct pure functions/closures (`in frame`, zero effects); `T`, `S`, `R`, and captures must be non-recursive snapshots (no handles, `SpatialHit`, owners, atoms, sets, channels, or closures). Dispatches via pull-queue Roblox `Actor` pool (`mod["$parallel"].configure(...)`, `pristine::parallel::ACTOR_WORKER_LUAU`) and runs sequentially in Lune/reference.
- **Signals**: `signal Tick: fn(int) -> () uses reads, writes in no_yield;`, `let c = Tick.connect(handler)` (or `Tick.connect(|n| { ... })`, optional second arg `scope`), `Tick.emit(42)`.

---

## 6. Roblox Engine, client, enums, properties and UI

### Datatypes, UI layout and geometry (`Engine.*`, `in frame`)
- **UI & Color**: `Engine.rgb(r: int, g: int, b: int) -> Color3` (`0..=255`), `Engine.vector2(x: number, y: number) -> Vector2`, `Engine.center() -> Vector2` (`(0.5, 0.5)`), `Engine.udim(scale: number, offset: int) -> UDim`, `Engine.radius(px: int) -> UDim` (`(0, px)`), `Engine.udim2(xs: number, xo: int, ys: number, yo: int) -> UDim2`, `Engine.px(w: int, h: int) -> UDim2` (`(0, w, 0, h)`), `Engine.fill() -> UDim2` (`(1, 0, 1, 0)`), `Engine.font(family: string, weight: FontWeight, style: FontStyle) -> Font`.
- **Particles**: `Engine.numberKeypoint(time: number, value: number, envelope: number) -> NumberSequenceKeypoint`, `Engine.numberSequence(points: Array<NumberSequenceKeypoint>) -> NumberSequence` (2..20 keypoints, times `0..=1`, nondecreasing, starts at 0, ends at 1).
- **3D Spatial**: `Engine.vector(x, y, z) -> Vector3`, `Engine.pose(pos: Vector3, rx, ry, rz) -> CFrame`, `Engine.position(cf) -> Vector3`, `Engine.delta(a, b)` / `Engine.add(a, b)` / `Engine.cross(a, b) -> Vector3`, `Engine.scale(v, s) -> Vector3`, `Engine.dot(a, b)` / `Engine.magnitude(v)` / `Engine.distance(a, b) -> number`, `Engine.unit(v) -> Option<Vector3>`, `Engine.lerpVector(a, b, t) -> Vector3`, `Engine.lookAt(pos, target) -> Option<CFrame>`, `Engine.lerpPose(a, b, t) -> CFrame`, `Engine.rightVector(cf)` / `Engine.upVector(cf)` / `Engine.lookVector(cf) -> Vector3`, `Engine.x(v)` / `Engine.y(v)` / `Engine.z(v) -> number`, `Engine.toWorld(base, local)` / `Engine.toLocal(base, world) -> CFrame`, `Engine.pointToWorld(cf, v)` / `Engine.directionToWorld(cf, v)` / `Engine.pointToLocal(cf, v)` / `Engine.directionToLocal(cf, v) -> Vector3`, `Engine.hitDistance(h: SpatialHit) -> number`, `Engine.hitPosition(h)` / `Engine.hitNormal(h) -> Vector3`, `Engine.hitInstance(h: SpatialHit) -> Option<Instance>`.

### Engine operations (`Engine.*`)
- **Instance / Hierarchy / Time / Creation** (cross-realm):
  - `Engine.clock() -> number` (`reads in frame`, monotonic `os.clock()`), `Engine.serverTime() -> number` (`reads in frame`, synchronized `Workspace:GetServerTimeNow()`), `Engine.workspace() -> Instance` (`reads`, cross-realm read-only root), `Engine.asInstance(h) -> Instance` (widens ordinary handle to `Instance`; use `h.Name`, `h.setName(s)`, `h.ClassName`, `a.IsPlaying` via dump-driven properties).
  - **Lookup, traversal & narrowing (`reads`)**: `Engine.findChild(parent, name) -> Option<Instance>`, `Engine.findChildPath(parent, path: Array<string>) -> Option<Instance>`, `Engine.parent(h) -> Option<Instance>`, `Engine.getChildren(h) -> Array<Instance>`, `Engine.asBasePart` / `asPart` / `asMeshPart` / `asFolder` / `asAudioPlayer` / `asModel` / `asHumanoid` / `asSound` / `asProximityPrompt` / `asHighlight` / `asAttachment` / `asPointLight` / `asSpotLight` / `asSurfaceLight` / `asParticleEmitter(h) -> Option<Class>`.
  - `Engine.create(className, parent) -> Option<Instance>` (`writes`; supports world classes, `Model`, and client GUI classes on client), `Engine.destroy(h)` (`writes`).
  - `Engine.under(h, ancestor) -> bool` (`reads`), `Engine.waitForChild(h, name: string, timeout: number) -> Option<Instance>` (`reads, yields`, `timeout > 0`).
  - `Engine.clone(h) -> Option<OwnedInstance>` (`reads, writes`; works on world & client GUI handles; match `Some(o)` must consume `o` exactly once via `Engine.dispose(o)` or `parent_to(o, parent) -> Instance`; statements may precede and follow consumption and unwind safely if a preceding statement panics).
  - **Imperative instance actions (`writes in no_yield`)**: `Engine.playSound(s: Sound | AudioPlayer)`, `Engine.stopSound(s: Sound | AudioPlayer)`, `Engine.emitParticles(e: ParticleEmitter, count: int)`, `Engine.takeDamage(h: Humanoid, amount: number)`, `Engine.moveTo(h: Humanoid, target: Vector3)`, `Engine.applyImpulse(part: BasePart, impulse: Vector3)`.
  - **Attributes & Tags**: `Engine.getAttrString(h, name) -> Option<string>`, `Engine.getAttrNumber(h, name) -> Option<number>`, `Engine.getAttrBool(h, name) -> Option<bool>` (`reads`); `Engine.setAttrString`/`Number`/`Bool(h, name, v)`, `Engine.clearAttr(h, name)` (`writes`); `Engine.hasTag(h, tag) -> bool` / `Engine.getTagged(tag) -> Array<Instance>` (`reads`), `Engine.addTag(h, tag)` / `Engine.removeTag(h, tag)` (`writes`).
  - **Tweens** (`writes`): `Engine.tweenNumber` / `tweenColor` / `tweenVector3` / `tweenCFrame` / `tweenUDim2(h, prop: string, target, duration: number, EasingStyle, EasingDirection)` (literal `prop` validated at compile time against writable catalog).
  - `Engine.pivot(m)` (`reads`), `Engine.pivotTo(m, cf)` (`writes`), `Engine.blockcast(origin, size, dir, ignore)` / `Engine.raycast(origin, dir, ignore)` / `Engine.raycastAll(origin, dir) -> Option<SpatialHit>`, `Engine.partsInBox(center, size)` / `Engine.partsInRadius(center, radius) -> Array<Instance>` (`reads`). `Engine.onTouched(scope, part, fn(Instance) ...)` (`writes`), `Engine.onPromptTriggered(scope, prompt, fn(Player) ...)` (`server`, `writes`). Non-yielding event callbacks may perform non-yielding effects or submit `spawn(app)`/`detach(app)`.
- **Client World, Camera, GUI Narrowing & Input Events (`client` realm only)**:
  - **Roots (`reads in no_yield`)**: `Engine.localGui() -> Option<Instance>`, `Engine.localUserId() -> Option<int>`, `Engine.localCharacter() -> Option<Model>`, `Engine.localHumanoid() -> Option<Humanoid>`, `Engine.currentCamera() -> Option<Camera>`.
  - **Client narrowing (`reads`)**: `Engine.asCamera` / `asGuiObject` / `asGuiButton` / `asFrame` / `asScreenGui` / `asTextLabel` / `asTextButton` / `asImageLabel` / `asImageButton` / `asTextBox` / `asCanvasGroup` / `asScrollingFrame(h) -> Option<Class>`.
  - **Camera**: `Engine.cameraSubject(cam: Camera) -> Option<CameraSubject>` (`reads`), `Engine.partSubject(p: BasePart) -> CameraSubject` (`reads`), `Engine.humanoidSubject(h: Humanoid) -> CameraSubject` (`reads`), `Engine.setCameraSubject(cam: Camera, subj: CameraSubject)` (`writes`), `Engine.followCameraSubject(subj: CameraSubject) -> Connection` (`reads, writes`).
  - **Client events (`reads, writes in no_yield`, all return affine `Connection`; accept named functions or inline `|...| { ... }` closures)**:
    - `Engine.onActivated(btn: GuiButton, || { ... })`
    - `Engine.onMouseEnter(gui: GuiObject, || { ... })`, `Engine.onMouseLeave(gui: GuiObject, || { ... })`
    - `Engine.onMouseButton1Down(btn: GuiButton, || { ... })`, `Engine.onMouseButton1Up(btn: GuiButton, || { ... })`
    - `Engine.onTextChanged(box: TextBox, |text| { ... })`, `Engine.onFocusLost(box: TextBox, |enter| { ... })`
    - `Engine.onCameraChanged(|| { ... })`, `Engine.onChildrenChanged(parent: Instance | Model | Folder | ..., || { ... })`
    - `Engine.onInputBegan(|kind, key, processed| { ... })`, `Engine.onInputEnded(|kind, key, processed| { ... })`
- **Players (`server` realm only)**:
  - `Engine.getPlayers() -> Array<Player>` (`reads`), `Engine.userId(p) -> int` (`reads`), `Engine.underPlayers(p) -> bool` (`reads`), `Engine.character(p) -> Option<Model>` (`reads`), `Engine.currentCharacter(p, m) -> bool` (`reads`), `Engine.playerFromCharacter(m: Model) -> Option<Player>` (`reads`), `Engine.kick(p, msg)` (`writes`).
  - `Engine.playerAdded(scope_or_app, handler: fn(Player) ...)` / `Engine.playerRemoving(scope_or_app, handler)` / `Engine.characterAdded(scope_or_app, player: Player, handler: fn(Model) ...)` (`writes`).
- **Frame & Camera Override**:
  - `Engine.heartbeat(scope_or_app, fn(dt: number) ... in frame)` (`writes`).
  - `Engine.renderStep(scope_or_app, priority: int, fn(dt: number) ... in frame)` (`client` only, `writes`).
  - `Engine.cameraOverride(scope_or_app, priority: int, fn(dt: number) -> CFrame ... in frame)` (`client` only, `reads, writes`).
- **Services**:
  - `Engine.gameplaySeed() -> int uses io(entropy) in no_yield` (fresh `1..=2147483646` from `Random.new()`).
  - `Engine.logCustomEvent(p: Player, name: string, value: number) uses io(analytics) in no_yield` (`server`).
  - `Engine.httpGet(url) -> Result<string, string>`, `Engine.httpPost(url, body, contentType) -> Result<string, string>` (`server`, `io(http), yields`).
  - `Engine.messagingPublish(topic, msg) -> Result<(), string>` (`server`, `io(messaging), yields`), `Engine.messagingSubscribe(scope_or_app, topic, fn(string) ...) -> Result<(), string>` (`server`, `io(messaging), writes, yields`).
  - `Engine.datastoreGet(store, key)` or uncached `Engine.datastoreGetFresh(store, key) -> Result<Option<string>, string>`, `Engine.datastoreSet(store, key, val) -> Result<(), string>`, `Engine.datastoreRemove(store, key) -> Result<(), string>`, `Engine.datastoreUpdate(store, key, |cur| next) -> Result<Option<string>, string>` (atomic `UpdateAsync` with pure `fn(Option<string>) -> Option<string>` transform; returning `None` cancels write) (`server`, `io(datastore), yields`).
  - `Engine.userOwnsGamePass(userId: int, passId: int) -> Result<bool, string>` (`server`, `io(marketplace), yields`), `Engine.promptProductPurchase(p: Player, productId: int)`, `Engine.promptGamePassPurchase(p: Player, productId: int)` (`server`, `io(marketplace)`).

### Supported `Enum.<Family>.<Item>` Families (18 families, validated from Roblox API dump)
`EasingStyle`, `EasingDirection`, `KeyCode`, `FontWeight`, `FontStyle`, `Material`, `HighlightDepthMode`, `TextXAlignment`, `TextYAlignment`, `HorizontalAlignment`, `VerticalAlignment`, `FillDirection`, `ScaleType`, `AutomaticSize`, `PartType`, `HumanoidStateType`, `ApplyStrokeMode`, `BorderStrokePosition`.

### Unified Dump-Driven Roblox Properties (`h.<Prop>` / `h.set<Prop>(v)`)
Available on ALL typed Engine handles (`Instance`, `Folder`, `AudioPlayer`, `Model`, `BasePart`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, `PointLight`, `SpotLight`, `SurfaceLight`, `ParticleEmitter`, `Camera`, `GuiObject`, `GuiButton`, `Frame`, `ScreenGui`, `TextLabel`, `TextButton`, `ImageLabel`, `ImageButton`, `TextBox`, `CanvasGroup`, `ScrollingFrame`).
- Read `h.<Prop>` (`reads`), write `h.set<Prop>(value)` (`writes`). Validated against 54 classes / 400+ properties (query via `pristine bindings props [CLASS] [--json]`); emulated in-memory in `pristine test` alongside in-memory DataStore/Messaging/Marketplace mocks.

### Native Client UI (`UiCore`, `UiBuilder`, `UiView`, `UiSurface`)
- **`UiCore`** (builtin `UiBuilder` available in any client crate with zero dependencies):
  - Containers/widgets (pure): `.box()`, `.row()`, `.column()`, `.scroll()`, `.canvas()`, `.text(label: string)`, `.button(label: string)`, `.text_input(placeholder: string)`, `.image(asset: ImageAsset)`, `.image_url(url: string)`, `.image_button(asset: ImageAsset)`, `.spacer(w: int, h: int)` → `UiView`.
  - Surfaces (`writes`): `.surface()`, `.surface_named(name: string)` → `UiSurface`.
- **`UiView` fluent modifiers** (all return `UiView`, pure except handlers carry callback authority):
  - Tree: `.child(view)`, `.keyed_rows(items: Array<T>, |x| key_int_or_str, |x| view)`.
  - Identity/layout: `.name(s)`, `.size(UDim2)`, `.position(UDim2)`, `.anchor(Vector2)`, `.padding(px: int)`, `.padding_xy(x: int, y: int)`, `.padding_edges(t, r, b, l: int)`, `.gap(px: int)`, `.align_h(HorizontalAlignment)`, `.align_v(VerticalAlignment)`, `.z_index(z: int)`, `.visible(bool)`, `.clips(bool)`.
  - Styling: `.background(Color3, transparency: number)`, `.group_transparency(number)`, `.corner(UDim)`, `.stroke(Color3, thickness: number, transparency: number, ApplyStrokeMode, BorderStrokePosition)`, `.stroke_name(s)`, `.rim(name: string, color: Color3, thickness: number, transparency: number)` (named inner border stroke shorthand), `.text_color(Color3)`, `.text_size(int)`, `.font(Font)`, `.text_align(TextXAlignment)`, `.text_y_align(TextYAlignment)`, `.text_wrapped(bool)`, `.text_scaled(bool)`, `.text_transparency(number)`, `.image_color(Color3)`, `.image_transparency(number)`, `.scale_type(ScaleType)`, `.value(string)`, `.clear_on_focus(bool)`.
  - Events (`no_yield`, `reads, writes`): `.on_click(|| { ... })`, `.on_input(|| { ... })`, `.on_hover(|over: bool| { ... })`, `.on_press(|down: bool| { ... })`, `.on_text_change(|text: string| { ... })`, `.on_submit(|enter: bool| { ... })` (also accept named functions).
- **`UiSurface`**:
  - `.display_order(int) -> UiSurface` (`writes`), `.reset_on_spawn(bool) -> UiSurface` (`writes`), `.is_mounted() -> bool` (`reads`), `.mount() -> Connection` (`writes`), `.update(UiView) -> bool` (`writes`), `.mount_state(state: atom<T>, |snap| view) -> Connection` (`reads, writes`; synchronous reactive reconciliation + automatic cleanup on `dispose`).

---

## 7. Bundled standard library

Use `seq = { std = "arrays" }` under `[dependencies]`, then `use seq::{map, fold};`. Run `pristine resolve .`. See the [package guide](../std/README.md) or `pristine std NAME` for signatures and tests.

- `arrays` — `map filter filter_map flatten flat_map fold any all count_where find find_index partition zip enumerate reverse take drop_first chunks lower_bound_by binary_search_by`
- `collections` — `sorted_keys sorted_entries map_values merge_with frequencies index_by group_by distinct_by`
- `csv` — `parse_delimited parse_csv write_delimited write_csv`
- `format` — `group_digits grouped_int fixed_units compact_int`
- `math` — `INT_MAX INT_MIN checked_add checked_sub checked_product saturating_add saturating_sub ceil_div gcd lcm clamp01 smoothstep mix progress`
- `options` — `value_or value_or_else map_option then_option filter_option zip_options flatten_option ok_or collect_options`
- `random` — `Random seed state next unit index next_bool chance range_int range_number weighted_index choose shuffled weighted_index_real fork derive`
- `rate_limit` — `Bucket bucket available retry_after_ms try_take`
- `replication` — `Cursor Decision cursor restart snapshot patch generation revision is_waiting mark_stale should_apply needs_snapshot is_ignored`
- `results` — `map_ok map_err and_then recover ok_value err_value collect_results partition_results`
- `retry` — `Retry retry attempts succeeded exhausted finished next_action_ms start_attempt finish_attempt cancel`
- `stats` — `sum_int min_max sum mean variance sample_variance quantile median`
- `text` — `char_count slice_chars reverse_chars strip_prefix strip_suffix split_once lines words collapse_whitespace pad_left pad_right parse_int`
- `time` — `SECOND MINUTE HOUR DAY WEEK utc_day seconds_today until_midnight weekday period_index until_next elapsed split_seconds duration_text is_leap_year days_in_month from_ymd ymd iso_date parse_date`

---

## 8. Remotes & Content Contracts

### Typed Remotes
```pristine
// Shared crate (capabilities = ["remotes"]):
pub remote Move {
    request: { x: number, y: number },
    limits: { depth: 4, elements: 16, bytes: 256, rate: 20 per 1 s }
}
// Client crate (capabilities = ["writes", "remotes", ...]):
Move.send(Move.Request { x: 1.0, y: 2.0 })           // uses io(remotes)
let c = Move.onClient(handler)                       // Connection, receives Move.Request

// Server crate (capabilities = ["writes", "remotes", ...]):
Move.sendTo(player, Move.Request { x: 1.0, y: 2.0 }) // targeted send to one Player
let c = Move.onServer(|player, req| { ... })          // Connection, receives (Player, Move.Request)
```
Supported wire types: scalars (`bool`, `int`, `u32`, `i32`, `number`, refined `number`, `string`, `bytes`, `()`), Roblox datatypes (`Vector3`, `CFrame`, `Color3`, `Vector2`, `UDim`, `UDim2`, all 18 `Enum.*` families), `Option`, `Result`, `Array`, tuples, `Map<string|bytes|int|i32|u32|bool, V>`, and non-recursive plain records/enums (handles and `SpatialHit` are rejected).

### Content Contracts & Standalone Host Helpers
- `scene lobby: Folder = "Workspace/Lobby";` → `lobby() -> Option<Folder> uses reads` (any concrete ordinary class: `Folder`, `AudioPlayer`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, lights, `ParticleEmitter`).
- `asset icon: ImageAsset = "logo";` → `icon() -> ImageAsset` (resolved via `assets.json`; `ImageAsset | SoundAsset | MeshAsset`).
- Standalone emitted Luau modules expose test/host shims (`$engineHandle(inst)`, `$engineCounts()`, `$fromVector3`, `$toVector3`, `$fromCFrame`, `$toCFrame`, `$toColor3`, `$setTaskHost(host)`, `$profileCalls(label)`, `$profileEvents`, `$uiHost`) with zero `getfenv()` in linked Roblox builds.

---

## 9. Contracts & Verification

- Attach `requires <pure_bool_expr>` and `ensures <pure_bool_expr>` clauses to `fn`.
- Inside `ensures`, `result` names the return value and `old(expr)` captures entry values of `inout` parameters/fields.
- `pristine verify` sends arithmetic, `to_number`, `abs`/`sign`/`min`/`max`/`clamp`, assignments, branches, constant ranges (≤32 iterations), records, enums, maps and binary64 contracts to Z3. It can follow pure, non-generic, same-package helpers with `ensures` and by-value int/bool signatures up to eight calls deep.
- `verify = true` requires proof on build. Proved rows in `verify --json` include `runtime_checks`. See `pristine check-report` for elided checks. Release output defaults to `--!native`, `--!optimize 2`, mangling, inline guards and compact errors.

---

## 10. Manifest, Rojo, CLI and diagnostics

### `pristine.toml`
```toml
[crate]
name = "my_game"
version = "0.1.0"
realm = "client"  # "shared" (default) | "server" | "client" | "plugin"
capabilities = ["reads", "writes"]  # default ["fails"]
verify = false  # require proofs on build
release = false  # root default, CLI flags override

[dependencies]
random = { std = "random" }
local = { path = "../local" }
lib = { git = "https://...", tag = "v1.0.0" } # supports tag | branch | rev
```

### Rojo Place Markers
In any Rojo `.project.json` script or mapped `.luau` file:
- `-- pristine:module <crate_name>` (or `-- pristine:module server/<crate>` / `client/<crate>` in two-realm builds) — replaced with that crate's linked `ModuleScript`.
- `-- pristine:bootstrap` (or `-- pristine:bootstrap server` / `client` in two-realm builds) — replaced with the realm startup script (runs each package's optional `fn init(app: AppScope)` in dependency order, then root's optional `pub fn start()`). Server packages cannot be placed under `ReplicatedStorage`/`ReplicatedFirst`.

### CLI Commands
```sh
pristine init DIR [--realm shared|server|client|dual]
pristine check PATH [--json|--json=v1]
pristine check PROJECT [--client CLIENT] --rojo FILE [--json=v1]
pristine build PROJECT [--client CLIENT] --rojo FILE -o PLACE.rbxlx [--json=v1] [FLAGS]
pristine emit-tree PROJECT [--client CLIENT] --rojo FILE [FLAGS]
pristine emit PATH [--copy-report] [--sourcemap MAP.json] [-o OUT.luau] [FLAGS]
pristine run PATH FN [ARG ...] [RUN]
pristine test PATH [--seed U64] [--filter SUBSTR] [--json|--json=v1] [--root-only] [--fail-empty] [RUN]
pristine verify PATH [--json|--json=v1]
pristine resolve PROJECT [--offline]
pristine std [NAME]
pristine lint PATH [--metrics-only] [--max-cc N] [--max-loc N] [--json=v1]
pristine fuzz [PATH] [--seed U64] [--runs N] [--json=v1]
pristine check-report PATH [--json]
pristine bindings generate | inspect CLASS MEMBER call|read|write|connect|install | props [CLASS] [--json]
```
`PATH` accepts a file or project. `FLAGS` includes `--release --no-native --no-mangle --optimize 0|1|2`. `RUN` includes `--backend reference|lune` (default reference), `--release` (Lune), `--optimize 0|1|2`.

Require exit zero and [`--json=v1`](cli-v1.md) outcome `ok`. Replay via `result.replay.argv`. [Fuzz](quality-tools.md) root properties with PATH or compiler backends without it. See the [linked runner](linked-runner.md).

### Diagnostic Code Quick-Map
- `E0001`–`E0002`: Lexer / syntax error.
- `E0101`: Numeric literal out of range / non-finite.
- `E0201`–`E0214`: Type mismatch, duplicate name, missing return, unknown field/type/method, arity, non-exhaustive/duplicate match, invalid assignment/inout/refinement.
- `E0220`–`E0225`: Unknown/undeclared effect, invalid context (`frame`/`no_yield`), authority/capability violation, callable/signal mismatch.
- `E0230`–`E0232`: Affine resource/endpoint leak, double-move, invalid Roblox handle/property/read-only write.
- `E0250`–`E0252`: Property test or `remote` schema violation.
- `E0260`–`E0262`: Placement, `scene`, or `asset` error.
- `E0301`–`E0302`: Runtime/CLI entry argument or host error.
- `E0401`–`E0402`: Missing/ambiguous/cyclic `mod`, unknown or private `use` import.
- `R0001` numeric error, `R0002` assertion/refinement/bounds failure, `R0003` precondition, `R0004` unhandled failure, `R0005` recursive signal, `R0006` postcondition, `R0007` stalled or incomplete run.
- `V0000` proved, `V0001` refuted, `V0002` unknown, `V0003` timeout, `V0004` no declared contracts.

---

## 11. Verified Canonical Examples

### Pure Logic, Generics, Containers, Contracts & Tests
```pristine
record Stats { hp: int, max_hp: int, shield: int }
type Pair<A, B> = (A, B);

fn map<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    var out: Array<B> = []
    for x in xs { out = out.push(f(x)) }
    out
}

fn double_int(n: int) -> int { n * 2 }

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

pub fn summarize(scores: Map<string, int>, tags: Set<string>) -> Pair<number, int> in frame {
    let base = match scores.get("hero") { Some(v) => v, None => 0 }
    var tag_bytes = 0
    for tag in tags {
        tag_bytes = tag_bytes + byte_len(tag)
    }
    (to_number(base), tag_bytes + tags.len())
}

test "damage, generics, and containers" {
    let s = Stats { hp: 100, max_hp: 100, shield: 20 }
    let s1 = take_damage(s, 15)
    assert s1.hp == 100 && s1.shield == 5
    let s2 = take_damage(s1, 30)
    assert s2.hp == 75 && s2.shield == 0
    assert map([1, 2, 3], double_int) == [2, 4, 6]
    var m: Map<string, int> = Map.new()
    m["hero"] = 42
    let tags: Set<string> = Set.new().insert("b").insert("a")
    let (score, weight) = summarize(m, tags)
    assert score == 42.0 && weight == 4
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
pub fn parallel_sum() -> int uses writes, yields {
    let (tx, rx) = oneshot<int>()
    let (a, b) = sync {
        match tx.send(10) {
            Ok(_) => 32,
            Err(_) => 0,
        }
    } {
        match rx.finish() {
            Some(v) => v,
            None => 0,
        }
    }
    a + b
}

test "sync channels" {
    assert parallel_sum() == 42
}
```

### Client Crate: `UiCore`, Client `Engine.*` & Dump-Driven Properties (`realm = "client"`)
```pristine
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

pub fn watch_input(state: atom<Hud>) -> Connection uses reads, writes in no_yield {
    Engine.onInputBegan(|_, key, processed| {
        if !processed && key == "H" {
            state.update(|cur| Hud { ..cur, open: !cur.open })
        }
    })
}

fn render_hud(state: atom<Hud>, s: Hud) -> UiView in no_yield authority(reads, writes) {
    let bg = if s.open { Engine.rgb(30, 36, 48) } else { Engine.rgb(20, 22, 28) }
    UiCore.column()
        .name("Panel")
        .size(Engine.px(240, 120))
        .background(bg, 0.1)
        .corner(Engine.radius(8))
        .rim("PanelRim", Engine.rgb(90, 120, 180), 2.0, 0.25)
        .child(
            UiCore.button(concat("Clicks: ", int_text(s.clicks)))
                .size(Engine.px(240, 40))
                .on_click(|| { state.update(|cur| Hud { ..cur, clicks: cur.clicks + 1 }) })
        )
}

pub fn mount_panel(state: atom<Hud>) -> Connection uses reads, writes {
    let surface = UiCore.surface_named("DemoHud").reset_on_spawn(false)
    surface.mount_state(state, |s| render_hud(state, s))
}
```
