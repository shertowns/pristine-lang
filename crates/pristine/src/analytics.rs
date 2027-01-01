//! Server-only, best-effort analytics through the pinned Roblox binding.
use super::*;

impl Module {
    pub fn recorded_analytics(&self) -> Vec<(i64, String, f64)> {
        self.analytics_events.borrow().clone()
    }
}

pub(super) fn emit_engine(code: &mut String, host: engine::Host, features: engine::Features) {
    let linked = host == engine::Host::Linked;
    let standalone = host == engine::Host::Standalone;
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
    if client && host != engine::Host::Lune {
        init.push_str("clientApi = clientBindings(clientService, clientEnumCameraCustom, rawByHandle, disposed, wrap, isClass)\n");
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
    let mut native = String::new();
    if features.has_native {
        native.push_str(if linked {
            "local function nativeGame(): any return game end\nlocal nativeNew = engineInstanceNew\n"
        } else if standalone {
            "local function nativeGame(): any return getfenv().game end\nlocal function nativeNew(name: string): any return getfenv().Instance.new(name) end\n"
        } else if host == engine::Host::REngine {
            "local function nativeGame(): any return game end\nlocal nativeNew = testInstanceNew\n"
        } else {
            "local function nativeGame(): any error('native Roblox services require a Roblox host') end\nlocal nativeNew = testInstanceNew\n"
        });
        let mut conversions = std::collections::HashSet::from([
            "importRobloxValue".to_owned(),
            "exportRobloxValue".to_owned(),
        ]);
        native.extend(emit::runtime_helpers(
            include_str!("roblox_props.luau"),
            &mut conversions,
        ));
        let (connect, movement, direction) = if host != engine::Host::Lune {
            ("return subscribe(live(raw)[name], kinds, handler)", "", "")
        } else {
            native.push_str(include_str!("bindings/test_signal.luau"));
            native.push_str(include_str!("bindings/test_movement.luau"));
            (
                "return subscribe(luneSignal(live(raw), name), kinds, handler)",
                "        if (name == 'Move' or name == 'GetMoveVelocity') and typeof(raw) == nativeType and raw.ClassName == 'Humanoid' then
            return fromNative(result, luneMovement(raw, name, ...))
        end\n",
                "            if name == 'MoveDirection' and typeof(raw) == nativeType and live(raw).ClassName == 'Humanoid' then
                return fromNative(tag, luneMovement(raw, name))
            end\n",
            )
        };
        native.push_str(
            &include_str!("bindings/runtime.luau")
                .replace("-- @native-connect", connect)
                .replace("        -- @native-movement\n", movement)
                .replace("            -- @native-direction\n", direction),
        );
        methods.push_str("    native = nativeApi,\n");
    }
    if features.world_events {
        services.push_str(if linked {
            "local function connectedPlayer(raw: any): boolean return raw.Presence == Enum.PlayerPresence.Connected end\nlocal function inGame(raw: any): boolean return raw:IsDescendantOf(game) end\nlocal function destroyingSignal(raw: any): any return raw.Destroying end\n"
        } else if standalone {
            "local function connectedPlayer(raw: any): boolean return raw.Presence == getfenv().Enum.PlayerPresence.Connected end\nlocal function inGame(raw: any): boolean local g = getfenv().game; return g ~= nil and raw:IsDescendantOf(g) end\nlocal function destroyingSignal(raw: any): any return raw.Destroying end\n"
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
    if features.actions {
        let key = |name| {
            crate::spatial::Kind::KeyCode
                .enum_code(name)
                .expect("input enum in catalog")
        };
        services.push_str(&format!(
            "local ACTION_NONE, ACTION_STICK1, ACTION_STICK2 = {}, {}, {}\n",
            key("None"),
            key("Thumbstick1"),
            key("Thumbstick2")
        ));
        if linked || standalone {
            services.push_str(if linked {
                "local newInputInstance = engineInstanceNew\n"
            } else {
                "local function newInputInstance(class: string): any return getfenv().Instance.new(class) end\n"
            });
            services.push_str(include_str!("input_native.luau"));
        } else {
            services.push_str(include_str!("input_test.luau"));
        }
        services.push_str(include_str!("input_actions.luau"));
        methods.push_str("    bindAction = bindInput(false), bindDirection = bindInput(true),\n");
    }
    if features.receipts {
        services.push_str(if linked {
            "local function receiptEnums(): any return Enum end\n"
        } else if standalone {
            "local function receiptEnums(): any return getfenv().Enum end\n"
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
        if host != engine::Host::Lune {
            methods.push_str("    client = clientApi,\n");
        } else {
            methods.push_str("    client = setmetatable({}, {__index = function(_: any, op: string): any error('Engine.' .. op .. ' requires the Luau client runtime',2) end}),\n");
        }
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
                if !linked && !standalone && features.world_events {
                    "if engineService('Workspace') ~= nil then
                        if childrenOnly then
                            for _, child in raw:GetChildren() do testDestroy(child) end
                        else testDestroy(raw) end
                        return true
                    end"
                } else {
                    ""
                },
            )
            .replace(
                "-- @after-parent",
                if !linked && !standalone && features.world_events {
                    "if engineService('Workspace') ~= nil then testParent(raw) end"
                } else {
                    ""
                },
            )
            .replace("-- @spatial-init\n", &init)
            .replace("-- @services\n", &services)
            .replace("-- @native-services\n", &native)
            .replace("    -- @analytics-methods", &methods),
    );
}
