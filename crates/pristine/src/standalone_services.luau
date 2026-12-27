-- Only a linked place has production services. A standalone module may
-- expose host utilities but must never confirm a save to a private table.
local linkedRuntime: boolean = false
local function engineService(name: string): any
    error("requires linked Roblox service: " .. name, 0)
end
local function engineInstanceNew(_className: string): any
    error("requires linked Roblox runtime", 0)
end
local function engineTweenInfo(_d: number, _s: any, _dir: any): any
    error("requires linked Roblox runtime", 0)
end
local function httpContentType(mime: string): any return mime end
