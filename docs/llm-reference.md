# Pristine language and API reference

## 1. Rules and common pitfalls

- A trailing expression returns its value. `return expr` and `return` run cleanup and `inout` writeback. No early return in speculative code or for affine results.
- Use bounded loops or `while cond max(bound)`. No recursion.
- Use `mod[a,b] ?? 0` for remainder. Convert numbers explicitly with `to_number(n)`, `floor[x]`, `round[x]` or `trunc[x]`.
- Pass a mutable place to `fn inc(x: inout int)` as `inc(inout count)`. Evaluation is left to right with short-circuit `&&`, `||`.
- Read `h.Prop`, write `h.setProp(v)`. Closures require an expected type and immutable captures.
- Consume each affine value once. Drain task scopes before exit. A final `_ =>` covers remaining match arms only if they have no affine payloads.
- Records and collections are snapshots. Use `atom<T>` for shared state. See §2 for declaration terminators.

## 2. Syntax & Grammar

### Keywords and literals
- Use `//` for line comments.
- Strings compare by UTF-8 bytes. Escape with `\\`, `\"`, `\n`, `\r`, `\t`, `\0`.
- Decimal `42` and hex `0xff` default to `int`. Context can infer `u32`, `i32` or `number`. Finite floats use `.`, `e` or `E` (`0.5`, `1e-3`).
- The lexer reserves `record`, `enum`, `match`, `fn`, `pub`, `const`, `if`, `else`, `let`, `inout`, `var`, `option`, `uses`, `fails`, `test`, `assert`, `true`, `false`, `int`, `bool`, `string`, `number`, `u32`, `i32`.
- Context determines the meaning of `mod` (top-level `mod name;` vs expression `mod[a, b]`), `use`, `type`, `signal`, `resource`, `remote`, `scene`, `asset`, `model`, `property`, `requires`, `ensures`, `in`, `authority`, `where`, `for`, `range`, `while`, `max`, `return`, `break`, `continue`, `sync`, `race`, `branch`, `defer`, `deinit`, `async`, `close`, `join`, `dispose`, `move`, `spawn`, `detach`, `try`, `Some`, `None`, `Ok`, `Err`.

### Top-Level Declarations
```pristine
use dep::symbol;
use dep::{a, b, c};  // optional trailing comma
use "hyphen-dep"::{Score, add};  // quote hyphenated aliases
mod submodule;  // inline submodule.pr or submodule/mod.pr

pub const LIMIT: int = 100  // scalar or nested record literal, frozen on export
pub type Alias = OtherType;  // declare before use
pub type Health = number where 0 <= self && self <= 1000;

record Point { x: int, y: int }  // nominal value record (private fields outside crate unless wire/const)
resource record Session { conn: Connection, id: int }
enum Hit { Blocked, Damage(amount: int) }

signal OnScored: fn(int) -> () uses reads, writes in no_yield;  // package-private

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
property "commutativity" (a: int, b: int) { assert min(a, b) == min(b, a) } // pure only; generated cases
```

`pub derive Diver as diver version 2` generates checked encode/decode/restore/version/diff/patch functions. See [schemas](roblox-schemas.md) for `json_decode_strict<T>` and budgets. In a test, isolate services with `provide { Clock.fixed(1), Players.simulated(), DataStore.simulated(), Marketplace.simulated() } { ... }`.

### Statements & Expressions
- Bind with `let x = e` or `var x: T = e`. Either can omit the type. Discard a non-affine result with `let _ = e`. Unpack tuples with `let (a, _, b) = t` and owned records with `let Rec { a, b: alias } = r`.
- Assign to `var` or `inout` places with `x = e`, `rec.field = e`, `m[k] = v`, `arr[i] = v`. An invalid array write traps `R0001`.
- `if cond { a } else if cond2 { b } else { c }` requires equally typed arms. Only statements can omit `else`. A guard such as `if d == 0 { return 0 }` narrows `d != 0`. Use `if let v = failable[x] { ... }` for failure.
- `match val { E.A(x) => expr, _ => { stmts; expr } }`. Commas after block arms are optional. A block without a value returns `()`. Ignore payloads with `E.Hit(_, _)`.
- Closures at `fn(...)` sites include `|x| expr`, `|a, b| { ... }`, `|| expr`.
- Records and spread use `Point { x: 1, y }`, `Point { ..base, x: 2 }`, `Point { x: 2, ..base }`.
- Other values include `Hit.Blocked`, `Hit.Damage(10)`, `Some(v)`, `None`, `Ok(v)`, `Err(e)`, tuples of 2+ values `(a, b)` with projection `t.0`, arrays `[a, b, c]`.
- Loop with `for x in arr` or a set, `for i in range(start, end)`, `while cond max(bound)`, `for (k, v) in map`, `for item in rx` (`yields`) or `for (k, item) in owner_map.drain()`. Use `break`, `continue`, `return`.
Operators, low to high, group left to right.

