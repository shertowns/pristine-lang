//! Static callable contracts shared by the package loader and source checker.
use std::collections::BTreeSet;
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Effect {
    Reads,
    Writes,
    Yields,
    Fails,
    Awaits,
    Io(&'static str),
}

impl Effect {
    pub const ALL: [Self; 15] = [
        Self::Reads,
        Self::Writes,
        Self::Yields,
        Self::Fails,
        Self::Awaits,
        Self::Io("analytics"),
        Self::Io("datastore"),
        Self::Io("http"),
        Self::Io("messaging"),
        Self::Io("marketplace"),
        Self::Io("remotes"),
        Self::Io("entropy"),
        Self::Io("roblox"),
        Self::Io("moderation"),
        Self::Io("capability_control"),
    ];

    pub fn capability(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.capability_name() == name)
    }

    pub fn capability_name(self) -> &'static str {
        match self {
            Self::Reads => "reads",
            Self::Writes => "writes",
            Self::Yields => "yields",
            Self::Fails => "fails",
            Self::Awaits => "awaits",
            Self::Io(group) => group,
        }
    }
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(group) => write!(f, "io({group})"),
            _ => f.write_str(self.capability_name()),
        }
    }
}

pub type Effects = BTreeSet<Effect>;

pub(super) fn parse_capabilities(names: Option<Vec<String>>) -> Result<Effects, String> {
    let Some(names) = names else {
        // Stage 1 manifests admitted failable functions and handled failure.
        return Ok(Effects::from([Effect::Fails]));
    };
    let mut set = Effects::new();
    for name in names {
        let effect =
            Effect::capability(&name).ok_or_else(|| format!("unknown capability '{name}'"))?;
        if !set.insert(effect) {
            return Err(format!("duplicate capability '{name}'"));
        }
    }
    Ok(set)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Context {
    Serial,
    NoYield,
    #[default]
    Frame,
}

impl Context {
    pub fn name(self) -> &'static str {
        match self {
            Self::Serial => "serial",
            Self::NoYield => "no_yield",
            Self::Frame => "frame",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contract {
    pub invocation: Effects,
    pub context: Context,
    pub authority: Effects,
}

impl Contract {
    /// The target is an upper bound on both invocation and latent authority.
    pub fn fits(&self, target: &Self) -> Result<(), String> {
        if let Some(e) = self.invocation.difference(&target.invocation).next() {
            return Err(format!("callable bound omits invocation effect '{e}'"));
        }
        if let Some(e) = self.authority.difference(&target.authority).next() {
            return Err(format!("callable bound omits authority '{e}'"));
        }
        if self.context < target.context {
            return Err(format!(
                "callable lacks {} context guarantee",
                target.context.name()
            ));
        }
        Ok(())
    }

    pub fn check_speculation(&self) -> Result<(), String> {
        if let Some(effect) = self.invocation.iter().find(|e| {
            matches!(
                e,
                Effect::Writes | Effect::Yields | Effect::Awaits | Effect::Io(_)
            )
        }) {
            return Err(format!(
                "effect '{effect}' is forbidden in a failure context"
            ));
        }
        Ok(())
    }

    pub fn check_call(&self, callee: &Self) -> Result<(), String> {
        // Bracket calls handle failure inside an explicitly checked failure context.
        if let Some(effect) = callee
            .invocation
            .difference(&self.invocation)
            .find(|e| **e != Effect::Fails)
        {
            return Err(format!("call requires undeclared effect '{effect}'"));
        }
        if self.context > callee.context {
            return Err(format!(
                "{} context cannot call a function guaranteed only for {}",
                self.context.name(),
                callee.context.name()
            ));
        }
        Ok(())
    }
}
