local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local level = assert(tonumber(require("@lune/process").args[1]))
local function run(deferred)
local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
local queue, cache, kicks = {}, {}, {}
local shutdown, onKick, onSnapshot
local disconnects = 0

local function signal()
    local callbacks = {}
    return {
        Connect = function(_, callback)
            callbacks[callback] = true
            return {Disconnect = function()
                assert(callbacks[callback], "double disconnect")
                callbacks[callback] = nil
                disconnects += 1
            end}
        end,
        fire = function(deferred, ...)
            local args = table.pack(...)
            for callback in table.clone(callbacks) do
                local invoke = function() callback(table.unpack(args, 1, args.n)) end
                if deferred then table.insert(queue, invoke) else invoke() end
            end
        end,
    }
end

local players = {ClassName = "Players", PlayerAdded = signal(), PlayerRemoving = signal()}
local p = {ClassName = "Player", UserId = 42, Parent = players}
local secret = {ClassName = "DataStore"}
local folder = {ClassName = "Folder"}
local objects = {[players]=true, [p]=true, [folder]=true, [secret]=true}
function p:IsDescendantOf(root)
    assert(root == players)
    return self.Parent == root
end
function p:Kick(message)
    table.insert(kicks, message)
    if onKick then onKick(message) end
end
function folder:WaitForChild(name)
    if name == "protected" then return self.child end
    coroutine.yield()
    return nil
end
function players:GetPlayers()
    if onSnapshot then onSnapshot() end
    return {p, secret, {ClassName="Player"}}
end
local function wrap(inst)
    return {instance = inst,
        GetService = function(_, name) return if name == "Players" then players else wrap(inst:GetService(name)) end,
        WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
        BindToClose = function(_, handler) shutdown = handler end,
    }
end
local env = {
    game = wrap(tree),
    task = {defer = function(f) table.insert(queue, f) end},
    typeof = function(v) return if objects[v] then "Instance" else typeof(v) end,
}
local function load(inst)
    return luau.load(luau.compile(inst.Source, {optimizationLevel = level}), {environment = env, injectGlobals = true, debugName = inst.Name})()
end
env.require = function(target)
    local inst = target.instance
    if not cache[inst] then cache[inst] = load(inst) end
    return cache[inst]
end
onSnapshot = function() players.PlayerAdded.fire(false, p) end
load(tree.ServerScriptService.Boot)
assert(table.concat(kicks, ",") == "joined,joined", "event and snapshot overlap")
local api = assert(cache[tree.ServerStorage.App])
local wrapHandle = api["$engineHandle"]
local h = assert(wrapHandle(p))
assert(h ~= p and api.id(h) == 42 and not pcall(api.id, p))
for _, raw in {p, players, secret} do
    folder.child = raw
    assert(api.child(wrapHandle(folder)) == nil)
