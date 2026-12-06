//! The client ABI is closed over these operations, opaque handle types and
//! effect bounds. A declaration selects compiler-owned code by its signature.
use super::*;
use std::collections::{BTreeMap, HashMap};

fn shape(ty: Type, types: &[Applied], decls: &HashMap<usize, Declaration>) -> Option<String> {
    let name = match ty {
        Type::String => "string",
        Type::Bool => "bool",
        Type::Number => "number",
        Type::Unit => "()",
        Type::Owner(OwnerKind::Connection) => "Connection",
        Type::Nominal(id) if decls[&id].opaque => &decls[&id].name.text,
        Type::Applied(_) => match Applied::of(ty, types)? {
            Applied::Option(item) => return Some(format!("{}?", shape(item, types, decls)?)),
            Applied::Callable(c)
                if c.slot.is_none()
                    && c.result == Type::Unit
                    && c.effects == contract(&[Effect::Reads, Effect::Writes]) =>
            {
                return Some(format!(
                    "fn({})",
                    c.params
                        .into_iter()
                        .map(|t| shape(t, types, decls))
                        .collect::<Option<Vec<_>>>()?
                        .join(",")
                ));
            }
            _ => return None,
        },
        _ => return None,
    };
    Some(name.into())
}
fn contract(effects: &[Effect]) -> EffectContract {
    let invocation = effects.iter().copied().collect::<Effects>();
    EffectContract {
        authority: invocation.clone(),
        invocation,
        context: Context::NoYield,
    }
}
pub(crate) fn handle_class(name: &str) -> Option<&'static str> {
    Some(match name {
        "ClientNodeHandle" => "Instance",
        "CameraHandle" => "Camera",
        "BasePartHandle" => "BasePart",
        "HumanoidHandle" => "Humanoid",
        "GuiObjectHandle" => "GuiObject",
        "GuiButtonHandle" => "GuiButton",
        "TextLabelHandle" => "TextLabel",
        "TextButtonHandle" => "TextButton",
        "ImageLabelHandle" => "ImageLabel",
        "ImageButtonHandle" => "ImageButton",
        "TextBoxHandle" => "TextBox",
        "CanvasGroupHandle" => "CanvasGroup",
        "ScrollingFrameHandle" => "ScrollingFrame",
        "HighlightHandle" => "Highlight",
        "ProximityPromptHandle" => "ProximityPrompt",
        "SoundHandle" => "Sound",
        _ => return None,
    })
}

pub(crate) fn scope_for_class(class: &str) -> &'static str {
    match class {
        "Instance" => "node",
        "Camera" => "camera",
        "BasePart" | "Humanoid" | "Highlight" | "ProximityPrompt" | "Sound" => "workspace",
        "GuiObject" | "GuiButton" | "TextLabel" | "TextButton" | "ImageLabel" | "ImageButton"
        | "TextBox" | "CanvasGroup" | "ScrollingFrame" => "gui",
        _ => "node",
    }
}

