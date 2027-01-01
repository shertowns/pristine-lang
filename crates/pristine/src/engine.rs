use super::*;

macro_rules! define_handle_classes {
    (
        internal: [$($internal:ident),* $(,)?],
        named_only: [$($named_only:ident),* $(,)?],
        narrow_special: [$($narrow_special:ident),* $(,)?],
        ordinary: [$($ordinary:ident),* $(,)?],
        abstract_gui: [$($abstract_gui:ident),* $(,)?],
        client_gui: [$($client_gui:ident),* $(,)?],
    ) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum HandleClass {
            $($internal,)*
            $($named_only,)*
            $($narrow_special,)*
            $($ordinary,)*
            $($abstract_gui,)*
            $($client_gui,)*
        }

        impl HandleClass {
            const NARROW_NAMES: &'static [&'static str] = &[
                $(concat!("as", stringify!($narrow_special)),)*
                $(concat!("as", stringify!($ordinary)),)*
                $(concat!("as", stringify!($abstract_gui)),)*
                $(concat!("as", stringify!($client_gui)),)*
            ];

            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Self::$internal => stringify!($internal),)*
                    $(Self::$named_only => stringify!($named_only),)*
                    $(Self::$narrow_special => stringify!($narrow_special),)*
                    $(Self::$ordinary => stringify!($ordinary),)*
                    $(Self::$abstract_gui => stringify!($abstract_gui),)*
                    $(Self::$client_gui => stringify!($client_gui),)*
                }
            }

            pub(crate) fn named(name: &str) -> Option<Self> {
                Some(match name {
                    $(stringify!($named_only) => Self::$named_only,)*
                    $(stringify!($narrow_special) => Self::$narrow_special,)*
                    $(stringify!($ordinary) => Self::$ordinary,)*
                    $(stringify!($abstract_gui) => Self::$abstract_gui,)*
                    $(stringify!($client_gui) => Self::$client_gui,)*
                    _ => return None,
                })
            }

            pub(crate) fn narrow_target(op_name: &str) -> Option<Self> {
                Some(match op_name {
                    $(concat!("as", stringify!($narrow_special)) => Self::$narrow_special,)*
                    $(concat!("as", stringify!($ordinary)) => Self::$ordinary,)*
                    $(concat!("as", stringify!($abstract_gui)) => Self::$abstract_gui,)*
                    $(concat!("as", stringify!($client_gui)) => Self::$client_gui,)*
                    _ => return None,
                })
            }

            pub(crate) fn is_gui(self) -> bool {
                matches!(self, $(Self::$abstract_gui)|* | $(Self::$client_gui)|*)
            }
        }

        pub(crate) const ORDINARY_CLASSES: &[&str] = &[$(stringify!($ordinary)),*];
        pub(crate) const CLIENT_GUI_CLASSES: &[&str] = &[$(stringify!($client_gui)),*];
    };
}

define_handle_classes! {
    internal: [OwnedInstance],
    named_only: [Instance, Player, CameraSubject],
    narrow_special: [Model, BasePart, Camera],
    ordinary: [
        Folder, AudioPlayer, Part, MeshPart, Humanoid, Sound, Highlight,
        ProximityPrompt, Attachment, PointLight, SpotLight, SurfaceLight, ParticleEmitter,
    ],
    abstract_gui: [GuiObject, GuiButton],
    client_gui: [
        Frame, ScreenGui, TextLabel, TextButton, ImageLabel, ImageButton,
        TextBox, CanvasGroup, ScrollingFrame,
    ],
}

impl HandleClass {
    pub(crate) fn is_gui_object(self) -> bool {
        self.is_gui() && self != Self::ScreenGui
    }

    pub(crate) fn is_gui_button(self) -> bool {
        matches!(self, Self::GuiButton | Self::TextButton | Self::ImageButton)
    }

    pub(crate) fn is_base_part(self) -> bool {
        matches!(self, Self::BasePart | Self::Part | Self::MeshPart)
    }

    pub(crate) fn is_client_only(self) -> bool {
        self.is_gui() || matches!(self, Self::Camera | Self::CameraSubject)
    }

    pub(crate) fn is_ordinary(self) -> bool {
        !matches!(
            self,
            Self::Player | Self::Model | Self::OwnedInstance | Self::CameraSubject
        )
    }

