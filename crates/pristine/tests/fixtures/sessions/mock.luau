--!strict
-- The schedules check this structural host interface against the policy.
type Record = {profile: number, token: string?, expiry: number}
type Guard = {now: number, deadline: number, allowed: boolean}
type Transform = (Record?, Guard) -> (Record?, string?)
type Step = () -> ()
type Timer = { due: number, run: Step, cancelled: boolean }
type Hook = (string, string, string, number) -> ()
local function new()
	local rows: {[string]: Record} = {}
	local cache: {[string]: number} = {}
	local versions: {[string]: number} = {}
	local timers: {Timer} = {}
	local function write(key: string, row: Record)
		rows[key] = table.freeze(table.clone(row))
		versions[key] = (versions[key] or 0) + 1
	end
	local state = {
		time = 0, sequence = 0, calls = {} :: {[string]: number}, callbacks = {} :: {[string]: number},
		hook = (function() end) :: Hook, faults = {} :: {[string]: number},
		replay = {} :: {[string]: number}, inspect = function(key: string): Record return assert(rows[key]) end,
		write = write, cache = cache, lostAck = {} :: {[string]: number},
	}
	local function at(due: number, run: Step): Step
		local item = {due = due, run = run, cancelled = false}
		table.insert(timers, item)
		return function() item.cancelled = true end
	end
	-- Advancing the clock and dispatching overdue events are separate actions.
	local function pump()
		while true do
			local best: number? = nil
			for i, item in timers do
				if not item.cancelled and item.due <= state.time and (not best or item.due < timers[best].due) then best = i end
			end
			if not best then return end
			local item = assert(table.remove(timers, best))
			local ok, err = coroutine.resume(coroutine.create(item.run))
			assert(ok, tostring(err))
		end
	end
	local function server(name: string, skew: number?)
		local offset = skew or 0
		return {
			now = function() return state.time + offset end,
			token = function()
				state.sequence += 1
				return name .. '-' .. tostring(state.sequence)
			end,
			defer = function(run: Step) at(state.time, run) end,
			at = function(due: number, run: Step) return at(due - offset, run) end,
			backoff = function() state.hook(name, 'backoff', 'wait', 0) end,
			readSnapshot = function(profile: number): (number?, string?)
				state.hook(name, 'read', 'before', 0)
				state.calls.read = (state.calls.read or 0) + 1
				if (state.faults.read or 0) > 0 then
					state.faults.read -= 1
					return nil, 'Retry'
				end
				return profile, nil
			end,
			update = function(key: string, op: string, sample: (Record?) -> Guard, transform: Transform): (Record?, string?)
				local id = name .. '.' .. op
				state.calls[id] = (state.calls[id] or 0) + 1
				state.hook(name, op, 'before', state.calls[id])
				if (state.faults[id] or 0) > 0 then
					state.faults[id] -= 1
					return nil, 'Retry'
				end
				for attempt = 1, 4 do
					local version = versions[key] or 0
					state.callbacks[id] = (state.callbacks[id] or 0) + 1
					local current = rows[key]
					local nextRow, refusal = transform(current, sample(current))
					if not nextRow then
						state.hook(name, op, 'refused', attempt)
						return nil, refusal
					end
					state.hook(name, op, 'proposed', attempt)
					if (state.replay[id] or 0) > 0 then
						state.replay[id] -= 1
						continue
					end
					if version ~= (versions[key] or 0) then continue end
					write(key, nextRow)
					local committed = rows[key]
					state.hook(name, op, 'committed', attempt)
					if (state.lostAck[id] or 0) > 0 then
						state.lostAck[id] -= 1
						return nil, 'Ambiguous'
					end
					return committed, nil
				end
				return nil, 'Retry'
			end,
		}
	end
	return state, server, pump
end
return {new = new}
