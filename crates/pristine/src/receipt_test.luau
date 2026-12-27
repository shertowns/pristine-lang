local function receiptEnums(): any
    return {
        ReceiptType = {DeveloperProduct = "developer"},
        ProductPurchaseDecision = {NotProcessedYet = "pending", PurchaseGranted = "granted"},
        ReceiptDecision = {NotProcessedYet = "retry", Processed = "processed"},
    }
end
do
    local market = engineService("MarketplaceService")
    local bound: any = nil
    function market:BindReceiptHandler(kind: string, handler: any)
        assert(kind == "developer" and bound == nil)
        bound = handler
        return {Disconnect = function() bound = nil end}
    end
    if testWorld ~= nil then
        function testWorld.deliverReceipt(info: any)
            if bound ~= nil then return bound(info) == "processed" end
            return market.ProcessReceipt ~= nil and market.ProcessReceipt(info) == "granted"
        end
    end
end
