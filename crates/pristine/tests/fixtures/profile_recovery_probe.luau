-- Load the exact generated Studio chunk. Only the services below exist.
local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local json, tasks = require("@lune/serde"), require("@lune/task")
local function inspect(path)
    local source = fs.readFile(path)
    local token = assert(source:match('local token = "(%x+)"'))
    local user = assert(source:match("local user = (%d+)"))
    assert(#token == 32 and #user == 14 and source:find('"User_' .. user .. '"',1,true))
    return source, token, user
end
local source, token, id = inspect(process.args[1])
local copy, other, nextId = inspect(process.args[2])
assert(other ~= token and id ~= nextId and source:gsub(token, other):gsub(id, nextId) == copy)
local bytecode = luau.compile(source, {optimizationLevel = 2})

local function check(fault, expected, commits, deletes)
    local writes, removals, attempts, guid, waits, accesses = 0, 0, 0, 0, 0, 0
    local failures = 0
    local expectedKey = "User_" .. id
    local raw, ids, meta = nil, {}, {}
    local info = {
        GetMetadata = function() return table.clone(meta) end,
        GetUserIds = function() return table.clone(ids) end,
    }
    local function foreign()
        raw, ids, meta = "unrelated", {}, {origin="another test"}
    end
    if fault == "busy" then foreign() end
    local db = {}
    function db:GetAsync(k, options)
        assert(k == expectedKey and options.UseCache == false)
        if fault == "denied" then error("preflight denied") end
        if fault == "tombstone" then return nil, info end
        if writes == 2 and ((fault == "unconfirmed" and failures < 2)
            or (fault == "lost-and-retry" and failures == 0)) then
            failures += 1
            error("confirmation unavailable")
        end
        return raw, if raw ~= nil then info else nil
    end
    function db:UpdateAsync(k, transform)
        assert(k == expectedKey)
        attempts += 1
        if fault == "race" then foreign() end
        if fault == "fail" and writes == 1 then error("unavailable") end
        local value, users, fields = transform(raw, if raw ~= nil then info else nil)
        if value == nil then return nil end
        if fault == "reproposed" and writes == 0 then
            foreign()
            assert(transform(raw, info) == nil)
            return nil
        end
        assert(#users == 1 and users[1] == tonumber(id) and fields.pristine_probe == token)
        local doc = json.decode("json", value)
        assert(doc.revision == writes+1 and doc.user == tonumber(id))
        if doc.revision == 4 then assert(doc.payload == "12" and doc.generation.owner ~= "") end
        if fault == "cancel" and attempts == 2 then error("before commit") end
        raw, ids, meta = value, users, fields
        writes += 1
        if fault == "overwrite" and writes == 3 then foreign() end
        if fault == "lost"..writes or fault == "all-lost" or (fault == "lost-and-retry" and writes == 2) then
            error("host response lost")
        end
        return value, info
    end
    function db:RemoveAsync(k)
        assert(k == expectedKey and meta.pristine_probe == token and raw ~= "unrelated")
        removals += 1
        if fault == "throttled" and removals == 1 then error("retry") end
        if fault == "residual" then return end
        raw = nil
        if fault == "removed" then error("remove response lost") end
    end
    local host = {
        PlaceId = if fault == "place" then 999 else 123,
        GameId = if fault == "universe" then 998 else 456,
    }
    function host:GetService(name)
        if name == "RunService" then
            return {IsStudio=function() return fault ~= "live" end, IsEdit=function() return fault ~= "play" end}
        end
        accesses += 1
        if name == "Workspace" then return {GetServerTimeNow=function() return 100000 end} end
        if name == "HttpService" then
            return {
                JSONDecode=function(_,text) return json.decode("json",text) end,
                GenerateGUID=function(_,braces)
                    assert(not braces)
                    guid += 1
                    return string.format("00000000-0000-4000-8000-%012d",guid)
                end,
            }
        end
        assert(name == "DataStoreService")
        return {GetDataStore=function(_,store,scope)
            assert(store == "PristineReadiness_v1" and scope == "p_"..token)
            return db
        end}
    end
    local env = {
        game=host, _G={},
        task={defer=tasks.defer,wait=function() waits += 1 end},
        Instance={new=function(name) assert(name == "DataStoreGetOptions");return {UseCache=true} end},
    }
    local ok, result = pcall(luau.load(bytecode,{environment=env,injectGlobals=true}))
    assert(ok == (expected == nil), fault .. ": " .. tostring(result))
    assert(string.find(tostring(result),expected or "profile removed and absent",1,true),tostring(result))
    if fault=="live" or fault=="play" or fault=="place" or fault=="universe" then assert(accesses == 0) end
    if fault=="denied" or fault=="busy" or fault=="tombstone" then assert(attempts==0) end
    assert(writes==commits and removals==deletes,fault .. ": commits="..writes.." deletes="..removals)
    if fault=="race" or fault=="overwrite" or fault=="busy" or fault=="reproposed" then
        assert(raw == "unrelated" and meta.origin == "another test")
    elseif fault=="residual" then assert(raw ~= nil and waits == 2)
    else assert(raw == nil) end
    if not expected then
        local retried = fault == "cancel" or fault == "lost-and-retry"
        assert(guid == 3 and attempts == (if retried then 6 else 5))
        assert(waits == (if fault=="throttled" or fault=="removed" then 1 else 0))
    end
end
check("live","Studio Edit only",0,0)
check("play","Studio Edit only",0,0)
check("place","wrong target",0,0)
check("universe","wrong target",0,0)
check("denied","preflight denied",0,0)
check("busy","already in use",0,0)
check("tombstone","already in use",0,0)
check("race","profile recovery failed",0,0)
check("reproposed","CHECK CLEANUP",0,0)
check("overwrite","CHECK CLEANUP",3,0)
check("fail","profile recovery failed",1,1)
check("unconfirmed","unconfirmed",2,1)
check("none",nil,5,1)
check("cancel",nil,5,1)
for revision = 1, 5 do check("lost"..revision,nil,5,1) end
check("all-lost",nil,5,1)
check("lost-and-retry",nil,5,1)
check("throttled",nil,5,2)
check("removed",nil,5,1)
check("residual","CHECK CLEANUP p_" .. token .. " User_" .. id,5,3)
print("profile recovery scoped and cleaned")
