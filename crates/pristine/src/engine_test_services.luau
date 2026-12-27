local testServiceHost = (function()
    local stores: {[string]: {[string]: string}} = {}
    local ordered: {[string]: {[string]: number}} = {}
    local topics: {[string]: {(any) -> ()}} = {}
    local tagsByInst: {[any]: {[string]: boolean}} = setmetatable({}, {__mode = "k"}) :: any
    local taggedByName: {[string]: {any}} = {}
    local function beforeRead()
        if testWorld and testWorld.failRead then
            testWorld.failRead = false
            error("simulated read failure", 0)
        end
    end
    local function beforeWrite()
        if testWorld and testWorld.failWrite then
            testWorld.failWrite = false
            error("simulated write failure", 0)
        end
    end
    local function committed()
        if testWorld then
            testWorld.writes += 1
            if testWorld.loseReply then
                testWorld.loseReply = false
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
                        local page: {{key: string, value: number}} = {}
                        for k, v in bucket do table.insert(page, {key = k, value = v}) end
                        table.sort(page, function(a, b)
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
                end
                return {
                    GetAsync = function(_s: any, key: string, options: any?): string?
                        assert(options == nil or options.UseCache == false)
                        beforeRead()
                        return bucket[key]
                    end,
                    SetAsync = function(_s: any, key: string, val: string)
                        beforeWrite()
                        bucket[key] = val
                        committed()
                    end,
                    RemoveAsync = function(_s: any, key: string)
                        beforeWrite()
                        bucket[key] = nil
                        committed()
                    end,
                    UpdateAsync = function(_s: any, key: string, transform: (any) -> any): string?
                        beforeWrite()
                        local nextVal = transform(bucket[key])
                        if nextVal ~= nil then
                            bucket[key] = nextVal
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
                local t = tagsByInst[inst]
                return t ~= nil and t[tag] == true
            end,
            AddTag = function(_self: any, inst: any, tag: string)
                local t = tagsByInst[inst]
                if t == nil then t = {}; tagsByInst[inst] = t end
                if not t[tag] then
                    t[tag] = true
                    local list = taggedByName[tag]
                    if list == nil then list = {}; taggedByName[tag] = list end
                    table.insert(list, inst)
                end
            end,
            RemoveTag = function(_self: any, inst: any, tag: string)
                local t = tagsByInst[inst]
                if t ~= nil and t[tag] then
                    t[tag] = nil
                    local list = taggedByName[tag]
                    if list ~= nil then
                        local idx = table.find(list, inst)
                        if idx ~= nil then table.remove(list, idx) end
                    end
                end
            end,
            GetTagged = function(_self: any, tag: string): {any}
                return taggedByName[tag] or {}
            end,
        },
        TweenService = {
            Create = function(_self: any, _inst: any, _info: any, _goal: any): any
                return { Play = function() end }
            end,
        },
        HttpService = {
            GetAsync = function(_self: any, url: string): string
                error("no mock HTTP response for " .. url, 0)
            end,
            PostAsync = function(_self: any, url: string): string
                error("no mock HTTP response for " .. url, 0)
            end,
        },
    }
    local mockWorkspace: any = nil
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
local function engineInstanceNew(className: string): any
    if className == "DataStoreGetOptions" then return {UseCache = true} end
    local rbx = luneRobloxHost()
    if rbx ~= nil then return rbx.Instance.new(className) end
    error('requires linked Roblox runtime', 0)
end
local function engineTweenInfo(_d: number, _s: any, _dir: any): any return {} end
local function httpContentType(mime: string): any return mime end
