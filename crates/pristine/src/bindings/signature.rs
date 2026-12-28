//! Shared type and permission mapping for inspection and source checking.
use super::api::{Access, Member, Parameter, TypeRef};
use crate::effects::{Effect, Effects};
use crate::packages::Realm;
use crate::{spatial, Type};
use serde::Serialize;

pub(crate) enum Form<'a> {
    Builtin(Type),
    Instances,
    Enum(&'a str),
    Native(&'a str),
}

impl TypeRef {
    pub(crate) fn form(&self) -> Form<'_> {
        let name = self.name.trim_end_matches('?');
        match (self.category.as_str(), name) {
            ("Primitive", "null") => Form::Builtin(Type::Unit),
            ("Primitive", "bool") => Form::Builtin(Type::Bool),
            ("Primitive", "string") | ("DataType", "ContentId" | "ProtectedString") => {
                Form::Builtin(Type::String)
            }
            ("Primitive", "int" | "int64") => Form::Builtin(Type::Int),
            ("Primitive", "float" | "double") => Form::Builtin(Type::Number),
            ("DataType", "BinaryString") => Form::Builtin(Type::Bytes),
            ("DataType", "Instances") => Form::Instances,
            ("DataType", "CoordinateFrame" | "OptionalCoordinateFrame") => {
                Form::Builtin(Type::Spatial(spatial::Kind::Pose))
            }
            (
                "DataType",
                "Vector3"
                | "Vector2"
                | "Color3"
                | "UDim"
                | "UDim2"
                | "CFrame"
                | "Font"
                | "NumberSequence"
                | "NumberSequenceKeypoint",
            ) => Form::Builtin(Type::Spatial(spatial::Kind::named(name).unwrap())),
            ("Enum", _) => Form::Enum(name),
            _ => Form::Native(name),
        }
    }

    pub(crate) fn optional(&self) -> bool {
        self.name.ends_with('?') || self.name == "OptionalCoordinateFrame"
    }

    pub fn source_type(&self, nullable: bool) -> String {
        let value = match self.form() {
            Form::Builtin(ty) => match ty {
                Type::Unit => "()",
                Type::Bool => "bool",
                Type::Int => "int",
                Type::Number => "number",
                Type::String => "string",
                Type::Bytes => "bytes",
                Type::Spatial(k) => k.name(),
                _ => unreachable!("built-in Roblox value type"),
            }
            .to_owned(),
            Form::Instances => "Array<Roblox.Instance>".into(),
            Form::Enum(name) => format!("Enum.{name}"),
            Form::Native(name) => format!("Roblox.{name}"),
        };
        if self.optional() || nullable {
            format!("Option<{value}>")
        } else {
            value
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Signature {
    pub arguments: Vec<String>,
    pub returns: Vec<String>,
    pub effects: Vec<String>,
    pub realm: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restriction: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name_argument: Option<usize>,
}

/// Apply service-wide rules to both acquisition and inherited member access.
/// Other services (e.g. HttpService) have a mixture of local and remote calls.
pub(crate) fn service_realm(name: &str) -> Option<Realm> {
    match name {
        "UserInputService" | "ContextActionService" | "CaptureService" => Some(Realm::Client),
        "ServerScriptService"
        | "ServerStorage"
        | "MessagingService"
        | "DataStoreService"
        | "MemoryStoreService"
        | "ModerationService" => Some(Realm::Server),
        "WebStreamClient" => Some(Realm::Plugin),
        _ => None,
    }
}

pub(crate) fn studio_access(name: &str) -> bool {
    matches!(
        name,
        "ServerScriptService"
            | "ServerStorage"
            | "HttpService"
            | "UserInputService"
            | "ContextActionService"
    )
}

impl Member {
    pub(crate) fn takes_service_literal(&self, owner: &str, mode: Access) -> bool {
        owner == "ServiceProvider"
            && mode == Access::Call
            && matches!(
                self.name.as_str(),
                "GetService" | "getService" | "service" | "FindService"
            )
    }

    /// Studio scriptability and support for a Pristine execution context are
    /// independent. Keep the declaration visible when a host adapter is needed.
    pub fn native_restriction(&self, owner: &str, mode: Access) -> Option<&'static str> {
        match (owner, self.name.as_str(), mode) {
            ("Actor", "BindToMessageParallel", Access::Call)
            | (
                "RunService",
                "BindToAnimationParallel" | "BindToSimulationParallel",
                Access::Call,
            )
            | ("Animator", "RegisterEvaluationParallelCallback", Access::Call)
            | ("SharedTableRegistry", _, _) => {
                Some("use Parallel workers for isolated parallel execution")
            }
            ("DataModel", "BindToClose" | "OnClose", _) => {
                Some("use game.bind_to_close in a server crate for coordinated shutdown")
            }
            _ => None,
        }
    }

    /// Studio omits defaults on some CustomLuaState and Variant slots.
    /// Only relax documented overloads when the owner and parameter match.
    pub fn required_args(&self, owner: &str) -> usize {
        self.parameters
            .iter()
            .rposition(|p| {
                p.default.is_none()
                    && !p.ty.variadic()
                    && !p.ty.name.ends_with('?')
                    && !matches!(
                        (
                            owner,
                            self.name.as_str(),
                            p.name.as_str(),
                            p.ty.name.as_str()
                        ),
                        ("Instance", "WaitForChild", "timeOut", "double")
                            | (
                                "HttpService",
                                "GetAsync" | "PostAsync",
                                "headers",
                                "Variant"
                            )
                    )
            })
            .map_or(0, |i| i + 1)
    }

    pub(crate) fn nullable_parameter(&self, owner: &str, p: &Parameter) -> bool {
        p.default.as_ref().and_then(|v| v.as_str()) == Some("nil")
            || (owner == "Instance" && self.name == "AncestryChanged" && p.name == "parent")
    }

    // Class-valued properties and results regularly return nil despite their
    // declared type. The physical override is also unset until explicitly assigned.
    pub(crate) fn nullable_property(&self) -> bool {
        self.value_type.as_ref().is_some_and(|t| {
            t.category == "Class"
                || (self.name == "CustomPhysicalProperties" && t.name == "PhysicalProperties")
        })
    }

    pub(crate) fn requirements(
        &self,
        receiver: &str,
        owner: &str,
        mode: Access,
    ) -> (Effects, Option<Realm>) {
        let mut effects = Effects::from([Effect::Io("roblox")]);
        if self.yields() {
            effects.insert(Effect::Yields);
        }
        // ThreadSafety=Safe is not a purity guarantee.
        match mode {
            Access::Read => effects.extend([Effect::Reads]),
            Access::Call => effects.extend([Effect::Reads, Effect::Writes]),
            _ => effects.extend([Effect::Writes]),
        }
        // Pages declares shared methods without capabilities. Their authority
        // depends on the concrete service that returned the collection.
        let service = if owner == "Pages" { receiver } else { owner };
        let group = match service {
            "GlobalDataStore" | "OrderedDataStore" => Some("datastore"),
            s if s.starts_with("DataStore") || s.starts_with("MemoryStore") => Some("datastore"),
            "HttpService" | "WebStreamClient" => Some("http"),
            "MessagingService" => Some("messaging"),
            "AnalyticsService" => Some("analytics"),
            "MarketplaceService" => Some("marketplace"),
            "RemoteEvent" | "RemoteFunction" | "UnreliableRemoteEvent" => Some("remotes"),
            _ if self.capabilities_for(mode).any(|c| c == "DataStore") => Some("datastore"),
            _ => None,
        };
        if let Some(group) = group {
            effects.insert(Effect::Io(group));
        }
        for capability in self.capabilities_for(mode) {
            match capability {
                "Consequences" => {
                    effects.insert(Effect::Io("moderation"));
                }
                "CapabilityControl" => {
                    effects.insert(Effect::Io("capability_control"));
                }
                _ => {}
            }
        }
        let realm = if self.restriction(mode).is_some() && self.plugin_restriction(mode).is_none() {
            Some(Realm::Plugin)
        } else if effects.contains(&Effect::Io("moderation")) {
            Some(Realm::Server)
        } else {
            service_realm(receiver)
                .or_else(|| service_realm(owner))
                .or_else(|| self.member_realm(owner, group))
        };
        (effects, realm)
    }

    fn member_realm(&self, owner: &str, group: Option<&str>) -> Option<Realm> {
        match (owner, self.name.as_str()) {
            ("Players", "LocalPlayer")
            | (
                "RunService",
                "RenderStepped" | "PreRender" | "BindToRenderStep" | "UnbindFromRenderStep",
            )
            | (
                "TeleportService",
                "GetArrivingTeleportGui"
                | "GetLocalPlayerTeleportData"
                | "GetTeleportSetting"
                | "LocalPlayerArrivedFromTeleport"
                | "SetTeleportGui"
                | "SetTeleportSetting",
            ) => return Some(Realm::Client),
            ("DataModel", "BindToClose" | "OnClose")
            | ("BadgeService", "AwardBadge" | "AwardBadgeAsync")
            | ("HttpService", "GetAsync" | "PostAsync" | "RequestAsync" | "GetSecret")
            | (
                "TeleportService",
                "TeleportAsync"
                | "TeleportPartyAsync"
                | "TeleportToPrivateServer"
                | "ReserveServer"
                | "ReserveServerAsync"
                | "GetPlayerPlaceInstanceAsync",
            ) => return Some(Realm::Server),
            ("HttpService", "CreateWebStreamClient") => return Some(Realm::Plugin),
            _ => {}
        }
        match (group, self.name.as_str()) {
            (Some("datastore" | "messaging" | "analytics"), _)
            | (Some("marketplace"), "ProcessReceipt" | "BindReceiptHandler")
            | (
                Some("remotes"),
                "FireClient" | "FireAllClients" | "InvokeClient" | "OnServerEvent"
                | "OnServerInvoke",
            ) => Some(Realm::Server),
            (
                Some("remotes"),
                "FireServer" | "InvokeServer" | "OnClientEvent" | "OnClientInvoke",
            ) => Some(Realm::Client),
            _ => None,
        }
    }

    /// The Pristine native signature. Engine adapter overloads stay separate.
    pub fn signature(&self, receiver: &str, owner: &str, mode: Access) -> Signature {
        let (effects, realm) = self.requirements(receiver, owner, mode);
        let mut arguments: Vec<_> = self
            .parameters
            .iter()
            .map(|p| p.ty.source_type(self.nullable_parameter(owner, p)))
            .collect();
        let mut returns: Vec<_> = self
            .returns
            .iter()
            .filter(|t| !t.void())
            .map(|t| t.source_type(t.category == "Class"))
            .collect();
        match mode {
            Access::Read => returns.extend(
                self.value_type
                    .iter()
                    .map(|t| t.source_type(self.nullable_property())),
            ),
            Access::Write => arguments.extend(
                self.value_type
                    .iter()
                    .map(|t| t.source_type(self.nullable_property())),
            ),
            Access::Connect | Access::Install => {
                let ret = match returns.as_slice() {
                    [] => String::new(),
                    [v] => format!(" -> {v}"),
                    _ => format!(" -> ({})", returns.join(", ")),
                };
                arguments = vec![format!("fn({}){ret} in no_yield", arguments.join(", "))];
                returns = vec!["Connection".into()];
            }
            Access::Call if self.returns_connection() => returns = vec!["Connection".into()],
            Access::Call => {}
        }
        Signature {
            restriction: self.native_restriction(owner, mode),
            service_name_argument: self.takes_service_literal(owner, mode).then_some(0),
            arguments,
            returns,
            effects: effects.iter().map(ToString::to_string).collect(),
            realm: match realm {
                Some(Realm::Client) => "client",
                Some(Realm::Server) => "server",
                Some(Realm::Plugin) => "plugin",
                _ => "any",
            },
        }
    }
}
