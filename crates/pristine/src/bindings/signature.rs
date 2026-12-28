//! Shared type and permission mapping for inspection and source checking.
use super::api::{Access, Api, Member, Parameter, TypeRef};
use crate::effects::{Context, Contract, Effect, Effects};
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
    pub context: &'static str,
    pub realm: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restriction: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name_argument: Option<usize>,
    /// The callback must also have known, non-acquiring provenance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable_argument: Option<usize>,
}

/// Apply service-wide rules to both acquisition and inherited member access.
/// Other services (e.g. HttpService) have a mixture of local and remote calls.
pub(crate) fn service_realm(name: &str) -> Option<Realm> {
    match name {
        "UserInputService" | "ContextActionService" | "CaptureService" => Some(Realm::Client),
        "ServerScriptService"
        | "ServerStorage"
        | "AnalyticsService"
        | "IntegrityService"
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

/// Function parameters are untyped in the Studio dump. These slots have
/// stronger execution guarantees than an arbitrary packed Roblox.Function.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Callback {
    Transform,
    Step,
    Receipt,
}

impl Callback {
    pub(crate) fn contract(self) -> Contract {
        match self {
            Self::Transform => Contract {
                context: Context::NoYield,
                ..Contract::default()
            },
            Self::Step => {
                let invocation = frame_effects();
                Contract {
                    context: Context::Frame,
                    authority: invocation.clone(),
                    invocation,
                }
            }
            Self::Receipt => Contract {
                context: Context::Serial,
                invocation: Effect::ALL
                    .into_iter()
                    .filter(|e| !matches!(e, Effect::Awaits | Effect::Fails))
                    .collect(),
                authority: Effect::ALL.into_iter().collect(),
            },
        }
    }

    fn signature(self) -> String {
        let ty = match self {
            Self::Transform => "fn(Roblox.Tuple) -> Roblox.Tuple",
            Self::Step => "fn(number)",
            Self::Receipt => "fn(Roblox.Dictionary) -> Enum.ReceiptDecision",
        };
        callback_type(ty, self.contract())
    }
}

fn frame_effects() -> Effects {
    Effects::from([Effect::Reads, Effect::Writes, Effect::Io("roblox")])
}

fn callback_type(ty: &str, contract: Contract) -> String {
    let context = contract.context.name();
    if contract.invocation.is_empty() {
        return format!("{ty} in {context}");
    }
    let effects = contract
        .invocation
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{ty} uses {effects} in {context}")
}

impl Api {
    // Implicit calls in native runtime adapters must remain synchronous,
    // accessible and within the effects of the operation the user wrote.
    pub(crate) fn supports_instance_method(&self, receiver: &str, name: &str) -> bool {
        self.lookup(receiver, name).is_some_and(|(owner, m)| {
            owner.name == "Instance"
                && m.restriction(Access::Call).is_none()
                && m.parameters.is_empty()
                && m.requirements(receiver, &owner.name, Access::Call).0.is_subset(&frame_effects())
                && match name {
                    "Clone" | "clone" => matches!(m.returns.as_slice(), [t] if t.category == "Class" && t.name == "Instance"),
                    "GetDescendants" => matches!(m.returns.as_slice(), [t] if t.category == "DataType" && t.name == "Instances"),
                    _ => m.returns.iter().all(TypeRef::void),
                }
        })
    }

    pub(crate) fn adapter_restriction(
        &self,
        receiver: &str,
        owner: &str,
        m: &Member,
        mode: Access,
    ) -> Option<&'static str> {
        if mode != Access::Call {
            return None;
        }
        if owner == "Instance" {
            let required: &[&str] = match m.name.as_str() {
                "destroy" => &["destroy", "Destroy", "GetDescendants"],
                "Destroy" | "ClearAllChildren" => &[&m.name, "GetDescendants"],
                "clone" => &["clone", "Clone"],
                "Clone" => &["Clone"],
                _ => &[],
            };
            if required
                .iter()
                .any(|name| !self.supports_instance_method(receiver, name))
            {
                return Some("unsupported or inaccessible tracked Instance method");
            }
        }
        if m.render_binding(owner)
            && !self
                .lookup(receiver, "UnbindFromRenderStep")
                .is_some_and(|(class, unbind)| {
                    unbind.render_unbinding(&class.name)
                        && unbind.restriction(Access::Call).is_none()
                        && unbind
                            .requirements(receiver, &class.name, mode)
                            .0
                            .is_subset(&m.requirements(receiver, owner, mode).0)
                })
        {
            return Some("requires an accessible synchronous UnbindFromRenderStep");
        }
        None
    }
}

impl Member {
    fn checked_slot(&self, owner: &str) -> Option<(usize, Callback)> {
        match (owner, self.name.as_str()) {
            ("GlobalDataStore" | "MemoryStoreHashMap" | "MemoryStoreSortedMap", "UpdateAsync") => {
                Some((1, Callback::Transform))
            }
            ("RunService", "BindToRenderStep") => Some((2, Callback::Step)),
            ("RunService", "BindToSimulation" | "BindToAnimation") => Some((0, Callback::Step)),
            ("MarketplaceService", "BindReceiptHandler") => Some((1, Callback::Receipt)),
            _ => None,
        }
    }

    pub(crate) fn callback_slot(&self, owner: &str, index: usize) -> Option<Callback> {
        let (expected, policy) = self.checked_slot(owner)?;
        let param = self.parameters.get(index)?;
        if self.kind != super::api::Kind::Function
            || index != expected
            || param.default.is_some()
            || param.ty.category != "DataType"
            || param.ty.name != "Function"
        {
            return None;
        }
        Some(policy)
    }

