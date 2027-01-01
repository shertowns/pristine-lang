local testServiceHost = (function()
    local stores: {[string]: {[string]: string}} = {}
    local users: {[string]: {[string]: {number}}} = if testWorld then testWorld.users else {}
    local serial = 0
    local ordered: {[string]: {[string]: number}} = {}
    local topics: {[string]: {(any) -> ()}} = {}
    local mockWorkspace: any = nil
    local function beforeRead()
        if testWorld and testWorld.failRead > 0 then
            testWorld.failRead -= 1
            error("simulated read failure", 0)
        end
    end
    local function beforeWrite()
        if testWorld and testWorld.failWrite > 0 then
            testWorld.failWrite -= 1
            error("simulated write failure", 0)
        end
    end
    local function committed()
        if testWorld then
            testWorld.writes += 1
            if testWorld.loseReply > 0 then
                testWorld.loseReply -= 1
                error("simulated lost reply", 0)
            end
        end
    end
    local function prompt(_self: any, _player: any, _id: number)
        if testWorld then testWorld.prompts += 1 end
    end
    local mockServices: {[string]: any} = {
        DataStoreService = {
            GetOrderedDataStore = function(_self: any, name: string): any
                local bucket = ordered[name]
                if not bucket then bucket = {}; ordered[name] = bucket end
                return {
                    UpdateAsync = function(_s: any, key: string, transform: (number?) -> number?): number?
                        beforeWrite()
                        local value = transform(bucket[key])
                        if value ~= nil then
                            bucket[key] = value
                            committed()
                        end
                        return value
                    end,
                    GetSortedAsync = function(_s: any, low: boolean, limit: number): any
                        beforeRead()
                        type Entry = {key: string, value: number}
                        local page: {Entry} = {}
                        for k, v in bucket do table.insert(page, {key = k, value = v}) end
                        table.sort(page, function(a: Entry, b: Entry)
                            if a.value == b.value then return a.key < b.key end
                            return if low then a.value < b.value else b.value < a.value
                        end)
                        while #page > limit do table.remove(page) end
                        return {GetCurrentPage = function() return page end}
                    end,
                }
            end,
            GetDataStore = function(_self: any, name: string): any
                local bucket = stores[name]
                if bucket == nil then
                    bucket = {}
                    stores[name] = bucket
                    users[name] = {}
                end
                return {
                    GetAsync = function(_s: any, key: string, options: any?): string?
                        assert(options == nil or options.UseCache == false)
                        beforeRead()
                        if options == nil and testWorld then
                            local stale: string? = testWorld.stale
                            if stale then
                                testWorld.stale = nil
                                return stale
                            end
                        end
                        return bucket[key]
                    end,
                    SetAsync = function(_s: any, key: string, val: string)
                        beforeWrite()
                        bucket[key] = val
                        users[name][key] = {}
                        committed()
                    end,
                    RemoveAsync = function(_s: any, key: string)
                        beforeWrite()
                        bucket[key] = nil
                        users[name][key] = nil
                        committed()
                    end,
                    UpdateAsync = function(_s: any, key: string, transform: any): string?
                        beforeWrite()
                        local info = {
                            GetUserIds = function() return users[name][key] or {} end,
                            GetMetadata = function() return {} end,
                        }
                        local nextVal, ids = transform(bucket[key], info)
                        if nextVal ~= nil and testWorld and testWorld.conflict ~= nil then
                            bucket[key] = testWorld.conflict
                            testWorld.conflict = nil
                            nextVal, ids = transform(bucket[key], info)
                        end
                        if nextVal ~= nil then
                            bucket[key] = nextVal
                            users[name][key] = ids or {}
                            committed()
                        end
                        return nextVal
                    end,
                }
            end,
        },
        MessagingService = {
            PublishAsync = function(_self: any, topic: string, msg: string)
                local subs = topics[topic]
                if subs ~= nil then
                    for _, fn in subs do
                        fn({ Data = msg })
                    end
                end
            end,
            SubscribeAsync = function(_self: any, topic: string, fn: (any) -> ()): any
                local subs = topics[topic]
                if subs == nil then
                    subs = {}
                    topics[topic] = subs
                end
                table.insert(subs, fn)
                return {
                    Disconnect = function()
                        local idx = table.find(subs, fn)
                        if idx ~= nil then table.remove(subs, idx) end
                    end,
                }
            end,
        },
        MarketplaceService = {
            UserOwnsGamePassAsync = function(_self: any, id: number, pass: number): boolean
                return testWorld ~= nil and testWorld.passes[id] ~= nil and testWorld.passes[id][pass] == true
            end,
            PromptProductPurchase = prompt,
            PromptGamePassPurchase = prompt,
        },
        CollectionService = {
            HasTag = function(_self: any, inst: any, tag: string): boolean
                -- Lune rejects property access after an ancestor was destroyed.
                local ok, tagged = pcall(function() return inst:HasTag(tag) end)
                return ok and tagged == true
            end,
            AddTag = function(_self: any, inst: any, tag: string) inst:AddTag(tag) end,
            RemoveTag = function(_self: any, inst: any, tag: string) inst:RemoveTag(tag) end,
            GetTagged = function(_self: any, tag: string): {any}
                local found = {}
                local workspace = mockWorkspace
                if workspace then
                    if workspace:HasTag(tag) then table.insert(found, workspace) end
                    for _, node in workspace:GetDescendants() do
                        if node:HasTag(tag) then table.insert(found, node) end
                    end
                end
                return found
            end,
        },
        TweenService = {
            Create = function(_self: any, _inst: any, _info: any, _goal: any): any
                return { Play = function() end }
            end,
        },
        HttpService = {
            GenerateGUID = function(_self: any, _braces: boolean): string
                serial += 1
                return string.format("00000000-0000-4000-8000-%012d", serial)
            end,
            GetAsync = function(_self: any, url: string): string
                error("no mock HTTP response for " .. url, 0)
            end,
            PostAsync = function(_self: any, url: string): string
                error("no mock HTTP response for " .. url, 0)
            end,
        },
    }
    return function(name: string): any
        if name == "Workspace" then
            if mockWorkspace == nil then
                local rbx = luneRobloxHost()
                if rbx ~= nil then mockWorkspace = rbx.Instance.new("Workspace") end
            end
            if mockWorkspace ~= nil then return mockWorkspace end
        end
        local svc = mockServices[name]
        if svc == nil then error("requires linked Roblox service: " .. name, 0) end
        return svc
    end
end)()
local function engineService(name: string): any return testServiceHost(name) end
if testWorld then testWorld.service = engineService end
local function luneInstanceNew(className: string): any
    local rbx = luneRobloxHost()
    if rbx == nil then error('requires linked Roblox runtime', 0) end
    local instance = rbx.Instance.new(className)
    if instance:IsA("BasePart") then
        -- Lune 0.11.2 has no defaults for these assembly properties.
        instance.AssemblyLinearVelocity = rbx.Vector3.zero
        instance.AssemblyAngularVelocity = rbx.Vector3.zero
    end
    return instance
end
local function engineInstanceNew(className: string): any
    if className == "DataStoreGetOptions" then return {UseCache = true} end
    return luneInstanceNew(className)
end
local function engineTweenInfo(_d: number, _s: any, _dir: any): any return {} end
local function httpContentType(mime: string): any return mime end
