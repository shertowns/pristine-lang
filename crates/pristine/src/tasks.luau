--!strict
type Step = () -> ()
-- Enqueue must defer callbacks (including when called from a running task).
type Enqueue = (Step) -> ()
export type Panic = { cause: unknown, traceback: string, attached: {Panic} }
export type Outcome<T> = { tag: "Done", value: T } | { tag: "Cancelled" } | { tag: "Panicked", panic: Panic }
export type Completion<T> = { await: () -> Outcome<T> }
export type Context = {
	defer: (Step) -> (),
	-- register and its returned disconnect are synchronous host operations.
	wait: ((Step) -> Step) -> (),
	engine: <T>(() -> T, (T) -> ()) -> T,
}
-- drop releases the captures the closure still owns, including before first entry.
export type Work<T> = { run: (Context) -> T, drop: Step }
export type Admission<T> = { tag: "Ok", completion: Completion<T> } | { tag: "Err", work: Work<T> }
export type Spawner = { submit: <T>(Work<T>) -> Admission<T> }
export type TaskScope = {
	spawn: <T>(Work<T>) -> Completion<T>,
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

local active: {[thread]: Step} = {}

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
		local cleanups: {Step} = {work.drop}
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
			local registered = false
			local disconnect: Step? = nil
			local function wake()
				if not pending then return end
				pending = false
				interrupt = nil
				if disconnect then disconnect() end
				enqueue(function()
					if registered then resumeThread(owner) end
				end)
			end
			if not cleaning then interrupt = wake end
			local ok, subscription = xpcall(function() return register(wake) end, capture)
			if not ok then
				pending = false
				interrupt = nil
				error(subscription, 0)
			end
			disconnect = subscription
			if not pending then assert(disconnect)() end -- synchronous notification during registration
			registered = true
			coroutine.yield()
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
		}
		table.insert(children, cancel)
		local thread = coroutine.create(function()
			local owner = coroutine.running()
			active[owner] = checkpoint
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
			while #cleanups > 0 do
				local action = assert(table.remove(cleanups))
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
		local checkpoint = active[coroutine.running()]
		if checkpoint then checkpoint() end
	end
	local spawner: Spawner = { submit = submit }
	local function spawn<T>(work: Work<T>): Completion<T>
		local admitted = submit(work)
		assert(admitted.tag == "Ok", "TaskScope sealed")
		return admitted.completion
	end
	return {
		spawn = spawn, spawner = function() return spawner end,
		close = function() drain(true) end, join = function() drain(false) end,
	}
end

return { newScope = newScope }
