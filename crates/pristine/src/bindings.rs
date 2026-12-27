//! Reviewed descriptions for native adapter authors. Looking up a row grants no
//! source-level extern, raw engine handle, or native package admission.
use crate::packages::effects::{Context, Contract, Effect, Effects};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

#[path = "bindings/properties.rs"]
pub mod properties;

/// Luau implementation of the guarded timeout overload for a trusted native host.
pub const WAIT_FOR_CHILD_LUAU: &str = include_str!("../bindings/wait_for_child.luau");

const API: &[u8] = include_bytes!("../bindings/api.json");
const REVIEW: &[u8] = include_bytes!("../bindings/review.json");
const REVIEW_SHA256: &str = "d7ef8883bcad1689542e7a02208660abcb3fa104c85c6a101b55b92657f7298b";

type Result<T> = std::result::Result<T, String>;

#[derive(Deserialize)]
struct Review {
    build: String,
    api_sha256: String,
    excerpt_sha256: String,
    classes: BTreeMap<String, String>,
    callbacks: BTreeMap<String, Correction>,
    events: BTreeMap<String, Correction>,
    methods: BTreeMap<String, Correction>,
    properties: BTreeMap<String, Property>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    /// Ordered, required arguments. Each signature is a distinct callable shape.
    pub arguments: Vec<String>,
    /// Ordered result slots, including nilable trailing values.
    pub returns: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Callback {
    pub argument: usize,
    pub context: String,
    pub effects: Vec<String>,
    pub invocation: String,
    pub arguments: Vec<String>,
    pub returns: Vec<Vec<String>>,
    pub nil: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Correction {
    realm: String,
    context: String,
    effects: Vec<String>,
    overloads: Vec<Signature>,
    #[serde(deserialize_with = "Option::deserialize")]
    callback: Option<Callback>,
    result_handling: String,
    source: String,
}

#[derive(Deserialize)]
struct Property {
    realm: String,
    #[serde(rename = "type")]
    value_type: String,
    engine_type: Option<String>,
    result_handling: Option<String>,
    source: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Dump {
    classes: Vec<Class>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Class {
    name: String,
    superclass: String,
    members: Vec<Member>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "PascalCase"))]
pub struct EngineType {
    pub category: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all(deserialize = "PascalCase"))]
pub struct Parameter {
    pub name: String,
    #[serde(rename(deserialize = "Type", serialize = "type"))]
    pub ty: EngineType,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Member {
    name: String,
    member_type: String,
    parameters: Option<Vec<Parameter>>,
    return_type: Option<EngineType>,
    value_type: Option<EngineType>,
    security: Security,
    thread_safety: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    capabilities: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Security {
    Method(String),
    Property {
        #[serde(rename = "Read")]
        read: String,
        #[serde(rename = "Write")]
        write: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct Binding {
    pub receiver: String,
    pub declared_on: String,
    pub member: String,
    pub access: String,
    pub security: String,
    pub read_only: bool,
    pub thread_safety: String,
    pub engine_parameters: Vec<Parameter>,
    pub engine_type: EngineType,
    pub engine_capabilities: serde_json::Value,
    pub realm: String,
    /// Required native adapter for this receiver, including inherited operations.
    pub adapter: Option<String>,
    pub context: String,
    pub effects: Vec<String>,
    pub overloads: Vec<Signature>,
    pub callback: Option<Callback>,
    pub result_handling: String,
    pub source: String,
}

fn effect_contract(names: &[String], context: &str) -> Result<Contract> {
    let invocation: Effects = names
        .iter()
        .map(|name| {
            let capability = name
                .strip_prefix("io(")
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(name);
            Effect::capability(capability)
                .filter(|effect| effect.to_string() == *name)
                .ok_or_else(|| format!("unknown binding effect {name}"))
        })
        .collect::<Result<_>>()?;
    let context = match context {
        "serial" => Context::Serial,
        "no_yield" => Context::NoYield,
        "frame" => Context::Frame,
        other => return Err(format!("unknown context {other}")),
    };
    if context != Context::Serial && invocation.contains(&Effect::Yields) {
        return Err("yielding binding requires serial context".into());
    }
    Ok(Contract {
        authority: invocation.clone(),
        invocation,
        context,
    })
}

impl Callback {
    pub fn contract(&self) -> Result<Contract> {
        effect_contract(&self.effects, &self.context)
    }
}

impl Binding {
    pub fn contract(&self) -> Result<Contract> {
        let mut contract = effect_contract(&self.effects, &self.context)?;
        if let Some(callback) = &self.callback {
            contract.authority.extend(callback.contract()?.authority);
        }
        Ok(contract)
    }

    // The engine API inherits these Variant slots. Ordered stores narrow
    // them to integers and never supply version or metadata information.
    fn ordered_store(&mut self) -> Result<()> {
        for signature in &mut self.overloads {
            match self.member.as_str() {
                "GetAsync" => signature.returns = vec!["Result<Option<int>, string>".into()],
                "SetAsync" => signature.arguments[1] = "int".into(),
                "UpdateAsync" => {
                    signature.returns = vec!["Option<int>".into(), "nil".into()];
                    let cb = self
                        .callback
                        .as_mut()
                        .ok_or("missing ordered update callback")?;
                    cb.arguments = signature.returns.clone();
                    cb.returns = vec![vec!["nil".into()], vec!["int".into()]];
                }
                "RemoveAsync" => {}
                _ => {
                    return Err(format!(
                        "unreviewed ordered store operation {}",
                        self.member
                    ))
                }
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        self.contract()?;
        if !matches!(self.security.as_str(), "None" | "RobloxSecurity")
            || !matches!(self.realm.as_str(), "shared" | "server" | "client")
            || !matches!(self.thread_safety.as_str(), "ReadSafe" | "Unsafe" | "Safe")
            || !matches!(
                self.result_handling.as_str(),
                "scalar"
                    | "filter_protected_handle"
                    | "owned_clone_with_protected_filter"
                    | "owned_parent_transfer"
                    | "owned_destroy"
                    | "best_effort"
                    | "native_store_tuple"
                    | "receipt_confirmation"
                    | "camera_adapter"
                    | "spatial_adapter"
                    | "players_adapter"
                    | "world_adapter"
                    | "service_result"
                    | "service_adapter"
                    | "checked_safe_integer"
            )
            || self.overloads.is_empty()
        {
            return Err(format!(
                "unknown or missing metadata for {}.{}",
                self.declared_on, self.member
            ));
        }
        let mut types = Vec::new();
        for signature in &self.overloads {
            types.extend(signature.arguments.iter().chain(&signature.returns));
        }
        if let Some(callback) = &self.callback {
            let check = |arg, ctx, fx: &[&str], inv, nil, args: &[&[&str]], ret: &[&str]| {
                callback.argument == arg
                    && callback.context == ctx
                    && callback.effects == fx
                    && callback.invocation == inv
                    && callback.nil == nil
                    && args.iter().any(|allowed| callback.arguments == *allowed)
                    && callback.returns.len() == 1
                    && callback.returns[0] == ret
            };
            let (ok, kind) = if self.access == "install" {
                (
                    check(
                        0,
                        "serial",
                        &["reads", "writes", "io(datastore)", "yields"],
                        "redelivered_receipt",
                        "defer_until_confirmed",
                        &[&["ReceiptInfo"]],
                        &["ProductPurchaseDecision"],
                    ),
                    "marketplace receipt",
                )
            } else if self.declared_on == "MarketplaceService"
                && self.member == "BindReceiptHandler"
            {
                (
                    check(
                        1,
                        "serial",
                        &["reads", "writes", "io(datastore)", "yields"],
                        "redelivered_receipt",
                        "defer_until_confirmed",
                        &[&["ReceiptInfo"]],
                        &["ReceiptDecision"],
                    ),
                    "marketplace receipt handler",
                )
            } else if self.declared_on == "RunService" {
                let pos = if self.member == "BindToRenderStep" {
                    2
                } else {
                    0
                };
                (
                    check(
                        pos,
                        "frame",
                        &["reads", "writes"],
                        "frame",
                        "unit",
                        &[&["number"]],
                        &[],
                    ),
                    "frame",
                )
            } else if self.access == "connect" {
                (
                    check(
                        0,
                        "no_yield",
                        &["reads", "writes"],
                        "signal",
                        "unit",
                        match (self.declared_on.as_str(), self.member.as_str()) {
                            ("Player", "CharacterAdded" | "CharacterRemoving") => &[&["Model"]],
                            ("Instance", "AncestryChanged") => &[&["Instance", "Option<Instance>"]],
                            ("InputAction", "StateChanged") => &[&["Variant"]],
                            ("UserInputService", "TextBoxFocused" | "TextBoxFocusReleased") => {
                                &[&["TextBox"]]
                            }
                            ("UserInputService", "GamepadDisconnected") => &[&["UserInputType"]],
                            ("UserInputService", "WindowFocused" | "WindowFocusReleased")
                            | ("InputAction", "Pressed" | "Released")
                            | ("Instance", "Destroying") => &[&[]],
                            ("BasePart", "Touched") => &[&["Instance"]],
                            _ => &[&["Player"]],
                        },
                        &[],
                    ),
                    "event",
                )
            } else if self.declared_on == "MessagingService" && self.member == "SubscribeAsync" {
                (
                    check(
                        1,
                        "no_yield",
                        &["reads", "writes"],
                        "signal",
                        "unit",
                        &[&["string"]],
                        &[],
                    ),
                    "messaging",
                )
            } else {
                (
                    callback.context == "no_yield"
                        && callback.invocation == "retry_on_conflict"
                        && callback.effects.is_empty()
                        && callback.nil == "cancel_without_write"
                        && !callback.returns.is_empty(),
                    "transform",
                )
            };
            if !ok {
                return Err(format!("unreviewed {kind} callback"));
            }
            types.extend(callback.arguments.iter());
            types.extend(callback.returns.iter().flatten());
        }
        for ty in types {
            if !matches!(
                ty.as_str(),
                "bool"
                    | "string"
                    | "finite_positive_seconds"
                    | "CFrame"
                    | "Vector3"
                    | "RaycastParams"
                    | "OverlapParams"
                    | "Array<Instance>"
                    | "Option<SpatialHit>"
                    | "Option<Vector3>"
                    | "AttributeValue"
                    | "TweenInfo"
                    | "PropertyGoal"
                    | "Tween"
                    | "Result<string, string>"
                    | "Result<(), string>"
                    | "Result<bool, string>"
                    | "Result<Option<string>, string>"
                    | "transform"
                    | "Instance"
                    | "Option<Model>"
                    | "Option<Instance>"
                    | "Option<OwnedInstance>"
                    | "Option<StoreValue>"
                    | "Option<DataStoreKeyInfo>"
                    | "DataStoreGetOptions"
                    | "nil"
                    | "StoreValue"
                    | "Option<Array<UserId>>"
                    | "Metadata"
                    | "number"
                    | "int"
                    | "Players"
                    | "Player"
                    | "Array<Player>"
                    | "Option<Camera>"
                    | "CameraType"
                    | "ReceiptInfo"
                    | "OrderedDataStore"
                    | "DataStorePages"
                    | "Array<ScoreEntry>"
                    | "ReceiptDecision"
                    | "ReceiptType"
                    | "PlayerPresence"
                    | "InstanceSignal"
                    | "VoidSignal"
                    | "InputActionType"
                    | "Variant"
                    | "UserInputType"
                    | "TextBox"
                    | "Option<TextBox>"
                    | "KeyCode"
                    | "GuiButton"
                    | "Option<GuiButton>"
                    | "Option<int>"
                    | "Result<Option<int>, string>"
                    | "Result<DataStorePages, string>"
                    | "Model"
                    | "ProductPurchaseDecision"
                    | "handler"
                    | "Connection"
            ) {
                return Err(format!("unknown binding type {ty}"));
            }
        }
        Ok(())
    }

    /// Metadata eligibility for a checked ordinary wrapper. An adapter still has to
    /// validate the dynamic receiver and enforce the indicated result handling.
    pub fn check_ordinary(&self, realm: crate::packages::Realm) -> Result<()> {
        if self.result_handling == "spatial_adapter" {
            return Err("requires the pinned spatial adapter".into());
        }
        if matches!(
            self.result_handling.as_str(),
            "world_adapter" | "service_adapter" | "service_result"
        ) {
            return Err(format!(
                "requires the pinned {} adapter",
                self.result_handling
            ));
        }
        if self.result_handling == "players_adapter" {
            return Err("requires the pinned native players adapter".into());
        }
        if let Some(adapter) = &self.adapter {
            return Err(format!("requires the pinned native {adapter} adapter"));
        }
        if self.security != "None" || self.read_only && self.access == "write" {
            return Err(format!(
                "{} access denied for {}.{}",
                self.access, self.declared_on, self.member
            ));
        }
        if self.realm != "shared"
            && !(self.realm == "server" && realm == crate::packages::Realm::Server)
        {
            return Err(format!("requires {} realm", self.realm));
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Catalog {
    pub build: String,
    pub api_sha256: String,
    pub review_sha256: String,
    pub bindings: Vec<Binding>,
}

fn property_contract(property: &Property, read: bool) -> Correction {
    let value = vec![property.value_type.clone()];
    let (arguments, returns) = if read {
        (vec![], value)
    } else {
        (value, vec![])
    };
    Correction {
        realm: property.realm.clone(),
        context: if matches!(
            property.result_handling.as_deref(),
            Some("camera_adapter" | "spatial_adapter")
        ) {
            "frame"
        } else {
            "no_yield"
        }
        .into(),
        effects: vec![if read { "reads" } else { "writes" }.into()],
        overloads: vec![Signature { arguments, returns }],
        callback: None,
        result_handling: property
            .result_handling
            .clone()
            .unwrap_or_else(|| "scalar".into()),
        source: property.source.clone(),
    }
}

// A declaration can be inherited by dozens of receivers. Validate its
// signature once. The receiver's policy is applied before exposing any row.
struct BindingIndex {
    build: String,
    api_sha256: String,
    declarations: Vec<Binding>,
    receivers: BTreeMap<String, Receiver>,
}

struct Receiver {
    adapter: Option<String>,
    rows: Vec<Slot>,
}

struct Slot {
    declaration: usize,
    binding: OnceLock<Box<Binding>>,
}

impl Binding {
    fn key(&self) -> (&str, &str) {
        (&self.member, &self.access)
    }

    fn for_receiver(&self, receiver: &str, policy: &Receiver) -> Self {
        let mut row = self.clone();
        receiver.clone_into(&mut row.receiver);
        row.adapter.clone_from(&policy.adapter);
        match row.adapter.as_deref() {
            Some("store" | "players" | "analytics" | "marketplace") => {
                "server".clone_into(&mut row.realm)
            }
            Some("input") => "client".clone_into(&mut row.realm),
            _ => {}
        }
        row
    }
}

fn declare(
    ancestor: &str,
    member: &Member,
    review: &Review,
    declarations: &mut Vec<Binding>,
) -> Result<()> {
    let key = format!("{ancestor}.{}", member.name);
    let signal_type = EngineType {
        category: "DataType".into(),
        name: "RBXScriptSignal".into(),
    };
    let engine_type = member
        .return_type
        .as_ref()
        .or(member.value_type.as_ref())
        .or_else(|| (member.member_type == "Event").then_some(&signal_type))
        .ok_or_else(|| format!("missing engine type for {key}"))?;
    let accessors = match (&*member.member_type, &member.security) {
        ("Function", Security::Method(security)) => {
            let method = review
                .methods
                .get(&key)
                .ok_or_else(|| format!("missing method review for {key}"))?;
            let parameters = member
                .parameters
                .as_deref()
                .ok_or_else(|| format!("missing parameters for {key}"))?;
            for overload in &method.overloads {
                if parameters.len() != overload.arguments.len() {
                    return Err(format!("unreviewed argument count for {key}"));
                }
                if overload.returns.len() != 1
                    && !(engine_type.name == "null" && overload.returns.is_empty())
                    && engine_type.name != "Tuple"
                {
                    return Err(format!("non-tuple dump return for {key}"));
                }
            }
            let transform = parameters.iter().position(|p| p.ty.name == "Function");
            if transform != method.callback.as_ref().map(|callback| callback.argument) {
                return Err(format!("missing or mismatched callback contract for {key}"));
            }
            let yields = member.tags.iter().any(|t| t == "Yields" || t == "CanYield");
            if yields != method.effects.iter().any(|e| e == "yields") {
                return Err(format!("yield contract disagrees with dump for {key}"));
            }
            vec![("call", security, method.clone())]
        }
        ("Callback", Security::Method(security)) => {
            let callback = review
                .callbacks
                .get(&key)
                .ok_or_else(|| format!("unreviewed engine callback {key}"))?;
            let params = member.parameters.as_deref().unwrap_or_default();
            if key != "MarketplaceService.ProcessReceipt"
                || engine_type.name != "ProductPurchaseDecision"
                || !params
                    .iter()
                    .map(|p| (p.name.as_str(), p.ty.name.as_str()))
                    .eq([("receiptInfo", "Dictionary")])
                || callback.callback.is_none()
            {
                return Err(format!("callback signature mismatch for {key}"));
            }
            vec![("install", security, callback.clone())]
        }
        ("Event", Security::Method(security)) => {
            let event = review
                .events
                .get(&key)
                .ok_or_else(|| format!("unreviewed event {key}"))?;
            let expected = match key.as_str() {
                "Player.CharacterAdded" | "Player.CharacterRemoving" => {
                    vec![("character", "Model")]
                }
                "Instance.AncestryChanged" => {
                    vec![("child", "Instance"), ("parent", "Instance")]
                }
                "InputAction.StateChanged" => vec![("value", "Variant")],
                "UserInputService.TextBoxFocused" => {
                    vec![("textboxFocused", "TextBox")]
                }
                "UserInputService.TextBoxFocusReleased" => {
                    vec![("textboxReleased", "TextBox")]
                }
                "UserInputService.GamepadDisconnected" => {
                    vec![("gamepadNum", "UserInputType")]
                }
                "UserInputService.WindowFocused"
                | "UserInputService.WindowFocusReleased"
                | "Instance.Destroying"
                | "InputAction.Pressed"
                | "InputAction.Released" => vec![],
                "RunService.Heartbeat" => vec![("deltaTime", "double")],
                "Players.PlayerAdded" => vec![("player", "Player")],
                "Players.PlayerRemoving" => {
                    vec![("player", "Player"), ("reason", "PlayerExitReason")]
                }
                "BasePart.Touched" => vec![("otherPart", "BasePart")],
                "ProximityPrompt.Triggered" => vec![("playerWhoTriggered", "Player")],
                _ => return Err(format!("unknown event {key}")),
            };
            if !member
                .parameters
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|p| (p.name.as_str(), p.ty.name.as_str()))
                .eq(expected)
                || event.callback.is_none()
            {
                return Err(format!("event signature mismatch for {key}"));
            }
            vec![("connect", security, event.clone())]
        }
        ("Property", Security::Property { read, write }) => {
            let property = review
                .properties
                .get(&key)
                .ok_or_else(|| format!("missing property review for {key}"))?;
            if engine_type.name
                != property
                    .engine_type
                    .as_ref()
                    .unwrap_or(&property.value_type)
                    .as_str()
            {
                return Err(format!("unreviewed property type for {key}"));
            }
            if property.result_handling.as_deref() == Some("owned_parent_transfer") {
                vec![("write", write, property_contract(property, false))]
            } else if matches!(
                key.as_str(),
                "Player.Character"
                    | "Player.Presence"
                    | "Workspace.CurrentCamera"
                    | "ObjectValue.Value"
            ) {
                vec![("read", read, property_contract(property, true))]
            } else {
                vec![
                    ("read", read, property_contract(property, true)),
                    ("write", write, property_contract(property, false)),
                ]
            }
        }
        _ => return Err(format!("unreviewed member or security shape for {key}")),
    };
    for (access, security, contract) in accessors {
        let capabilities = match &member.capabilities {
            serde_json::Value::Object(directions) => directions
                .get(if access == "read" { "Read" } else { "Write" })
                .cloned()
                .unwrap_or_default(),
            value => value.clone(),
        };
        let binding = Binding {
            receiver: ancestor.into(),
            declared_on: ancestor.into(),
            member: member.name.clone(),
            access: access.into(),
            security: security.clone(),
            read_only: member.tags.iter().any(|t| t == "ReadOnly"),
            thread_safety: member.thread_safety.clone(),
            engine_parameters: member.parameters.clone().unwrap_or_default(),
            engine_type: engine_type.clone(),
            engine_capabilities: capabilities,
            adapter: None,
            realm: contract.realm,
            context: contract.context,
            effects: contract.effects,
            overloads: contract.overloads,
            callback: contract.callback,
            result_handling: contract.result_handling,
            source: contract.source,
        };
        binding.validate()?;
        declarations.push(binding);
    }
    Ok(())
}

fn generate(api: &[u8], review: &[u8]) -> Result<BindingIndex> {
    let verify_digest = |data: &[u8], expected: &str, name: &str| {
        if format!("{:x}", Sha256::digest(data)) == expected {
            Ok(())
        } else {
            Err(format!("unreviewed {name} digest"))
        }
    };
    verify_digest(review, REVIEW_SHA256, "correction layer")?;
    let review: Review = serde_json::from_slice(review).map_err(|e| e.to_string())?;
    verify_digest(api, &review.excerpt_sha256, "API excerpt")?;
    assemble(api, review)
}

// The digest pins source identity. These structural checks also apply when reviewing a new pin.
fn assemble(api: &[u8], review: Review) -> Result<BindingIndex> {
    let dump: Dump = serde_json::from_slice(api).map_err(|e| e.to_string())?;
    let classes: BTreeMap<_, _> = dump.classes.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut declarations = Vec::new();
    let mut members: BTreeMap<_, std::ops::Range<usize>> = BTreeMap::new();
    let mut receivers = BTreeMap::new();
    for (receiver, route) in &review.classes {
        let adapter = match route.as_str() {
            "unprotected" => None,
            "store" | "players" | "analytics" | "marketplace" | "world" | "frames" | "camera"
            | "http" | "messaging" | "input" => Some(route.clone()),
            _ => return Err(format!("unknown receiver policy for {receiver}")),
        };
        let mut rows = Vec::new();
        let mut ancestor = receiver.as_str();
        let mut seen = BTreeSet::new();
        let mut inherited = BTreeSet::new();
        while ancestor != "<<<ROOT>>>" {
            if !seen.insert(ancestor) {
                return Err(format!("inheritance cycle at {ancestor}"));
            }
            let class = classes
                .get(ancestor)
                .ok_or_else(|| format!("unknown class {ancestor}"))?;
            let ancestor_route = review
                .classes
                .get(ancestor)
                .ok_or_else(|| format!("unreviewed ancestor {ancestor}"))?;
            if ancestor_route != "unprotected"
                && ancestor_route != route
                && !(matches!(receiver.as_str(), "WorldRoot" | "Workspace") && ancestor == "Model")
            {
                return Err(format!("receiver {receiver} dropped its inherited adapter"));
            }
            for member in &class.members {
                if !inherited.insert(&member.name) {
                    continue;
                }
                let key = (ancestor, member.name.as_str());
                let slots = match members.entry(key) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.get().clone(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let start = declarations.len();
                        declare(ancestor, member, &review, &mut declarations)?;
                        entry.insert(start..declarations.len()).clone()
                    }
                };
                for mut declaration in slots {
                    // Ordered stores inherit the API name but narrow the value
                    // type and callback. Validate that distinct signature too.
                    if receiver == "OrderedDataStore" && ancestor == "GlobalDataStore" {
                        let mut ordered = declarations[declaration].clone();
                        ordered.ordered_store()?;
                        ordered.validate()?;
                        declaration = declarations.len();
                        declarations.push(ordered);
                    }
                    rows.push(Slot {
                        declaration,
                        binding: OnceLock::new(),
                    });
                }
            }
            ancestor = &class.superclass;
        }
        rows.sort_unstable_by_key(|slot| declarations[slot.declaration].key());
        receivers.insert(receiver.clone(), Receiver { adapter, rows });
    }
    Ok(BindingIndex {
        build: review.build,
        api_sha256: review.api_sha256,
        declarations,
        receivers,
    })
}

fn index() -> Result<&'static BindingIndex> {
    static DATA: OnceLock<Result<BindingIndex>> = OnceLock::new();
    DATA.get_or_init(|| generate(API, REVIEW))
        .as_ref()
        .map_err(Clone::clone)
}

pub fn catalog() -> Result<&'static Catalog> {
    static FULL: OnceLock<Catalog> = OnceLock::new();
    let index = index()?;
    Ok(FULL.get_or_init(|| {
        let mut bindings = Vec::new();
        for (name, receiver) in &index.receivers {
            for slot in &receiver.rows {
                bindings.push(index.declarations[slot.declaration].for_receiver(name, receiver));
            }
        }
        Catalog {
            build: index.build.clone(),
            api_sha256: index.api_sha256.clone(),
            review_sha256: REVIEW_SHA256.into(),
            bindings,
        }
    }))
}

pub fn lookup(receiver: &str, member: &str, access: &str) -> Result<&'static Binding> {
    let index = index()?;
    let missing = || format!("no reviewed binding for {receiver}.{member} ({access})");
    let policy = index.receivers.get(receiver).ok_or_else(missing)?;
    let position = policy
        .rows
        .binary_search_by_key(&(member, access), |slot| {
            index.declarations[slot.declaration].key()
        })
        .map_err(|_| missing())?;
    let slot = &policy.rows[position];
    Ok(slot.binding.get_or_init(|| {
        Box::new(index.declarations[slot.declaration].for_receiver(receiver, policy))
    }))
}

pub fn cli(args: Vec<String>) -> Result<()> {
    let mut json = false;
    let mut positional: Vec<&str> = Vec::new();
    for arg in &args {
        if arg == "--json" {
            json = true;
        } else {
            positional.push(arg.as_str());
        }
    }
    match positional.as_slice() {
        ["generate"] => {
            println!(
                "{}",
                serde_json::to_string_pretty(catalog()?).map_err(|e| e.to_string())?
            );
        }
        ["inspect", receiver, member, access] => {
            println!(
                "{}",
                serde_json::to_string_pretty(lookup(receiver, member, access)?)
                    .map_err(|e| e.to_string())?
            );
        }
        ["props"] => {
            let classes = properties::classes();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&classes).map_err(|e| e.to_string())?
                );
            } else {
                for class in classes {
                    println!("{class}");
                }
            }
        }
        ["props", class] => {
            let Some(specs) = properties::class_properties(class) else {
                let classes = properties::classes();
                let lower = class.to_ascii_lowercase();
                let hint = classes
                    .iter()
                    .find(|c| c.to_ascii_lowercase() == lower)
                    .or_else(|| {
                        classes
                            .iter()
                            .find(|c| c.to_ascii_lowercase().contains(&lower))
                    });
                return Err(match hint {
                    Some(h) => format!("unknown Roblox property class {class:?} (did you mean {h:?}?)"),
                    None => format!(
                        "unknown Roblox property class {class:?}; run `pristine bindings props` to list classes"
                    ),
                });
            };
            if json {
                let rows: Vec<_> = specs
                    .iter()
                    .map(|s| {
                        serde_json::json!({
                            "name": s.name,
                            "type": s.ty.display_name(),
                            "writable": s.writable,
                            "declared_on": s.declared_on,
                        })
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "class": class,
                        "properties": rows,
                    }))
                    .map_err(|e| e.to_string())?
                );
            } else {
                for s in specs {
                    let mode = if s.writable { "rw" } else { "ro" };
                    println!(
                        "{}: {} ({}, {})",
                        s.name,
                        s.ty.display_name(),
                        mode,
                        s.declared_on
                    );
                }
            }
        }
        _ => {
            return Err(
                "expected bindings generate, bindings inspect CLASS MEMBER call|read|write|connect|install, or bindings props [CLASS] [--json]"
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn remove_security_label(api: &mut Value) {
        let class = api["Classes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["Name"] == "AudioPlayer")
            .unwrap();
        let member = class["Members"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|m| m["Name"] == "IsPlaying")
            .unwrap();
        member["Security"]
            .as_object_mut()
            .unwrap()
            .remove("Write")
            .unwrap();
    }

    #[test]
    fn missing_or_unknown_fields_fail_during_review_too() {
        let baseline: Value = serde_json::from_slice(REVIEW).unwrap();
        for (path, replacement) in [
            (
                "/methods/Instance.Clone/overloads/0/returns",
                json!(["UnknownType"]),
            ),
            ("/methods/Instance.WaitForChild/context", json!("unknown")),
            ("/methods/GlobalDataStore.UpdateAsync/callback", Value::Null),
            (
                "/methods/GlobalDataStore.UpdateAsync/callback/invocation",
                json!("once"),
            ),
            ("/classes/DataStore", json!("unprotected")),
        ] {
            let mut changed = baseline.clone();
            *changed.pointer_mut(path).unwrap() = replacement;
            let review = serde_json::from_value(changed).unwrap();
            assert!(assemble(API, review).is_err(), "{path}");
        }
        let mut changed = baseline;
        changed
            .pointer_mut("/methods/Instance.Clone")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("callback");
        assert!(serde_json::from_value::<Review>(changed).is_err());
        let mut api: Value = serde_json::from_slice(API).unwrap();
        remove_security_label(&mut api);
        assert!(assemble(
            &serde_json::to_vec(&api).unwrap(),
            serde_json::from_slice(REVIEW).unwrap()
        )
        .is_err());
    }

    #[test]
    fn only_reviewed_inputs_generate() {
        let review: Value = serde_json::from_slice(REVIEW).unwrap();
        for (path, replacement) in [
            (
                "/methods/Instance.Clone/overloads/0/returns",
                json!(["Instance"]),
            ),
            ("/methods/Instance.WaitForChild/context", json!("unknown")),
            ("/methods/GlobalDataStore.UpdateAsync/callback", Value::Null),
            (
                "/methods/GlobalDataStore.UpdateAsync/realm",
                json!("shared"),
            ),
            ("/classes/GlobalDataStore", json!("unprotected")),
        ] {
            let mut changed = review.clone();
            *changed.pointer_mut(path).unwrap() = replacement;
            assert!(generate(API, &serde_json::to_vec(&changed).unwrap()).is_err());
        }
        let mut api: Value = serde_json::from_slice(API).unwrap();
        remove_security_label(&mut api);
        assert!(generate(&serde_json::to_vec(&api).unwrap(), REVIEW).is_err());
        assert!(generate(API, REVIEW).is_ok());
    }
}