    pub(crate) fn is_concrete_ordinary(self) -> bool {
        self.is_ordinary()
            && !matches!(
                self,
                Self::Instance | Self::BasePart | Self::GuiObject | Self::GuiButton
            )
    }

    pub(crate) fn is_instance_like(self) -> bool {
        self.is_ordinary() || self == Self::Model
    }
}

const OP_SUB: u8 = 1;
const OP_CLIENT: u8 = 2;
const OP_RESULT: u8 = 4;

macro_rules! op_flag_bit {
    (sub) => {
        OP_SUB
    };
    (client) => {
        OP_CLIENT
    };
    (result) => {
        OP_RESULT
    };
}

macro_rules! define_operations {
    (
        $( $var:ident => $name:literal $( [$($flag:ident),+] )? ),+ $(,)?
    ) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub(crate) enum Operation {
            Spatial(spatial::Op),
            Native(bindings::native::Op),
            Narrow(HandleClass),
            Provider(providers::Op),
            $( $var ),+
        }

        impl Operation {
            const UNIT_NAMES: &'static [&'static str] = &[ $( $name ),+ ];

            const fn unit_flags(self) -> u8 {
                match self {
                    Self::Native(_) | Self::Spatial(_) | Self::Narrow(_) | Self::Provider(_) => 0,
                    $( Self::$var => 0 $( $( | op_flag_bit!($flag) )+ )?, )+
                }
            }

            pub(crate) fn is_subscription(self) -> bool {
                match self {
                    Self::Spatial(op) => op.frame(),
                    _ => (self.unit_flags() & OP_SUB) != 0,
                }
            }

            pub(crate) fn is_action(self) -> bool {
                matches!(self, Self::BindAction | Self::BindDirection)
            }

            pub(crate) fn is_client(self) -> bool {
                (self.unit_flags() & OP_CLIENT) != 0
            }

            pub(crate) fn returns_result(self) -> bool {
                (self.unit_flags() & OP_RESULT) != 0
            }

            pub(crate) fn name(self) -> &'static str {
                match self {
                    Self::Spatial(op) => op.name(),
                    Self::Native(_) => "roblox",
                    Self::Narrow(_) => "narrow",
                    Self::Provider(op) => op.name(),
                    $( Self::$var => $name ),+
                }
            }

            fn unit_named(name: &str) -> Option<Self> {
                match name {
                    $( $name => Some(Self::$var), )+
                    _ => None,
                }
            }
        }
    };
}

