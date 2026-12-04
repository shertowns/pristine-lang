for _, row in rows do
    local ok, failure = pcall(trial, row)
    if not ok then
        local changed = true
        while changed do
            changed = false
            for i = 1, #row do
                local old = row[i]
                for candidate = 1, old - 1 do
                    row[i] = candidate
                    local passed, reason = pcall(trial, row)
                    if not passed and tostring(reason) == tostring(failure) then
                        changed = true
                        break
                    end
                    row[i] = old
                end
            end
        end
