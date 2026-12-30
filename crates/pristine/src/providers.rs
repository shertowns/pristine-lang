//! Test-only service selection. Operations are separate from the public Engine
//! catalog, so they cannot be named by a production function or a dependency.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Service {
    Clock,
    Players,
    DataStore,
    Marketplace,
    Input,
}

#[derive(Debug, Default)]
pub(crate) struct Providers {
    pub services: BTreeSet<Service>,
    pub time: Option<f64>,
}

impl Service {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Clock" => Self::Clock,
            "Players" => Self::Players,
            "DataStore" => Self::DataStore,
            "Marketplace" => Self::Marketplace,
            "Input" => Self::Input,
            _ => return None,
        })
    }
}

macro_rules! methods {
    ($($service:ident . $method:literal => $variant:ident ($($ty:expr),*) -> $ret:expr),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub(crate) enum Op { $($variant),+ }

        impl Op {
            pub fn named(service: Service, method: &Name) -> Result<Self> {
                match (service, method.text.as_str()) {
                    $((Service::$service, $method) => Ok(Self::$variant),)+
                    _ => Err(error("E0231", method.span, format!("unknown {service:?} test operation"))),
                }
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $method,)+ }
            }

            pub fn signature(self) -> (Service, &'static [Type], Type) {
                match self { $(Self::$variant => (Service::$service, &[$($ty),*], $ret),)+ }
            }
        }
    };
}

const PLAYER: Type = Type::Engine(HandleClass::Player);
methods! {
    Input."press" => Press(Type::String) -> Type::Unit,
    Input."release" => Release(Type::String) -> Type::Unit,
    Input."detach" => Detach(Type::String) -> Type::Unit,
    Input."move" => Move(Type::String,Type::Number,Type::Number) -> Type::Unit,
    Input."blur" => Blur() -> Type::Unit,
    Input."focus" => Focus() -> Type::Unit,
    Clock."advance" => Advance(Type::Number) -> Type::Unit,
    Players."simulate" => Simulate(Type::Int) -> PLAYER,
    Players."loading" => Loading(Type::Int) -> PLAYER,
    Players."connect" => Connect(PLAYER) -> Type::Unit,
    Players."despawn" => Despawn(PLAYER) -> Type::Unit,
    Players."leave" => Leave(PLAYER) -> Type::Unit,
    Players."respawn" => Respawn(PLAYER) -> Type::Engine(HandleClass::Model),
    DataStore."fail_next_read" => FailRead() -> Type::Unit,
    DataStore."fail_next_write" => FailWrite() -> Type::Unit,
    DataStore."lose_next_reply" => LoseReply() -> Type::Unit,
    DataStore."writes" => Writes() -> Type::Int,
    DataStore."stale_next_read" => Stale(Type::String) -> Type::Unit,
    DataStore."conflict_next_update" => Conflict(Type::String) -> Type::Unit,
    DataStore."associated" => Associated(Type::String, Type::String, Type::Int) -> Type::Bool,
    Marketplace."set_pass" => SetPass(Type::Int, Type::Int, Type::Bool) -> Type::Unit,
    Marketplace."prompts" => Prompts() -> Type::Int,
    Marketplace."deliver" => Deliver(Type::Int, Type::Int, Type::String, Type::Int) -> Type::Bool,
}

impl Op {
    pub fn yields(self) -> bool {
        // Player and input signals run synchronously. Only receipt handlers can suspend.
        matches!(self, Self::Deliver)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Faults {
    pub fail_read: u64,
    pub fail_write: u64,
    pub lose_reply: u64,
    pub writes: i64,
    pub stale: Option<String>,
    pub conflict: Option<String>,
}

impl Faults {
    fn consume(count: &mut u64) -> bool {
        if *count == 0 {
            return false;
        }
        *count -= 1;
        true
    }

    pub fn before_read(&mut self) -> Option<&'static str> {
        Self::consume(&mut self.fail_read).then_some("simulated read failure")
    }
    pub fn before_write(&mut self) -> Option<&'static str> {
        Self::consume(&mut self.fail_write).then_some("simulated write failure")
    }
    pub fn committed(&mut self) -> Option<&'static str> {
        self.writes += 1;
        Self::consume(&mut self.lose_reply).then_some("simulated lost reply")
    }
}

impl Module {
    pub(crate) fn service_error(&self, ty: Type, message: &str) -> Value {
        self.variant_value(ty, "Err", Some(Value::String(message.into())))
    }

    /// The entire test owns a fresh host. Restore even after an assertion or
    /// runtime error, so test order, filters and repeated runs agree.
    pub(crate) fn with_providers<T>(&self, config: &Providers, body: impl FnOnce() -> T) -> T {
        self.with_test_host(Some(config), body)
    }

    // A scheduled campaign must start each attempted run, including shrink
    // attempts, from the same unconfigured host as a fresh CLI invocation.
    pub(crate) fn with_test_host<T>(
        &self,
        config: Option<&Providers>,
        body: impl FnOnce() -> T,
    ) -> T {
        let saved = self.model_services.take();
        if let Some(config) = config {
            self.model_services.borrow_mut().fixed_clock = true;
            self.model_services.borrow_mut().clock_seconds = config.time.unwrap_or_default();
        }
        let players = self.model_players.take();
        let handlers = self.player_handlers.take();
        self.player_handlers.borrow_mut().simulated_input =
            config.is_some_and(|c| c.services.contains(&Service::Input));
        let signals = self.signal_handlers.take();
        let events = self.analytics_events.take();
        let scene = self.model_scene.take();
        let extra = config.is_none().then(|| {
            (
                self.remote_targets.take(),
                self.remote_outbox.take(),
                self.profile_events.take(),
                self.resource_counts.take(),
                self.gameplay_seeds.take(),
            )
        });
        let out = body();
        if let Some((targets, outbox, profiles, counts, seeds)) = extra {
            self.remote_targets.replace(targets);
            self.remote_outbox.replace(outbox);
            self.profile_events.replace(profiles);
            self.resource_counts.replace(counts);
            self.gameplay_seeds.replace(seeds);
        }
        self.model_scene.replace(scene);
        self.analytics_events.replace(events);
        self.signal_handlers.replace(signals);
        self.player_handlers.replace(handlers);
        self.model_players.replace(players);
        self.model_services.replace(saved);
        out
    }
}