1. `??` recovers from `fails`. In loops, `let v = opt[] ?? continue` skips a missing value. Use `?? break` to stop.
2. `||` then `&&`
3. `==`, `!=` then `<`, `<=`, `>`, `>=`
4. Word `|` then `^` then `&` then `<<`, `>>`. Shift by `int` 0..31. Right shift is arithmetic on `i32`, logical on `u32`.
5. `+`, `-` then `*`, `/`. Word arithmetic wraps. `int / int` yields `number`. Prove divisors nonzero (`E0207`) with checked arithmetic (`+ - * /`, unary `-`) on constants and local `let` aliases, guards (`x != 0`, `abs(x) >= 1e-8`) or bounds (`max(1.0,x)`, `clamp(x,1.0,10.0)`). `let` preserves each proof.
6. Prefix `!`, `-`, `~` (word complement), `try` (propagate `Err`).
7. Postfix `.field`, `.method(args)`, `(args)`, `[args]`, `opt[]`.

## 3. Types, Numerics & Refinements

- `bool`, `()`, `int` (±9007199254740991), `u32` (0..2³²−1), `i32` (−2³¹..2³¹−1), `number` (finite binary64). Integer overflow or nonfinite arithmetic raises `R0001` except wrapping word operations.
- `string` is UTF-8. Use `as_bytes(s)` for ordering. Raw `bytes` support equality and ordering, with CLI form `0x...`.
- Refine `number` in aliases, fields or parameters. `Health[x] ?? 0` catches out-of-range values. A refined value widens to `number` except through `inout`.
- Dense `Array<T>` uses zero-based indices. `Array<Option<T>>` keeps absent slots via a sentinel. `Map<K,V>` distinguishes missing keys from stored `None`. Keys can be `string`, `bytes`, `int`, `u32`, `i32`, `bool`, `Player`, `Instance`, payload-free enums or tuples/records of keys. `Set<T>` uses these key types. `atom<T>` shares state. `OwnerMap<K,V>` owns resources.
- `fn(A,B) -> R uses ... in ... authority(...)` excludes `uses fails` as a function value.
- Functions and aliases take up to 8 type parameters, e.g. `fn apply<A,B,F: fn(A) -> B>(x:A, f:F) -> B`. Infer from arguments, closures, bounds and expected results or write `map<int,string>(xs,f)`. `T: data` permits atom payloads, e.g. `fn read<T: data>(a: atom<T>) -> T uses reads { a.get() }`. Callbacks and affine resources cannot satisfy this bound. Data bounds, options, results, tuples and map values specialize at call sites. Export concrete wrappers to Luau.

- **Assets**: `ImageAsset`, `SoundAsset`, `MeshAsset`.
- **Roblox value types**: `Color3`, `Vector2`, `Vector3`, `CFrame`, `UDim`, `UDim2`, `Font`, `NumberSequenceKeypoint`, `NumberSequence`, `SpatialHit`, and all `Enum.Family` types (§6).
- **Roblox handle types**:
  - Cross-realm / world handles: `Instance`, `Folder`, `AudioPlayer`, `Model`, `Player`, `OwnedInstance` (affine clone owner), `BasePart`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, `PointLight`, `SpotLight`, `SurfaceLight`, `ParticleEmitter`.
  - Client handles (built-in, `realm = "client"`): `Camera`, `CameraSubject`, `GuiObject`, `GuiButton`, `Frame`, `ScreenGui`, `TextLabel`, `TextButton`, `ImageLabel`, `ImageButton`, `TextBox`, `CanvasGroup`, `ScrollingFrame`, plus native UI types `UiBuilder`, `UiView`, `UiSurface`.
- **Realm & task types**: `AppScope`, `Scope`, `TaskScope`, `TaskScope<io(...)>`, `Connection`, `Spawner<...>`, `Sender<T>`, `Receiver<T>`, `OneshotSender<T>`, `OneshotReceiver<T>`, `Completion<T>`, `Outcome<T>`, `Admission<T>`, `Panic`.

## 4. Effects, Call Contexts, Authority & Realms

- Declare `reads`, `writes`, `yields`, `fails`, `awaits` or `io(group)`. Groups are `analytics datastore http messaging marketplace remotes entropy roblox moderation capability_control`. Manifest `capabilities` uses bare names, defaults to `["fails"]` and covers tests.
- Contexts from strictest to loosest are `in frame` (frame-safe, default for pure or fails-only), `in no_yield` (no `yields` or `awaits`), `in serial` (may suspend, default for other effects).
- `authority(...)` bounds transitive and registered callback effects. Otherwise the compiler infers it.
- Realms are `shared` (default), `server`, `client` and `plugin`. Server and client may depend on shared code, never on each other.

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
- **`bytes` and JSON in frame code.** Use `as_bytes(s)`, `bytes_concat(a, b)`, `bytes_len(b)`, `bytes_contains(haystack, needle)`, `ascii_lower(b)` and `bytes_trim(b)`. For scalars, refined numbers, `Option`, `Array`, `Map<string, V>`, plain records and enums, use `json_encode(val) -> string` or `json_decode<T>(s: string) -> Result<T, string>`. Encoding sorts keys even in enum payloads and uses shortest round-tripping number digits. Decoding ignores unknown record fields and [checks depth through 64](quality-tools.md), counting the root at zero.

