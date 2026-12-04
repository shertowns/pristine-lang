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

-- A sticky, multicast cell. Publication happens after cleanup. Resumptions
-- are queued so a handler cannot re-enter a partially settled scope.
local function cell<T>(enqueue: Enqueue): (() -> T, (T) -> ())
	local box: {value: T}? = nil
	local readers: {thread} = {}
	local function read(): T
		if not box then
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

type ActiveTask = {checkpoint: Step, ctx: Context}
local active: {[thread]: ActiveTask} = {}

-- A source call may enter a dependency with no lexical TaskContext. The
-- running coroutine still belongs to the same realm's scheduler.
local function engineCall<T>(call: () -> T, abandon: (T) -> ()): T
	local current = active[coroutine.running()]
	if current then return current.ctx.engine(call, abandon) end
	return call()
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
			local value = call()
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
			active[owner] = {checkpoint = checkpoint, ctx = ctx}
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

	local consumed = false
	local function drain(cancelChildren: boolean)
		assert(not consumed, "TaskScope already consumed")
		consumed = true
		sealed = true
		if cancelChildren then
			for _, cancel in children do cancel() end
		end
		if #children > 0 then drained() end
		if first then error(first, 0) end
		local current = active[coroutine.running()]
		if current then current.checkpoint() end
	end
	local spawner: Spawner = { submit = submit }
	local function spawn<T>(work: Work<T>, rejection: string?): Completion<T>
		local admitted = submit(work)
		assert(admitted.tag == "Ok", rejection or "TaskScope sealed")
		return admitted.completion
	end
	return {
		spawn = spawn, spawner = function() return spawner end,
		close = function() drain(true) end, join = function() drain(false) end,
	}
end

-- Generated code explicitly drains on normal paths. A panic or propagated
-- exit before the drain transfers the obligation to this yielding handler.
local function host(enqueue: Enqueue)
	local function owned(body: (any) -> any, ctx: Context?): any
		local scope = newScope(enqueue)
		local consumed = false
		local function drain(action: Step)
			consumed = true
			action()
		end
		local handle = {
			spawn = scope.spawn,
			close = function() drain(scope.close) end,
			join = function() drain(scope.join) end,
		}
		if ctx then
			ctx.own(function()
				if not consumed then drain(scope.close) end
			end)
			return body(handle)
		end
		local ok, value = pcall(body, handle)
		if not consumed then
			local closed, fault = pcall(function() scope.close(); return true end)
			if not closed then
				if not ok and (reports[value] or type(value) == "string") then
					local primary = capture(value)
					table.insert(primary.attached, fault)
					error(primary, 0)
				else
					error(fault, 0)
				end
			end
		end
		if not ok then error(value, 0) end
		return value
	end
	return {owned = owned, engine = engineCall}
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
