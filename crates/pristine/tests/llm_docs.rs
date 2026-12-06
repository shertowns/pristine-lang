#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::project::{compile_input, InputError};
use pristine::{compile, EmitTarget};
use std::fs;
use std::path::Path;

const DOC: &str = include_str!("../../../docs/llm-reference.md");
const LLMS_TXT: &str = include_str!("../../../llms.txt");

#[test]
fn canonical_examples_in_llm_reference_compile_run_and_pass_strict_luau() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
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
        let module = if code.contains("use ui::") || code.contains("use client::") {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("src")).unwrap();
            fs::write(
                dir.path().join("pristine.toml"),
                format!(
                    "[crate]\nname = \"doc_ex_{count}\"\nversion = \"0.1.0\"\nrealm = \"client\"\ncapabilities = [\"reads\", \"writes\"]\n[dependencies]\nui = {{ path = {:?} }}\nclient = {{ path = {:?} }}\n",
                    root.join("std/ui").canonicalize().unwrap().display().to_string(),
                    root.join("std/client").canonicalize().unwrap().display().to_string(),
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
                InputError::Verification(_) => panic!("LLM reference example #{count} verification error"),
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
        if code.contains("use ui::") || code.contains("use client::") {
            luau_analyze::check(
                &format!("llm_doc_example_{count}"),
                &luau.replacen(
                    "--!strict\n",
                    "--!strict\nlocal task: any = nil :: any\n",
                    1,
                ),
            );
        } else {
            luau_analyze::check(&format!("llm_doc_example_{count}"), &luau);
        }
    }
    assert!(count >= 4, "expected at least 4 verified examples, found {count}");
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

    // Every pub fn and pub type in std/* must be documented in docs/llm-reference.md.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for pkg in ["ui", "client", "random", "replication", "analytics"] {
        let path = root.join(format!("std/{pkg}/src/lib.pr"));
        let source = fs::read_to_string(&path).unwrap();
        for line in source.lines() {
            let trimmed = line.trim();
            let symbol = if let Some(after) = trimmed.strip_prefix("pub fn ") {
                after.split(['(', '<']).next()
            } else if let Some(after) = trimmed.strip_prefix("pub native client fn ") {
                after.split(['(', '<']).next()
            } else if let Some(after) = trimmed.strip_prefix("pub type ") {
                after.split([' ', '=']).next()
            } else {
                None
            };
            if let Some(sym) = symbol {
                assert!(
                    DOC.contains(sym),
                    "std/{pkg} export '{sym}' is missing from docs/llm-reference.md"
                );
            }
        }
    }

    // Core builtins, string/bytes ops, Engine ops, Enum families, and UI methods must stay listed.
    for token in [
        // Bracket primitives & pure math
        "div_floor", "mod[", "checked_mul", "pow[", "sqrt[", "ln[", "log10", "exp[",
        "asin[", "acos[", "tan[", "deg[", "lerp[", "floor[", "round[", "trunc[",
        "parse_number", "format_fixed", "number_text",
        "abs(", "sign(", "min(", "max(", "clamp(", "sin(", "cos(", "atan(", "atan2(", "rad(", "pi()",
        "low_u32", "u32_to_int", "low_i32", "i32_to_int",
        // Array & Map ops
        "arr.len()", "arr.get(", "arr.set(", "arr[i] = v", "arr.push(", "arr.concat(", "arr.slice(", "arr.sort()", "arr.sort_by(", "arr[i]",
        "m.len()", "m.contains(", "m.remove(",
        // String, bytes & JSON builtins
        "concat", "ascii_upper", "ascii_lower", "ascii_alnum", "byte_len", "truncate_bytes",
        "int_text", "bool_text", "str_contains", "starts_with", "ends_with", "str_trim",
        "str_slice", "str_split", "str_replace", "str_join",
        "as_bytes", "bytes_concat", "bytes_len", "bytes_contains", "bytes_trim",
        "json_encode(", "json_decode<T>(",
        // Enum families (all 18)
        "EasingStyle", "EasingDirection", "KeyCode", "FontWeight", "FontStyle",
        "Material", "HighlightDepthMode", "TextXAlignment", "TextYAlignment",
        "HorizontalAlignment", "VerticalAlignment", "FillDirection", "ScaleType",
        "AutomaticSize", "PartType", "HumanoidStateType", "ApplyStrokeMode", "BorderStrokePosition",
        // Engine spatial + world + players + services
        "Engine.rgb", "Engine.vector2", "Engine.udim", "Engine.udim2", "Engine.font",
        "Engine.numberKeypoint", "Engine.numberSequence", "Engine.vector", "Engine.pose",
        "Engine.add", "Engine.scale", "Engine.dot", "Engine.cross", "Engine.magnitude",
        "Engine.distance", "Engine.unit", "Engine.lerpVector", "Engine.lookAt", "Engine.lerpPose",
        "Engine.rightVector", "Engine.upVector", "Engine.lookVector",
        "Engine.pivot", "Engine.pivotTo", "Engine.blockcast", "Engine.raycast", "Engine.raycastAll",
        "Engine.partsInBox", "Engine.partsInRadius", "Engine.findChild", "Engine.asBasePart", "Engine.create", "Engine.destroy",
        "Engine.getAttrString", "Engine.setAttrString", "Engine.clearAttr",
        "Engine.hasTag", "Engine.addTag", "Engine.removeTag", "Engine.getTagged",
        "Engine.tweenNumber", "Engine.onTouched", "Engine.onPromptTriggered",
        "Engine.httpGet", "Engine.httpPost", "Engine.messagingPublish", "Engine.messagingSubscribe",
        "Engine.datastoreGet", "Engine.datastoreSet", "Engine.datastoreRemove",
        "Engine.userOwnsGamePass", "Engine.promptProductPurchase", "Engine.promptGamePassPurchase",
        "Engine.heartbeat", "Engine.renderStep", "Engine.cameraOverride", "Engine.gameplaySeed",
        // CLI
        "pristine init", "bindings props", "--filter", "--sourcemap",
        "Engine.logCustomEvent", "Engine.getPlayers", "Engine.userId", "Engine.character",
        "Engine.currentCharacter", "Engine.renameCharacter", "Engine.kick",
        "Engine.playerAdded", "Engine.playerRemoving", "Engine.waitForChild", "Engine.clone",
        "Engine.isAudioPlayer", "Engine.under", "Engine.renameUnder",
        // UI surface & view methods
        "surface_named", "mount_state", "display_order", "reset_on_spawn", "is_mounted",
        "keyed_rows", "on_click", "on_hover", "on_press", "on_input", "on_text_change", "on_submit",
        "stroke_name", "text_input", "image_button", "image_url", "canvas",
        "align_h", "align_v", "scale_type", "group_transparency", "clear_on_focus",
        // CLI sourcemap
        "--sourcemap",
    ] {
        assert!(
            DOC.contains(token),
            "compiler surface item '{token}' is missing from docs/llm-reference.md"
        );
    }
}
