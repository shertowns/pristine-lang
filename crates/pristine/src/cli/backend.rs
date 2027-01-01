use pristine::{Diagnostic, EmitOptions, EmitTarget, Module, SourceMap};
use std::process::Output;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Backend {
    Reference,
    REngine,
    Lune,
}

impl Backend {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "reference" => Ok(Self::Reference),
            "r-engine" => Ok(Self::REngine),
            "lune" => Ok(Self::Lune),
            _ => Err(format!("unknown backend {name:?}")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::REngine => "r-engine",
            Self::Lune => "lune",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lune => "Lune",
            _ => self.name(),
        }
    }

    pub fn emitted(self) -> bool {
        self != Self::Reference
    }

    pub fn emit(
        self,
        m: &Module,
        target: EmitTarget<'_>,
        options: EmitOptions,
    ) -> Result<(String, SourceMap), Diagnostic> {
        match self {
            Self::REngine => m.emit_for_r_engine(target, options),
            Self::Lune => m.emit_with_sourcemap_options(target, options),
            Self::Reference => unreachable!("the reference interpreter executes the source"),
        }
    }

    pub fn run(
        self,
        m: &Module,
        script: &str,
        optimize: Option<u8>,
    ) -> Result<(Output, bool), String> {
        match self {
            Self::REngine => crate::r_engine::run(script, optimize, m.r_engine_context()),
            Self::Lune => crate::run_lune_output(script, optimize),
            Self::Reference => unreachable!("the reference interpreter executes the source"),
        }
    }
}
