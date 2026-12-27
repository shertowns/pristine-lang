-- Invoke production binding code with the two native decision enum families.
-- Keep the durable value across re-instantiation of the linked server.
local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local serde = require("@lune/serde")
local bytecode = luau.compile(fs.readFile(process.args[1]), {optimizationLevel = tonumber(process.args[2])})
local enums = {
    ReceiptType = {DeveloperProduct = {}},
    ReceiptDecision = {Processed = {}, NotProcessedYet = {}},
    ProductPurchaseDecision = {PurchaseGranted = {}, NotProcessedYet = {}},
}
local function run(legacy)
    local player = {ClassName="Player", UserId=42}
    local players = {ClassName="Players", GetPlayers=function() return {player} end}
    local now, writes, offline, busy, lost, nextID = 10, 0, false, false, false, 0
    local current, bound, close, market
    function player:IsDescendantOf(root) return root == players end
    local store = {}
    function store:GetAsync(key, options)
        assert(key == "User_42" and options and options.UseCache == false)
        if offline then error("unavailable") end
        return current
    end
    function store:UpdateAsync(key, transform)
        assert(key == "User_42")
        if offline then error("no service") end
        if busy then busy = false; coroutine.yield() end
        local info = {GetUserIds=function() return {7} end, GetMetadata=function() return {saved=1} end}
        local nextValue, users, metadata = transform(current, info)
        if not nextValue then return nil end
        assert(users[1] == 7 and users[2] == 42 and #users == 2 and metadata.saved == 1)
        current, writes = nextValue, writes+1
        if lost then lost=false; error("lost reply") end
        return current
    end
    local function boot()
        market = {}
        function market:BindReceiptHandler(kind, handler, filter)
            assert(kind == enums.ReceiptType.DeveloperProduct and not filter and not bound)
            bound = handler
            return {Disconnect=function() assert(bound); bound=nil end}
        end
        local services = {
            Players=players, MarketplaceService=market,
            HttpService={GenerateGUID=function(_, braces)
                assert(not braces)
                nextID += 1
                return string.format("00000000-0000-0000-0000-%012d", nextID)
            end},
            Workspace={GetServerTimeNow=function() return now end},
            DataStoreService={GetDataStore=function(_,name) assert(name == "wallet"); return store end},
        }
        local env = {
            _G={}, Enum=enums, task=require("@lune/task"),
            Instance={new=function(name) assert(name=="DataStoreGetOptions"); return {UseCache=true} end},
            typeof=function(v) return if v==player or v==players then "Instance" else typeof(v) end,
            game={GetService=function(_,name) return assert(services[name],name) end,
                BindToClose=function(_,f) close=f end},
        }
        local m=luau.load(bytecode,{environment=env,injectGlobals=true})()
        local result = m.install(m["$realm"].app,legacy)
        assert(result.tag=="Ok",tostring(result.p_0))
        assert((bound~=nil) ~= legacy and (market.ProcessReceipt~=nil) == legacy)
        return bound or market.ProcessReceipt, function() return m.count(result.p_0) end
    end
    local receive, count = boot()
    local accepted = if legacy then enums.ProductPurchaseDecision.PurchaseGranted else enums.ReceiptDecision.Processed
    local pending = if legacy then enums.ProductPurchaseDecision.NotProcessedYet else enums.ReceiptDecision.NotProcessedYet
    local info = {PlayerId=42, ProductId=81, PurchaseId="purchase", CurrencySpent=7}
    for _, bad in {false, {}, "bad", {PlayerId=42, ProductId=81, PurchaseId=string.char(255), CurrencySpent=7},
        {PlayerId=42, ProductId=81, PurchaseId="x", CurrencySpent=0/0},
        {PlayerId=42.5, ProductId=81, PurchaseId="x", CurrencySpent=7}} do
        assert(receive(bad)==pending)
    end
    assert(writes==1 and count()==0)
    -- Concurrent redelivery while the first write is suspended must defer.
    local decision
    busy, lost = true,true
    local worker=coroutine.create(function() decision=receive(info) end)
    assert(coroutine.resume(worker) and coroutine.status(worker)=="suspended")
    assert(receive(info)==pending and count()==0 and writes==1)
    assert(coroutine.resume(worker) and coroutine.status(worker)=="dead")
    assert(decision==accepted and count()==1 and receive(info)==accepted)
    assert(count()==1 and writes==2 and serde.decode("json",current).payload=="100")
    offline=true
    local second=table.clone(info)
    second.PurchaseId="next"
    assert(receive(second)==pending and count()==1 and writes==2)
    close()
    assert(not bound and receive(info)==pending)
    now,offline=17,false
    receive,count=boot()
    assert(receive(info)==accepted and count()==0)
    assert(receive(second)==accepted and count()==1 and writes==4)
    assert(serde.decode("json",current).payload=="200")
    -- Release the owner while a commit is in flight. Recovery on the next
    -- server must recognize this grant even though its reply was deferred.
    local late=table.clone(info)
    late.PurchaseId="late"
    busy=true
    worker=coroutine.create(function() decision=receive(late) end)
    assert(coroutine.resume(worker) and coroutine.status(worker)=="suspended")
    close()
    assert(coroutine.resume(worker) and coroutine.status(worker)=="dead")
    assert(decision==pending and not bound and writes==5)
    now=24
    receive,count=boot()
    assert(receive(late)==accepted and count()==0 and writes==6)
    assert(serde.decode("json",current).payload=="300")
    close()
end
run(false)
run(true)
print("confirmed")