end
local old, nextAvatar = {ClassName="Model", Name="old"}, {ClassName="Model", Name="new"}
objects[old], objects[nextAvatar] = true, true
folder.child = old
assert(not api.child(wrapHandle(folder)) and not api.avatar(h))
p.Character = {ClassName="Model"}
assert(not api.avatar(h))
p.Character = old
local avatar = assert(api.avatar(h))
assert(avatar == wrapHandle(old) and api.renameAvatar(h, avatar, "first") and old.Name == "first")
local resumed
local waiting = coroutine.create(function() resumed = api.afterWait(h, avatar, wrapHandle(folder)) end)
assert(coroutine.resume(waiting) and coroutine.status(waiting) == "suspended")
p.Character = nextAvatar
assert(coroutine.resume(waiting) and resumed == false and old.Name == "first")
assert(api.renameAvatar(h, api.avatar(h), "second") and nextAvatar.Name == "second")
assert(api.linkedPlayer(h, avatar) == h)
local roster = api.roster()
assert(#roster == 1 and roster[1] == h)
for _, value in {0/0, math.huge, 1.5, 9007199254740992, -9007199254740992} do
    p.UserId = value
    assert(not pcall(api.id,h))
end
for _, value in {-9007199254740991, 9007199254740991} do
    p.UserId = value
    assert(api.id(h) == value)
end
assert(not wrapHandle(players) and not wrapHandle(secret) and not wrapHandle({ClassName="Player"}))
p.UserId = 42
assert(api.queued_joins() == 84 and disconnects == 1)
table.clear(kicks)
players.PlayerRemoving.fire(false, p, "Disconnect")
players.PlayerRemoving.fire(true, p, "Disconnect")
p.Parent = nil
table.remove(queue, 1)()
assert(table.concat(kicks, ",") == "leaving,left")
p.Parent = players
onKick = function() p.Parent = nil end
assert(not api.recheck_write(h))
p.Parent = players
onKick = function()
    onKick = function() p.Parent = nil end
    players.PlayerRemoving.fire(false, p, "Disconnect")
end
assert(not api.recheck_write(h))
onKick = nil
p.Parent = players
local result
local thread = coroutine.create(function() result = api.recheck(h, wrapHandle(folder)) end)
assert(coroutine.resume(thread) and coroutine.status(thread) == "suspended")
p.Parent = nil
assert(coroutine.resume(thread) and result == false)

p.Parent = players
table.clear(kicks)
onSnapshot = function() players.PlayerAdded.fire(true, p) end
api.scoped()
assert(disconnects == 2)
while #queue > 0 do table.remove(queue, 1)() end
assert(table.concat(kicks, ",") == "joined,joined", "queued delivery after ordinary scope disposal")

local count = api.counter()
api.install_pair(api["$realm"].app, count)
local entered, stopped = 0, 0
onKick = function(message)
    if message == "A" then
        entered += 1
        if entered == 1 then
            players.PlayerAdded.fire(false, p)
        else
            players.PlayerRemoving.fire(false, p)
        end
    elseif message == "B" then
        stopped += 1
        shutdown()
        assert(disconnects == 6 and api.count(count) == 7)
    end
end
players.PlayerAdded.fire(true, p)
players.PlayerAdded.fire(deferred, p)
while #queue > 0 do table.remove(queue, 1)() end
shutdown()
assert(entered == 2 and stopped == 1 and disconnects == 6 and api.count(count) == 9)
onKick = nil

local replacement = table.clone(p)
replacement.Parent = players
objects[replacement] = true
p.Parent = nil
local d = api.marks()
onSnapshot = function() players.PlayerRemoving.fire(false, p) end
local prior = api.observed(d)
local h2 = assert(wrapHandle(replacement))
assert(api.member(prior, h) and not api.member(prior, h2))
onSnapshot = function() players.PlayerRemoving.fire(false, replacement) end
api.observed(d)
api.prune(d)
assert(not api.marked(d, h) and api.marked(d, h2))
api.clear(d, h2)
assert(not api.marked(d, h2) and api.member(prior, h))
local c = api.counter()
api.reset(c, 9007199254740991)
assert(not pcall(api.increment, c))
assert(api.count(c) == 9007199254740991)
assert(not pcall(api.reset, {}, 2) and not pcall(api.marked, c, h))
local external = {17}
local batch = api.batch(external)
local keep = api.items(batch)
external[1] = 18
api.replace_items(batch, external)
external[1] = 19
assert(keep[1] == 17 and api.items(batch)[1] == 18)
assert(not pcall(function() keep[1] = 20 end))
assert(not pcall(api.rollback, c) and api.count(c) == 9007199254740991)

api.reset(c, 9)
local worker = coroutine.create(function() api.increment_task(c) end)
assert(coroutine.resume(worker))
while #queue > 0 do table.remove(queue, 1)() end
assert(coroutine.status(worker) == "dead" and api.count(c) == 10)
local profile = api.optional()
assert(api.current(profile) == nil)
api.publish(profile, 0)
assert(api.current(profile) == 0)
api.revoke(profile)
assert(api.current(profile) == nil)

end
run(false)
run(true)
