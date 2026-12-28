mod support;

use pristine::project::{compile_input, InputError};
use pristine::{compile, EmitTarget};
use std::fs;
use support::luau_analyze;

const DOC: &str = include_str!("../../../docs/llm-reference.md");
const LLMS_TXT: &str = include_str!("../../../llms.txt");

#[test]
fn canonical_examples_in_llm_reference_compile_run_and_pass_strict_luau() {
    let (_, examples) = DOC
        .split_once("## 11. Verified Canonical Examples")
        .expect("missing Verified Canonical Examples section");
    let mut count = 0usize;
    let mut rest = examples;
    while let Some((_, after_fence)) = rest.split_once("```pristine\n") {
        let (code, tail) = after_fence
            .split_once("\n```")
            .expect("unterminated pristine code fence");
        rest = tail;
        count += 1;
        let module = if code.contains("UiCore") || code.contains("UiView") {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("src")).unwrap();
            fs::write(
                dir.path().join("pristine.toml"),
                format!(
                    "[crate]\nname = \"doc_ex_{count}\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n",
                ),
            )
            .unwrap();
            fs::write(dir.path().join("src/lib.pr"), code).unwrap();
            compile_input(dir.path()).unwrap_or_else(|err| match err {
                InputError::Load(msg) => panic!("LLM reference example #{count} load error: {msg}"),
                InputError::Source(d) => panic!(
                    "LLM reference example #{count} failed to compile ({}): {}\n{code}",
                    d.code, d.message
                ),
                InputError::Verification(_) => {
                    panic!("LLM reference example #{count} verification error")
                }
            })
        } else {
            compile(code).unwrap_or_else(|err| {
                panic!(
                    "LLM reference example #{count} failed to compile ({}): {}\n{code}",
                    err.code, err.message
                )
            })
        };
        if module.test_count() > 0 {
            module.run_tests().unwrap_or_else(|err| {
                panic!(
                    "LLM reference example #{count} failed inline tests ({}): {}",
                    err.code, err.message
                )
            });
        }
        let luau = module.emit(EmitTarget::Module, None).unwrap();
        if code.contains("UiCore") || code.contains("UiView") {
            luau_analyze::check_with_roblox_globals(&format!("llm_doc_example_{count}"), &luau);
        } else {
            luau_analyze::check_clean(&format!("llm_doc_example_{count}"), &luau);
        }
    }
    assert!(
        count >= 4,
        "expected at least 4 verified examples, found {count}"
    );
}

#[test]
fn native_binding_guide_compiles_and_emits_strict_luau() {
    let guide = include_str!("../bindings/README.md");
    let mut examples = 0;
    for block in guide.split("```").skip(1).step_by(2) {
        let Some(source) = block.strip_prefix("pristine\n") else {
            continue;
        };
        examples += 1;
        let module = compile(source).expect("native bindings example must type-check");
        let luau = module.emit(EmitTarget::Module, None).unwrap();
        luau_analyze::check_clean(&format!("native_guide_{examples}"), &luau);
    }
    assert!(
        examples > 0,
        "missing Pristine example in the bindings guide"
    );
}

