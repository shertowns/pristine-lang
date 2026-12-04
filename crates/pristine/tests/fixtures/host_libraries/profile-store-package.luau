-- Optional replay with the game's installed @rbxts/profile-store 1.0.3.
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local roblox = require("@lune/roblox")
local process = require("@lune/process")
local task = require("@lune/task")
local place = roblox.deserializePlace(fs.readFile(assert(process.args[1])))
local librarySource = fs.readFile(assert(process.args[2]))

-- Report Studio API access as disabled. ProfileStore itself supplies its
-- in-memory stores, profile objects, signals and asynchronous final saves.
local services = {
    DataStoreService = {GetDataStore = function(_, name)
        assert(name == "____PS", "unexpected service access")
        return {SetAsync = function() error("403: Studio API access disabled") end}
    end},
    RunService = {IsStudio = function() return true end, Heartbeat = {Connect = function() end}},
    MessagingService = {},
    HttpService = {GenerateGUID = function() return "offline-session" end},
}
local game = {PlaceId = 42, JobId = "test", GetService = function(_, name) return assert(services[name]) end,
    BindToClose = function() end}
local holdNext, held = false, nil
local libraryTask = table.clone(task)
libraryTask.wait = function(...)
    if holdNext then
        holdNext, held = false, coroutine.running()
        return coroutine.yield()
    end
    return task.wait(...)
end
local library = luau.load(librarySource, {injectGlobals = true, debugName = "ProfileStore", environment = {
    game = game, script = {Name = "ProfileStore"}, task = libraryTask,
    Instance = {new = function(class)
        assert(class == "DataStoreOptions")
        return {SetExperimentalFeatures = function() end}
    end},
}})()
assert(library.DataStoreState == "NoAccess")
local store = library.New("existing-game-store", {tutorialCompleted = false})
local function bind(instance)
    local root = luau.load(place.ServerStorage.Profiles.Source,
        {injectGlobals = true, environment = {game = game, task = task}})()
    return root["$bindHost"]({ProfileStore = instance})
end
local function settled()
    for _ = 1, 200 do
        if library.Test().ActiveProfileSaveJobs == 0 then return end
        task.wait()
    end
    error("final save did not settle")
end
local function run(instance, key)
    local initial = assert(instance:StartSessionAsync(key))
    initial.Data = {tutorialCompleted = false, legacy = {inventory = {"Pearl", "Gem"}}, revision = 19}
    initial:AddUserId(301)
    initial:EndSession()
    settled()
    local api = bind(instance)
    local owner = api.open_profile(key)
    local live = assert(next(library.Test().ActiveSessionCheck))
    local profile = library.Test().ActiveSessionCheck[live]
    assert(profile.Key == key and profile:IsActive())
    local original = profile.Data
    local ended = 0
    profile.OnSessionEnd:Connect(function() ended += 1 end)
    assert(api.mark_tutorial_complete(owner))
    settled()
    assert(ended == 1 and not profile:IsActive() and profile.Data == original)
    local reopened = assert(instance:StartSessionAsync(key))
    assert(reopened.Data.tutorialCompleted and reopened.Data.legacy.inventory[2] == "Gem")
    assert(reopened.Data.revision == 19 and table.find(reopened.UserIds, 301))
    reopened:EndSession()
    settled()
    return api
end
run(store.Mock, "Player_301")
local api = run(store, "Player_302")
-- The test package adds a Pristine predicate which panics. The library must
-- receive a cancellation decision so it can decrement ActiveProfileLoadJobs.
api.close_profile(api.open_broken("Player_bad"))
assert(library.Test().ActiveProfileLoadJobs == 0)

-- The 1.0.3 Mock convenience wrapper drops params. Exercise Cancel through
-- the ordinary store method using the library's offline DataStore backend.
local polls, cancelledPolls = 0, 0
local start = store.StartSessionAsync
function store:StartSessionAsync(key, params)
    return start(self, key, {Cancel = function()
        polls += 1
        local cancelled = params.Cancel()
        if cancelled then cancelledPolls += 1 end
        return cancelled
    end})
end
holdNext = true
local monitor = api.monitor("Player_303")
for _ = 1, 200 do
    if held then break end
    task.wait()
end
assert(held and polls > 0 and cancelledPolls == 0)
task.defer(function() assert(coroutine.resume(held)) end)
api.stop_monitor(monitor)
settled()
assert(cancelledPolls > 0 and next(library.Test().ActiveSessionCheck) == nil)
assert(library.Test().ActiveProfileLoadJobs == 0)
print("ProfileStore package preserved data and user IDs across release and reacquisition, and observed task cancellation")