### Containers & Shared State
- **`Array<T>`** (0-based, snapshot values): `Array.repeat(v, n) -> Array<T>`, `arr.len() -> int`, `arr.get(i) -> Option<T>`, `arr[i]` (`uses fails`), `arr.set(i, v) -> Option<Array<T>>`, `arr[i] = v` (on `var`/`inout`), `arr.push(v)`, `arr.concat(other)`, `arr.slice(start, end)`, `arr.sort()` (scalars), `arr.sort_by(cmp)` (stable sort with `cmp: fn(T, T) -> int`, pure/`reads`).
- **`Map<K, V>`**: `let m: Map<K, V> = Map.new()`, pure reads `m.len() -> int`, `m.get(k) -> Option<V>` (distinguishes absent `None` vs present `Some(None)` on `Map<K, Option<T>>`), `m.contains(k) -> bool`, `m[k]` (`uses fails`), mutable place writes `m[k] = v` / `m.set(k, v)` and `m.remove(k)` (on `var`/`inout`), `for (k, v) in m` (scalar, `Player`, or payload-free `enum` keys).
- **`Set<T>`**: `let s: Set<T> = Set.new()` (type hints propagate through chained `.insert(...)`/`.remove(...)`), pure value methods: `s.len() -> int`, `s.contains(v) -> bool`, `s.insert(v) -> Set<T>`, `s.remove(v) -> Set<T>`, `s.remove_all(other) -> Set<T>`, `s.filter(|x| pred) -> Set<T>`, and deterministic sorted iteration `for x in s { ... }` (supports scalar and composite record/tuple/enum sets with `break`/`continue`).
- **`atom<T>`**: `let a = atom(init)` or `atom<T>(init)` (`writes`), `a.get() -> T` (`reads`), `a.set(v)` (`writes`), `a.update(|cur| next)` or `a.update(pure_inout_fn)` (`writes`), `a.transact(transition_fn [, req]) -> Result<R, E>` (`writes`; `transition_fn` is a pure concrete `fn(inout T [, Q]) -> Result<R, E>`; commits atomically on `Ok`, discards draft on `Err` or panic).
- **`OwnerMap<K, V>`**: `let om: OwnerMap<K, V> = OwnerMap.new()` (`writes`), `om.contains(k) -> bool`, `om.insert(k, v)` / `om.remove(k)` / `for (k, v) in om.drain() { ... }` (affine resource map).

### Concurrency, Scopes, Channels & Profiling
- Transfer synchronous owners to `let s = Scope.new()` with `s.own(handle)`. Consume the scope on normal exit with `dispose(s)` for LIFO cleanup or move it to another owner. `defer { ... }` runs LIFO on exit or unwind. Use `let next = move handle`, `dispose(handle)` or async `close(handle)`.
- `let t = TaskScope.new()` or `TaskScope<io(datastore)>.new()` owns tasks and async resources. `join(t)` drains. `close(t)` cancels and drains.
- `let (a,b) = sync { expr1 } { expr2 }` runs concurrently in source result order. Optional outer braces, no commas. `race { expr1 } { expr2 }` takes the first result, breaks ties in source order and cancels and drains losers. `branch { ... }` starts a scoped child. `sleep(seconds)` requires `yields` and nonnegative finite time.
- `profile.scope("label", || expr)` sets a MicroProfiler marker.
- `let (tx,rx) = channel<T>()` gives a copyable sender and affine receiver. Both `oneshot<T>()` ends are affine. `match tx.send(v) { Ok(_) => ..., Err(v) => ... }` returns rejected payloads. Unconditional subexpressions and assignments accept owned payloads.
- `rx.receive() -> Option<T>` needs `writes, yields` and leaves the receiver open. Consume it via `rx.finish()` (`Drained` queue or oneshot `Option<T>`), `for item in rx { ... }` or a consuming helper. `dispose(tx)` abandons a oneshot.
- In `fn init(app: AppScope)` use `match spawn(app) { ... } { Ok(done) => ..., Err(work) => dispose(work) }`. `detach(app)` and `scope.spawner()` also support admission. `done.await()` needs `awaits` and yields `Done(v)`, `Cancelled` or `Panicked(p)`. `game.bind_to_close(|| { ... }) -> Result<(), ()>` registers shutdown.
- `Parallel.map(items, worker)`, `Parallel.map_with(items, shared, worker)`, `Parallel.range(count, worker)`, `Parallel.range_with(count, shared, worker)` return `Array<R>` and need `yields in serial`. Direct, pure `in frame` workers use nonrecursive snapshots including captures. Exclude handles, `SpatialHit`, owners, atoms, sets, channels and closures as data. Configure Roblox Actors via `mod["$parallel"].configure(...)` and `pristine::parallel::ACTOR_WORKER_LUAU`. Reference and Lune run sequentially by default. Both range forms reject counts above 16,777,216 before dispatch.
- `let c = Tick.connect(handler)` also accepts `|n| { ... }` and optional second argument `scope`. Call `Tick.emit(42)`.

## 6. Roblox Engine, client, enums, properties and UI