define_operations! {
    GameplaySeed => "gameplaySeed",
    Guid => "guid",
    LogCustomEvent => "logCustomEvent",
    Lifetime => "lifetime",
    Alive => "alive",
    EndLifetime => "endLifetime",
    OnCleanup => "onCleanup" [sub],
    GetPlayers => "getPlayers",
    UserId => "userId",
    UnderPlayers => "underPlayers",
    Under => "under",
    Character => "character",
    CurrentCharacter => "currentCharacter",
    PlayerFromCharacter => "playerFromCharacter",
    CharacterAdded => "characterAdded" [sub],
    CharacterRemoving => "characterRemoving" [sub],
    Connected => "connected",
    PresenceChanged => "presenceChanged" [sub],
    OnDestroying => "onDestroying" [sub],
    TagAdded => "tagAdded" [sub],
    TagRemoved => "tagRemoved" [sub],
    InDataModel => "inDataModel",
    Kick => "kick",
    PlayerAdded => "playerAdded" [sub],
    PlayerRemoving => "playerRemoving" [sub],
    Clock => "clock",
    ServerTime => "serverTime",
    WaitForChild => "waitForChild",
    FindChild => "findChild",
    FindChildPath => "findChildPath",
    Parent => "parent",
    GetChildren => "getChildren",
    Workspace => "workspace",
    LocalGui => "localGui" [client],
    LocalUserId => "localUserId" [client],
    LocalCharacter => "localCharacter" [client],
    LocalHumanoid => "localHumanoid" [client],
    CurrentCamera => "currentCamera" [client],
    CameraSubject => "cameraSubject" [client],
    PartSubject => "partSubject" [client],
    HumanoidSubject => "humanoidSubject" [client],
    SetCameraSubject => "setCameraSubject" [client],
    FollowCameraSubject => "followCameraSubject" [client],
    OnActivated => "onActivated" [client, sub],
    OnMouseEnter => "onMouseEnter" [client, sub],
    OnMouseLeave => "onMouseLeave" [client, sub],
    OnMouseButton1Down => "onMouseButton1Down" [client, sub],
    OnMouseButton1Up => "onMouseButton1Up" [client, sub],
    OnTextChanged => "onTextChanged" [client, sub],
    OnFocusLost => "onFocusLost" [client, sub],
    OnCameraChanged => "onCameraChanged" [client, sub],
    OnChildrenChanged => "onChildrenChanged" [client, sub],
    BindAction => "bindAction" [client, sub, result],
    BindDirection => "bindDirection" [client, sub, result],
    OnInputBegan => "onInputBegan" [client, sub],
    OnInputEnded => "onInputEnded" [client, sub],
    Clone => "clone",
    Dispose => "dispose",
    ParentTo => "parent_to",
    Create => "create",
    Destroy => "destroy",
    GetAttrString => "getAttrString",
    GetAttrNumber => "getAttrNumber",
    GetAttrBool => "getAttrBool",
    SetAttrString => "setAttrString",
    SetAttrNumber => "setAttrNumber",
    SetAttrBool => "setAttrBool",
    ClearAttr => "clearAttr",
    HasTag => "hasTag",
    AddTag => "addTag",
    RemoveTag => "removeTag",
    GetTagged => "getTagged",
    TweenNumber => "tweenNumber",
    TweenColor => "tweenColor",
    TweenVector3 => "tweenVector3",
    TweenCFrame => "tweenCFrame",
    TweenUDim2 => "tweenUDim2",
    OnTouched => "onTouched" [sub],
    OnPromptTriggered => "onPromptTriggered" [sub],
    HttpGet => "httpGet" [result],
    HttpPost => "httpPost" [result],
    MessagingPublish => "messagingPublish" [result],
    MessagingSubscribe => "messagingSubscribe" [sub, result],
    DatastoreGet => "datastoreGet" [result],
    DatastoreGetFresh => "datastoreGetFresh" [result],
    DatastoreSet => "datastoreSet" [result],
    DatastoreRemove => "datastoreRemove" [result],
    DatastoreUpdate => "datastoreUpdate" [result],
    DatastoreUpdateUser => "datastoreUpdateUser" [result],
    OrderedBest => "orderedBest" [result],
    OrderedTop => "orderedTop" [result],
    PlaySound => "playSound",
    StopSound => "stopSound",
    EmitParticles => "emitParticles",
    TakeDamage => "takeDamage",
    MoveTo => "moveTo",
    ApplyImpulse => "applyImpulse",
    BindReceiptHandler => "bindReceiptHandler" [sub, result],
    ProcessReceipt => "processReceipt" [sub, result],
    UserOwnsGamePass => "userOwnsGamePass" [result],
    PromptProductPurchase => "promptProductPurchase",
    PromptGamePassPurchase => "promptGamePassPurchase",
    AsInstance => "asInstance",
}

impl Operation {
    pub(crate) fn player_binding(self) -> Option<(&'static str, &'static str, &'static str)> {
        use Operation::*;
        Some(match self {
            GetPlayers => ("Players", "GetPlayers", "call"),
            UserId => ("Player", "UserId", "read"),
            Connected => ("Player", "Presence", "read"),
            UnderPlayers => ("Player", "IsDescendantOf", "call"),
            Character | CurrentCharacter => ("Player", "Character", "read"),
            Kick => ("Player", "Kick", "call"),
            PlayerAdded => ("Players", "PlayerAdded", "connect"),
            PlayerRemoving => ("Players", "PlayerRemoving", "connect"),
            _ => return None,
        })
    }

    pub(crate) fn named(n: &Name) -> Result<Self> {
        if let Some(op) = spatial::Op::named(&n.text) {
            return Ok(Self::Spatial(op));
        }
        if let Some(class) = HandleClass::narrow_target(&n.text) {
            return Ok(Self::Narrow(class));
        }
        Self::unit_named(&n.text).ok_or_else(|| {
            let hint = suggest(
                &n.text,
                Self::UNIT_NAMES
                    .iter()
                    .chain(HandleClass::NARROW_NAMES)
                    .chain(spatial::Op::ALL_NAMES)
                    .copied(),
            );
            error(
                "E0231",
                n.span,
                with_hint("unknown reviewed engine operation", hint),
            )
        })
    }
}

