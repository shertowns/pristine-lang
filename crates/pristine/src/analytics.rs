//! Server-only, best-effort analytics through the pinned Roblox binding.
use super::*;

impl Module {
    pub fn recorded_analytics(&self) -> Vec<(i64, String, f64)> {
        self.analytics_events.borrow().clone()
    }
}

pub(super) fn emit_engine(code: &mut String, linked: bool, features: engine::Features) {
    let (analytics, spatial, client) = (
        features.has_analytics,
        features.has_spatial,
        features.has_client_engine,
    );
    if analytics {
        code.push_str(if linked {
            "local function deliver(p:any, name:string, value:number) state.analyticsService():LogCustomEvent(p, name, value, nil) end\n"
        } else {
            "local analyticsEvents: {any} = {}\nlocal function deliver(p:any, name:string, value:number) table.insert(analyticsEvents, table.freeze({user=p.UserId,name=name,value=value})) end\n"
        });
    }
    let mut init = String::new();
    if client {
        init.push_str("clientApi = clientBindings(clientService, clientEnumCameraCustom, rawByHandle, wrap, isClass)\n");
    }
    if spatial {
        init.push_str(
            "local spatialApi: any = spatialBindings(spatialService, adapterRaw, wrap, valid)\n",
        );
    } else {
        init.push_str("local spatialApi: any = nil\n");
    }
    let mut methods = String::new();
    let mut services = String::new();
    if features.world_events {
        services.push_str(if linked {
            "local function connectedPlayer(raw: any): boolean return raw.Presence == Enum.PlayerPresence.Connected end\nlocal function inGame(raw: any): boolean return raw:IsDescendantOf(game) end\nlocal function destroyingSignal(raw: any): any return raw.Destroying end\n"
        } else {
            include_str!("world_test_events.luau")
        });
        services.push_str(include_str!("world_events.luau"));
        methods.push_str("    characterRemoving = characterRemoving, connected = connected, presenceChanged = presenceChanged, onDestroying = onDestroying, tagAdded = tagEvent(true), tagRemoved = tagEvent(false), inDataModel = inDataModel,\n");
    }
    if features.lifetimes {
        services.push_str(include_str!("lifetime.luau"));
        methods.push_str("    lifetime = newLifetime, alive = lifetimeAlive, endLifetime = endLifetime, validLifetime = validLifetime, onCleanup = onCleanup,\n");
    }
    if features.receipts {
        services.push_str(if linked {
            "local function receiptEnums(): any return Enum end\n"
        } else {
            include_str!("receipt_test.luau")
        });
        services.push_str(include_str!("receipts.luau"));
        methods.push_str(
            "    bindReceiptHandler = bindProducts(false), processReceipt = bindProducts(true),\n",
        );
    }
    if features.ordered {
        services.push_str(include_str!("ordered.luau"));
        methods.push_str("    orderedBest = orderedBest, orderedTop = orderedTop,\n");
    }
    if client {
        methods.push_str("    client = clientApi,\n");
    }
    if spatial {
        methods.push_str("    spatial = spatialApi,\n");
    }
    if analytics {
        methods.push_str(include_str!("analytics.luau"));
        if !linked {
            methods.push_str(
                "    analyticsEvents = function() return table.clone(analyticsEvents) end,\n",
            );
        }
    }
    code.push_str(
        &include_str!("engine.luau")
            .replace(
                "-- @before-destroy",
                if !linked && features.world_events {
                    "if luneRobloxHost() ~= nil then testDestroy(raw); return true end"
                } else {
                    ""
                },
            )
            .replace(
                "-- @after-parent",
                if !linked && features.world_events {
                    "if luneRobloxHost() ~= nil then testParent(raw) end"
                } else {
                    ""
                },
            )
            .replace("-- @spatial-init\n", &init)
            .replace("-- @services\n", &services)
            .replace("    -- @analytics-methods", &methods),
    );
}
