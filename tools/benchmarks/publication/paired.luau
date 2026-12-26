-- Two separately compiled releases, with fresh instances for traversal counts.
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")
local serde = require("@lune/serde")
local args = process.args
local repetitions = assert(tonumber(args[3]))
local results = {}
local function prepare(directory, case, n, batch)
    local source = fs.readFile(directory.."/"..case..".luau")
    local function load(code, env)
        return luau.load(luau.compile(code, {optimizationLevel=2}), {environment=env})()
    end
    local f = if case == "change" then "replace" else "bump"
    local anchor = "local nextChild = immutable_snapshot(child)"
    local pos = assert(string.find(source, anchor, 1, true))
    assert(not string.find(source, anchor, pos+1, true))
    local edges, entries, root = 0, 0, nil
    local traced = load(source:sub(1, pos-1).."visit(value); "..source:sub(pos), {
        visit=function(t) edges += 1 if t == root then entries += 1 end end,
    })
    local state = traced.setup(n)
    local old = traced.read(state)
    root = old.f_inventory
    edges, entries = 0, 0
    traced[f](state)
    local saved = traced.read(state)
    assert(saved.f_balance == 1 and old.f_balance == 0)
    assert((saved.f_inventory == root) == (case ~= "change"))
    local api = load(source, {})
    local h = api.setup(n)
    local before = api.read(h)
    local timed = api[f]
    local row = {edges=edges, unchanged_entries=entries, samples={}, batch=batch}
    local ticks = 0
    local function run(measure)
        local started = os.clock()
        for _=1,batch do timed(h) end
        local cost = (os.clock() - started)*1e6/batch
        ticks += batch
        local after = api.read(h)
        assert(before.f_balance == 0 and after.f_balance == ticks and cost > 0)
        if case == "change" then
            assert(before.f_inventory["0"].f_total == 0 and after.f_inventory["0"].f_total == ticks)
            assert(after.f_inventory["1"] == before.f_inventory["1"])
        else
            assert(before.f_inventory == after.f_inventory)
        end
        if measure then table.insert(row.samples, cost) end
    end
    return {measure=run, row=row}
end
for _, spec in {
    {"profile",0,1024}, {"profile",100,256}, {"profile",2000,64},
    {"flat",100,256}, {"flat",2000,64}, {"fast",100,1024}, {"fast",2000,1024},
    {"arrays",100,128}, {"change",100,128}, {"change",2000,32}, {"split_profile",2000,1024}
} do
    local a = prepare(args[1],table.unpack(spec))
    local b = prepare(args[2],table.unpack(spec))
    a.measure(false)
    b.measure(false)
    for i=1,repetitions do
        if i % 2 == 1 then a.measure(true) b.measure(true)
        else b.measure(true) a.measure(true) end
    end
    results[spec[1].."/"..tostring(spec[2])] = {a.row,b.row}
end
print(serde.encode("json", results))
