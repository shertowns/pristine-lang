//! Server-only, best-effort analytics through the pinned Roblox binding.
use super::*;

impl Module {
    pub fn recorded_analytics(&self) -> Vec<(i64, String, f64)> {
        self.analytics_events.borrow().clone()
    }
}

pub(super) fn emit_engine(code: &mut String, linked: bool, analytics: bool, spatial: bool) {
    if analytics {
        code.push_str(if linked {
            "local function deliver(p:any, name:string, value:number) state.analyticsService():LogCustomEvent(p, name, value, nil) end\n"
        } else {
            "local analyticsEvents: {any} = {}\nlocal function deliver(p:any, name:string, value:number) table.insert(analyticsEvents, table.freeze({user=p.UserId,name=name,value=value})) end\n"
        });
    }
    let spatial_init = if spatial {
        "local spatialApi: any = spatialBindings(spatialService, adapterRaw, wrap, valid)\n"
    } else {
        "local spatialApi: any = nil\n"
    };
    let mut methods = String::new();
    if spatial { methods.push_str("    spatial = spatialApi,\n"); }
    if analytics {
        methods.push_str(include_str!("analytics.luau"));
        if !linked {
            methods.push_str("    analyticsEvents = function() return table.clone(analyticsEvents) end,\n");
        }
    }
    code.push_str(
        &include_str!("engine.luau")
            .replace("-- @spatial-init\n", spatial_init)
            .replace("    -- @analytics-methods", &methods),
    );
}
