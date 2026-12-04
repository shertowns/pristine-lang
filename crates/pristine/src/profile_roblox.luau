local profile_debug: any = debug
local function profile_marker(begin: boolean, label: string)
    if profile_debug.profilebegin and profile_debug.profileend then
        if begin then profile_debug.profilebegin(label) else profile_debug.profileend() end
    end
end
