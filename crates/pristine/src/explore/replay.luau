-- Replay only the recorded action ordinals from a fresh state. Do not copy
-- the reference state, chosen values or expected invariant into this script.
local function replay_model(initial: any, actions: any, step: any, invariant: any, choices: {number}, none: any)
    local phase, depth = "initial", 0
    local function report(code: string, detail: string)
        local text = string.gsub(string.gsub(string.gsub(string.gsub(detail, '\\', '\\\\'), '\n', '\\n'), '\r', '\\r'), '\t', '\\t')
        print("__PRISTINE_MODEL_V1__\t" .. phase .. "\t" .. tostring(depth) .. "\t" .. code .. "\t" .. text)
    end
    local ok, err = pcall(function(): boolean
        local state: any = initial()
        while true do
            phase = "invariant"
            local valid: any = invariant(state)
            if valid == false then
                report("R0011", "invariant")
                return true
            elseif valid ~= true then
                if valid.tag == "Err" then
                    report("R0011", valid.p_0)
                    return true
                end
                assert(valid.tag == "Ok", "unrecognized invariant result")
            end
            phase = "actions"
            local enabled: any = actions(state)
            if depth == #choices then
                phase = "complete"
                report("ok", "")
                return true
            end
            local index = choices[depth + 1] + 1
            if index > #enabled then
                report("invalid", "choice unavailable")
                return true
            end
            depth += 1
            phase = "step"
            local item = enabled[index]
            state = step(state, if item == none then nil else item)
        end
    end)
    if not ok then
        local text = tostring(err)
        local code = string.match(text, "R%d%d%d%d") or "error"
        report(code, text)
    end
end
