local keys = require("@lune/roblox").Enum.KeyCode
local config = require("./writer")
local function pristineDefaults(value)
    assert(value.enabled == false)
    local forward = value.bindings.forward
    assert(forward.alternate == nil)
    assert(#forward.keys == 1 and forward.keys[1] == keys.W)
    assert(typeof(forward.keys[1]) == "EnumItem")
    assert(value.bindings.reverse == nil)
end

pristineDefaults(config)
local api = require("./module")
local fresh = api.newDefaults()
local forward = config.bindings.forward
forward.keys[1] = keys.S
forward.alternate = keys.A
config.bindings.reverse = {keys = {keys.D}}
config.enabled = true

local observed = require("./reader")
assert(rawequal(config, observed))
assert(observed.bindings.forward.keys[1] == keys.S)
assert(observed.bindings.forward.alternate == keys.A)
assert(observed.bindings.reverse.keys[1] == keys.D and observed.enabled == true)

pristineDefaults(fresh)
table.clear(fresh.bindings)
pristineDefaults(api.newDefaults())
pristineDefaults(require("./independent").DIVE_CONTROLS)
assert(config.bindings.forward.keys[1] == keys.S)
