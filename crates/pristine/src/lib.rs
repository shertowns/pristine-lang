//! Single-module pure compiler. Only a checked module can be executed or emitted.
mod check;
mod emit;
mod eval;
mod nominal;
pub mod numeric;
mod parse;
use nominal::*;
pub mod project;
use project::SourceFile;
use std::sync::Arc;
pub mod verify;

pub use eval::Value;
pub use numeric::MAX_INT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}
#[derive(Debug)]
pub struct Diagnostic {
    pub code: &'static str,
    pub source: Option<Arc<SourceFile>>,
    pub span: Span,
    pub message: String,
}
fn error(code: &'static str, span: Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        source: None,
        code,
        span,
        message: message.into(),
    }
}
type Result<T> = std::result::Result<T, Diagnostic>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Nominal(usize),
    Int,
    Number,
    I32,
    U32,
    Bool,
}
impl Type {
    fn luau(self) -> String {
        match self {
            Self::Int | Self::Number | Self::I32 | Self::U32 => "number",
            Self::Bool => "boolean",
            Self::Nominal(id) => return format!("T_{id}"),
        }
        .into()
    }
}
#[derive(Debug, Clone)]
struct Name {
    text: String,
    span: Span,
}
#[derive(Debug, Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}
#[derive(Debug)]
enum ExprKind {
    Construct(
        Type,
        Option<Name>,
        Vec<(Option<Name>, Expr)>,
        Option<Box<Expr>>,
    ),
    Field(Box<Expr>, Name),
    Match(Box<Expr>, Vec<Arm>),
    Int(i64),
    Number(f64),
    Bool(bool),
    Name(Name),
    Call(Name, Vec<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Block, Block),
}
#[derive(Debug)]
struct Expr {
    kind: ExprKind,
    span: Span,
    ty: Option<Type>,
}
#[derive(Debug)]
enum Statement {
    Let(Name, Option<Type>, Expr),
    Assert(Expr),
}
#[derive(Debug)]
struct Block {
    statements: Vec<Statement>,
    value: Option<Box<Expr>>,
    span: Span,
}
#[derive(Debug)]
struct Function {
    source: Option<Arc<SourceFile>>,
    public: bool,
    name: Name,
    params: Vec<(Name, Type)>,
    result: Type,
    requires: Vec<Expr>,
    ensures: Vec<Expr>,
    checked_entry: bool,
    body: Block,
}
#[derive(Debug)]
struct Test {
    source: Option<Arc<SourceFile>>,
    name: Name,
    body: Block,
}
#[derive(Default)]
pub struct Module {
    identity: Arc<()>,
    declarations: Vec<Declaration>,
    project: bool,
    functions: Vec<Function>,
    tests: Vec<Test>,
    order: Vec<usize>,
}

pub fn compile(source: &str) -> Result<Module> {
    let (mut module, imports) = parse::module(source)?;
    if let Some((alias, _)) = imports.first() {
        return Err(error(
            "E0401",
            alias.span,
            "imports require a project directory",
        ));
    }
    check::module(&mut module, Default::default(), "")?;
    Ok(module)
}
pub use emit::EmitTarget;
pub use pristine_packages as packages;
