--!strict
-- Optional policy for the numeric progress profile in the executable fixture.
export type Record = { profile: number, token: string?, expiry: number }
export type Guard = { now: number, deadline: number, allowed: boolean }
type Step = () -> ()
type Transform = (Record?, Guard) -> (Record?, string?)
export type Host = {
	now: () -> number, token: () -> string,
	defer: (Step) -> (), at: (number, Step) -> Step, backoff: () -> (),
	update: (string, string, (Record?) -> Guard, Transform) -> (Record?, string?),
	readSnapshot: (number) -> (number?, string?),
}
export type Watch = { await: (((Step) -> Step) -> ()) -> string }
export type Lease = {
	readProfile: () -> (number?, string?), isActive: () -> boolean, ownership: () -> Watch,
	close: () -> (boolean, string?), saveAndRelease: (number) -> (boolean, string?),
}
type Config = { ttl: number, margin: number, renewAfter: number, attempts: number }

local function new(host: Host, config: Config)
	local ttl, margin, interval, attempts = config.ttl, config.margin, config.renewAfter, config.attempts
	assert(margin >= 0 and interval > 0 and interval < ttl - margin)
	assert(attempts >= 1 and attempts % 1 == 0)

	local function acquire(key: string): (Lease?, string?)
		local token = host.token()
		local deadline = math.huge
		local ended: string? = nil
		local closing = false
		local watchers: {[Step]: boolean} = {}
		local cancelExpiry: Step? = nil
		local cancelRenew: Step? = nil
		local function stopTimers()
			if cancelExpiry then cancelExpiry() end
			if cancelRenew then cancelRenew() end
		end
		local function finish(reason: string)
			if ended then return end
			ended = reason
			host.defer(function()
				stopTimers()
				for wake in watchers do wake() end
				table.clear(watchers)
			end)
		end
		local watch: Watch = { await = function(wait)
			if not ended then
				wait(function(wake)
					if ended then wake() else watchers[wake] = true end
					return function() watchers[wake] = nil end
				end)
			end
			return assert(ended)
		end }
		local function active(now: number): boolean
			if now >= deadline then finish('Lost') end
			return ended == nil
		end
		local function transact(op: string, change: Transform): (Record?, string?)
			local function sample(row: Record?): Guard
				local now = host.now()
				local mayWrite = not closing or op == 'release'
				local live = active(now)
				if live and op ~= 'acquire' then
					local foreign = row and row.token ~= nil and row.token ~= token
					-- An unlocked row can be our own release awaiting acknowledgement.
					if foreign or (mayWrite and (not row or not row.token or now >= row.expiry)) then
						finish('Lost')
						live = false
					end
				end
				return table.freeze({now = now, deadline = deadline, allowed = live and mayWrite})
			end
			local function transform(row: Record?, guard: Guard): (Record?, string?)
				if not guard.allowed or guard.now >= guard.deadline then return nil, 'Inactive' end
				return change(row, guard)
			end
			for attempt = 1, attempts do
				if not active(host.now()) or (closing and op ~= 'release') then return nil, ended or 'Closing' end
				local row, failure = host.update(key, op, sample, transform)
				if row then return row, nil end
				if failure == 'Ambiguous' then
					finish('Lost')
					return nil, failure
				end
				if (failure ~= 'Busy' and failure ~= 'Retry') or attempt == attempts then
					return nil, ended or failure
				end
				host.backoff()
			end
			error('invalid attempt budget')
		end
		local snapshot, failure = transact('acquire', function(row, guard)
			if row and row.token and guard.now < row.expiry + margin then return nil, 'Busy' end
			return {profile = if row then row.profile else 0, token = token, expiry = guard.now + ttl}, nil
		end)
		if not snapshot then return nil, failure end
		local profile = snapshot.profile
		deadline = snapshot.expiry - margin
		if not active(host.now()) then return nil, 'Lost' end
		local function arm(expiry: number)
			stopTimers()
			deadline = expiry - margin
			cancelExpiry = host.at(deadline, function() active(host.now()) end)
			cancelRenew = host.at(expiry - ttl + interval, function()
				local row = transact('renew', function(old, guard)
					return {profile = assert(old).profile, token = token, expiry = guard.now + ttl}, nil
				end)
				-- A remote commit does not extend the acknowledged local deadline.
				if row and active(host.now()) and not closing then arm(row.expiry) end
			end)
		end
		arm(snapshot.expiry)
		local closed = false
		local closeError: string? = nil
		local function close(): (boolean, string?)
			if closed then return closeError == nil, closeError end
			assert(not closing, 'concurrent close on a single-owner lease')
			closing = true
			if cancelRenew then cancelRenew() end
			local row, err = transact('release', function(old)
				return {profile = assert(old).profile, token = nil, expiry = 0}, nil
			end)
			active(host.now())
			finish('Released')
			closed = true
			closeError = err
			return row ~= nil, err
		end
		local lease: Lease = {
			readProfile = function()
				for attempt = 1, attempts do
					local data, err = host.readSnapshot(profile)
					if data ~= nil or err ~= 'Retry' or attempt == attempts then return data, err end
					host.backoff()
				end
				error('invalid attempt budget')
			end,
			ownership = function() return watch end, isActive = function() return active(host.now()) and not closing end,
			close = close, saveAndRelease = function(data)
				local saved, err = transact('save', function(old)
					return {profile = data, token = token, expiry = assert(old).expiry}, nil
				end)
				local released, releaseError = close()
				if releaseError == 'Ambiguous' then return false, releaseError end
				if not saved then return false, err end
				return released, releaseError
			end,
		}
		return lease, nil
	end
	return { acquire = acquire }
end
return { new = new }
