use super::*;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HandleClass {
    Instance,
    Player,
    Model,
    Folder,
    AudioPlayer,
    OwnedInstance,
    BasePart,
    Part,
    MeshPart,
    Humanoid,
    Sound,
    ProximityPrompt,
    Highlight,
    Attachment,
    PointLight,
    SpotLight,
    SurfaceLight,
    ParticleEmitter,
    Camera,
    CameraSubject,
    GuiObject,
    GuiButton,
    Frame,
    ScreenGui,
    TextLabel,
    TextButton,
    ImageLabel,
    ImageButton,
    TextBox,
    CanvasGroup,
    ScrollingFrame,
}

impl HandleClass {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Instance" => Self::Instance,
            "Player" => Self::Player,
            "Model" => Self::Model,
            "Folder" => Self::Folder,
            "AudioPlayer" => Self::AudioPlayer,
            "BasePart" => Self::BasePart,
            "Part" => Self::Part,
            "MeshPart" => Self::MeshPart,
            "Humanoid" => Self::Humanoid,
            "Sound" => Self::Sound,
            "ProximityPrompt" => Self::ProximityPrompt,
            "Highlight" => Self::Highlight,
            "Attachment" => Self::Attachment,
            "PointLight" => Self::PointLight,
            "SpotLight" => Self::SpotLight,
            "SurfaceLight" => Self::SurfaceLight,
            "ParticleEmitter" => Self::ParticleEmitter,
            "Camera" => Self::Camera,
            "CameraSubject" => Self::CameraSubject,
            "GuiObject" => Self::GuiObject,
            "GuiButton" => Self::GuiButton,
            "Frame" => Self::Frame,
            "ScreenGui" => Self::ScreenGui,
            "TextLabel" => Self::TextLabel,
            "TextButton" => Self::TextButton,
            "ImageLabel" => Self::ImageLabel,
            "ImageButton" => Self::ImageButton,
            "TextBox" => Self::TextBox,
            "CanvasGroup" => Self::CanvasGroup,
            "ScrollingFrame" => Self::ScrollingFrame,
            _ => return None,
        })
    }

    pub(crate) fn is_gui(self) -> bool {
        matches!(
            self,
            Self::GuiObject
                | Self::GuiButton
                | Self::Frame
                | Self::ScreenGui
                | Self::TextLabel
                | Self::TextButton
                | Self::ImageLabel
                | Self::ImageButton
                | Self::TextBox
                | Self::CanvasGroup
                | Self::ScrollingFrame
        )
    }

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

    pub(crate) fn narrow_target(op_name: &str) -> Option<Self> {
        Some(match op_name {
            "asBasePart" => Self::BasePart,
            "asPart" => Self::Part,
            "asMeshPart" => Self::MeshPart,
            "asFolder" => Self::Folder,
            "asAudioPlayer" => Self::AudioPlayer,
            "asModel" => Self::Model,
            "asHumanoid" => Self::Humanoid,
            "asSound" => Self::Sound,
            "asProximityPrompt" => Self::ProximityPrompt,
            "asHighlight" => Self::Highlight,
            "asAttachment" => Self::Attachment,
            "asPointLight" => Self::PointLight,
            "asSpotLight" => Self::SpotLight,
            "asSurfaceLight" => Self::SurfaceLight,
            "asParticleEmitter" => Self::ParticleEmitter,
            "asCamera" => Self::Camera,
            "asGuiObject" => Self::GuiObject,
            "asGuiButton" => Self::GuiButton,
            "asFrame" => Self::Frame,
            "asScreenGui" => Self::ScreenGui,
            "asTextLabel" => Self::TextLabel,
            "asTextButton" => Self::TextButton,
            "asImageLabel" => Self::ImageLabel,
            "asImageButton" => Self::ImageButton,
            "asTextBox" => Self::TextBox,
            "asCanvasGroup" => Self::CanvasGroup,
            "asScrollingFrame" => Self::ScrollingFrame,
            _ => return None,
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Instance => "Instance",
            Self::Player => "Player",
            Self::Model => "Model",
            Self::Folder => "Folder",
            Self::AudioPlayer => "AudioPlayer",
            Self::OwnedInstance => "OwnedInstance",
            Self::BasePart => "BasePart",
            Self::Part => "Part",
            Self::MeshPart => "MeshPart",
            Self::Humanoid => "Humanoid",
            Self::Sound => "Sound",
            Self::ProximityPrompt => "ProximityPrompt",
            Self::Highlight => "Highlight",
            Self::Attachment => "Attachment",
            Self::PointLight => "PointLight",
            Self::SpotLight => "SpotLight",
            Self::SurfaceLight => "SurfaceLight",
            Self::ParticleEmitter => "ParticleEmitter",
            Self::Camera => "Camera",
            Self::CameraSubject => "CameraSubject",
            Self::GuiObject => "GuiObject",
            Self::GuiButton => "GuiButton",
            Self::Frame => "Frame",
            Self::ScreenGui => "ScreenGui",
            Self::TextLabel => "TextLabel",
            Self::TextButton => "TextButton",
            Self::ImageLabel => "ImageLabel",
            Self::ImageButton => "ImageButton",
            Self::TextBox => "TextBox",
            Self::CanvasGroup => "CanvasGroup",
            Self::ScrollingFrame => "ScrollingFrame",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Operation {
    Spatial(spatial::Op),
    GameplaySeed,
    LogCustomEvent,
    GetPlayers,
    UserId,
    UnderPlayers,
    Under,
    Character,
    CurrentCharacter,
    PlayerFromCharacter,
    CharacterAdded,
    Kick,
    PlayerAdded,
    PlayerRemoving,
    Clock,
    ServerTime,
    WaitForChild,
    FindChild,
    FindChildPath,
    Parent,
    GetChildren,
    Narrow(HandleClass),
    Workspace,
    LocalGui,
    LocalUserId,
    LocalCharacter,
    LocalHumanoid,
    CurrentCamera,
    CameraSubject,
    PartSubject,
    HumanoidSubject,
    SetCameraSubject,
    FollowCameraSubject,
    OnActivated,
    OnMouseEnter,
    OnMouseLeave,
    OnMouseButton1Down,
    OnMouseButton1Up,
    OnTextChanged,
    OnFocusLost,
    OnCameraChanged,
    OnChildrenChanged,
    OnInputBegan,
    OnInputEnded,
    Clone,
    Dispose,
    ParentTo,
    Create,
    Destroy,
    GetAttrString,
    GetAttrNumber,
    GetAttrBool,
    SetAttrString,
    SetAttrNumber,
    SetAttrBool,
    ClearAttr,
    HasTag,
    AddTag,
    RemoveTag,
    GetTagged,
    TweenNumber,
    TweenColor,
    TweenVector3,
    TweenCFrame,
    TweenUDim2,
    OnTouched,
    OnPromptTriggered,
    HttpGet,
    HttpPost,
    MessagingPublish,
    MessagingSubscribe,
    DatastoreGet,
    DatastoreSet,
    DatastoreRemove,
    DatastoreUpdate,
    PlaySound,
    StopSound,
    EmitParticles,
    TakeDamage,
    MoveTo,
    ApplyImpulse,
    UserOwnsGamePass,
    PromptProductPurchase,
    PromptGamePassPurchase,
    AsInstance,
}

impl Operation {
    pub(crate) fn is_subscription(self) -> bool {
        matches!(
            self,
            Self::PlayerAdded
                | Self::PlayerRemoving
                | Self::CharacterAdded
                | Self::OnTouched
                | Self::OnPromptTriggered
                | Self::MessagingSubscribe
                | Self::OnActivated
                | Self::OnMouseEnter
                | Self::OnMouseLeave
                | Self::OnMouseButton1Down
                | Self::OnMouseButton1Up
                | Self::OnTextChanged
                | Self::OnFocusLost
                | Self::OnCameraChanged
                | Self::OnChildrenChanged
                | Self::OnInputBegan
                | Self::OnInputEnded
        ) || matches!(self, Self::Spatial(op) if op.frame())
    }
    pub(crate) fn is_client(self) -> bool {
        matches!(
            self,
            Self::LocalGui
                | Self::LocalUserId
                | Self::LocalCharacter
                | Self::LocalHumanoid
                | Self::CurrentCamera
                | Self::CameraSubject
                | Self::PartSubject
                | Self::HumanoidSubject
                | Self::SetCameraSubject
                | Self::FollowCameraSubject
                | Self::OnActivated
                | Self::OnMouseEnter
                | Self::OnMouseLeave
                | Self::OnMouseButton1Down
                | Self::OnMouseButton1Up
                | Self::OnTextChanged
                | Self::OnFocusLost
                | Self::OnCameraChanged
                | Self::OnChildrenChanged
                | Self::OnInputBegan
                | Self::OnInputEnded
        )
    }
    pub(crate) fn returns_result(self) -> bool {
        matches!(
            self,
            Self::HttpGet
                | Self::HttpPost
                | Self::MessagingPublish
                | Self::MessagingSubscribe
                | Self::DatastoreGet
                | Self::DatastoreSet
                | Self::DatastoreRemove
                | Self::DatastoreUpdate
                | Self::UserOwnsGamePass
        )
    }
    pub(crate) fn name(self) -> &'static str {
        use Operation::*;
        match self {
            Spatial(op) => op.name(),
            GameplaySeed => "gameplaySeed",
            LogCustomEvent => "logCustomEvent",
            GetPlayers => "getPlayers",
            UserId => "userId",
            UnderPlayers => "underPlayers",
            Under => "under",
            Character => "character",
            CurrentCharacter => "currentCharacter",
            PlayerFromCharacter => "playerFromCharacter",
            CharacterAdded => "characterAdded",
            Kick => "kick",
            PlayerAdded => "playerAdded",
            PlayerRemoving => "playerRemoving",
            Clock => "clock",
            ServerTime => "serverTime",
            WaitForChild => "waitForChild",
            FindChild => "findChild",
            FindChildPath => "findChildPath",
            Parent => "parent",
            GetChildren => "getChildren",
            Narrow(_) => "narrow",
            Workspace => "workspace",
            LocalGui => "localGui",
            LocalUserId => "localUserId",
            LocalCharacter => "localCharacter",
            LocalHumanoid => "localHumanoid",
            CurrentCamera => "currentCamera",
            CameraSubject => "cameraSubject",
            PartSubject => "partSubject",
            HumanoidSubject => "humanoidSubject",
            SetCameraSubject => "setCameraSubject",
            FollowCameraSubject => "followCameraSubject",
            OnActivated => "onActivated",
            OnMouseEnter => "onMouseEnter",
            OnMouseLeave => "onMouseLeave",
            OnMouseButton1Down => "onMouseButton1Down",
            OnMouseButton1Up => "onMouseButton1Up",
            OnTextChanged => "onTextChanged",
            OnFocusLost => "onFocusLost",
            OnCameraChanged => "onCameraChanged",
            OnChildrenChanged => "onChildrenChanged",
            OnInputBegan => "onInputBegan",
            OnInputEnded => "onInputEnded",
            Clone => "clone",
            ParentTo => "parent_to",
            Dispose => "dispose",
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
            OnTouched => "onTouched",
            OnPromptTriggered => "onPromptTriggered",
            HttpGet => "httpGet",
            HttpPost => "httpPost",
            MessagingPublish => "messagingPublish",
            MessagingSubscribe => "messagingSubscribe",
            DatastoreGet => "datastoreGet",
            DatastoreSet => "datastoreSet",
            DatastoreRemove => "datastoreRemove",
            DatastoreUpdate => "datastoreUpdate",
            PlaySound => "playSound",
            StopSound => "stopSound",
            EmitParticles => "emitParticles",
            TakeDamage => "takeDamage",
            MoveTo => "moveTo",
            ApplyImpulse => "applyImpulse",
            UserOwnsGamePass => "userOwnsGamePass",
            PromptProductPurchase => "promptProductPurchase",
            PromptGamePassPurchase => "promptGamePassPurchase",
            AsInstance => "asInstance",
        }
    }

    pub(crate) fn player_binding(self) -> Option<(&'static str, &'static str, &'static str)> {
        use Operation::*;
        Some(match self {
            GetPlayers => ("Players", "GetPlayers", "call"),
            UserId => ("Player", "UserId", "read"),
            UnderPlayers => ("Player", "IsDescendantOf", "call"),
            Character | CurrentCharacter => ("Player", "Character", "read"),
            Kick => ("Player", "Kick", "call"),
            PlayerAdded => ("Players", "PlayerAdded", "connect"),
            PlayerRemoving => ("Players", "PlayerRemoving", "connect"),
            _ => return None,
        })
    }

    pub(crate) fn named(n: &Name) -> Result<Self> {
        use Operation::*;
        if let Some(op) = spatial::Op::named(&n.text) {
            return Ok(Spatial(op));
        }
        if let Some(class) = HandleClass::narrow_target(&n.text) {
            return Ok(Narrow(class));
        }
        let ops = [
            GameplaySeed,
            LogCustomEvent,
            GetPlayers,
            UserId,
            UnderPlayers,
            Under,
            Character,
            CurrentCharacter,
            PlayerFromCharacter,
            CharacterAdded,
            Kick,
            PlayerAdded,
            PlayerRemoving,
            Clock,
            ServerTime,
            WaitForChild,
            FindChild,
            FindChildPath,
            Parent,
            GetChildren,
            Workspace,
            LocalGui,
            LocalUserId,
            LocalCharacter,
            LocalHumanoid,
            CurrentCamera,
            CameraSubject,
            PartSubject,
            HumanoidSubject,
            SetCameraSubject,
            FollowCameraSubject,
            OnActivated,
            OnMouseEnter,
            OnMouseLeave,
            OnMouseButton1Down,
            OnMouseButton1Up,
            OnTextChanged,
            OnFocusLost,
            OnCameraChanged,
            OnChildrenChanged,
            OnInputBegan,
            OnInputEnded,
            Clone,
            Dispose,
            ParentTo,
            Create,
            Destroy,
            GetAttrString,
            GetAttrNumber,
            GetAttrBool,
            SetAttrString,
            SetAttrNumber,
            SetAttrBool,
            ClearAttr,
            HasTag,
            AddTag,
            RemoveTag,
            GetTagged,
            TweenNumber,
            TweenColor,
            TweenVector3,
            TweenCFrame,
            TweenUDim2,
            OnTouched,
            OnPromptTriggered,
            HttpGet,
            HttpPost,
            MessagingPublish,
            MessagingSubscribe,
            DatastoreGet,
            DatastoreSet,
            DatastoreRemove,
            DatastoreUpdate,
            PlaySound,
            StopSound,
            EmitParticles,
            TakeDamage,
            MoveTo,
            ApplyImpulse,
            UserOwnsGamePass,
            PromptProductPurchase,
            PromptGamePassPurchase,
            AsInstance,
        ];
        ops.into_iter().find(|op| op.name() == n.text).ok_or_else(|| {
            const EXTRA: &[&str] = &[
                "asBasePart", "asPart", "asMeshPart", "asFolder", "asAudioPlayer", "asModel",
                "asHumanoid", "asSound", "asProximityPrompt", "asHighlight", "asAttachment",
                "asPointLight", "asSpotLight", "asSurfaceLight", "asParticleEmitter",
                "asCamera", "asGuiObject", "asGuiButton", "asFrame", "asScreenGui",
                "asTextLabel", "asTextButton", "asImageLabel", "asImageButton",
                "asTextBox", "asCanvasGroup", "asScrollingFrame",
                "rgb", "vector", "vector2", "udim", "udim2", "px", "fill", "radius", "center",
                "font", "pose", "add", "delta",
                "scale", "dot", "cross", "magnitude", "distance", "unit", "lerpVector", "lookAt",
                "lerpPose", "rightVector", "upVector", "lookVector", "toWorld", "toLocal",
                "position", "pointToWorld", "directionToWorld", "pointToLocal",
                "directionToLocal", "pivot", "pivotTo", "raycast", "raycastAll", "blockcast",
                "partsInBox", "partsInRadius", "hitDistance", "hitPosition", "hitNormal", "hitInstance",
                "heartbeat", "renderStep", "cameraOverride",
            ];
            let hint = suggest(
                &n.text,
                ops.iter().map(|op| op.name()).chain(EXTRA.iter().copied()),
            );
            error("E0231", n.span, with_hint("unknown reviewed engine operation", hint))
        })
    }
}

pub(crate) const ORDINARY_CLASSES: &[&str] = &[
    "Folder",
    "AudioPlayer",
    "Part",
    "MeshPart",
    "Humanoid",
    "Sound",
    "Highlight",
    "ProximityPrompt",
    "Attachment",
    "PointLight",
    "SpotLight",
    "SurfaceLight",
    "ParticleEmitter",
];

pub(crate) const CLIENT_GUI_CLASSES: &[&str] = &[
    "Frame",
    "ScreenGui",
    "TextLabel",
    "TextButton",
    "ImageLabel",
    "ImageButton",
    "TextBox",
    "CanvasGroup",
    "ScrollingFrame",
];

pub(crate) fn emit_runtime(code: &mut String, linked: bool, analytics: bool, spatial: bool, client: bool, target: &EmitTarget<'_>) {
    code.push_str("type EngineHandle = typeof(newproxy(false))\nlocal function newEngine()\n");
    code.push_str("local waitForChild = (function()\n");
    code.push_str(bindings::WAIT_FOR_CHILD_LUAU);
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
    if client {
        code.push_str("    PlayerGui = { readName = true, readClassName = true, callWaitForChild = true, callIsDescendantOf = true },\n");
        for class in CLIENT_GUI_CLASSES {
            code.push_str(&format!(
                "    {class} = {{ readName = true, writeName = true, writeParent = true, readClassName = true, callWaitForChild = true, callClone = true, callDestroy = true, callIsDescendantOf = true }},\n"
            ));
        }
    }
    code.push_str("}\n");
    code.push_str(if linked {
        "local playersService: (() -> any)? = rawget(state, 'playersService')\n"
    } else {
        "local playersService: (() -> any)? = nil\n"
    });
    code.push_str(include_str!("players.luau"));
    code.push_str(if linked {
        "local function randomHost(): any return Random end\n"
    } else {
        "local function randomHost(): any return getfenv().Random end\n"
    });
    code.push_str(if linked {
        "local linkedRuntime: boolean = true\nlocal function engineService(name: string): any return game:GetService(name) end\nlocal function engineInstanceNew(className: string): any return Instance.new(className) end\nlocal function engineTweenInfo(duration: number, style: any, dir: any): any return TweenInfo.new(duration, style, dir) end\nlocal function httpContentType(mime: string): any if mime == 'text/plain' then return Enum.HttpContentType.TextPlain elseif mime == 'application/x-www-form-urlencoded' then return Enum.HttpContentType.ApplicationUrlEncoded else return Enum.HttpContentType.ApplicationJson end end\n"
    } else {
        if matches!(target, EmitTarget::Module) {
            "local linkedRuntime: boolean = false\nlocal function luneRobloxHost(): any return nil end\n"
        } else {
            "local linkedRuntime: boolean = false\nlocal function luneRobloxHost(): any return (require :: any)('@lune/roblox') end\n"
        }
    });
    if !linked {
        code.push_str(include_str!("engine_test_services.luau"));
    }
    if client {
        code.push_str(if linked {
            "local function clientService(name: string): any assert(game:GetService('RunService'):IsClient(), 'client binding requires the Roblox client'); return game:GetService(name) end\nlocal function clientEnumCameraCustom(): any return Enum.CameraType.Custom end\n"
        } else {
            "local function clientService(name: string): any local g = getfenv().game; assert(g and g:GetService('RunService'):IsClient(), 'client binding requires the Roblox client'); return g:GetService(name) end\nlocal function clientEnumCameraCustom(): any return getfenv().Enum.CameraType.Custom end\n"
        });
        code.push_str(include_str!("client_engine.luau"));
    }
    if spatial {
        // Linked Roblox builds bind engine globals directly so Luau keeps safeenv fastcalls.
        // Standalone Lune/Module targets load datatypes from @lune/roblox or the host environment.
        code.push_str(if linked {
            "local function geometryTypes(): any return { Color3 = Color3, Vector2 = Vector2, Vector3 = Vector3, CFrame = CFrame, UDim = UDim, UDim2 = UDim2, Font = Font, Enum = Enum, NumberSequenceKeypoint = NumberSequenceKeypoint, NumberSequence = NumberSequence, RaycastParams = RaycastParams, OverlapParams = OverlapParams, TweenInfo = TweenInfo } end\n"
        } else if matches!(target, EmitTarget::Module) {
            "local function geometryTypes(): any return getfenv() end\n"
        } else {
            "local function geometryTypes(): any return (require :: any)('@lune/roblox') end\n"
        });
        code.push_str(if linked { "local function spatialService(name: string): any return game:GetService(name) end\n" } else { "local function spatialService(_name: string): any error(\"requires linked Roblox service\") end\n" });
        code.push_str(include_str!("camera.luau"));
        code.push_str(include_str!("spatial.luau"));
    }
    analytics::emit_engine(code, linked, analytics, spatial, client);
    code.push_str("\nend\n");
    if linked {
        code.push_str("state.engine = state.engine or newEngine()\nlocal engine = state.engine\n");
    } else {
        code.push_str("local engine = newEngine()\n");
    }
}