### Datatypes, UI layout and geometry (`in frame`)
- `Engine.rgb(r,g,b)` takes bytes. `Engine.vector2(x,y)`, `Engine.center()` (0.5,0.5), `Engine.udim(scale,offset)`, `Engine.radius(px)`, `Engine.udim2(xs,xo,ys,yo)`, `Engine.px(w,h)`, `Engine.fill()` and `Engine.font(family,weight,style)` construct Roblox values.
- `Engine.numberSequence(points)` takes 2..20 `Engine.numberKeypoint(time,value,envelope)` values ordered from time 0 to 1 inclusive.
- `Engine.vector(x,y,z)`, `Engine.x/y/z(v)`, `Engine.delta(a,b)`, `Engine.add(a,b)`, `Engine.cross(a,b)`, `Engine.scale(v,s)`, `Engine.dot(a,b)`, `Engine.magnitude(v)`, `Engine.distance(a,b)`, `Engine.unit(v) -> Option<Vector3>`, `Engine.lerpVector(a,b,t)`.
- `Engine.pose(pos,rx,ry,rz)`, `Engine.position(cf)`, `Engine.lookAt(pos,target) -> Option<CFrame>`, `Engine.lerpPose(a,b,t)`, `Engine.rightVector(cf)`, `Engine.upVector(cf)`, `Engine.lookVector(cf)`. Convert frames with `Engine.toWorld/toLocal(base,cf)` and vectors with `Engine.pointToWorld/directionToWorld/pointToLocal/directionToLocal(cf,v)`.

`Engine.lifetime(scope_or_app)` creates a copyable `Lifetime`. Guard work after a yield with `Engine.alive(life)`. `life.own(connection)` and `Engine.onCleanup(life,|| {...})` drain on parent disposal or `Engine.endLifetime(life)`. See [scopes](roblox-lifecycle.md).

### World and time
- Read monotonic `Engine.clock()` or synchronized `Engine.serverTime()` in frame code. `Engine.workspace()` returns a read-only root. `Engine.asInstance(h)` widens ordinary handles.
- `Engine.findChild(h,name)`, `Engine.findChildPath(h,pathArray)`, `Engine.parent(h)` return `Option<Instance>`. `Engine.getChildren(h)` returns an array. `Engine.waitForChild(h,name,timeout)` yields with positive timeout. Narrow with `Engine.asBasePart(h) -> Option<BasePart>` or `asPart/asMeshPart/asFolder/asAudioPlayer/asModel/asHumanoid/asSound/asProximityPrompt/asHighlight/asAttachment/asPointLight/asSpotLight/asSurfaceLight/asParticleEmitter`. Check ancestry via `Engine.under(h,ancestor)`.
- `Engine.create(className,parent) -> Option<Instance>` and `Engine.destroy(h)` write. `Engine.clone(h) -> Option<OwnedInstance>` reads and writes. Consume `Some(o)` once via `Engine.dispose(o)` or `parent_to(o,parent) -> Instance`. Unwind cleans up on panic.
- Actions (`writes in no_yield`) include `Engine.playSound(s)`, `Engine.stopSound(s)` for Sound/AudioPlayer, `Engine.emitParticles(e,count)`, `Engine.takeDamage(h,amount)`, `Engine.moveTo(h,target)`, `Engine.applyImpulse(part,impulse)`.
- `Engine.getAttrString/Number/Bool(h,name)` returns options. `Engine.setAttrString/Number/Bool(h,name,v)`, `Engine.clearAttr(h,name)`, `Engine.hasTag(h,tag)`, `Engine.getTagged(tag)`, `Engine.addTag(h,tag)`, `Engine.removeTag(h,tag)`.
- `Engine.tweenNumber/tweenColor/tweenVector3/tweenCFrame/tweenUDim2(h,prop,target,duration,style,direction)` checks the literal writable property.
- `Engine.pivot(m)`, `Engine.pivotTo(m,cf)`. `Engine.blockcast(origin,size,dir,ignore)`, `Engine.raycast(origin,dir,ignore)`, `Engine.raycastAll(origin,dir)` return `Option<SpatialHit>`. Inspect with `Engine.hitDistance(h)`, `Engine.hitPosition(h)`, `Engine.hitNormal(h)` and `Engine.hitInstance(h) -> Option<Instance>`. `Engine.partsInBox(center,size)`, `Engine.partsInRadius(center,radius)` return instance arrays.
- `Engine.onTouched(scope,part,|instance| {...})` and server `Engine.onPromptTriggered(scope,prompt,|player| {...})` require `writes`. Non-yielding handlers can submit `spawn(app)` or `detach(app)`.

### Client
- [`roblox/input`](roblox-input.md) binds typed `KeyCode` arrays, optional `GuiButton` touch controls and thumbsticks. `bind_button` and `bind_direction` return `Result<Lifetime,string>`. Test via `provide { Input.simulated() }`.
- Optional roots (`reads in no_yield`) include `Engine.localGui()`, `Engine.localUserId()`, `Engine.localCharacter()`, `Engine.localHumanoid()` and `Engine.currentCamera()`.
- Narrow with `Engine.asCamera/asGuiObject/asGuiButton/asFrame/asScreenGui/asTextLabel/asTextButton/asImageLabel/asImageButton/asTextBox/asCanvasGroup/asScrollingFrame(h) -> Option<Class>`.
- `Engine.cameraSubject(cam) -> Option<CameraSubject>`, `Engine.partSubject(part)`, `Engine.humanoidSubject(h)`, `Engine.setCameraSubject(cam,subj)`, `Engine.followCameraSubject(subj) -> Connection`.
- Events return affine `Connection` (`reads, writes in no_yield`). Pass a named function or closure.
  - `Engine.onActivated(btn,f)`, `Engine.onMouseEnter(gui,f)`, `Engine.onMouseLeave(gui,f)`, `Engine.onMouseButton1Down(btn,f)`, `Engine.onMouseButton1Up(btn,f)`, `Engine.onCameraChanged(f)`, `Engine.onChildrenChanged(parent,f)` use zero arguments.
  - `Engine.onTextChanged(box,|text| {...})`, `Engine.onFocusLost(box,|enter| {...})`, `Engine.onInputBegan(|kind,key,processed| {...})` and `Engine.onInputEnded`.

