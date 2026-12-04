local fs = require("@lune/fs")
local luau = require("@lune/luau")
local tables, buffers = table.clone(table), table.clone(buffer)
local constructed = 0
local function count(original)
    return function(...)
        constructed += 1
        return original(...)
    end
end
tables.freeze = count(table.freeze)
tables.create = count(table.create)
buffers.readstring = count(buffer.readstring)
local modules = {}
local function loadCodec(name)
    if not modules[name] then
        modules[name] = luau.load(fs.readFile(name .. ".luau"), {
            environment = {table=tables, buffer=buffers}, injectGlobals=true,
        })()
    end
    return modules[name]
end
