local function writes(fn, initial, fails)
    local seen, reads = {}, 0
    local ok, err = pcall(fn, {
        get = function() reads += 1 return initial end,
        set = function(value) table.insert(seen, value) end,
    })
    if fails then
        assert(not ok and string.find(tostring(err), "R0002", 1, true), tostring(err))
    else
        assert(ok, tostring(err))
    end
    assert(reads == 1, "a public loan must validate exactly one entry value")
    for _, value in seen do assert(table.isfrozen(value), "mutable value crossed set") end
    return seen
end
for _, fn in {api.write_profile, api.forward} do
    local history = writes(fn, api.initial())
    assert(#history == 3)
    assert(history[1].f_item.f_total == 1 and history[1].f_bag[1] == 1)
    assert(history[2].f_item.f_total == 2 and history[2].f_bag[1] == 1)
    assert(history[3].f_item.f_total == 2 and history[3].f_bag[1] == 3)
    for _, p in history do
        assert(table.isfrozen(p.f_item) and table.isfrozen(p.f_bag))
    end
end
local partial = writes(api.partial, api.initial(), true)
assert(#partial == 1 and partial[1].f_item.f_total == 11)
local items = writes(api.write_items, api.empty())
assert(#items == 2 and not items[1].second and items[2].second.f_total == 2)
assert(items[1].first.f_total == 1 and table.isfrozen(items[1].first))
local saved = api.save(items[1])
assert(not pcall(function() items[1].first.f_total = 10 end))
assert(api.read(saved).first.f_total == 1)
local raw = {5}
local values = writes(api.write_list, raw)
assert(not table.isfrozen(raw) and raw[1] == 5)
assert(#values == 2 and values[1][1] == 1 and values[2][1] == 2)
print("stable")
