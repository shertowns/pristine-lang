-- Test-only observation of the backing tables, without changing publication.
local luau = require("@lune/luau")
local counts = {}
local function loadModule()
    local types, watchers, sizes, snapshot
    local api = luau.load(luau.compile(source, {optimizationLevel = level}), {environment = {
        visit = function(t) counts[t] = (counts[t] or 0) + 1 end,
        instrument = function(a,b,c,d) types,watchers,sizes,snapshot = a,b,c,d end,
    }})()
    return api, types, watchers, sizes, snapshot
end
local api, types, watchers, sizes, snapshot = loadModule()
local raw, row = {7,8}, {9}
local a = api.setup(raw, table.freeze({row}))
local before = api.read(a)
raw[1], row[1] = -1, -2
assert(before.f_raw.first[1] == 7 and before.f_nested.first.f_values[1] == 7)
assert(before.f_rows[1][1] == 9 and table.isfrozen(before.f_rows[1]))
assert(table.isfrozen(before.f_stock) and table.isfrozen(before.f_stock.one))
assert(before.f_stock.one.f_total == 3 and before.f_stock.two.f_total == 7)
assert(not pcall(api.save, table.freeze(table.clone(before.f_stock))))
assert(not pcall(api.save, before.f_counts))
local other = loadModule()
assert(not pcall(other.save, before.f_stock))
assert(not pcall(function() before.f_stock.one.f_total = 0 end))

local seen = {}
watchers[a] = {[1] = function() table.insert(seen, api.read(a)) end}
table.clear(counts)
api.bump(a)
local middle = api.read(a)
assert(middle.f_stock == before.f_stock and middle.f_counts == before.f_counts)
assert((counts[before.f_stock] == nil) == fast and (counts[before.f_counts] == nil) == fast)
assert(counts[before.f_raw] and counts[before.f_nested] and counts[before.f_rows])
assert(#seen == 1 and seen[1] == middle and seen[1].f_balance == 1)
assert(api.apply(a, false).tag == "Err" and api.read(a) == middle and #seen == 1)
assert(api.apply(a, true).tag == "Ok")
local after = api.read(a)
assert(#seen == 2 and seen[2] == after and after.f_balance == 3)
assert(before.f_balance == 0 and middle.f_balance == 1)
assert(after.f_stock ~= before.f_stock and after.f_stock.two == nil and after.f_stock.three.f_total == 11)
assert(before.f_stock.one.f_total == 3 and middle.f_stock.two.f_total == 7)
for _, s in {before, middle, after} do
    local totals = api.inspect(s)
    assert(totals.f_1 == 2 and totals.f_2 == 2 and sizes[s.f_stock] == 2)
    assert(totals.f_0 == (if s == after then 16 else 10))
end
local decoded = api.load('{"u":{"title":"Shell","total":32,"weight":0.5,"enabled":false}}')
assert(decoded.tag == "Ok" and table.isfrozen(decoded.p_0) and table.isfrozen(decoded.p_0.u))
table.clear(counts)
local saved = api.view(api.save(decoded.p_0))
assert(saved.u.f_total == 32 and sizes[saved] == 1 and (counts[saved] == nil) == fast)

-- Reproduce a still-private builder with the right brand but a mutable root.
local private = table.clone(before.f_stock)
types[private], sizes[private] = types[before.f_stock], 2
local result = snapshot(private)
assert(counts[private] and result ~= private and table.isfrozen(result) and sizes[result] == 2)
private.one = nil
assert(result.one.f_total == 3)

-- A frozen shell with native descendants must take the recursive path.
local mutable = {31}
local wrapped = table.freeze({f_values = mutable})
local mixed = table.freeze({first = wrapped})
types[wrapped], types[mixed] = types[before.f_nested.first], types[before.f_nested]
sizes[mixed] = 1
local owned = snapshot(mixed)
mutable[1] = 32
assert(owned ~= mixed and counts[mixed] and counts[wrapped])
assert(owned.first.f_values[1] == 31 and table.isfrozen(owned.first.f_values))
assert(sizes[owned] == 1 and types[owned] == types[mixed] and types[owned.first] == types[wrapped])
print("isolated")