### Server players, frame updates and services
- `Engine.getPlayers() -> Array<Player>`, `Engine.userId(p)`, `Engine.underPlayers(p)`, `Engine.character(p) -> Option<Model>`, `Engine.currentCharacter(p,m)`, `Engine.playerFromCharacter(m) -> Option<Player>` read. `Engine.kick(p,msg)` writes.
- `Engine.playerAdded(scope,|player| {...})`, `Engine.playerRemoving(scope,f)` and `Engine.characterAdded(scope,player,|model| {...})` use Scope or AppScope.
- `Engine.heartbeat(scope,f)` takes an `in frame` handler with `dt: number`. Client `Engine.renderStep(scope,priority,f)` and `Engine.cameraOverride(scope,priority,f)` use the same arguments. Camera callbacks return CFrame.
- `Engine.gameplaySeed() -> int uses io(entropy) in no_yield` returns 1..2147483646. `Engine.guid()` returns a fresh string. Other services below are server-only.
- `Engine.logCustomEvent(player,name,value)` uses `io(analytics)`. `Engine.httpGet(url)` and `Engine.httpPost(url,body,contentType)` yield with `io(http)` and return `Result<string,string>`. `Engine.messagingPublish(topic,msg)` and `Engine.messagingSubscribe(scope,topic,|msg| {...})` yield with `io(messaging)`. Subscription also writes.
- `io(datastore), yields` covers `Engine.datastoreGet(store,key)`, uncached `Engine.datastoreGetFresh(store,key)`, `Engine.datastoreSet(store,key,val)`, `Engine.datastoreRemove(store,key)`, `Engine.datastoreUpdate(store,key,|current| next)`, `Engine.datastoreUpdateUser(store,key,user,transform)`, `Engine.orderedBest` and `Engine.orderedTop`. Get/update return `Result<Option<string>,string>`. The pure transform may run repeatedly. Returning `None` cancels.
- `Engine.userOwnsGamePass(userId,passId) -> Result<bool,string>` yields. `Engine.promptProductPurchase(p,id)` and `Engine.promptGamePassPurchase(p,id)` prompt. All use `io(marketplace)`.

- `Engine.bindReceiptHandler(owner,|user,product,id,paid| {...})` or legacy `Engine.processReceipt` installs one serial handler returning `bool`. Use `io(marketplace), writes` and check the registration result. Confirm only durable grants. Test with `Marketplace.deliver(user,product,id,paid)`.

### [Full Roblox API](../crates/pristine/bindings/README.md)

Add `"roblox"` to crate capabilities and `io(roblox)` to functions that call Studio APIs. Use literal names in `Roblox.new("Part")` and `Roblox.getService("Lighting")`. Use `Roblox.newIn(owner, "Part")` or `Roblox.cloneIn(owner, source)` for cleanup via `Scope`, `AppScope` or `Lifetime`. On `Roblox.Part`, `h.Name` needs `reads`, `h.setName(v)` needs `writes`, and methods need both. Dispose or transfer each `Connection` from events and registration methods. Inspect `native` for realm, context, effects and callback types. `UpdateAsync` transforms must be pure and cannot acquire owners. Decode snapshots with `Roblox.asDictionary` and `Roblox.asArray`. Recheck handles after suspension (`L0006`).

`Enum.Family.Item` covers every family, including `EasingStyle`, `EasingDirection`, `FontWeight`, `FontStyle`, `HighlightDepthMode`, `FillDirection`, `AutomaticSize`, `PartType`, `HumanoidStateType`. `Enum.Font` differs from `Font`.

### Native Client UI (`UiCore`, `UiBuilder`, `UiView`, `UiSurface`)
- [Reactive HUDs](roblox-ui.md) use `std/roblox/ui`, keyed lists, transitions and lifetime cleanup.
- **`UiCore`** is the client `UiBuilder`.
  - Containers/widgets (pure): `.box()`, `.row()`, `.column()`, `.scroll()`, `.canvas()`, `.text(label: string)`, `.button(label: string)`, `.text_input(placeholder: string)`, `.image(asset: ImageAsset)`, `.image_url(url: string)`, `.image_button(asset: ImageAsset)`, `.spacer(w: int, h: int)` → `UiView`.
  - Surfaces (`writes`): `.surface()`, `.surface_named(name: string)` → `UiSurface`.
