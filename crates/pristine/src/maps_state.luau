-- A private identity distinct from every source value, including an empty array.
local function present_none() end

local map_sizes = setmetatable({} :: {[any]: number}, {__mode = "k"})
