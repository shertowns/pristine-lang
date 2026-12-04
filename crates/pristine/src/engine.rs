use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandleClass {
    Instance,
    Folder,
    AudioPlayer,
    OwnedInstance,
}

impl HandleClass {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Instance" => Self::Instance,
            "Folder" => Self::Folder,
            "AudioPlayer" => Self::AudioPlayer,
            _ => return None,
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Instance => "Instance",
            Self::Folder => "Folder",
            Self::AudioPlayer => "AudioPlayer",
            Self::OwnedInstance => "OwnedInstance",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Operation {
    WaitForChild,
    Clone,
    Dispose,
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
            WaitForChild => "waitForChild",
            Clone => "clone",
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

    pub(crate) fn named(n: &Name) -> Result<Self> {
        use Operation::*;
        [
            WaitForChild,
            Clone,
            Dispose,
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

pub(crate) fn emit_runtime(code: &mut String, linked: bool) {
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
            ("ClassName", "read"),
            ("IsPlaying", "read"),
            ("WaitForChild", "call"),
            ("Clone", "call"),
        ] {
            if eligible(member, mode) {
                code.push_str(&format!(" {mode}{member} = true,"));
            }
        }
        code.push_str(" },\n");
    }
    code.push_str("}\n");
    code.push_str(include_str!("engine.luau"));
    code.push_str("\nend\n");
    if linked {
        code.push_str("state.engine = state.engine or newEngine()\nlocal engine = state.engine\n");
    } else {
        code.push_str("local engine = newEngine()\n");
    }
}