#[test]
fn llm_reference_covers_all_std_exports_builtins_enums_and_stays_compact() {
    // Keep the full language spec well within a single LLM context window.
    assert!(
        DOC.len() <= 45_000,
        "docs/llm-reference.md grew to {} bytes (keep <= 45 KB so it fits cleanly in LLM context)",
        DOC.len()
    );
    assert!(LLMS_TXT.contains("docs/llm-reference.md"));

    // Keep every bundled function, type and constant in the package index.
    let index = DOC
        .split_once("## 7. Bundled standard library")
        .unwrap()
        .1
        .split_once("## 8.")
        .unwrap()
        .0;
    for package in pristine::packages::STANDARD_LIBRARY {
        let pkg = package.name;
        let source = package.source;
        let entry = index
            .lines()
            .find(|line| line.starts_with(&format!("- `{pkg}` ")))
            .unwrap_or_else(|| panic!("missing std/{pkg}"));
        for line in source.lines() {
            let trimmed = line.trim();
            let symbol = if let Some(after) = trimmed.strip_prefix("pub fn ") {
                after.split(['(', '<']).next()
            } else if let Some(after) = trimmed.strip_prefix("pub type ") {
                after.split([' ', '=']).next()
            } else if let Some(after) = trimmed.strip_prefix("pub const ") {
                after.split(':').next()
            } else {
                None
            };
            if let Some(sym) = symbol {
                assert!(
                    entry.split([' ', '`']).any(|token| token == sym),
                    "std/{pkg} export '{sym}' is missing from docs/llm-reference.md"
                );
            }
        }
    }

    // Core builtins, ergonomics, containers, Engine/Client ops, Enum families, and UI methods must stay listed.
    for token in [
        // Bracket primitives & pure math
        "div_floor",
        "mod[",
        "checked_mul",
        "pow[",
        "sqrt[",
        "ln[",
        "log10",
        "exp[",
        "asin[",
        "acos[",
        "tan[",
        "deg[",
        "lerp[",
        "floor[",
        "round[",
        "trunc[",
        "parse_number",
        "format_fixed",
        "number_text",
        "to_number(",
        "abs(",
        "sign(",
        "min(",
        "max(",
        "clamp(",
        "sin(",
        "cos(",
        "atan(",
        "atan2(",
        "rad(",
        "pi()",
        "noise(",
        "low_u32",
        "u32_to_int",
        "low_i32",
        "i32_to_int",
        // Ergonomics, generics & parallel workers
        "let (a, _, b) =",
        "use dep::{",
        "fn map<A, B>",
        "type Pair<A, B>",
        "profile.scope(\"label\", ||",
        "while cond max(bound)",
        "return expr",
        "_ =>",
        "Array<Option<T>>",
        "Parallel.map(",
        "Parallel.map_with(",
        "Parallel.range(",
        "Parallel.range_with(",
        // Array, Map & Set ops
        "Array.repeat(",
        "arr.len()",
        "arr.get(",
        "arr.set(",
        "arr[i] = v",
        "arr.push(",
        "arr.concat(",
        "arr.slice(",
        "arr.sort()",
        "arr.sort_by(",
        "arr[i]",
        "m.len()",
        "m.get(",
        "m.contains(",
        "m.remove(",
        "s.len()",
        "s.contains(",
        "s.insert(",
        "s.remove(",
        "for x in s",
        // String, bytes & JSON builtins
        "concat",
        "ascii_upper",
        "ascii_lower",
        "ascii_alnum",
        "byte_len",
        "truncate_bytes",
        "int_text",
        "bool_text",
        "str_contains",
        "starts_with",
        "ends_with",
        "str_trim",
        "str_slice",
        "str_split",
        "str_replace",
        "str_join",
        "as_bytes",
        "bytes_concat",
        "bytes_len",
        "bytes_contains",
        "bytes_trim",
        "json_encode(",
        "json_decode<T>(",
        // Native API and a representative selection of enum families
        "Roblox.getService",
        "bindings inspect",
        "io(roblox)",
        "Enum.Font",
        "EasingStyle",
        "EasingDirection",
        "KeyCode",
        "FontWeight",
        "FontStyle",
        "Material",
        "HighlightDepthMode",
        "TextXAlignment",
        "TextYAlignment",
        "HorizontalAlignment",
        "VerticalAlignment",
        "FillDirection",
        "ScaleType",
        "AutomaticSize",
        "PartType",
        "HumanoidStateType",
        "ApplyStrokeMode",
        "BorderStrokePosition",
        // Engine spatial + layout + world + client + players + services
        "Engine.rgb",
        "Engine.vector2",
        "Engine.center",
        "Engine.udim",
        "Engine.radius",
        "Engine.udim2",
        "Engine.px",
        "Engine.fill",
        "Engine.font",
        "Engine.numberKeypoint",
        "Engine.numberSequence",
        "Engine.vector",
        "Engine.pose",
        "Engine.add",
        "Engine.scale",
        "Engine.dot",
        "Engine.cross",
        "Engine.magnitude",
        "Engine.distance",
        "Engine.unit",
        "Engine.lerpVector",
        "Engine.lookAt",
        "Engine.lerpPose",
        "Engine.rightVector",
        "Engine.upVector",
        "Engine.lookVector",
        "Engine.pivot",
        "Engine.pivotTo",
        "Engine.blockcast",
        "Engine.raycast",
        "Engine.raycastAll",
        "Engine.partsInBox",
        "Engine.partsInRadius",
        "Engine.hitInstance",
        "Engine.findChild",
        "Engine.findChildPath",
        "Engine.parent",
        "Engine.getChildren",
        "Engine.asBasePart",
        "Engine.create",
        "Engine.destroy",
        "Engine.playSound",
        "Engine.stopSound",
        "Engine.emitParticles",
        "Engine.takeDamage",
        "Engine.moveTo",
        "Engine.applyImpulse",
        "Engine.getAttrString",
        "Engine.setAttrString",
        "Engine.clearAttr",
        "Engine.hasTag",
        "Engine.addTag",
        "Engine.removeTag",
        "Engine.getTagged",
        "Engine.tweenNumber",
        "Engine.onTouched",
        "Engine.onPromptTriggered",
        "Engine.workspace",
        "Engine.clock",
        "Engine.serverTime",
        "Engine.localGui",
        "Engine.localUserId",
        "Engine.localCharacter",
        "Engine.localHumanoid",
        "Engine.currentCamera",
        "Engine.cameraSubject",
        "Engine.partSubject",
        "Engine.humanoidSubject",
        "Engine.setCameraSubject",
        "Engine.followCameraSubject",
        "Engine.onActivated",
        "Engine.onMouseEnter",
        "Engine.onMouseLeave",
        "Engine.onMouseButton1Down",
        "Engine.onMouseButton1Up",
        "Engine.onTextChanged",
        "Engine.onFocusLost",
        "Engine.onCameraChanged",
        "Engine.onChildrenChanged",
        "Engine.onInputBegan",
        "Engine.onInputEnded",
        "Engine.asCamera",
        "asGuiObject",
        "asGuiButton",
        "asFrame",
        "asScreenGui",
        "asTextLabel",
        "asTextButton",
        "asImageLabel",
        "asImageButton",
        "asTextBox",
        "asCanvasGroup",
        "asScrollingFrame",
        "Engine.httpGet",
        "Engine.httpPost",
        "Engine.messagingPublish",
        "Engine.messagingSubscribe",
        "Engine.datastoreGet",
        "Engine.datastoreGetFresh",
        "Engine.datastoreSet",
        "Engine.datastoreRemove",
        "Engine.datastoreUpdate",
        "Engine.userOwnsGamePass",
        "Engine.promptProductPurchase",
        "Engine.promptGamePassPurchase",
        "Engine.heartbeat",
        "Engine.renderStep",
        "Engine.cameraOverride",
        "Engine.gameplaySeed",
        "Engine.logCustomEvent",
        "Engine.getPlayers",
        "Engine.userId",
        "Engine.character",
        "Engine.currentCharacter",
        "Engine.playerFromCharacter",
        "Engine.characterAdded",
        "Engine.kick",
        "Engine.playerAdded",
        "Engine.playerRemoving",
        "Engine.waitForChild",
        "Engine.clone",
        "Engine.under",
        // UI surface & view methods
        "UiCore",
        "surface_named",
        "mount_state",
        "mount_sized",
        "full_bleed",
        "display_order",
        "reset_on_spawn",
        "is_mounted",
        "keyed_rows",
        "on_click",
        "on_hover",
        "on_press",
        "on_input",
        "on_text_change",
        "on_submit",
        "stroke_name",
        ".rim(",
        "text_input",
        "image_button",
        "image_url",
        "canvas",
        "align_h",
        "align_v",
        "scale_type",
        "group_transparency",
        "clear_on_focus",
        // CLI
        "pristine init",
        "bindings props",
        "bindings generate --reviewed",
        "bindings luau",
        "PRISTINE_API_DUMP",
        "--filter",
        "--sourcemap",
        "--release",
    ] {
        assert!(
            DOC.contains(token),
            "compiler surface item '{token}' is missing from docs/llm-reference.md"
        );
    }

    // Deleted legacy features must stay out of docs/llm-reference.md.
    for removed in [
        "host-abi",
        "store-lock",
        "guarantee-diff",
        "Deque<",
        "opaque resource",
        "opaque record",
        "native fn",
        "native client fn",
        "$bindHost",
        "Engine.isAudioPlayer",
        "Engine.renameUnder",
        "Engine.renameCharacter",
        "number<studs>",
        "std/ui",
        "std/client",
        "std/analytics",
    ] {
        assert!(
            !DOC.contains(removed),
            "removed legacy item '{removed}' still appears in docs/llm-reference.md"
        );
    }
}
