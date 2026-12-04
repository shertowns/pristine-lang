use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandleClass {
    Instance,
    Player,
    Model,
    Folder,
    AudioPlayer,
    OwnedInstance,
}

impl HandleClass {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Instance" => Self::Instance,
            "Player" => Self::Player,
            "Model" => Self::Model,
            "Folder" => Self::Folder,
            "AudioPlayer" => Self::AudioPlayer,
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
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Operation {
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
    Clone,
    Dispose,
    ParentTo,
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
    pub(crate) fn name(self) -> &'static str {
        use Operation::*;
        match self {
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
            Clone => "clone",
            ParentTo => "parent_to",
            Dispose => "dispose",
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
        [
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
            Clone,
            Dispose,
            ParentTo,
            Name,
            SetName,
            ClassName,
            SetClassName,
            IsPlaying,
            SetIsPlaying,
            IsAudioPlayer,
            AsInstance,
        ]
        .into_iter()
        .find(|op| op.name() == n.text)
        .ok_or_else(|| error("E0231", n.span, "unknown reviewed engine operation"))
    }
}

pub(crate) fn emit_runtime(code: &mut String, linked: bool, analytics: bool) {
    code.push_str("type EngineHandle = typeof(newproxy(false))\nlocal function newEngine()\n");
    code.push_str("local waitForChild = (function()\n");
    code.push_str(bindings::WAIT_FOR_CHILD_LUAU);
    code.push_str("\nend)()\n");
    code.push_str("local grants: {[string]: {[string]: boolean}} = {\n");
    for class in [HandleClass::Folder, HandleClass::AudioPlayer] {
        let eligible = |member, mode| {
            bindings::lookup(class.name(), member, mode)
                .is_ok_and(|row| row.check_ordinary(packages::Realm::Shared).is_ok())
        };
        if !eligible("ClassName", "read") {
            continue;
        }
        code.push_str(&format!("    {} = {{", class.name()));
        for (member, mode) in [
            ("Name", "read"),
            ("Name", "write"),
            ("Parent", "write"),
            ("ClassName", "read"),
            ("IsPlaying", "read"),
            ("WaitForChild", "call"),
            ("Clone", "call"),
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
        "local playersService: (() -> any)? = state.playersService\n"
    } else {
        "local playersService: (() -> any)? = nil\n"
    });
    code.push_str(include_str!("players.luau"));
    analytics::emit_engine(code, linked, analytics);
    code.push_str("\nend\n");
    if linked {
        code.push_str("state.engine = state.engine or newEngine()\nlocal engine = state.engine\n");
    } else {
        code.push_str("local engine = newEngine()\n");
    }
}
