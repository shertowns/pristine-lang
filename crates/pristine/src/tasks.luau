--!strict
type Step = () -> ()
-- Enqueue must defer callbacks (including when called from a running task).
type Enqueue = (Step) -> ()
export type Panic = { cause: unknown, traceback: string, attached: {Panic} }
export type Outcome<T> = { tag: "Done", value: T } | { tag: "Cancelled" } | { tag: "Panicked", panic: Panic }
export type Completion<T> = { await: () -> Outcome<T> }
export type Context = {
	defer: (Step) -> (),
	own: (Step) -> (),
	-- register and its returned disconnect are synchronous host operations.
	wait: ((Step) -> Step) -> (),
	engine: <T>(() -> T, (T) -> ()) -> T,
}
-- drop releases the captures the closure still owns, including before first entry.
export type Work<T> = { run: (Context) -> T, drop: Step }
export type Admission<T> = { tag: "Ok", completion: Completion<T> } | { tag: "Err", work: Work<T> }
-- Derive the frozen shape without the V2-only read modifier.
export type Spawner = typeof(table.freeze({} :: { submit: <T>(Work<T>) -> Admission<T> }))
export type TaskScope = {
	own: (Step) -> (),
    link: (Step) -> Step,
	spawn: <T>(Work<T>, string?) -> Completion<T>,
	spawner: () -> Spawner,
	close: Step,
	join: Step,
}

local loopBreak, loopContinue = table.freeze({}), table.freeze({})
local cancelled = table.freeze({})
local reports: {[any]: boolean} = setmetatable({}, { __mode = "k" }) :: any

local function capture(cause: any): any
	if cause == cancelled or (type(cause) == "table" and reports[cause]) then
		return cause
	end
	local report: Panic = { cause = cause, traceback = debug.traceback(nil, 2), attached = {} }
	reports[report] = true
	return report
end

local function resumeThread(thread: thread)
	local ok, reason = coroutine.resume(thread)
	if not ok then error(reason, 0) end
end

local readyReceives: {[thread]: number} = setmetatable({}, {__mode = "k"}) :: any

-- A sticky, multicast cell. Publication happens after cleanup. Resumptions
-- are queued so a handler cannot re-enter a partially settled scope.
local function cell<T>(enqueue: Enqueue): (() -> T, (T) -> ())
	local box: {value: T}? = nil
	local readers: {thread} = {}
	local function read(): T
		if not box then
			readyReceives[coroutine.running()] = nil
			table.insert(readers, coroutine.running())
			coroutine.yield()
		end
		return assert(box).value
	end
	local function publish(value: T)
		assert(not box)
		box = { value = value }
		for _, reader in readers do
			enqueue(function() resumeThread(reader) end)
		end
		table.clear(readers)
	end
	return read, publish
end

local function attachFault(primary: Panic?, fault: any): Panic
	if primary then
		table.insert(primary.attached, fault)
		return primary
	end
	return fault
end

local function parkDetached(enqueue: Enqueue, register: (Step) -> Step)
	local thread = coroutine.running()
	local pending = true
	local disconnect = register(function()
		if pending then
			pending = false
			enqueue(function() resumeThread(thread) end)
		end
	end)
	coroutine.yield()
	disconnect()
end

type ActiveTask = {checkpoint: Step, ctx: Context, mask: (boolean) -> boolean, onCancel: (Step?) -> ()}
local active: {[thread]: ActiveTask} = {}

-- A ready notification never transfers a payload. The receiver checks for
-- cancellation after resumption and only then takes the oldest queued item.

-- A token in a message has exactly one disposer, even if an enclosing
-- payload guard observes it again during exception cleanup.
local payloadDrops: {[any]: Step} = setmetatable({}, {__mode = "k"}) :: any

--@profile_guards
-- Only exits raised by the language's control operators bypass panic capture.
local profiling: {[thread]: boolean} = {}
local controlExits: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
local function controlExit(value: any): any
    controlExits[value] = true
    return value
end

local function profileError(reason: any): any
    if type(reason) == "table" and controlExits[reason] then return reason end
    return capture(reason)
end

local function profileCall(body: () -> any, onError: ((any) -> any)?): (boolean, any)
    local thread = coroutine.running()
    local previous = profiling[thread]
    profiling[thread] = true
    local ok, value = xpcall(body, onError or profileError)
    profiling[thread] = previous
    return ok, value
