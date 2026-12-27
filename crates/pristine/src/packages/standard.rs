//! The CLI ships these ordinary Pristine packages. No install step or checkout is needed.
pub struct StandardPackage {
    pub name: &'static str,
    pub source: &'static str,
    pub(super) manifest: &'static str,
}

macro_rules! packages {
    ($($name:literal),+ $(,)?) => {
        pub const STANDARD_LIBRARY: &[StandardPackage] = &[$(
            StandardPackage {
                name: $name,
                manifest: include_str!(concat!("../../../../std/", $name, "/pristine.toml")),
                source: include_str!(concat!("../../../../std/", $name, "/src/lib.pr")),
            },
        )+];
    };
}

packages!(
    "arrays",
    "collections",
    "combat",
    "cooldown",
    "csv",
    "ecs",
    "effects",
    "format",
    "geometry",
    "graph",
    "grid",
    "input",
    "inventory",
    "layout",
    "leaderboard",
    "leases",
    "localization",
    "loot",
    "math",
    "motion",
    "netcode",
    "options",
    "palette",
    "priority_queue",
    "progression",
    "projectiles",
    "proximity",
    "random",
    "rate_limit",
    "receipts",
    "replication",
    "results",
    "retry",
    "roblox/commerce",
    "roblox/entities",
    "roblox/input",
    "roblox/leaderboard",
    "roblox/lifecycle",
    "roblox/prediction",
    "roblox/prediction_client",
    "roblox/prediction_server",
    "roblox/profile",
    "roblox/replica",
    "roblox/replica_client",
    "roblox/replica_server",
    "roblox/ui",
    "simulation",
    "state_machine",
    "stats",
    "text",
    "time",
    "timers",
    "worldgen",
);

pub fn standard_package(name: &str) -> Result<&'static StandardPackage, String> {
    STANDARD_LIBRARY
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| {
            format!(
                "unknown standard package {name:?}. Run `pristine std` to list bundled packages"
            )
        })
}
