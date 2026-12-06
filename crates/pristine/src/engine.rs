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
            _ => return None,
        })
    }

    pub(crate) fn is_core(self) -> bool {
        matches!(
            self,
            Self::Instance
                | Self::Player
                | Self::Model
                | Self::Folder
                | Self::AudioPlayer
                | Self::OwnedInstance
        )
    }

    pub(crate) fn is_ordinary(self) -> bool {
        !matches!(self, Self::Player | Self::Model | Self::OwnedInstance)
    }

    pub(crate) fn is_concrete_ordinary(self) -> bool {
        self.is_ordinary() && !matches!(self, Self::Instance | Self::BasePart)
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
    RenameUnder,
    Character,
    CurrentCharacter,
    RenameCharacter,
    Kick,
    PlayerAdded,
    PlayerRemoving,
    WaitForChild,
    FindChild,
    Narrow(HandleClass),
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
    UserOwnsGamePass,
    PromptProductPurchase,
    PromptGamePassPurchase,
    Name,
    SetName,
    ClassName,
    SetClassName,
    IsPlaying,
    SetIsPlaying,
    IsAudioPlayer,
    AsInstance,
}

impl Operation {
    pub(crate) fn is_subscription(self) -> bool {
        matches!(
            self,
            Self::PlayerAdded
                | Self::PlayerRemoving
                | Self::OnTouched
                | Self::OnPromptTriggered
                | Self::MessagingSubscribe
        ) || matches!(self, Self::Spatial(op) if op.frame())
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
            RenameUnder => "renameUnder",
            Character => "character",
            CurrentCharacter => "currentCharacter",
            RenameCharacter => "renameCharacter",
            Kick => "kick",
            PlayerAdded => "playerAdded",
            PlayerRemoving => "playerRemoving",
            WaitForChild => "waitForChild",
            FindChild => "findChild",
            Narrow(_) => "narrow",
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
            UserOwnsGamePass => "userOwnsGamePass",
            PromptProductPurchase => "promptProductPurchase",
            PromptGamePassPurchase => "promptGamePassPurchase",
            Name => "name",
            SetName => "setName",
            ClassName => "className",
            SetClassName => "setClassName",
            IsPlaying => "isPlaying",
            SetIsPlaying => "setIsPlaying",
            IsAudioPlayer => "isAudioPlayer",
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
            RenameCharacter => ("Model", "Name", "write"),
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
            RenameUnder,
            Character,
            CurrentCharacter,
            RenameCharacter,
            Kick,
            PlayerAdded,
            PlayerRemoving,
            WaitForChild,
            FindChild,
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
            UserOwnsGamePass,
            PromptProductPurchase,
            PromptGamePassPurchase,
            Name,
            SetName,
            ClassName,
            SetClassName,
            IsPlaying,
            SetIsPlaying,
            IsAudioPlayer,
            AsInstance,
        ];
        ops.into_iter().find(|op| op.name() == n.text).ok_or_else(|| {
            const EXTRA: &[&str] = &[
                "asBasePart", "asPart", "asMeshPart", "asFolder", "asAudioPlayer", "asModel",
                "asHumanoid", "asSound", "asProximityPrompt", "asHighlight", "asAttachment",
                "asPointLight", "asSpotLight", "asSurfaceLight", "asParticleEmitter",
                "rgb", "vector", "vector2", "udim", "udim2", "font", "pose", "add", "delta",
                "scale", "dot", "cross", "magnitude", "distance", "unit", "lerpVector", "lookAt",
                "lerpPose", "rightVector", "upVector", "lookVector", "toWorld", "toLocal",
                "position", "pointToWorld", "directionToWorld", "pointToLocal",
                "directionToLocal", "pivot", "pivotTo", "raycast", "raycastAll", "blockcast",
                "partsInBox", "partsInRadius", "hitDistance", "hitPosition", "hitNormal",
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

pub(crate) fn emit_runtime(code: &mut String, linked: bool, analytics: bool, spatial: bool, target: &EmitTarget<'_>) {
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
        "local function engineService(name: string): any return game:GetService(name) end\nlocal function engineInstanceNew(className: string): any return Instance.new(className) end\nlocal function engineTweenInfo(duration: number, style: any, dir: any): any return TweenInfo.new(duration, style, dir) end\nlocal function httpContentType(mime: string): any if mime == 'text/plain' then return Enum.HttpContentType.TextPlain elseif mime == 'application/x-www-form-urlencoded' then return Enum.HttpContentType.ApplicationUrlEncoded else return Enum.HttpContentType.ApplicationJson end end\n"
    } else {
        include_str!("engine_test_services.luau")
    });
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
    analytics::emit_engine(code, linked, analytics, spatial);
    code.push_str("\nend\n");
    if linked {
        code.push_str("state.engine = state.engine or newEngine()\nlocal engine = state.engine\n");
    } else {
        code.push_str("local engine = newEngine()\n");
    }
}