    pub(crate) fn render_binding(&self, owner: &str) -> bool {
        owner == "RunService"
            && self.name == "BindToRenderStep"
            && !self.yields()
            && self.callback_slot(owner, 2) == Some(Callback::Step)
            && self.parameters.len() == 3
            && self.required_args(owner) == 3
            && self.parameters[0].ty.category == "Primitive"
            && self.parameters[0].ty.name == "string"
            && self.parameters[1].ty.category == "Primitive"
            && self.parameters[1].ty.name == "int"
            && self.returns.iter().all(TypeRef::void)
    }

    pub(crate) fn render_unbinding(&self, owner: &str) -> bool {
        owner == "RunService"
            && self.name == "UnbindFromRenderStep"
            && !self.yields()
            && self.kind == super::api::Kind::Function
            && matches!(self.parameters.as_slice(), [name] if name.ty.category == "Primitive" && name.ty.name == "string")
            && self.required_args(owner) == 1
            && self.returns.iter().all(TypeRef::void)
    }

    pub(crate) fn callback_context(&self, owner: &str) -> Context {
        match (owner, self.name.as_str()) {
            (
                "RunService",
                "PreRender" | "RenderStepped" | "Heartbeat" | "PreSimulation" | "PostSimulation"
                | "PreAnimation" | "Stepped",
            ) => Context::Frame,
            ("MarketplaceService", "ProcessReceipt") => Context::Serial,
            _ => Context::NoYield,
        }
    }

    /// Frame code may update properties and use audited local queries and
    /// geometry operations. A missing Yields tag alone is insufficient.
    pub(crate) fn native_context(&self, owner: &str, mode: Access, effects: &Effects) -> Context {
        if effects.contains(&Effect::Yields) {
            return Context::Serial;
        }
        let local = match mode {
            Access::Read | Access::Write => true,
            Access::Call => {
                matches!(
                    (owner, self.name.as_str()),
                    ("Object", "IsA")
                        | (
                            "Instance",
                            "GetAttribute"
                                | "SetAttribute"
                                | "IsDescendantOf"
                                | "IsAncestorOf"
                                | "FindFirstChild"
                                | "FindFirstChildOfClass"
                                | "FindFirstChildWhichIsA"
                                | "GetChildren"
                                | "GetDescendants"
                        )
                        | ("PVInstance", "GetPivot" | "PivotTo")
                        | (
                            "Camera",
                            "ScreenPointToRay"
                                | "ViewportPointToRay"
                                | "WorldToViewportPoint"
                                | "WorldToScreenPoint"
                        )
                        | ("Workspace", "GetServerTimeNow")
                        | (
                            "WorldRoot",
                            "Raycast"
                                | "Blockcast"
                                | "Spherecast"
                                | "GetPartBoundsInBox"
                                | "GetPartBoundsInRadius"
                        )
                ) && !self.returns_connection()
            }
            _ => false,
        };
        if local && effects.is_subset(&frame_effects()) {
            Context::Frame
        } else {
            Context::NoYield
        }
    }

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
    pub fn native_restriction(
        &self,
        receiver: &str,
        owner: &str,
        mode: Access,
    ) -> Option<&'static str> {
        if receiver == "SharedTableRegistry" {
            return Some("use Parallel workers for isolated parallel execution");
        }
        // A changed dump must not silently downgrade a checked callback to
        // an opaque Function or drop the cleanup contract of a registration.
        if let Some((index, policy)) = self.checked_slot(owner) {
            if self.callback_slot(owner, index).is_none()
                || (policy != Callback::Transform
                    && !self.render_binding(owner)
                    && !self.returns_connection())
            {
                return Some("unsupported checked callback signature");
            }
        }
        match (owner, self.name.as_str(), mode) {
            ("RunService", "BindToRenderStep", Access::Call) if !self.render_binding(owner) => {
                Some("unsupported render registration signature")
            }
            ("RunService", "UnbindFromRenderStep", Access::Call)
                if !self.render_unbinding(owner) =>
            {
                Some("unsupported render cleanup signature")
            }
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
            ("Players", "LocalPlayer" | "localPlayer")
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
            .enumerate()
            .map(|(i, p)| match self.callback_slot(owner, i) {
                Some(cb) => cb.signature(),
                None => p.ty.source_type(self.nullable_parameter(owner, p)),
            })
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
                let ty = format!("fn({}){ret}", arguments.join(", "));
                arguments = vec![match self.callback_context(owner) {
                    Context::Frame => callback_type(&ty, Callback::Step.contract()),
                    Context::Serial => callback_type(&ty, Callback::Receipt.contract()),
                    Context::NoYield => format!("{ty} in no_yield"),
                }];
                returns = vec!["Connection".into()];
            }
            Access::Call if self.returns_connection() || self.render_binding(owner) => {
                returns = vec!["Connection".into()]
            }
            Access::Call => {}
        }
        Signature {
            restriction: self.native_restriction(receiver, owner, mode),
            service_name_argument: self.takes_service_literal(owner, mode).then_some(0),
            retryable_argument: (0..self.parameters.len())
                .find(|&i| self.callback_slot(owner, i) == Some(Callback::Transform)),
            arguments,
            returns,
            context: self.native_context(owner, mode, &effects).name(),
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
