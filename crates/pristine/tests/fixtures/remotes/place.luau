local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("client.rbxlx"))
local ui = tree.ReplicatedFirst["Loading UI"]

-- ReplicatedFirst can be running while neither the folder nor its children
-- have reached this client. Only the module load may wait for them.
local function boot(level, mode)
    local ready, waits, cache = {}, {}, {}
    local loading, received, connected, elapsed = true, nil, false, 0
    local function remote(name)
        return name == "Remotes" or name == "BuyItem" or name == "Receipt"
    end
    local function wrap(inst)
        local proxy = {instance = inst}
        function proxy:GetService(name) return wrap(inst:GetService(name)) end
        function proxy:FindFirstChild(name)
            assert(name ~= "Batch", "unused declaration blocked client startup")
            if remote(name) and mode ~= "ready" and not ready[name] then return nil end
            local child = inst:FindFirstChild(name)
            return if child then wrap(child) else nil
        end
        function proxy:WaitForChild(name, seconds)
            assert(name ~= "Batch", "wait for unused declaration")
            if remote(name) then
                assert(loading and mode ~= "ready", "waited after initialization or on a ready object")
                assert(seconds > 0 and seconds <= 30 - elapsed, "missing or reset deadline")
                table.insert(waits, name)
                coroutine.yield("replicate")
                if mode == name then return nil end
                elapsed += if mode == "expired" then seconds else 4
                ready[name] = true
            end
            return wrap(assert(inst:FindFirstChild(name), name))
        end
        function proxy:IsA(class)
            if mode == "wrong folder" and inst.Name == "Remotes" then return false end
            if mode == "wrong type" and inst.Name == "Receipt" then return false end
            return inst:IsA(class)
        end
        function proxy:FireServer(bytes)
            assert(inst == tree.ReplicatedStorage.Remotes.BuyItem)
            assert(received == nil, "unexpected second send")
            received = bytes
        end
        if inst == tree.ReplicatedStorage.Remotes.Receipt then
            proxy.OnClientEvent = {Connect = function()
                assert(not connected)
                connected = true
                return {Disconnect = function() end}
            end}
        end
        return proxy
    end
    local env = {game=wrap(tree), task=require("@lune/task"), os={clock=function() return elapsed end}}
    local function execute(source)
        local chunk = luau.compile(source, {optimizationLevel=level})
        return luau.load(chunk, {environment=env, injectGlobals=true})()
    end
    env.require = function(target)
        local inst = target.instance
        if not cache[inst] then cache[inst] = execute(inst.Source) end
        return cache[inst]
    end
    local startup = coroutine.create(function() execute(ui.Boot.Source) end)
    while coroutine.status(startup) ~= "dead" do
        local ok, value = coroutine.resume(startup)
        if not ok then
            assert(not received and not connected, "partial activation after load failure")
            return tostring(value)
        end
        if coroutine.status(startup) ~= "dead" then
            assert(value == "replicate" and #waits <= 3 and not received)
        end
    end
    loading = false
    local app = assert(cache[ui.App])
    app.listen(app["$realm"].app)
    assert(connected and received and buffer.len(received) == 12)
    assert(buffer.readu32(received, 0) == 7 and buffer.readf64(received, 4) == -1)
    assert(#waits == (if mode == "ready" then 0 else 3))
    return "started"
end
for level = 0, 2 do
    for _, mode in {"ready", "delayed"} do
        local result = boot(level, mode)
        assert(result == "started", mode .. ": " .. result)
    end
    for mode, reason in {
        Remotes = "missing ReplicatedStorage.Remotes",
        BuyItem = "missing remote event BuyItem",
        Receipt = "missing remote event Receipt",
        expired = "missing remote event BuyItem",
        ["wrong folder"] = "expected Folder ReplicatedStorage.Remotes",
        ["wrong type"] = "expected RemoteEvent Receipt",
    } do
        local message = boot(level, mode)
        assert(string.find(message, reason, 1, true), message)
    end
end
print("verified startup")