/// Keep larger adapters out of projects which do not import those services.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Features {
    pub has_engine: bool,
    pub has_native: bool,
    pub has_client_engine: bool,
    pub has_analytics: bool,
    pub has_spatial: bool,
    pub has_scopes: bool,
    pub has_scheduler: bool,
    pub has_ui: bool,
    pub ordered: bool,
    pub receipts: bool,
    pub lifetimes: bool,
    pub world_events: bool,
    pub actions: bool,
}

impl Features {
    pub fn native(&mut self) {
        self.has_native = true;
        self.has_engine = true;
        self.has_spatial = true;
        self.has_scopes = true;
    }

    pub fn record(&mut self, op: Operation) {
        use Operation::*;
        self.ordered |= matches!(op, OrderedBest | OrderedTop);
        self.receipts |= matches!(op, BindReceiptHandler | ProcessReceipt);
        self.world_events |= matches!(
            op,
            CharacterRemoving
                | Connected
                | PresenceChanged
                | OnDestroying
                | TagAdded
                | TagRemoved
                | InDataModel
        );
        self.lifetimes |= matches!(op, Lifetime | Alive | EndLifetime | OnCleanup);
        if op.is_action() {
            self.actions = true;
            self.has_spatial = true;
            self.lifetimes = true;
        }
    }

