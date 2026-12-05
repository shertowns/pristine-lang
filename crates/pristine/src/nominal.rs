use super::*;

pub(super) type Fields = Vec<(Name, Type)>;
#[derive(Clone, Debug)]
pub(super) enum Shape {
    Record(Fields),
    Enum(Vec<(Name, Fields)>),
}
#[derive(Clone, Debug)]
pub(super) struct Declaration {
    pub id: Type,
    pub name: Name,
    pub shape: Shape,
    pub resource: bool,
    pub opaque: bool,
    pub wire_fields: bool,
    pub client_class: Option<&'static str>,
}
#[derive(Debug, Clone)]
pub(super) struct Arm {
    pub owner: Option<Type>,
    pub variant: Name,
    pub bindings: Vec<Name>,
    pub body: Block,
}
