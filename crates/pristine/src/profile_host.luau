local profile_events: {{string}} = {}
local function profile_marker(begin: boolean, label: string)
    table.insert(profile_events, {if begin then "begin" else "end", label})
end

local function profile_calls(label: string): number
    local count = 0
    for _, event in profile_events do
        if event[1] == "begin" and event[2] == label then count += 1 end
    end
    return count
end