- **`UiView` fluent modifiers** (pure, with latent callback authority):
  - Tree: `.child(view)`, `.keyed_rows(items: Array<T>, |x| key_int_or_str, |x| view)`.
  - Identity/layout: `.name(s)`, `.size(UDim2)`, `.aspect_ratio(number)`, `.max_size(w,h)`, `.position(UDim2)`, `.anchor(Vector2)`, `.padding(px: int)`, `.padding_xy(x: int, y: int)`, `.padding_edges(t, r, b, l: int)`, `.gap(px: int)`, `.align_h(HorizontalAlignment)`, `.align_v(VerticalAlignment)`, `.z_index(z: int)`, `.visible(bool)`, `.clips(bool)`.
  - Styling: `.background(Color3, transparency: number)`, `.group_transparency(number)`, `.fade(seconds)` (canvas, 0–10), `.corner(UDim)`, `.stroke(Color3, thickness: number, transparency: number, ApplyStrokeMode, BorderStrokePosition)`, `.stroke_name(s)`, `.rim(name: string, color: Color3, thickness: number, transparency: number)` (inner border), `.text_color(Color3)`, `.text_size(int)`, `.font(Font)`, `.text_align(TextXAlignment)`, `.text_y_align(TextYAlignment)`, `.text_wrapped(bool)`, `.text_scaled(bool)`, `.text_limits(min,max)`, `.text_transparency(number)`, `.image_color(Color3)`, `.image_transparency(number)`, `.scale_type(ScaleType)`, `.value(string)`, `.clear_on_focus(bool)`.
  - Events (`no_yield`, `reads, writes`): `.on_click(|| { ... })`, `.on_input(|| { ... })`, `.on_hover(|over: bool| { ... })`, `.on_press(|down: bool| { ... })`, `.on_text_change(|text: string| { ... })`, `.on_submit(|enter: bool| { ... })` (also accept named functions).
- **`UiSurface`**:
  - `.display_order(int)`, `.reset_on_spawn(bool)`, `.full_bleed(bool)` return the surface (`writes`). `.is_mounted()`, `.is_current()` read ownership and frame validity. `.mount() -> Connection` and `.update(UiView) -> bool` require `writes`. `.mount_state(atom,|s| view)` and `.mount_sized(atom,|s,w,h| view)` react to changes (`reads,writes`). Dispose the returned `Connection`.

## 7. Bundled standard library

Use `seq = { std = "arrays" }` under `[dependencies]`, then `use seq::{map, fold};`. Run `pristine resolve .`. See the [package guide](../std/README.md) or `pristine std NAME` for signatures and tests.