end

local function guarded(body: () -> any): (boolean, any)
    if profiling[coroutine.running()] then return xpcall(body, profileError) end
    return pcall(body)
end
--@end_profile_guards

local function protected(body: () -> any, cleanup: Step): any
	local ok, value = guarded(body)
	-- A cancellation can enter this guard before the task driver starts its
	-- finalizers. Nested record and receiver drops must still finish.
	local current = active[coroutine.running()]
	local masked = current and current.mask(true)
	local released, fault = guarded(function() cleanup(); return true end)
	if current then current.mask(masked == true) end
	if not released then
		if ok and type(value) == "table" and payloadDrops[value] then
			local release = payloadDrops[value]
			payloadDrops[value] = nil
			local releasing = active[coroutine.running()]
			local previous = releasing and releasing.mask(true)
			local done, why = xpcall(function() release(); return true end, capture)
			if releasing then releasing.mask(previous == true) end
			if not done then
				local primary = capture(fault)
				table.insert(primary.attached, why)
				error(primary, 0)
			end
		end
		if ok or value == cancelled or controlExits[value] then error(fault, 0) end
		local primary = capture(value)
		table.insert(primary.attached, capture(fault))
		error(primary, 0)
	end
	if not ok then error(value, 0) end
	return value
end

-- Only buffers created by the ownership runtime may be drained in place.
local payloadBuffer = table.freeze({})
local function newPayloadBuffer(size: number): any
	return {[payloadBuffer] = true, n = size}
end

local function dropPayload(value: any, queueItems: boolean?)
	if type(value) ~= "table" then return end
	local drop = payloadDrops[value]
	if drop then payloadDrops[value] = nil; drop(); return end
	if not rawget(value, payloadBuffer) then
		local payload = rawget(value, "p_0")
		if payload ~= nil then dropPayload(payload) end
		return
	end
	local primary: Panic? = nil
	for i = value.n, 1, -1 do
		local item = value[i]
		value[i] = nil
		local ok, fault = xpcall(function()
			if queueItems then
				local release = payloadDrops[item]
				if release then payloadDrops[item] = nil; release() end
			else dropPayload(item) end
			return true
		end, capture)
		if not ok then primary = attachFault(primary, fault) end
	end
	if primary then error(primary, 0) end
end

local function withPayload(value: any, body: (any) -> any): any
	return protected(function() return body(value) end, function() dropPayload(value) end)
end

-- Each move issues a new cleanup ticket. Older lexical guards become inert.
local recordFields: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
local function recordTicket(fields: any, ownedKeys: {string}, stamp: (any) -> ()): any
	local function issue(): any
		local live = true
		local ticket: any = {}
		recordFields[ticket] = fields
		local function drop()
			if not live then return end
			live = false
			payloadDrops[ticket] = nil
			recordFields[ticket] = nil
			local primary: Panic? = nil
			for i = #ownedKeys, 1, -1 do
				local ok, fault = xpcall(function() fields[ownedKeys[i]].drop(); return true end, capture)
				if not ok then primary = attachFault(primary, fault) end
			end
			if primary then error(primary, 0) end
		end
		ticket.drop = drop
		ticket.move = function()
			assert(live, "record already consumed")
			live = false
			payloadDrops[ticket] = nil
			recordFields[ticket] = nil
			return issue()
		end
		payloadDrops[ticket] = drop
		stamp(ticket)
		return ticket
	end
	return issue()
end

