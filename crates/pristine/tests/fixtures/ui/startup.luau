local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")

local function run(availableAt)
    local place = rbx.deserializePlace(fs.readFile("scores.rbxlx"))
    local deferred, timers, cache = {}, {}, {}
    local objects, connections, requests = {}, 0, 0
    local gui = {}
    local player = {FindFirstChildOfClass = function(_, class)
        assert(class == "PlayerGui")
        requests += 1
        return if requests >= availableAt then gui else nil
    end}
    local function new(class)
        local object = {
            ClassName = class,
            IsA = function(_, name) return name == class end,
            InputBegan = {Connect = function(_, _callback)
                connections += 1
                return {Disconnect = function() connections -= 1 end}
            end},
            Destroy = function(self) self.destroyed = true end,
        }
        setmetatable(object, {__newindex = function(self, key, value)
            rawset(self, key, value)
            if key == "Parent" and class == "UIPadding" then value.UIPadding = self end
        end})
        table.insert(objects, object)
        return object
    end
    local function wrap(inst)
        return {inst = inst, WaitForChild = function(_, name)
            return wrap(assert(inst:FindFirstChild(name)))
        end}
    end
    local env = {
        game = {GetService = function(_, service)
            if service == "Players" then return {LocalPlayer = player} end
            return wrap(place:GetService(service))
        end},
        Instance = {new = new}, UDim = rbx.UDim, UDim2 = rbx.UDim2, Enum = rbx.Enum,
        task = {
            defer = function(step) table.insert(deferred, step) end,
            delay = function(_, fire) table.insert(timers, fire); return fire end,
            cancel = function(timer) table.remove(timers, assert(table.find(timers, timer))) end,
        },
        warn = function(...) error(table.concat({...}, " ")) end,
    }
    local function load(inst)
        return luau.load(luau.compile(inst.Source), {environment = env, injectGlobals = true})()
    end
    env.require = function(target)
        if not cache[target.inst] then cache[target.inst] = load(target.inst) end
        return cache[target.inst]
    end
    load(place.ReplicatedFirst.Boot)
    assert(requests == 1)
    if availableAt > 1 then assert(#objects == 0 and connections == 0) end
    local elapsed = 0
    while #deferred > 0 or #timers > 0 do
        while #deferred > 0 do table.remove(deferred, 1)() end
        if #timers > 0 then
            elapsed += 1
            assert(elapsed <= 4, "retries must terminate")
            table.remove(timers, 1)()
        end
    end
    if availableAt <= 5 then
        assert(objects[1].ClassName == "ScreenGui" and objects[1].Parent == gui)
        local changed = false
        for _, instance in objects do
            if instance.Text == "7" then
                assert(instance.Parent.LayoutOrder == 2)
                changed = true
            end
        end
        assert(changed and connections == 2)
    else
        assert(requests == 5 and #objects == 0 and connections == 0)
    end
end
run(1)
run(3)
run(math.huge)
