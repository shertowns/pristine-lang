local function rejected(fn, ...)
    local ok, err = pcall(fn, ...)
    assert(not ok and string.find(tostring(err), "E0301", 1, true), tostring(err))
end
local f = api.make_adder(1)
assert(f.invoke(9) == 10)
for _, value in {1.5, "x", math.huge, 0/0, 9007199254740992} do
    rejected(f.invoke, value)
end
rejected(f.invoke, nil)
assert(1 / api.int_id().invoke(-0.0) == math.huge)
local unit = api.make_unit_id()
assert(unit.invoke(0) == 0 and unit.invoke(1) == 1)
for _, value in {-0.01, 1.01, 0/0, math.huge} do
    rejected(unit.invoke, value)
end
local ignore = api.ignore()
assert(ignore.invoke(1, "ok"))
rejected(ignore.invoke, 1.5, "ok")
rejected(ignore.invoke, 1, 2)
local pack = api.make_pack().invoke
for _, bad in {{[2] = 9}, {1.2}, setmetatable({12}, {}), {hello = 9}} do
    rejected(pack, bad)
end
local raw = {42}
local stored = pack(raw)
raw[1] = 99
assert(api.first_item(stored) == 42)
assert(table.isfrozen(stored.f_items) and not table.isfrozen(raw))

local absent = api.absent()[1]
local row = {7}
local nested = api.pack_nested(table.freeze({absent, row}))
row[1] = 8
local saved = api.nested_values(nested)
assert(saved[1] == absent and saved[2][1] == 7)
assert(table.isfrozen(saved) and table.isfrozen(saved[2]) and not table.isfrozen(row))
assert(table.isfrozen(api.wrap()[1].invoke()))
assert(table.isfrozen(api.wrap_named()[1].invoke()))

local real = api.get_cb()
assert(real.invoke(9) == 10 and api.real_cb(9) == 10)
rejected(real.invoke, 1.5)
rejected(api.real_cb, 1.5)
local count = api.make_count(real)
assert(api.count_cb({real, f}) == 2 and count.invoke({real}) == 1)
assert(api.count_nested({{real}, {f}}) == 2)
assert(api.first_cb({real}, f) == real)
assert(api.first_cb({}, f) == f)
for _, bad in {"bad", {invoke = function() return 1 end}, api.make_word(), absent} do
    rejected(api.count_cb, {bad})
    rejected(api.count_nested, {{bad}})
    rejected(api.first_cb, {bad}, real)
    rejected(api.first_cb, {real}, bad)
    rejected(count.invoke, {bad})
end
print("ok")