fn signature(name: &str) -> Option<(&'static str, &'static [Effect])> {
    use Effect::*;
    Some(match name {
        "workspaceRoot" => ("->ClientNodeHandle", &[Reads]),
        "localGui" | "localCharacter" => ("->ClientNodeHandle?", &[Reads]),
        "child" => ("ClientNodeHandle,string->ClientNodeHandle?", &[Reads]),
        "asPart" => ("ClientNodeHandle->BasePartHandle?", &[Reads]),
        "asHumanoid" => ("ClientNodeHandle->HumanoidHandle?", &[Reads]),
        "asGui" => ("ClientNodeHandle->GuiObjectHandle?", &[Reads]),
        "asButton" => ("ClientNodeHandle->GuiButtonHandle?", &[Reads]),
        "asTextLabel" => ("ClientNodeHandle->TextLabelHandle?", &[Reads]),
        "asTextButton" => ("ClientNodeHandle->TextButtonHandle?", &[Reads]),
        "asImageLabel" => ("ClientNodeHandle->ImageLabelHandle?", &[Reads]),
        "asImageButton" => ("ClientNodeHandle->ImageButtonHandle?", &[Reads]),
        "asTextBox" => ("ClientNodeHandle->TextBoxHandle?", &[Reads]),
        "asCanvasGroup" => ("ClientNodeHandle->CanvasGroupHandle?", &[Reads]),
        "asScrollingFrame" => ("ClientNodeHandle->ScrollingFrameHandle?", &[Reads]),
        "asHighlight" => ("ClientNodeHandle->HighlightHandle?", &[Reads]),
        "asProximityPrompt" => ("ClientNodeHandle->ProximityPromptHandle?", &[Reads]),
        "asSound" => ("ClientNodeHandle->SoundHandle?", &[Reads]),
        "currentCamera" => ("->CameraHandle?", &[Reads]),
        "localHumanoid" => ("->HumanoidHandle?", &[Reads]),
        "cameraSubject" => ("CameraHandle->CameraSubjectHandle?", &[Reads]),
        "partSubject" => ("BasePartHandle->CameraSubjectHandle", &[Reads]),
        "humanoidSubject" => ("HumanoidHandle->CameraSubjectHandle", &[Reads]),
        "setCameraSubject" => ("CameraHandle,CameraSubjectHandle->()", &[Writes]),
        "followCameraSubject" => ("CameraSubjectHandle->Connection", &[Reads, Writes]),
        "onActivated" => ("GuiButtonHandle,fn()->Connection", &[Reads, Writes]),
        "onMouseEnter" => ("GuiObjectHandle,fn()->Connection", &[Reads, Writes]),
        "onMouseLeave" => ("GuiObjectHandle,fn()->Connection", &[Reads, Writes]),
        "onMouseButton1Down" => ("GuiButtonHandle,fn()->Connection", &[Reads, Writes]),
        "onMouseButton1Up" => ("GuiButtonHandle,fn()->Connection", &[Reads, Writes]),
        "onTextChanged" => ("TextBoxHandle,fn(string)->Connection", &[Reads, Writes]),
        "onFocusLost" => ("TextBoxHandle,fn(bool)->Connection", &[Reads, Writes]),
        "onCameraChanged" => ("fn()->Connection", &[Reads, Writes]),
        "onChildrenChanged" => ("ClientNodeHandle,fn()->Connection", &[Reads, Writes]),
        "onInputBegan" => ("fn(string,string,bool)->Connection", &[Reads, Writes]),
        "onInputEnded" => ("fn(string,string,bool)->Connection", &[Reads, Writes]),
        _ => return None,
    })
}
pub(crate) fn check(
    f: &Function,
    types: &[Applied],
    decls: &HashMap<usize, Declaration>,
    first_local: usize,
) -> Result<Vec<(usize, &'static str)>> {
    let bad = || {
        error(
            "E0240",
            f.name.span,
            "client declaration must match a reviewed operation, its handle types and its effects",
        )
    };
    if f.generic || f.inout.contains(&true) || !f.requires.is_empty() || !f.ensures.is_empty() {
        return Err(bad());
    }
    let mut names = std::collections::HashSet::new();
    if f.params.iter().any(|(name, _)| !names.insert(&name.text)) {
        return Err(bad());
    }
    let mut bound = Vec::new();
    for ty in f.params.iter().map(|p| p.1).chain([f.result]) {
        let handle = if let Some(Applied::Option(inner)) = Applied::of(ty, types) {
            inner
        } else {
            ty
        };
        if let Type::Nominal(id) = handle {
            if id < first_local {
                return Err(bad());
            }
            if let Some(class) = handle_class(&decls[&id].name.text) {
                bound.push((id, class));
            }
        }
    }
    let (expected, effects) = signature(&f.name.text).ok_or_else(bad)?;
    let args = f
        .params
        .iter()
        .map(|(_, ty)| shape(*ty, types, decls))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(bad)?;
    let result = shape(f.result, types, decls).ok_or_else(bad)?;
    if format!("{}->{result}", args.join(",")) != expected || f.effects != contract(effects) {
        return Err(bad());
    }
    Ok(bound)
}
pub(super) fn body(f: &Function, types: &[Applied]) -> String {
    let name = f
        .name
        .text
        .split_once('_')
        .filter(|(p, _)| p.parse::<usize>().is_ok())
        .map_or(f.name.text.as_str(), |(_, s)| s);
    let mut args = Vec::new();
    let mut handler = None;
    for (n, ty) in &f.params {
        let v = format!("v_{}", n.text);
        match ty {
            Type::Nominal(id) => args.push(format!("client_api.raw({v}, {id}, nominal_types)")),
            Type::Applied(id) if Callable::of(*ty, types).is_some() => {
                handler = Some(format!("callable_body({v}, -{})", id + 1))
            }
            _ => args.push(v),
        }
    }
    let call = format!("client_api.{name}({})", args.join(", "));
    if let Some(handler) = handler {
        return format!("    local callback = {handler}\n    return task_state.connection(task_state.subscribe({call}, callback, nil))\n");
    }
    if f.result == Type::Owner(OwnerKind::Connection) {
        return format!("    return task_state.connection({call})\n");
    }
    let item = match Applied::of(f.result, types) {
        Some(Applied::Option(t)) => t,
        _ => f.result,
    };
    if let Type::Nominal(id) = item {
        return format!("    return client_api.pack({call}, {id}, seal)\n");
    }
    format!("    return {call}\n")
}

/// Only nominal classes used by a reviewed declaration are available at the raw
/// Luau boundary. Two independently vendored copies have distinct nominal IDs.
pub(crate) fn emit_host_import(module: &Module, out: &mut String) {
    use std::fmt::Write as _;
    let mut classes = BTreeMap::new();
    for ty in module
        .functions
        .iter()
        .filter(|f| f.native_client)
        .flat_map(|f| f.params.iter().map(|p| p.1).chain([f.result]))
    {
        let handle = match Applied::of(ty, &module.applied) {
            Some(Applied::Option(inner)) => inner,
            _ => ty,
        };
        if let Type::Nominal(id) = handle {
            if let Some(class) = module.declarations[id].name.text.strip_suffix("Handle") {
                classes
                    .entry(class)
                    .and_modify(|previous| {
                        if *previous != Some(id) {
                            *previous = None;
                        }
                    })
                    .or_insert(Some(id));
            }
        }
    }
    out.push_str("    [\"$clientHandle\"] = function(class: string, raw: any): any\n        local ids: {[string]:number} = {");
    for (class, id) in classes {
        if let Some(id) = id {
            write!(out, "[{class:?}]={id},").unwrap();
        }
    }
    out.push_str("}\n        local id = ids[class]\n        return if id then client_api.pack(client_api.import(class, raw), id, seal) else nil\n    end,\n");
}