- `arrays` — `map filter filter_map flatten flat_map fold any all count_where find find_index partition zip enumerate reverse take drop_first chunks lower_bound_by binary_search_by`
- `collections` — `sorted_keys sorted_entries map_values merge_with frequencies index_by group_by distinct_by`
- `combat` — `Health Damage restore_health health hp max_hp shield max_shield alive reduced absorbed hp_lost overkill defeated incoming strike heal recharge revive`
- `cooldown` — `Charges charges available wait_ms spend refill`
- `csv` — `parse_delimited parse_csv write_delimited write_csv`
- `ecs` — `Entity Store<T> World world count alive create destroy entities store put component remove_component compact query query_pair`
- `effects` — `Effects Effect effects stacks remaining_ms apply_effect dispel active_effects advance_effects`
- `format` — `group_digits grouped_int fixed_units compact_int`
- `geometry` — `Vec2 Rect magnitude direction distance point_at rect contains_point overlaps closest_point circle_overlaps segment_rect nearest`
- `graph` — `Edge Graph MAX_VERTICES MAX_EDGES MAX_COST graph vertex_count edge_count full_budget distances route`
- `grid` — `MAX_CELLS Grid grid cell coords walkable set_blocked paint neighbors flow_field path`
- `input` — `digital stick Action action held held_ms press release consume_press clear_action`
- `inventory` — `Bundle Bag restore_bag bag contents quantity free_slots add take exchange trade`
- `layout` — `Panel viewport inset bounds position_px size_px contains_pixel SlotGrid layout_grid slot slot_at visible_rows`
- `leaderboard` — `Entry Place Board leaderboard board_size best_scores score_of submit_score rank_of page`
- `leases` — `Lease vacant restore_lease lease_observed holds acquire renew release_lease`
- `localization` — `Translation MAX_PATTERN_BYTES MAX_MESSAGE_BYTES Catalog escape_rich_text format_text catalog message rich_message`
- `loot` — `LootTable loot_table total_weight select_ticket draw draw_pity`
- `math` — `INT_MAX INT_MIN checked_add checked_sub checked_product saturating_add saturating_sub ceil_div gcd lcm clamp01 smoothstep mix progress`
- `motion` — `Spring Keyframe spring_step damp angle_delta turn_toward sine_in_out cubic_out cubic_in_out sample_track`
- `netcode` — `Prediction<C> Inbox Correction prediction resume_prediction enqueue unconfirmed resend reconcile inbox acknowledged receive_command advance_inbox History<T> history insert_sample sample_at`
- `options` — `value_or value_or_else map_option then_option filter_option zip_options flatten_option ok_or collect_options`
- `palette` — `RGB rgb8 channels color3 to_hex from_hex hsv to_hsv blend_rgb luminance contrast contrasting_text`
- `priority_queue` — `Job PriorityQueue MAX_CAPACITY priority_queue queue_size peek_min enqueue pop_min`
- `progression` — `Track track level total_xp capped remaining_xp level_fraction earn`
- `projectiles` — `trajectory intercept sweep_spheres bounce`
- `proximity` — `PointIndex MAX_POINTS MAX_BUCKETS point_index point_at_id within closest`
- `random` — `Random seed state next unit index next_bool chance range_int range_number weighted_index choose shuffled weighted_index_real fork derive`
- `rate_limit` — `Bucket bucket available retry_after_ms try_take`
- `receipts` — `Log Credits receipts lookup remember credited grant_credit`
- `replication` — `Cursor Decision cursor restart snapshot patch generation revision is_waiting mark_stale should_apply needs_snapshot is_ignored`
- `results` — `map_ok map_err and_then recover ok_value err_value collect_results partition_results`
- `retry` — `Retry retry attempts succeeded exhausted finished next_action_ms start_attempt finish_attempt cancel`
- `roblox/commerce` — `ResolveSession ReceiptSaved Products products settle install_products install_legacy_products has_pass prompt_pass prompt_product`
- `roblox/entities` — `watch_instance Attach watch_tagged Scene scene scene_world entity_for instance_for bind_entity`
- `roblox/input` — `ActionContext ButtonChanged DirectionChanged action_context bind_button bind_direction`
- `roblox/leaderboard` — `submit_best top_scores`
- `roblox/lifecycle` — `PlayerReady CharacterReady watch_players watch_character`
- `roblox/prediction` — `Command Update Simulation<S,C> simulation valid_simulation stamp correction restore_state input_capacity command_frame command_text read_command`
- `roblox/prediction_client` — `Controller<S,C> reconcile_player resync_player display pending_inputs submit_input pump_inputs watch_game leave_game play_game`
- `roblox/prediction_server` — `Authority<S,C> listen_game listen_observed_game host_game host_observed_game admit_player authoritative correction_issue correct_player flush_game close_game`
- `roblox/profile` — `Restore LoadEdit GrantProduct PurchaseLog Profile FinalSave Profiles profiles profiles_with_final_save profile_data active_profile profile_user profile_generation purchase_usage purchase_ready stage_profile save_profile autosave release_profile open_profile open_profile_with_edit propose_purchase commit_purchase autosave_due shutdown_profiles`
- `roblox/replica` — `Ready Packet Codec<T> REPLICA_BYTES replica valid_codec Peer<T> peer active_session replace_owner caught_up valid_ready accept_ready next_packet ReplicaView<T> begin_view restart_view request current waiting problem receive_packet`
- `roblox/replica_client` — `Subscriber<T> replica_state latest poll restart watch unsubscribe subscribe`
- `roblox/replica_server` — `Distributor<T> listen bind_owner owns_stream delivery_issue flush close_server serve`
- `roblox/ui` — `Theme Click theme ocean panel label counter_text counter fraction meter action_button fade_row keyed_list screen mount_ui mount_responsive`
- `simulation` — `Clock TickBatch fixed_clock steps skipped alpha remainder_ms reset_clock advance`
- `state_machine` — `Rule Timeout Change Machine State MAX_TRANSITIONS machine start_machine current entered_ms entry_id deadline_ms send advance`
- `stats` — `sum_int min_max sum mean variance sample_variance quantile median`
- `text` — `char_count slice_chars reverse_chars strip_prefix strip_suffix split_once lines words collapse_whitespace pad_left pad_right parse_int`
- `time` — `SECOND MINUTE HOUR DAY WEEK utc_day seconds_today until_midnight weekday period_index until_next elapsed split_seconds duration_text is_leap_year days_in_month from_ymd ymd iso_date parse_date`
- `timers` — `Alarm Timers timers pending next_due_ms schedule after cancel_timer drain_due`
- `worldgen` — `Cell Terrain MAX_CHUNK_CELLS cell_value chunk_address terrain height_at heightmap scatter`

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
Wire types include scalars (`bool`, `int`, `u32`, `i32`, `number`, refined `number`, `string`, `bytes`, `()`), Roblox values (`Vector3`, `CFrame`, `Color3`, `Vector2`, `UDim`, `UDim2`, all `Enum.*` families), `Option`, `Result`, `Array`, tuples, `Map<string|bytes|int|i32|u32|bool, V>`, and non-recursive plain records/enums. Handles, `Roblox.*` and `SpatialHit` are rejected.

Linked clients wait during root module loading for the used events in `ReplicatedStorage.Remotes`. All waits share a 30-second budget. Missing or mistyped events fail startup before any initializer runs. Sending and subscribing stay non-yielding.

### Content Contracts & Standalone Host Helpers
- `scene lobby: Folder = "Workspace/Lobby";` → `lobby() -> Option<Folder> uses reads` (any concrete ordinary class: `Folder`, `AudioPlayer`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, lights, `ParticleEmitter`).
- `asset icon: ImageAsset = "logo";` → `icon() -> ImageAsset` (resolved via `assets.json`; `ImageAsset | SoundAsset | MeshAsset`).
- Standalone emitted Luau modules expose test/host shims (`$engineHandle(inst)`, `$engineCounts()`, `$fromVector3`, `$toVector3`, `$fromCFrame`, `$toCFrame`, `$toColor3`, `$setTaskHost(host)`, `$profileCalls(label)`, `$profileEvents`, `$uiHost`) with zero `getfenv()` in linked Roblox builds.

## 9. Contracts & Verification

