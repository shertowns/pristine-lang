local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")
local serde = require("@lune/serde")

local function observe(failure, panics)
    local cause = if type(failure) == "table" then failure.cause else failure
    local offset = string.match(tostring(cause), "R0002: assertion failed at .*byte (%d+)$")
    if offset then
        table.insert(panics, "assert@" .. offset)
    elseif string.find(tostring(cause), "integer overflow", 1, true) then
        table.insert(panics, "overflow")
    else
        error("unexpected panic: " .. tostring(cause))
    end
    if type(failure) == "table" then
        for _, child in failure.attached do observe(child, panics) end
    end
end

local function loadFile(path)
    return luau.load(luau.compile(fs.readFile(path)))()
end
local module = loadFile(process.args[1])
local tasks = loadFile(process.args[2])
local acquired, released, panics = {}, {}, {}
if module["$setTaskHost"] then
    module["$setTaskHost"](tasks.host(function() error("unexpected scheduled task") end, function(name, phase)
        assert(phase == "released" or phase == "acquired", phase)
        table.insert(if phase == "acquired" then acquired else released, name)
    end))
end
local ok, failure = pcall(module[process.args[3]])
if not ok then observe(failure, panics) end
print(serde.encode("json", {acquired = acquired, released = released, panics = panics}))
