local function profile_scope<T>(label: string, body: () -> T): T
    profile_marker(true, label)
    local ok, value = profile_guards().profileCall(body)
    profile_marker(false, label)
    if not ok then error(value, 0) end
    return value
end
