-- Runs against the catalog emitted by the real CLI. Engine doubles never use game or a network.
local fs = require("@lune/fs")
local serde = require("@lune/serde")
local args = require("@lune/process").args
local catalog = serde.decode("json", fs.readFile(args[1]))

local function binding(class, member, access)
    for _, row in catalog.bindings do
        if row.receiver == class and row.member == member and row.access == access then
            return row
        end
    end
    error("unreviewed binding")
end

-- This tiny test caller interprets only the fixture ABI, including required argument counts.
local checks = {
    string = function(v) return type(v) == "string" end,
    bool = function(v) return type(v) == "boolean" end,
    finite_positive_seconds = function(v) return type(v) == "number" and v > 0 and v < math.huge end,
    transform = function(v) return type(v) == "function" end,
    ["Option<Instance>"] = function(v) return v == nil or v.kind == "handle" end,
    ["Option<OwnedInstance>"] = function(v) return v == nil or v.kind == "owned" end,
    ["Option<StoreValue>"] = function(v) return v == nil or type(v) == "number" end,
    ["Option<DataStoreKeyInfo>"] = function(v) return v == nil or type(v.version) == "string" end,
}
local function invoke(receiver, row, adapter, ...)
    assert(row.security == "None" and not (row.access == "write" and row.read_only))
    assert(row.adapter == adapter)
    local signature = row.overloads[1]
    local inputs = table.pack(...)
    assert(inputs.n == #signature.arguments)
    for i, t in signature.arguments do assert(checks[t](inputs[i])) end
    local output
    if row.access == "call" then
        output = table.pack(receiver[row.member](receiver, ...))
    elseif row.access == "read" then
        output = table.pack(receiver[row.member])
    else
        receiver[row.member] = inputs[1]
        output = table.pack()
    end
    assert(output.n <= #signature.returns)
    for i, t in signature.returns do assert(checks[t](output[i])) end
    return table.unpack(output, 1, output.n)
end

local folder = {Name = "parent", archivable = false}
local child = {kind = "handle"}
function folder:WaitForChild(name, seconds)
    assert(seconds == 1)
    if name == "present" then return child end
    return nil
end
function folder:Clone()
    if self.archivable then return {kind = "owned"} end
    return nil
end
local wait = binding("Folder", "WaitForChild", "call")
assert(invoke(folder, wait, nil, "missing", 1) == nil)
assert(invoke(folder, wait, nil, "present", 1) == child)
assert(not pcall(invoke, folder, wait, nil, "present"))
assert(not pcall(invoke, folder, wait, nil, "present", 0))
assert(not pcall(invoke, folder, wait, nil, "present", math.huge))
local guardedWait = require("../../../bindings/wait_for_child")
local function allowed(value) return value == folder or value == child end
assert(guardedWait(folder, "present", 1, allowed) == child)
assert(guardedWait(folder, "missing", 1, allowed) == nil)
assert(guardedWait(folder, "present", 1, function(v) return v == folder end) == nil)
for _, invalid in {0, -1, math.huge, 0/0} do
    assert(not pcall(guardedWait, folder, "present", invalid, allowed))
end
assert(not pcall(guardedWait, folder, "present", 1, function() return false end))
local clone = binding("Folder", "Clone", "call")
assert(invoke(folder, clone, nil) == nil)
folder.archivable = true
assert(invoke(folder, clone, nil).kind == "owned")

local speaker = {IsPlaying = true}
assert(invoke(speaker, binding("AudioPlayer", "IsPlaying", "read"), nil))
assert(not pcall(invoke, speaker, binding("AudioPlayer", "IsPlaying", "write"), nil, false))
assert(speaker.IsPlaying)
invoke(folder, binding("Folder", "Name", "write"), nil, "new")
assert(invoke(folder, binding("Folder", "Name", "read"), nil) == "new")

local store = {value = 1}
function store:UpdateAsync(key, transform)
    assert(key == "profile")
    local initial = transform(self.value, {version = "1"})
    if initial == nil then return nil end
    self.value = 20 -- another server wins; first proposed update is discarded
    local retried = transform(self.value, {version = "2"})
    if retried == nil then return nil end
    self.value = retried
    return self.value, {version = "3"}
end
local update = binding("DataStore", "UpdateAsync", "call")
local attempts = {}
local function increment(old, info)
    table.insert(attempts, info.version)
    return old + 1
end
assert(not pcall(invoke, store, update, nil, "profile", increment))
local updated, info = invoke(store, update, "store", "profile", increment)
assert(updated == 21 and info.version == "3" and table.concat(attempts) == "12")
assert(invoke(store, update, "store", "profile", function() return nil end) == nil)
assert(store.value == 21)
