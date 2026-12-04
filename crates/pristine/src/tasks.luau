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
export type Spawner = { submit: <T>(Work<T>) -> Admission<T> }
export type TaskScope = {
	own: (Step) -> (),
	spawn: <T>(Work<T>, string?) -> Completion<T>,
	spawner: () -> Spawner,
	close: Step,
	join: Step,
}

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

type ActiveTask = {checkpoint: Step, ctx: Context, mask: (boolean) -> boolean}
local active: {[thread]: ActiveTask} = {}

-- A ready notification never transfers a payload. The receiver checks for
-- cancellation after resumption and only then takes the oldest queued item.

-- A token in a message has exactly one disposer, even if an enclosing
-- payload guard observes it again during exception cleanup.
local payloadDrops: {[any]: Step} = setmetatable({}, {__mode = "k"}) :: any

local function protected(body: () -> any, cleanup: Step): any
	local ok, value = pcall(body)
	local released, fault = pcall(function() cleanup(); return true end)
	if not released then
		if ok or value == cancelled then error(fault, 0) end
		local primary = capture(value)
		table.insert(primary.attached, capture(fault))
		error(primary, 0)
	end
	if not ok then error(value, 0) end
	return value
end

local function dropPayload(value: any, queueItems: boolean?)
	if type(value) ~= "table" then return end
	local drop = payloadDrops[value]
	if drop then payloadDrops[value] = nil; drop(); return end
	if value.n == nil then
		if value.p_0 ~= nil then dropPayload(value.p_0) end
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
		if not ok then
			if primary then table.insert(primary.attached, fault :: any)
			else primary = fault :: any end
		end
	end
	if primary then error(primary, 0) end
end

local function withPayload(value: any, body: (any) -> any): any
	return protected(function() return body(value) end, function() dropPayload(value) end)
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
			if not ok then
				if primary then table.insert(primary.attached, fault :: any)
				else primary = fault :: any end
			end
		end
		if primary then error(primary, 0) end
	end
	local ok, fault = pcall(function()
		for _, handle in handles do table.insert(captured, handle.move()) end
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
			if task then task.ctx.wait(register)
			else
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
		local drained: any = {n = last - first + 1}
		for i = first, last do drained[i-first+1] = values[i] end
		table.clear(values)
		first = last + 1
		return drained
	end
	local function transfer(owner: any): any
		local prior = payloadDrops[owner]
		local cleanup: Step
		if prior then
			payloadDrops[owner] = nil
			cleanup = prior
		else cleanup = owner.take() end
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

local function engineTurn<R>(enqueue: Enqueue, call: () -> R): R
	local thread = coroutine.running()
	if readyReceives[thread] == nil then return call() end
	local inside = true
	enqueue(function()
		if inside then readyReceives[thread] = nil end
	end)
	local value = call()
	inside = false
	return value
end

-- A source call may enter a dependency with no lexical TaskContext. The
-- running coroutine still belongs to the same realm's scheduler.
local function engineCall<T>(enqueue: Enqueue, call: () -> T, abandon: (T) -> ()): T
	local current = active[coroutine.running()]
	if current then return current.ctx.engine(call, abandon) end
	return engineTurn(enqueue, call)
end

local function newScope(enqueue: Enqueue): TaskScope
	local sealed = false
	local first: Panic? = nil
	local children: {Step} = {}
	local drained: () -> boolean, finish: (boolean) -> () = cell(enqueue)

	local function submit<T>(work: Work<T>): Admission<T>
		if sealed then return { tag = "Err", work = work } end
		local observe: () -> Outcome<T>, settle: (Outcome<T>) -> () = cell(enqueue)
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
			local value = engineTurn(enqueue, call)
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
			active[owner] = {checkpoint = checkpoint, ctx = ctx, mask = function(value)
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
		return { tag = "Ok", completion = { await = observe } }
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
			if not ok then
				if first then table.insert(first.attached, reason :: any) else first = reason :: any end
			end
		end
		if current then current.mask(wasCleaning == true) end
		if first then error(first, 0) end
		if current then current.checkpoint() end
	end
	local spawner: Spawner = { submit = submit }
	local function spawn<T>(work: Work<T>, rejection: string?): Completion<T>
		local admitted = submit(work)
		assert(admitted.tag == "Ok", rejection or "TaskScope sealed")
		return admitted.completion
	end
	return {
		own = function(step) assert(not consumed); table.insert(ownedResources, step) end,
		spawn = spawn, spawner = function() return spawner end,
		close = function() drain(true) end, join = function() drain(false) end,
	}
end

-- Generated code explicitly drains on normal paths. A panic or propagated
-- exit before the drain transfers the obligation to this yielding handler.
local function host(enqueue: Enqueue, observe: ((string, string) -> ())?)
	local kinds: {[any]: number | string} = setmetatable({}, {__mode = "k"}) :: any
	local function withChannel(one: boolean, body: (any, any) -> any): any
		local tx, rx = newChannel(enqueue, one)
		return protected(function() return body(tx, rx) end, function()
			tx.drop()
			rx.drop()
		end)
	end
	local function owned(body: (any) -> any, ctx: Context?, kind: (number | string)?): any
		local scope = newScope(enqueue)
		local handle: any = {}
		local function drain(action: Step)
			assert(kinds[handle] ~= nil, "owner already consumed")
			kinds[handle] = nil
			action()
		end
		local function cleanup()
			if kinds[handle] ~= nil then drain(scope.close) end
		end
		local function protected(run: () -> any): any
			local ok, value = pcall(run)
			local released, fault = pcall(function() cleanup(); return true end)
			if not released then
				if not ok and (reports[value] or type(value) == "string") then
					local primary = capture(value)
					table.insert(primary.attached, capture(fault))
					error(primary, 0)
				end
				error(fault, 0)
			end
			if not ok then error(value, 0) end
			return value
		end
		kinds[handle] = kind or 0
		handle.spawn = scope.spawn
		handle.own = scope.own
		handle.token = function(name: string, release: Step)
			scope.own(function()
				if observe then observe(name, "released") end
				release()
			end)
			if observe then observe(name, "acquired") end
		end
		handle.take = function()
			assert(kinds[handle] ~= nil)
			kinds[handle] = nil
			return scope.close
		end
		handle.close = function() drain(scope.close) end
		handle.join = function() drain(scope.join) end
		handle.withOwner = protected
		table.freeze(handle)
		if ctx then
			ctx.own(cleanup)
			return body(handle)
		end
		return protected(function() return body(handle) end)
	end
	return {
		valid = function(handle: any, kind: number | string) return kinds[handle] == kind end,
		captureWork = captureWork,
		withPayload = withPayload,
		withEndpoint = withEndpoint,
		withChannel = withChannel,
		channel = function(one: boolean) return newChannel(enqueue, one) end,
		owned = owned,
		engine = function<T>(call: () -> T, abandon: (T) -> ()): T
			return engineCall(enqueue, call, abandon)
		end,
	}
end

-- Executable targets surface the primary source cause at the process boundary.
local function entry(body: Step)
	local ok, reason = pcall(function() body(); return true end)
	if not ok then
		if type(reason) == "table" and reports[reason] then error(reason.cause, 0) end
		error(reason, 0)
	end
end

return { newScope = newScope, host = host, capture = capture, entry = entry }
