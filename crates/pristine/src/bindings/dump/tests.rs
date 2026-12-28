use super::*;
use serde_json::json;
use std::fs;

const STUDIO: &[u8] = include_bytes!("../../../tests/fixtures/bindings/local_api.json");

#[test]
fn local_snapshot_preserves_metadata_and_separates_engine_properties() {
    let snapshot = extract(STUDIO).unwrap();
    let api = &snapshot.api;
    assert_eq!(api.build, "local");
    assert_eq!(api.api_sha256, format!("{:x}", Sha256::digest(STUDIO)));
    assert!(api.reviewed_api_sha256.is_none());
    let members = &api.classes[0].members;
    assert_eq!(
        members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["Fired", "Get Pair", "Name", "NewKey", "OnRequest"]
    );
    assert_eq!(members[1].parameters[0].default, Some(json!("hello")));
    assert_eq!(members[1].returns[1].name, "Variant");
    assert_eq!(members[1].tags, ["Yields"]);
    assert_eq!(
        members[1].tag_metadata[0]["PreferredDescriptorName"],
        "GetPair"
    );
    assert_eq!(members[3].default, "A");
    assert_eq!(api.enums[1].items[0].legacy_names, ["Old", "Old Name"]);
    assert_eq!(snapshot.enums, "enum Empty\nenum NewEnum\n-2 NewItem Old\n");
    assert_eq!(
        snapshot.properties,
        "class NewClass Object\nprop NewClass NewKey Enum.NewEnum ro\n\
         class Object <<<ROOT>>>\nprop Object Name string rw\nhide NewClass Name\n"
    );
}

#[test]
fn bom_is_ignored_for_parsing_but_part_of_the_snapshot_identity() {
    let bytes = [b"\xef\xbb\xbf".as_slice(), STUDIO].concat();
    let plain = extract(STUDIO).unwrap();
    let bom = extract(&bytes).unwrap();
    assert_eq!(bom.properties, plain.properties);
    assert_eq!(bom.enums, plain.enums);
    assert_ne!(bom.api.api_sha256, plain.api.api_sha256);
    assert_eq!(bom.api.api_sha256, format!("{:x}", Sha256::digest(&bytes)));
}

#[test]
fn pinned_snapshots_promote_only_the_reviewed_digest_and_validate_full_class_references() {
    let digest = |raw: &[u8]| format!("{:x}", Sha256::digest(raw));
    let mut dump: Value = serde_json::from_slice(STUDIO).unwrap();
    dump["Classes"][0]["Members"][2]["ReturnType"][0] =
        json!({"Category":"Class", "Name":"Omitted?"});
    let standard = serde_json::to_vec(&dump).unwrap();
    let pins = || Pins {
        build: "version-test".into(),
        full: digest(STUDIO),
        reviewed: digest(&standard),
    };
    for raw in [STUDIO, standard.as_slice()] {
        let snapshot = extract_with_pins(raw, pins()).unwrap();
        assert_eq!(snapshot.api.build, "version-test");
        assert_eq!(snapshot.api.reviewed_api_sha256, Some(digest(&standard)));
        assert_eq!(snapshot.api.api_sha256, digest(raw));
    }
    let strict = Pins {
        full: digest(&standard),
        reviewed: digest(STUDIO),
        ..pins()
    };
    let failure = extract_with_pins(&standard, strict).err().unwrap();
    assert!(
        failure.contains("Class reference") && failure.contains("Omitted"),
        "{failure}"
    );
}

#[test]
fn property_ids_allow_the_last_index_and_reject_the_first_overflow() {
    // The small dump has two visible properties. Exercise both sides of the
    // zero-based boundary without building a 65,537-member JSON file.
    let snapshot = extract(STUDIO).unwrap();
    assert_eq!(
        index::properties_with_max_id(&snapshot.api, 1).unwrap(),
        snapshot.properties
    );
    assert!(index::properties_with_max_id(&snapshot.api, 0)
        .unwrap_err()
        .contains("exceeds u16"));
}

#[test]
fn both_indexes_match_the_checked_in_full_catalog() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("bindings");
    let api: Api = serde_json::from_slice(&fs::read(root.join("catalog.json")).unwrap()).unwrap();
    assert_eq!(
        index::properties(&api).unwrap(),
        fs::read_to_string(root.join("properties.txt")).unwrap()
    );
    assert_eq!(
        index::enums(&api),
        fs::read_to_string(root.join("enum_items.txt")).unwrap()
    );
}

#[test]
fn local_standard_dumps_can_reference_an_omitted_class() {
    let mut dump: Value = serde_json::from_slice(STUDIO).unwrap();
    dump["Classes"][0]["Members"][2]["ReturnType"][0] =
        json!({"Category":"Class", "Name":"AuroraScript?"});
    let snapshot = extract(&serde_json::to_vec(&dump).unwrap()).unwrap();
    assert_eq!(
        snapshot.api.classes[0].members[1].returns[0].name,
        "AuroraScript?"
    );
    assert_eq!(snapshot.api.classes.len(), 2);
}

#[test]
fn malformed_overrides_never_produce_a_partial_catalog() {
    let original: Value = serde_json::from_slice(STUDIO).unwrap();
    for (field, invalid, expected) in [
        ("/Version", json!(1.0), "version"),
        ("/Classes", json!([]), "empty"),
        ("/Classes/0/Name", json!("Bad Name"), "invalid name"),
        ("/Classes/0/Name", json!("Object"), "duplicate"),
        (
            "/Classes/0/Superclass",
            json!("Unknown"),
            "unknown superclass",
        ),
        ("/Classes/1/Superclass", json!("NewClass"), "cycle"),
        (
            "/Classes/0/Members/0/Security",
            json!({"Read":"None"}),
            "security",
        ),
        (
            "/Classes/0/Members/1/Capabilities",
            json!({"Read":"Basic"}),
            "capabilities",
        ),
        (
            "/Classes/0/Members/1/ValueType/Name",
            json!("Missing"),
            "Enum reference",
        ),
        (
            "/Classes/0/Members/1/MemberType",
            json!("Bad"),
            "member kind",
        ),
        ("/Classes/0/Members/2/Tags", json!([false]), "tags"),
        (
            "/Classes/0/Members/2/Security",
            json!({"Read":"None","Write":"None"}),
            "security",
        ),
        ("/Classes/0/Members/3/Security", Value::Null, "security"),
        (
            "/Classes/0/Members/2/Parameters/0/Default",
            Value::Null,
            "default",
        ),
        ("/Enums/0/Items/0/Value", json!(true), "enum code"),
        ("/Enums/0/Items/0/Value", json!(2147483648_i64), "enum code"),
        (
            "/Enums/0/Items/0/LegacyNames",
            json!([false]),
            "legacy names",
        ),
    ] {
        let mut dump = original.clone();
        *dump.pointer_mut(field).unwrap() = invalid;
        match extract(&serde_json::to_vec(&dump).unwrap()) {
            Err(message) => assert!(message.contains(expected), "{field}: {message}"),
            Ok(_) => panic!("accepted invalid {field}"),
        }
    }
    for index in [2, 3, 4] {
        let mut dump = original.clone();
        dump["Classes"][0]["Members"][index]["Capabilities"] = json!({"Read":["Basic"]});
        let failure = extract(&serde_json::to_vec(&dump).unwrap()).err().unwrap();
        assert!(failure.contains("capabilities"), "{failure}");
    }
}
