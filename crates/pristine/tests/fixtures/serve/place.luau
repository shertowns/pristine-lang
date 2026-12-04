local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local task = require("@lune/task")
local client = require("./client")
local bytes
client["$remotes"].BuyItem.installSender({FireServer = function(_, frame) bytes = frame end})

local disk = {}
local diskWrites = 0
local ambiguous = false
local holdReply, held = false, nil
local buyers = { [11] = { UserId = 11 }, [12] = { UserId = 12 }, [13] = { UserId = 13 } }

local function boot(mode)
    local place = rbx.deserializePlace(fs.readFile(mode .. ".rbxlx"))
    local callback, close
    local replies = {}
    local publishes = 0
    local function wrap(inst)
        return {
            instance = inst,
            GetService = function(_, name)
                if name == "Players" then return {GetPlayerByUserId = function(_, id) return buyers[id] end} end
                if name == "DataStoreService" then
                    return {GetDataStore = function(_, store)
                        assert(store == "accounts")
                        return {UpdateAsync = function(_, key, transform)
                            local updated = transform(disk[key], nil)
                            if updated then
                                diskWrites += 1
                                disk[key] = updated
                                if ambiguous then error("lost reply after commit") end
                            end
                            if holdReply then
                                held = coroutine.running()
                                coroutine.yield()
                            end
                            return updated
                        end}
                    end}
                end
                return wrap(inst:GetService(name))
            end,
            WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
            FindFirstChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
            BindToClose = function(_, f) close = f end,
            IsA = function(_, class) return inst:IsA(class) end,
            OnServerEvent = {Connect = function(_, f)
                assert(inst == place.ReplicatedStorage.Remotes.BuyItem and not callback)
                callback = f
                return {Disconnect = function() callback = nil end}
            end},
            FireClient = function(_, player, status, value)
                table.insert(replies, {player.UserId, status, value})
            end,
        }
    end
    local cache = {}
    local env = {game = wrap(place), task = task}
    -- Observe publications without exposing the private atom to authored source.
    env.observe = function() publishes += 1 end
    env.require = function(target)
        local inst = target.instance
        if not cache[inst] then
            local code = inst.Source
            if mode == "atom" and inst == place.ServerScriptService.Shop then
                local stored = "local atom_values = setmetatable({} :: {[any]: any}, {__mode = \"k\"})"
                local first, last = string.find(code, stored, 1, true)
                assert(first)
                code = string.sub(code, 1, first-1) .. [[
local backing = {}
local atom_values = setmetatable({}, {__index=backing,__newindex=function(_, k, v)
    observe()
    backing[k] = v
end})
]] .. string.sub(code, last+1)
            end
            cache[inst] = luau.load(code, {environment=env, injectGlobals=true})()
        end
        return cache[inst]
    end
    luau.load(place.ServerScriptService.Boot.Source, {environment=env, injectGlobals=true})()
    assert(callback and close)
    publishes = 0
    return {
        send = function(buyer, id, item, ...)
            bytes = nil
            client.send(id, item)
            callback(if type(buyer) == "number" then buyers[buyer] else buyer, assert(bytes), ...)
            if mode == "durable" then task.wait() end
        end,
        replies = replies,
        writes = function() return publishes end,
        close = function() close(); assert(callback == nil) end,
    }
end

local atom = boot("atom")
atom.send(11, "first", 1, 12)
assert(#atom.replies == 0 and atom.writes() == 0)
atom.send(11, "first", 1)
atom.send(11, "first", 1)
atom.send(12, "first", 1)
atom.send(13, "other", 1)
atom.send(11, "other", 99)
assert(atom.writes() == 2 and #atom.replies == 5)
assert(atom.replies[1][1] == 11 and atom.replies[1][2] == "Ok")
assert(atom.replies[2][3].tag == "Duplicate")
assert(atom.replies[3][1] == 12 and atom.replies[3][2] == "Ok")
assert(atom.replies[4][3].tag == "Poor" and atom.replies[5][3].tag == "Unknown")
local ok, why = pcall(atom.send, 12, "overflow", 2)
assert(not ok and string.find(tostring(why), "overflow"))
assert(#atom.replies == 5 and atom.writes() == 2)
atom.close()

local first = boot("durable")
ambiguous = true
first.send(11, "first", 1)
assert(diskWrites == 1 and #first.replies == 0)
first.close()
ambiguous = false
local fresh = boot("durable")
fresh.send(11, "first", 1)
fresh.send(11, "first", 2)
fresh.send(12, "first", 1)
assert(#fresh.replies == 3 and diskWrites == 2)
assert(fresh.replies[1][1] == 11 and fresh.replies[1][2] == "Confirmed" and fresh.replies[1][3] == 8)
assert(fresh.replies[2][3] == -1 and fresh.replies[3][1] == 12 and fresh.replies[3][3] == 8)
for _, key in {"11", "12"} do
    assert(disk[key].fields["1"] == 8 and disk[key].fields["2"] == 1)
end
fresh.close()

-- A deferred callback belongs to the Player instance that sent it.
for _, mode in {"atom", "durable"} do
    local server = boot(mode)
    local origin = buyers[11]
    buyers[11] = { UserId = origin.UserId }
    server.send(origin, "queued", 1)
    assert(#server.replies == 0)
    server.close()
end

-- Shutdown waits for a submitted store operation but suppresses its late reply.
for _, cancel in {false, true} do
    local server = boot("durable")
    local before = diskWrites
    holdReply = true
    held = nil
    server.send(12, if cancel then "cancel" else "keep", 1)
    assert(held and diskWrites == before + 1 and #server.replies == 0)
    local shutdown = coroutine.create(server.close)
    if cancel then
        assert(coroutine.resume(shutdown))
        assert(coroutine.status(shutdown) == "suspended")
    end
    holdReply = false
    assert(coroutine.resume(held))
    task.wait()
    if not cancel then assert(coroutine.resume(shutdown)) end
    assert(coroutine.status(shutdown) == "dead")
    assert(#server.replies == (if cancel then 0 else 1))
end