local function ownerMap(): any
	local entries: {any} = {}
	local map: any = {}
	local function locate(key: {any}): number?
		local found: number? = nil
		for i, entry in entries do
			local same = #key == #entry.key
			for j, part in key do
				if part ~= entry.key[j] then same = false; break end
			end
			if same then found = i; break end
		end
		return found
	end
	map.contains = function(key: {any}): boolean return locate(key) ~= nil end
	map.edit = function(raw: any, key: {any}, input: any, limit: number?): any
		local found = locate(key)
		local value = input
		if limit and (found or #entries >= limit) then return value end
		local old: any = nil
		if found then
			old = entries[found].value
			table.remove(entries, found)
		end
		if input then table.insert(entries, {key = key, raw = raw, value = value}) end
		return old
	end
	map.drain = function(): any
		local queue: any = newPayloadBuffer(#entries)
		queue.keys = {}
		for i, entry in entries do queue[i] = entry.value; queue.keys[i] = entry.raw end
		table.clear(entries)
		return queue
	end
	payloadDrops[map] = function() dropPayload(map.drain()) end
	return map
end

-- Work owns the moved handles before admission. Both accepted task cleanup
-- and disposal of Err(work) enter the same idempotent finalizer.
local function captureWork<T>(handles: {any}, body: (Context, {any}) -> T): Work<T>
	local captured: {any} = {}
	local function drop()
		local primary: Panic? = nil
		while #captured > 0 do
			local handle = table.remove(captured)
			local ok, fault = xpcall(function() handle.drop(); return true end, capture)
			if not ok then primary = attachFault(primary, fault) end
		end
		if primary then error(primary, 0) end
	end
	local ok, fault = pcall(function()
		for _, handle in handles do
			local moved = handle.move()
			table.insert(captured, moved)
		end
		return true
	end)
	if not ok then
		protected(function() error(fault, 0) end, drop)
	end
	return {run = function(ctx) return body(ctx, captured) end, drop = drop}
end

local function withEndpoint(handle: any, body: (any) -> any): any
	local moved = handle.move()
	return protected(function() return body(moved) end, moved.drop)
end

local function forReceiver(handle: any, body: (any) -> any)
    withEndpoint(handle, function(receiver)
        while true do
            local present, item = receiver.receive()
            if not present then break end
            local ok, reason = pcall(withPayload, item, body)
            if not ok then
                if reason == loopBreak then break end
                if reason ~= loopContinue then error(reason, 0) end
            end
        end
        return true
    end)
end

local function newChannel(enqueue: Enqueue, one: boolean)
	local first, last = 1, 0
	local values: {[number]: any} = {}
	local sealed, sent = false, false
	local notify: Step? = nil
	local function wake()
		if notify then notify() end
	end
	local function send(value: any): (boolean, any)
		assert(not (one and sent), "oneshot sender consumed")
		sent = true
		if sealed then return false, value end
		last += 1
		values[last] = value
		wake()
		return true, true
	end
	local function dispose()
		assert(one and not sent, "oneshot sender consumed")
		sent = true
		wake()
		return true
	end
	local function receive(): (boolean, any)
		local thread = coroutine.running()
		local task = active[thread]
		if task then task.checkpoint() end
		local function park(register: (Step) -> Step)
			readyReceives[thread] = nil
			if task then task.ctx.wait(register) else parkDetached(enqueue, register) end
		end
		local suspended = false
		if (first <= last or sealed or (one and sent)) and (readyReceives[thread] or 0) >= 63 then
			park(function(resume) resume(); return function() end end)
			suspended = true
		end
		while first > last and not sealed and not (one and sent) do
			park(function(resume)
				assert(not notify, "receiver already waiting")
				notify = resume
				return function() notify = nil end
			end)
			suspended = true
		end
		if not suspended then readyReceives[thread] = (readyReceives[thread] or 0) + 1 end
		if first > last then return false, nil end
		local value = values[first]
		values[first] = nil
		first += 1
		return true, value
	end
	local function finish(): any
		assert(not sealed, "receiver consumed")
		sealed = true
		wake()
		if one then
			local present, value = first <= last, values[first]
			values[first] = nil
			first = last + 1
			return {present = present, value = value}
		end
		local drained: any = newPayloadBuffer(last - first + 1)
		for i = first, last do drained[i-first+1] = values[i] end
		table.clear(values)
		first = last + 1
		return drained
	end
	local function transfer(owner: any): any
		-- An ordinary handle also has a lexical guard. Taking it disarms
		-- that guard before ownership passes to the queued token.
		local take: (() -> Step)? = owner.take
		local cleanup: Step = if take then take() else assert(payloadDrops[owner])
		payloadDrops[owner] = nil
		local token: any = {}
		local function drop()
			if payloadDrops[token] then
				payloadDrops[token] = nil
				cleanup()
			end
		end
		token.close = function()
			assert(payloadDrops[token], "token already consumed")
			drop()
			return true
		end
		payloadDrops[token] = cleanup
		return token
	end
	local function endpoint(isSender: boolean): any
		local stamp: ((any) -> ())? = nil
		local function issue(): any
			local live = true
			local handle: any = {}
			local function available()
				assert(live, "channel endpoint moved or dropped")
			end
			handle.stamp = function(brand: (any) -> ())
				assert(not stamp)
				stamp = brand
				brand(handle)
			end
			handle.move = function()
				available()
				if isSender and not one then return handle end
				assert(if isSender then not sent else not sealed, "channel endpoint consumed")
				live = false
				return issue()
			end
			handle.drop = function()
				if not live or (isSender and not one) then return end
				live = false
				if isSender then
					if not sent then dispose() end
				elseif not sealed then
					local remaining = finish()
					if one then
						local release = payloadDrops[remaining.value]
						if release then payloadDrops[remaining.value] = nil; release() end
					else dropPayload(remaining, true) end
				end
			end
			if isSender then
				handle.send = function(value: any) available(); return send(value) end
				handle.dispose = function() available(); return dispose() end
				handle.transfer = function(owner: any) available(); return transfer(owner) end
			else
				handle.receive = function() available(); assert(not sealed); return receive() end
				handle.finish = function() available(); return finish() end
			end
			if stamp then stamp(handle) end
			return handle
		end
		return issue()
	end
	return endpoint(true), endpoint(false)
end

local function engineTurn<R>(enqueue: Enqueue?, call: () -> R): R
	local thread = coroutine.running()
	-- Capture host failures before an owning payload guard can unwind the
	-- native frames. Subsequent capture calls preserve this report's identity.
	local inside = true
	-- Native calls may yield behind our back. A modeled engine resets
	-- the budget at its explicit suspension point and needs no probe.
	if enqueue and readyReceives[thread] ~= nil then
		enqueue(function()
			if inside then readyReceives[thread] = nil end
		end)
	end
	local ok, value = xpcall(call, capture)
	inside = false
	if not ok then error(value, 0) end
	return value
end

-- A source call may enter a dependency with no lexical TaskContext. The
-- running coroutine still belongs to the same realm's scheduler.
local function engineCall<T>(enqueue: Enqueue?, call: () -> T, abandon: (T) -> ()): T
	local current = active[coroutine.running()]
	if current then return current.ctx.engine(call, abandon) end
	return engineTurn(enqueue, call)
end

local function newScope(enqueue: Enqueue, controls: {cancel: Step}?, kinds: {[any]: number | string}?, modeled: boolean?): TaskScope
	local sealed = false
	local first: Panic? = nil
	local children: {Step} = {}
	local drained, finish = cell<<boolean>>(enqueue)

	local function cancelAll()
		for _, cancel in children do cancel() end
	end
	if controls then controls.cancel = cancelAll end

	local function submit<T>(work: Work<T>): Admission<T>
		if sealed then return { tag = "Err", work = work } end
		local observe, settle = cell<<Outcome<T>>>(enqueue)
		local stopping = false
		local cleaning = false
		local interrupt: Step? = nil
		local cleanups: {Step} = {}
		local resources: {Step} = {work.drop}
		local function checkpoint()
			if stopping and not cleaning then error(cancelled, 0) end
		end
		local function cancel()
			stopping = true
			if interrupt then interrupt() end
		end
		local function waitFor(register: (Step) -> Step)
			checkpoint()
			local owner = coroutine.running()
			readyReceives[owner] = nil
			local pending = true
			local disconnect: Step? = nil
			local failure: any = nil
			local function release(action: Step)
				local ok, reason = xpcall(function() action(); return true end, capture)
				if not ok then failure = reason end
				enqueue(function() resumeThread(owner) end)
			end
			local function wake()
				if not pending then return end
				pending = false
				interrupt = nil
				if disconnect then release(disconnect) end
			end
			if not cleaning then interrupt = wake end
			local ok, subscription = xpcall(function() return register(wake) end, capture)
			if not ok then
				pending = false
				interrupt = nil
				error(subscription, 0)
			end
			disconnect = subscription
			if not pending then release(subscription) end -- notified before registration returned
			coroutine.yield()
			-- Deliver host faults on the owner, including when cancellation woke it.
			if failure then error(failure, 0) end
			checkpoint()
		end
		local function engine<R>(call: () -> R, abandon: (R) -> ()): R
			checkpoint()
			-- No scheduler waiter exists while the engine owns this coroutine.
			local value = engineTurn(if modeled then nil else enqueue, call)
			if stopping and not cleaning then
				cleaning = true
				abandon(value)
				error(cancelled, 0)
			end
			return value
		end
		local ctx: Context = {
			wait = waitFor, engine = engine,
			defer = function(action) table.insert(cleanups, action) end,
			own = function(action) table.insert(resources, action) end,
		}
		table.insert(children, cancel)
		local thread = coroutine.create(function()
			local owner = coroutine.running()
			active[owner] = {checkpoint = checkpoint, ctx = ctx, onCancel = function(action: Step?)
				if not cleaning then
					interrupt = action
					if stopping and action then action() end
				end
			end, mask = function(value: boolean)
				local previous = cleaning
				cleaning = value
				return previous
			end}
			local fault: Panic? = nil
			local function record(report: Panic)
				if fault then
					table.insert(fault.attached, report)
				else
					fault = report
					if first then
						table.insert(first.attached, report)
					else
						first = report
						sealed = true
						for _, sibling in children do
							if sibling ~= cancel then sibling() end
						end
					end
				end
			end
			local ok, result = xpcall(function()
				checkpoint()
				return work.run(ctx)
			end, capture)
			cleaning = true
			if not ok and result ~= cancelled then record(result :: any) end
			while #cleanups > 0 or #resources > 0 do
				local action = assert(table.remove(if #cleanups > 0 then cleanups else resources))
				local success, failure = xpcall(function()
					action()
					return true
				end, capture)
				if not success then record(failure :: any) end
			end
			if fault then
				settle({ tag = "Panicked", panic = fault })
			elseif stopping then
				settle({ tag = "Cancelled" })
			else
				settle({ tag = "Done", value = result :: T })
			end
			active[owner] = nil
			table.remove(children, assert(table.find(children, cancel)))
			if sealed and #children == 0 then finish(true) end
		end)
		enqueue(function() resumeThread(thread) end)
		local completion = { await = observe }
		if kinds then kinds[completion] = "completion" end
		return { tag = "Ok", completion = completion }
	end

	local ownedResources: {Step} = {}
	local consumed = false
	local function drain(cancelChildren: boolean)
		assert(not consumed, "TaskScope already consumed")
		consumed = true
		sealed = true
		if cancelChildren then
			for _, cancel in children do cancel() end
		end
		if #children > 0 then drained() end
		local current = active[coroutine.running()]
		local wasCleaning = current and current.mask(true)
		while #ownedResources > 0 do
			local release = assert(table.remove(ownedResources))
			local ok, reason = xpcall(function() release(); return true end, capture)
			if not ok then first = attachFault(first, reason) end
		end
		if current then current.mask(wasCleaning == true) end
		if first then error(first, 0) end
		if current then current.checkpoint() end
	end
	local spawner: Spawner = table.freeze({ submit = submit })
	local function spawn<T>(work: Work<T>, rejection: string?): Completion<T>
		local admitted = submit(work)
		if admitted.tag == "Err" then
			protected(function() error(rejection or "TaskScope sealed", 0) end, admitted.work.drop)
		end
		assert(admitted.tag == "Ok")
		return admitted.completion
	end
	return {
		own = function(step) assert(not consumed); table.insert(ownedResources, step) end,
        link = function(step)
            assert(not consumed)
            table.insert(ownedResources,step)
            return function()
                local i = table.find(ownedResources,step)
                if i then table.remove(ownedResources,i) end
            end
        end,
		spawn = spawn, spawner = function() return spawner end,
		close = function() drain(true) end, join = function() drain(false) end,
	}
end

-- All scopes on a host share a step. Freeze its membership when its first
-- FIFO callback runs. Work made ready during that step belongs to the next.
type Wave = {remaining: number, elections: {Step}}
local function scheduler(defer: Enqueue): (Enqueue, () -> {Step})
	local pending: Wave? = nil
	local running: Wave? = nil
	local function enqueue(action: Step)
		local wave: Wave = pending or {remaining = 0, elections = {}}
		pending = wave
		wave.remaining += 1
		defer(function()
			if pending == wave then pending = nil end
			running = wave
			local ok, reason = pcall(function() action(); return true end)
			running = nil
			wave.remaining -= 1
			if wave.remaining == 0 then
				for _, elect in wave.elections do elect() end
			end
			if not ok then error(reason, 0) end
		end)
	end
	local function stepElections(): {Step}
		-- An engine-owned coroutine may finish directly on an external wake.
		-- Rejoin the ready queue before its result participates in an election.
		if not running then
			local thread = coroutine.running()
			enqueue(function() resumeThread(thread) end)
			coroutine.yield()
		end
		return assert(running).elections
	end
	return enqueue, stepElections
end

-- Every slot owns its arm result from production through the final join.
local function group(enqueue: Enqueue, stepElections: () -> {Step}, race: boolean, works: {Work<any>}, modeled: boolean): {any}
	local controls = {cancel = function() end}
	local values: any = newPayloadBuffer(#works)
	local winner: number? = nil
	local decided = false
	local function elect()
		decided = true
		controls.cancel()
	end
	local scope = newScope(enqueue, controls, nil, modeled)
	for i, work in works do
		local produced = false
		scope.spawn({
			run = function(ctx)
				values[i] = work.run(ctx)
				produced = true
				return true
			end,
			drop = function()
				work.drop()
				if race and produced and not decided then
					local elections = stepElections()
					if not winner then table.insert(elections, elect) end
					if not decided then winner = math.min(winner or i, i) end
				end
			end,
		})
	end
	local current = active[coroutine.running()]
	if current then current.onCancel(controls.cancel) end
	local ok, reason = pcall(function() scope.join(); return true end)
	if current then current.onCancel(nil) end
	local masked = current and current.mask(true)
	local retained: any = newPayloadBuffer(#works)
	for i = 1, #works do
		if ok and (not race or i == winner) then
			retained[if race then 1 else i] = values[i]
			values[i] = nil
		end
	end
	local released, fault = xpcall(function() dropPayload(values); return true end, capture)
	if current then current.mask(masked == true) end
	return protected(function()
		if not ok then error(reason, 0) end
		if not released then error(fault, 0) end
		if current then current.checkpoint() end
		local delivery = retained
		retained = nil
		return delivery
	end, function()
		local previous = current and current.mask(true)
		protected(function() dropPayload(retained); return true end, function()
			if current then current.mask(previous == true) end
		end)
		if not ok and not released then error(fault, 0) end
	end)
end

-- Generated code explicitly drains on normal paths. A panic or propagated
-- exit before the drain transfers the obligation to this yielding handler.
type Timer = (number, Step) -> Step
local function host(defer: Enqueue, observe: ((string, string) -> ())?, timer: Timer?, model: {timeout: Step?}?)
	local enqueue, stepElections = scheduler(defer)
	local modeled = model ~= nil
	if model then
		-- An engine timeout owns exactly one resumption, even if the task
		-- is cancelled in the meantime. It does not advance virtual timers.
		model.timeout = function()
			local owner = coroutine.running()
			readyReceives[owner] = nil
			enqueue(function() resumeThread(owner) end)
			coroutine.yield()
		end
	end
	local kinds: {[any]: number | string} = setmetatable({}, {__mode = "k"}) :: any
	local function withChannel(one: boolean, body: (any, any) -> any): any
		local tx, rx = newChannel(enqueue, one)
		return protected(function() return body(tx, rx) end, function()
			tx.drop()
			rx.drop()
		end)
	end
	local function owned(body: (any) -> any, ctx: Context?, kind: (number | string)?): any
		local scope = newScope(enqueue, nil, kinds, modeled)
        local lifetimeAnchor: {adopt: ((unknown) -> ())?} = {}
		local function issue(): any
			local handle: any = {}
			local function consume()
				assert(kinds[handle] ~= nil, "owner already consumed")
				kinds[handle] = nil
				payloadDrops[handle] = nil
			end
			local function drain(action: Step)
				consume()
				action()
			end
			local function cleanup()
				if kinds[handle] ~= nil then drain(scope.close) end
			end
			payloadDrops[handle] = cleanup
			kinds[handle] = kind or 0
			handle.spawner = function()
				assert(kinds[handle] ~= nil, "owner already consumed")
				local spawner = scope.spawner()
				kinds[spawner] = "spawner:" .. tostring(kind or 0)
				return spawner
			end
			handle.spawn = scope.spawn
			handle.own = scope.own
            handle.link = scope.link
            handle.lifetimeAnchor = lifetimeAnchor
			handle.token = function(name: string, release: Step)
				scope.own(function()
					if observe then observe(name, "released") end
					release()
				end)
				if observe then observe(name, "acquired") end
			end
			handle.take = function(parent: any?)
                if parent and lifetimeAnchor.adopt then lifetimeAnchor.adopt(parent) end
				consume()
				return scope.close
			end
			handle.close = function() drain(scope.close) end
			handle.join = function() drain(scope.join) end
			handle.drop = cleanup
			handle.withOwner = function(run: () -> any) return protected(run, cleanup) end
			handle.move = function()
				consume()
				return issue()
			end
			table.freeze(handle)
			return handle
		end
		local handle = issue()
		local cleanup = handle.drop
		if ctx then
			ctx.own(cleanup)
			return body(handle)
		end
		return protected(function() return body(handle) end, cleanup)
	end
	return {
        isCancelled = function(fault: any): boolean return fault == cancelled end,
		sleep = function(seconds: number, message: string): boolean
			if not (seconds >= 0) then error(message, 2) end
			local schedule = assert(timer, "sleep requires a host timer")
			local register = function(wake: Step) return schedule(seconds, wake) end
			local current = active[coroutine.running()]
			if current then current.ctx.wait(register) else parkDetached(enqueue, register) end
			return true
		end,
        subscribe = function(register: (any) -> Step, callback: any, lifetime: any?): Step
            local connected, running = true, 0
            local function release()
                if not connected and running == 0 then
                    callback = nil
                    local owner = lifetime
                    lifetime = nil
                    if owner then owner.close() end
                end
            end
            local function invoke(...: any)
                if not connected then return end
                running += 1
                local args = table.pack(...)
                protected(function() return callback(table.unpack(args, 1, args.n)) end, function()
                    running -= 1
                    release()
                end)
            end
            local ok, remove = pcall(register, invoke)
            if not ok then
                connected = false
                protected(function() error(remove, 0) end, release)
            end
            return function()
                if connected then
                    connected = false
                    protected(remove :: any, release)
                end
            end
        end,
        connection = function(disconnect: Step)
            return owned(function(handle)
                handle.own(disconnect)
                return handle.move()
            end, nil, "connection")
        end,
		valid = function(handle: any, kind: number | string) return kinds[handle] == kind end,
		group = function(race: boolean, works: {Work<any>}) return group(enqueue, stepElections, race, works, modeled) end,
		profileCall = profileCall,
		guarded = guarded,
		controlExit = controlExit,
		capture = capture,
		captureWork = captureWork,
		forReceiver = forReceiver,
		loopExit = function(stop: boolean): any error(controlExit(if stop then loopBreak else loopContinue), 0) end,
		withPayload = withPayload,
		record = recordTicket,
		recordFields = function(handle: any): any return assert(recordFields[handle], "record already consumed") end,
		ownerMap = ownerMap,
		withEndpoint = withEndpoint,
		withChannel = withChannel,
		channel = function(one: boolean) return newChannel(enqueue, one) end,
		owned = owned,
		engine = function<T>(call: () -> T, abandon: (T) -> ()): T
			return engineCall(if modeled then nil else enqueue, call, abandon)
		end,
	}
end

-- Preserve the child's stack and primary diagnostic when a joined task or
-- cleanup fails. A protected report is opaque outside this runtime.
local function describe(reason: any): string
    if type(reason) ~= "table" or not reports[reason] then
        return debug.traceback(tostring(reason), 2)
    end
    local lines = {tostring(reason.cause), reason.traceback}
    for _, attached in reason.attached do
        table.insert(lines, "attached cleanup failure: " .. describe(attached))
    end
    return table.concat(lines, "\n")
end

-- Executable targets surface the primary source cause at the process boundary.
local function entry(body: Step)
	local ok, reason = pcall(function() body(); return true end)
	if not ok then
		if type(reason) == "table" and reports[reason] then error(describe(reason), 0) end
		error(reason, 0)
	end
end

return { newScope = newScope, host = host, capture = capture, entry = entry, describe = describe }
