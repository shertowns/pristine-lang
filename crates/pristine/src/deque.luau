local deque = {}
function deque.new(id: number): any
    local handle = seal(id, {identity = newproxy(false)})
    atom_values[handle] = {data = {}, head = 0, size = 0, capacity = 4}
    return handle
end

function deque.len(handle: any): number
    return atom_values[handle].size
end

function deque.toArray(handle: any): {any}
    local q = atom_values[handle]
    local result = table.create(q.size)
    local first = math.min(q.size, q.capacity - q.head)
    if first > 0 then table.move(q.data, q.head + 1, q.head + first, 1, result) end
    if first < q.size then table.move(q.data, 1, q.size - first, first + 1, result) end
    return table.freeze(result)
end

function deque.append(handle: any, item: any): true
    local q = atom_values[handle]
    local value = immutable_snapshot(item)
    if q.size == q.capacity then
        local data = table.create(q.capacity * 2)
        for i = 0, q.size - 1 do
            data[i + 1] = q.data[(q.head + i) % q.capacity + 1]
        end
        q.data = data
        q.head = 0
        q.capacity *= 2
    end
    q.data[(q.head + q.size) % q.capacity + 1] = value
    q.size += 1
    return true
end

function deque.get(handle: any, index: number, box: number?): any
    local q = atom_values[handle]
    if index < 1 or index > q.size then return nil end
    local value = q.data[(q.head + index - 1) % q.capacity + 1]
    return if box then seal(box, {p_0 = value}) else value
end

function deque.replace(handle: any, index: number, item: any): boolean
    local q = atom_values[handle]
    if index < 1 or index > q.size then return false end
    q.data[(q.head + index - 1) % q.capacity + 1] = immutable_snapshot(item)
    return true
end

function deque.popFront(handle: any, box: number?): any
    local q = atom_values[handle]
    if q.size == 0 then return nil end
    local value = q.data[q.head + 1]
    q.data[q.head + 1] = nil
    q.head = (q.head + 1) % q.capacity
    q.size -= 1
    return if box then seal(box, {p_0 = value}) else value
end
