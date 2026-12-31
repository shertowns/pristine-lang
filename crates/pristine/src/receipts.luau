-- Only one developer-product owner is allowed per linked server. The legacy
-- callback slot cannot be read. An expired closure drops all captured policy
-- and safely defers any delivery still in flight.
local ownsReceipts = false
local legacyInstalled = false
local legacyTarget: ((unknown) -> unknown)? = nil
type ReceiptHandler = (number, number, string, number) -> boolean
local function receiptNumber(n: any, minimum: number): boolean
    return type(n) == "number" and n >= minimum and n <= 9007199254740991 and n % 1 == 0
end

local function bindProducts(legacy: boolean): any
    return function(owner: any, handler: ReceiptHandler?, id: number, sealValue: any): any
        if ownsReceipts then return wrapResult(false, "receipt handler already installed", id, sealValue) end
        ownsReceipts = true
        local connection: any = nil
        local function unbind()
            if handler == nil then return end
            handler = nil
            if legacy then legacyTarget = nil end
            ownsReceipts = false
            if connection ~= nil then connection:Disconnect() end
        end
        local ok, err = pcall(function()
            local service = engineService("MarketplaceService")
            local enums = receiptEnums()
            local decisions = if legacy then enums.ProductPurchaseDecision else enums.ReceiptDecision
            local pending = assert(decisions.NotProcessedYet)
            local success = assert(if legacy then decisions.PurchaseGranted else decisions.Processed)
            local function decide(info: any): boolean
                if handler == nil or type(info) ~= "table" then return false end
                local user, product, purchase, paid = info.PlayerId, info.ProductId, info.PurchaseId, info.CurrencySpent
                if not receiptNumber(user, 1) or not receiptNumber(product, 1) or not receiptNumber(paid, 0)
                    or type(purchase) ~= "string" or #purchase < 1 or #purchase > 128 or not utf8.len(purchase) then
                    return false
                end
                return handler(user, product, purchase, paid) == true
            end
            local function receive(info: any): any
                local valid, confirmed = pcall(decide, info)
                if not valid then
                    local isCancelled: ((unknown) -> boolean)? = task_state.isCancelled
                    if isCancelled and isCancelled(confirmed) then error(confirmed, 0) end
                end
                if valid and confirmed and handler ~= nil then return success end
                return pending
            end
            -- A closed AppScope disposes synchronously. Check ownership before
            -- touching the write-only legacy slot or any native registration.
            owner.own(unbind)
            if handler == nil then error("receipt owner already closed", 0) end
            if legacy then
                if not legacyInstalled then
                    service.ProcessReceipt = function(info: any): any
                        local target = legacyTarget
                        return if target then target(info) else pending
                    end
                    legacyInstalled = true
                end
                legacyTarget = receive
            else
                connection = assert(service:BindReceiptHandler(enums.ReceiptType.DeveloperProduct, receive))
                if handler == nil then connection:Disconnect(); error("receipt owner already closed", 0) end
            end
            return true
        end)
        if not ok then unbind() end
        return wrapResult(ok, err, id, sealValue)
    end
end