- [Models](models.md) use pure functions. Write `model "name" {initial:init,actions:enabled,step:apply,invariant:valid}` for `()->S`, `(S)->Array<A>`, `(S,A)->S` and `(S)->bool|Result<(),string>`.
- Attach `requires <pure_bool_expr>` and `ensures <pure_bool_expr>` clauses to `fn`.
- Inside `ensures`, `result` names the return value and `old(expr)` captures entry values of `inout` parameters/fields.
- `pristine verify` sends arithmetic, `to_number`, `abs`/`sign`/`min`/`max`/`clamp`, assignments, branches, constant ranges (≤32 iterations), records, enums, maps and binary64 contracts to Z3. It can follow pure, non-generic, same-package helpers with `ensures` and by-value int/bool signatures up to eight calls deep.
- `verify = true` requires proof on build. Proved rows in `verify --json` include `runtime_checks`. See `pristine check-report` for elided checks. Release output defaults to `--!native`, `--!optimize 2`, mangling, inline guards and compact errors.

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
Use one `-- pristine:module <crate_name>` per package and `-- pristine:bootstrap` per realm. Dual builds prefix modules with `server/` or `client/` and append the realm to bootstrap. Bundled helpers embed in root or use `std/name`. Optional `fn init(app: AppScope)` runs in dependency order before root `pub fn start()`. Keep server code out of `ReplicatedStorage` and `ReplicatedFirst`. Large packages [split automatically](../CONTRIBUTING.md#split-packages).

### CLI Commands
```sh
pristine COMMAND --help
pristine init DIR [--realm shared|server|client|dual]
pristine check PATH [--json|--json=v1]
pristine check PROJECT [--client CLIENT] --rojo FILE [--json=v1]
pristine build PROJECT [--client CLIENT] --rojo FILE -o PLACE.rbxlx [--json=v1] [FLAGS]
pristine emit-tree PROJECT [--client CLIENT] --rojo FILE [FLAGS]
pristine emit PATH [--copy-report] [--sourcemap MAP.json] [-o OUT.luau] [FLAGS]
pristine run PATH FN [ARG ...] [RUN]
pristine test PATH [--seed U64] [--filter SUBSTR] [--json|--json=v1] [--root-only] [--fail-empty] [--affected|--test-indices IDS] [--schedule IDS|--schedule-seed U64 [--schedule-runs N]] [RUN]
pristine explore PATH [NAME] [--require-exhaustive|--runs N|--trace INDICES] [--confirm-lune] [--json=v1]
pristine verify PATH [--json|--json=v1]
pristine resolve PROJECT [--offline]
pristine std [NAME]
pristine lint PATH [--include-tests] [--metrics-only] [--max-cc N] [--max-loc N] [--max-file-loc N] [--max-nesting N] [--max-params N] [--json=v1]
pristine fuzz [--seed U64] [--runs N] [--case INDEX] [--json=v1]
pristine fuzz PATH [--model NAME] [--seed U64] [--runs N] [--filter SUBSTR] [--backend reference|lune|both] [--release] [--optimize 0|1|2] [--json=v1]
pristine check-report PATH [--json]
pristine bindings stats
pristine bindings props [CLASS] [--json]
pristine bindings enums [FAMILY] [--json]
pristine bindings inspect CLASS MEMBER call|read|write|connect|install
pristine bindings generate [CLASS]
pristine bindings generate --reviewed
pristine bindings luau [CLASS] [--plugin]
```
Use `--latest` or `--dump FILE` for one bindings command (except `--reviewed`). Set `PRISTINE_API_DUMP` to `latest` or a file path for compilation. Local dumps need no Python. Set `PRISTINE_Z3` to override the solver executable.

`PATH` = file/project. `FLAGS` = `--release --no-native --no-mangle --optimize 0|1|2`. `RUN` = `--backend reference|lune` (default reference), `--release` (Lune), `--optimize 0|1|2`.

Check exit 0 and [v1](cli-v1.md) `ok`. Replay `result.replay.argv`. See [quality tools](quality-tools.md) and [linked runner](linked-runner.md).

### Diagnostics

| Code | Check |
|---|---|
| `E0001`–`E0002`, `E0101` | Syntax, nesting, numeric literals |
| `E0201`–`E0214` | Names, types, return values, arity, match coverage, assignments, refinements |
| `E0220`–`E0225` | Effects, contexts, authority, capabilities, callables and signals |
| `E0230`–`E0232` | Affine ownership, endpoints, Roblox handles and properties |
| `E0250`–`E0254` | Properties, remotes, models, schedules |
| `E0260`–`E0262` | Placement, scenes and assets |
| `E0301`, `E0302` | Host values, arguments and [compiler limits](quality-tools.md#source-size-and-generated-luau) |
| `E0401`–`E0402` | Modules and imports |

## 11. Verified Canonical Examples

### Damage, contracts and collections
```pristine
record Stats { hp: int, max_hp: int, shield: int }
type Pair<A, B> = (A, B);

fn map<A, B>(xs: Array<A>, f: fn(A) -> B) -> Array<B> {
    var out: Array<B> = []
    for x in xs { out = out.push(f(x)) }
    out
}

pub fn double_scores(xs: Array<int>) -> Array<int> {
    map(xs, |x| { x * 2 })
}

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

test "damage and score" {
    assert double_scores([1, 2]) == [2, 4]
    let s = Stats { hp: 100, max_hp: 100, shield: 20 }
    let s1 = take_damage(s, 15)
    assert s1.hp == 100 && s1.shield == 5
    let s2 = take_damage(s1, 30)
    assert s2.hp == 75 && s2.shield == 0
    var m: Map<string, int> = Map.new()
    m["hero"] = 42
    let tags: Set<string> = Set.new().insert("b").insert("a")
    let (score, weight) = summarize(m, tags)
    assert score == 42.0 && weight == 4
}
```

### Atomic updates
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

### Channels and cleanup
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

### Client UI and Engine properties (`realm = "client"`)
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
