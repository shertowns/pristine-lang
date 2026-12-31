-- The catalog describes Roblox events, only some of which exist in Lune.
-- Protect just the lookup so Connect and handler faults keep their cause.
local function luneSignal(raw: any, name: string): any
    local ok, signal = pcall(function() return raw[name] end)
    if ok and signal ~= nil then return signal end
    local class = raw.ClassName
    if not ok and not string.find(tostring(signal), name .. " is not a valid member of " .. class, 1, true) then
        error(signal, 0)
    end
    -- Capture the subscription site before scope cleanup unwinds its frame.
    local message = "Lune does not provide " .. class .. "." .. name .. ". Test this event in Studio Play."
    error(task_state.capture(message), 0)
end