    pub fn merge(&mut self, other: Self) {
        self.has_engine |= other.has_engine;
        self.has_native |= other.has_native;
        self.has_client_engine |= other.has_client_engine;
        self.has_analytics |= other.has_analytics;
        self.has_spatial |= other.has_spatial;
        self.has_scopes |= other.has_scopes;
        self.has_scheduler |= other.has_scheduler;
        self.has_ui |= other.has_ui;
        self.ordered |= other.ordered;
        self.receipts |= other.receipts;
        self.lifetimes |= other.lifetimes;
        self.world_events |= other.world_events;
        self.actions |= other.actions;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Host {
    Linked,
    Standalone,
    Lune,
    REngine,
}

pub(crate) fn emit_runtime(
    code: &mut String,
    host: Host,
    features: Features,
    target: &EmitTarget<'_>,
) {
    let (client, spatial) = (features.has_client_engine, features.has_spatial);
    code.push_str("type EngineHandle = typeof(newproxy(false))\n");
    // Metatables belong to the compiled module, not to an individual test
    // service world. Vector helpers and wire codecs also cache their identity.
    if spatial {
        code.push_str("local spatialKinds: {[string]: any} = {}\n");
    }
    let linked = host == Host::Linked;
    let standalone = host == Host::Standalone;
    let roblox = matches!(host, Host::Linked | Host::REngine);
    code.push_str(if linked || standalone {
        "local function newEngine()\n"
    } else {
        "local function newEngine(testWorld: any?)\n"
    });
    code.push_str("local waitForChild = (function()\n");
    code.push_str(if linked || standalone {
        bindings::WAIT_FOR_CHILD_LUAU
    } else {
        include_str!("wait_for_child_model.luau")
    });
    code.push_str("\nend)()\n");
    code.push_str("local grants: {[string]: {[string]: boolean}} = {\n");
    for class in ORDINARY_CLASSES {
        let eligible = |member, mode| {
            bindings::lookup(class, member, mode)
                .is_ok_and(|row| row.check_ordinary(packages::Realm::Shared).is_ok())
        };
        if !eligible("ClassName", "read") {
            continue;
        }
        code.push_str(&format!("    {class} = {{"));
        for (member, mode) in [
            ("Name", "read"),
            ("Name", "write"),
            ("Parent", "write"),
            ("ClassName", "read"),
            ("IsPlaying", "read"),
            ("WaitForChild", "call"),
            ("Clone", "call"),
            ("Destroy", "call"),
            ("IsDescendantOf", "call"),
        ] {
            if eligible(member, mode) {
                code.push_str(&format!(" {mode}{member} = true,"));
            }
        }
        code.push_str(" },\n");
    }
    code.push_str("    Workspace = { readName = true, readClassName = true, callWaitForChild = true, callIsDescendantOf = true },\n");
    // Headless clients have no PlayerGui root. Match the reference host:
    // never manufacture a GUI handle under an ordinary Workspace instance.
    let native_client = client && host != Host::Lune;
    if native_client {
        code.push_str("    PlayerGui = { readName = true, readClassName = true, callWaitForChild = true, callIsDescendantOf = true },\n");
        for class in CLIENT_GUI_CLASSES {
            code.push_str(&format!(
                "    {class} = {{ readName = true, writeName = true, writeParent = true, readClassName = true, callWaitForChild = true, callClone = true, callDestroy = true, callIsDescendantOf = true }},\n"
            ));
        }
    }
    code.push_str("}\n");
    code.push_str(if linked {
        "local playersService = rawget(state, 'playersService') :: (() -> any)?\n"
    } else if host == Host::REngine {
        "local function playersService(): any return game:GetService('Players') end\n"
    } else {
        "local playersService: (() -> any)? = nil\n"
    });
    code.push_str(include_str!("players.luau"));
    code.push_str(if roblox {
        "local function randomHost(): any return Random end\n"
    } else {
        "local function randomHost(): any return getfenv().Random end\n"
    });
    code.push_str(if linked {
        "local linkedRuntime: boolean = true\nlocal function engineService(name: string): any return game:GetService(name) end\nlocal function engineInstanceNew(className: string): any return Instance.new(className) end\nlocal function engineTweenInfo(duration: number, style: any, dir: any): any return TweenInfo.new(duration, style, dir) end\nlocal function httpContentType(mime: string): any if mime == 'text/plain' then return Enum.HttpContentType.TextPlain elseif mime == 'application/x-www-form-urlencoded' then return Enum.HttpContentType.ApplicationUrlEncoded else return Enum.HttpContentType.ApplicationJson end end\n"
    } else if standalone {
        include_str!("standalone_services.luau")
    } else if host == Host::REngine {
        concat!("local linkedRuntime: boolean = false\n", include_str!("r_engine_instances.luau"), include_str!("engine_test_services.luau"))
    } else {
        concat!("local linkedRuntime: boolean = false\n", include_str!("lune_instances.luau"), include_str!("engine_test_services.luau"))
    });
    if native_client {
        code.push_str(if roblox {
            "local function clientService(name: string): any assert(game:GetService('RunService'):IsClient(), 'client binding requires the Roblox client'); return game:GetService(name) end\nlocal function clientEnumCameraCustom(): any return Enum.CameraType.Custom end\n"
        } else {
            "local function clientService(name: string): any local g = getfenv().game; assert(g and g:GetService('RunService'):IsClient(), 'client binding requires the Roblox client'); return g:GetService(name) end\nlocal function clientEnumCameraCustom(): any return getfenv().Enum.CameraType.Custom end\n"
        });
        code.push_str(include_str!("client_engine.luau"));
    }
    if spatial {
        // Linked Roblox builds bind engine globals directly so Luau keeps safeenv fastcalls.
        // Standalone Lune/Module targets load datatypes from @lune/roblox or the host environment.
        code.push_str(if roblox {
            "local function geometryTypes(): any return { Color3 = Color3, Vector2 = Vector2, Vector3 = Vector3, CFrame = CFrame, UDim = UDim, UDim2 = UDim2, Font = Font, Enum = Enum, NumberSequenceKeypoint = NumberSequenceKeypoint, NumberSequence = NumberSequence, RaycastParams = RaycastParams, OverlapParams = OverlapParams, TweenInfo = TweenInfo, PhysicalProperties = PhysicalProperties } end\n"
        } else if matches!(target, EmitTarget::Module) {
            "local function geometryTypes(): any return getfenv() end\n"
        } else {
            "local function geometryTypes(): any return (require :: any)('@lune/roblox') end\n"
        });
        code.push_str(if roblox {
            "local function spatialService(name: string): any return game:GetService(name) end\n"
        } else if standalone {
            "local function spatialService(_name: string): any error(\"requires linked Roblox service\") end\n"
        } else {
            include_str!("spatial_test_services.luau")
        });
        code.push_str(include_str!("camera.luau"));
        let (filters, raycast) = if host == Host::REngine {
            code.push_str(include_str!("r_engine_raycast.luau"));
            ("", "rEngineRaycast")
        } else {
            (
                "        if not linkedRuntime then return nil end\n",
                "service(\"Workspace\"):Raycast",
            )
        };
        code.push_str(
            &include_str!("spatial.luau")
                .replace("        -- @exclude-guard\n", filters)
                .replace("workspaceRaycast", raycast),
        );
    }
    analytics::emit_engine(code, host, features);
    code.push_str("\nend\n");
    if linked {
        code.push_str("state.engine = state.engine or newEngine()\nlocal engine = state.engine\n");
    } else {
        code.push_str("local engine = newEngine()\n");
    }
}
