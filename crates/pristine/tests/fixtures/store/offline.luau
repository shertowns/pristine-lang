--!strict
-- The backing rows outlive individual simulated servers. A version change
-- between proposal and commit forces a new callback with the winning row.
type Transform = (any, any?) -> (any, {number}?, any?)
local function new()
    local rows: {[string]: any} = {}
    local revisions: {[string]: number} = {}
    local control = {
        afterProposal = nil :: ((string) -> ())?,
        loseConfirmation = false,
        attempts = 0,
        commits = 0,
    }
    local function seed(key: string, value: any)
        rows[key] = value
        revisions[key] = (revisions[key] or 0) + 1
    end
    local function update(key: string, transform: Transform): any
        while true do
            local revision = revisions[key]
            control.attempts += 1
            local candidate = transform(rows[key], nil)
            if candidate == nil then return nil end
            if control.afterProposal then
                local step = control.afterProposal
                control.afterProposal = nil
                step(key)
            end
            if revisions[key] ~= revision then continue end
            seed(key, candidate)
            control.commits += 1
            if control.loseConfirmation then
                control.loseConfirmation = false
                error("lost confirmation")
            end
            return candidate
        end
    end
    return {seed=seed, rows=rows, update=update, control=control}
end
return {new=new}
