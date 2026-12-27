"""Reproduce checked bindings and property/enum catalogs from the official Studio API dump."""
import argparse
import hashlib
import json
import os
import re
import urllib.request
from pathlib import Path

BUILD = "version-f5b76192db064e09"
URL = f"https://setup.rbxcdn.com/{BUILD}-API-Dump.json"
LIVE_VERSION_URL = "https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE"
DIGEST = "a54aff836124321fd6d4d5d8083a2113848e66b15c678eca0b0aa7a0a8b121b3"
MEMBERS = {
    "Object": {"ClassName", "GetPropertyChangedSignal"},
    "Instance": {"GetAttribute", "SetAttribute", "GetChildren", "GetDescendants", "FindFirstChild", "Clone", "Parent", "WaitForChild", "Name", "IsDescendantOf", "Destroy", "Destroying", "AncestryChanged"},
    "Players": {"GetPlayers", "PlayerAdded", "PlayerRemoving"},
    "Player": {"Kick", "UserId", "Character", "CharacterAdded", "CharacterRemoving", "Presence"},
    "PVInstance": {"GetPivot", "PivotTo"},
    "BasePart": {"Touched"},
    "FormFactorPart": set(),
    "Part": set(),
    "TriangleMeshPart": set(),
    "MeshPart": set(),
    "Humanoid": set(),
    "Model": set(),
    "Folder": set(),
    "AudioPlayer": {"IsPlaying"},
    "Sound": set(),
    "Highlight": set(),
    "ProximityPrompt": {"Triggered"},
    "Attachment": set(),
    "Light": set(),
    "PointLight": set(),
    "SpotLight": set(),
    "SurfaceLight": set(),
    "ParticleEmitter": set(),
    "Camera": {"CameraType", "CFrame"},
    "Workspace": {"CurrentCamera"},
    "ValueBase": set(),
    "ObjectValue": {"Value"},
    "MarketplaceService": {"BindReceiptHandler", "ProcessReceipt", "UserOwnsGamePassAsync", "PromptProductPurchase", "PromptGamePassPurchase"},
    "WorldRoot": {"Blockcast", "Raycast", "GetPartBoundsInBox", "GetPartBoundsInRadius"},
    "RunService": {"Heartbeat", "BindToRenderStep", "UnbindFromRenderStep"},
    "AnalyticsService": {"LogCustomEvent"},
    "CollectionService": {"HasTag", "AddTag", "RemoveTag", "GetTagged", "GetInstanceAddedSignal", "GetInstanceRemovedSignal"},
    "TweenService": {"Create"},
    "HttpService": {"GenerateGUID", "GetAsync", "PostAsync", "JSONEncode", "JSONDecode"},
    "MessagingService": {"PublishAsync", "SubscribeAsync"},
    "GlobalDataStore": {"UpdateAsync", "GetAsync", "SetAsync", "RemoveAsync"},
    "DataStore": set(),
    "DataStoreService": {"GetOrderedDataStore"},
    "OrderedDataStore": {"GetSortedAsync"},
    "Pages": {"GetCurrentPage"},
    "DataStorePages": set(),
    "InputContext": {"Priority", "Enabled", "Sink"},
    "InputAction": {"Type", "Pressed", "Released", "StateChanged"},
    "InputBinding": {"KeyCode", "UIButton", "Up", "Down", "Left", "Right"},
    "UserInputService": {"WindowFocused", "WindowFocusReleased", "TextBoxFocused", "TextBoxFocusReleased", "GamepadDisconnected", "GetFocusedTextBox"},
}
ENUM_FAMILIES = {
    "EasingStyle", "EasingDirection", "KeyCode", "FontWeight", "FontStyle",
    "Material", "HighlightDepthMode", "TextXAlignment", "ApplyStrokeMode", "BorderStrokePosition",
    "TextYAlignment", "HorizontalAlignment", "VerticalAlignment", "FillDirection",
    "ScaleType", "AutomaticSize", "PartType", "HumanoidStateType",
}
PROPERTY_CLASSES = [
    "Object", "Instance", "PVInstance",
    "BasePart", "FormFactorPart", "Part", "WedgePart", "TrussPart",
    "TriangleMeshPart", "MeshPart", "Seat", "VehicleSeat",
    "Humanoid", "Camera",
    "GuiBase", "GuiBase2d", "LayerCollector", "ScreenGui", "BillboardGui",
    "SurfaceGuiBase", "SurfaceGui",
    "GuiObject", "Frame", "ScrollingFrame", "CanvasGroup", "TextBox",
    "GuiButton", "ImageButton", "TextButton",
    "GuiLabel", "ImageLabel", "TextLabel",
    "Model", "BackpackItem", "Tool", "Folder",
    "AudioPlayer", "Sound", "ProximityPrompt", "Highlight",
    "Light", "PointLight", "SpotLight", "SurfaceLight",
    "ParticleEmitter", "Beam", "Trail", "Attachment",
    "Constraint", "LinearVelocity", "AlignPosition", "AlignOrientation",
    "Animator", "AnimationTrack",
]
ALLOWED_PROPERTY_CAPS = {
    "Basic", "UI", "Audio", "LegacySound", "AvatarAppearance", "AvatarBehavior",
    "Physics", "Animation", "Input", "Environment", "CSG",
}
SUPPORTED_DATATYPES = {"Color3", "Vector2", "Vector3", "CFrame", "UDim", "UDim2", "Font"}
EXCERPT = Path(__file__).with_name("api.json")


def enum_catalog(dump):
    rows = []
    for family in dump["Enums"]:
        if family["Name"] in ENUM_FAMILIES:
            for item in family["Items"]:
                # Only a single source identifier can follow Enum.Family.
                aliases = [name for name in item.get("LegacyNames", []) if name.isascii() and name.isidentifier()]
                rows.append([family["Name"], item["Value"], item["Name"], *aliases])
    return "".join(" ".join(map(str, row)) + "\n" for row in rows)


def _caps_allowed(caps, direction):
    if caps is None:
        return True
    if isinstance(caps, list):
        return all(c in ALLOWED_PROPERTY_CAPS for c in caps)
    if isinstance(caps, dict):
        return all(c in ALLOWED_PROPERTY_CAPS for c in caps.get(direction, []))
    return False


def _map_property_type(value_type):
    cat = value_type.get("Category")
    name = value_type.get("Name")
    if cat == "Primitive":
        if name == "bool":
            return "bool"
        if name == "string":
            return "string"
        if name in {"int", "int64"}:
            return "int"
        if name in {"float", "double"}:
            return "number"
        return None
    if cat == "DataType" and name in SUPPORTED_DATATYPES:
        return name
    if cat == "Enum" and name in ENUM_FAMILIES:
        return f"Enum.{name}"
    return None


def property_catalog(dump):
    by_name = {cls["Name"]: cls for cls in dump["Classes"]}
    lines = []
    for cname in PROPERTY_CLASSES:
        cls = by_name.get(cname)
        if cls is None:
            raise ValueError(f"missing class {cname} in API dump")
        lines.append(f"class {cname} {cls['Superclass']}\n")
    for cname in PROPERTY_CLASSES:
        cls = by_name[cname]
        props = []
        for member in cls["Members"]:
            if member.get("MemberType") != "Property":
                continue
            name = member.get("Name", "")
            if not (name.isascii() and name.isidentifier()):
                continue
            tags = set(member.get("Tags", []))
            if tags & {"Deprecated", "NotScriptable", "Hidden"}:
                continue
            sec = member.get("Security")
            if not isinstance(sec, dict) or sec.get("Read") != "None":
                continue
            caps = member.get("Capabilities")
            if not _caps_allowed(caps, "Read"):
                continue
            pristine_ty = _map_property_type(member.get("ValueType", {}))
            if pristine_ty is None:
                continue
            writable = (
                sec.get("Write") == "None"
                and "ReadOnly" not in tags
                and _caps_allowed(caps, "Write")
            )
            props.append((name, pristine_ty, "rw" if writable else "ro"))
        for name, pristine_ty, mode in sorted(props):
            lines.append(f"prop {cname} {name} {pristine_ty} {mode}\n")
    return "".join(lines)


def format_excerpt(version, classes):
    rows = ",\n".join(json.dumps(cls, separators=(",", ":"), sort_keys=True) for cls in classes)
    return f'{{"Classes":[\n{rows}\n],"Version":{json.dumps(version)}}}\n'


def extract(raw):
    if hashlib.sha256(raw).hexdigest() != DIGEST:
        raise ValueError(f"expected pinned Studio dump from {URL} ({DIGEST})")
    dump = json.loads(raw)
    classes = []
    for cls in dump["Classes"]:
        name = cls["Name"]
        if name in MEMBERS:
            members = [m for m in cls["Members"] if m["Name"] in MEMBERS[name]]
            if {m["Name"] for m in members} != MEMBERS[name]:
                raise ValueError(f"missing reviewed member in {name}")
            classes.append(dict(Name=name, Superclass=cls["Superclass"], Members=members))
    return format_excerpt(dump["Version"], classes)


def fetch_latest_dump(cache_dir=None, timeout=5):
    req = urllib.request.Request(LIVE_VERSION_URL, headers={"User-Agent": "pristine-build"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        meta = json.loads(resp.read().decode("utf-8"))
    version = meta.get("clientVersionUpload", "")
    if not re.fullmatch(r"version-[0-9a-f]+", version):
        raise ValueError(f"unexpected Studio version string: {version!r}")
    if cache_dir is not None:
        cache_dir.mkdir(parents=True, exist_ok=True)
        cached = cache_dir / f"{version}-API-Dump.json"
        if cached.is_file():
            return version, cached.read_bytes()
    dump_url = f"https://setup.rbxcdn.com/{version}-API-Dump.json"
    req = urllib.request.Request(dump_url, headers={"User-Agent": "pristine-build"})
    with urllib.request.urlopen(req, timeout=max(timeout, 10)) as resp:
        raw = resp.read()
    if cache_dir is not None:
        tmp = cache_dir / f".{version}-{os.getpid()}.tmp"
        tmp.write_bytes(raw)
        tmp.replace(cache_dir / f"{version}-API-Dump.json")
    return version, raw


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dump", nargs="?", type=Path)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--fetch", action="store_true")
    parser.add_argument("--cache-dir", type=Path)
    parser.add_argument("--emit-dir", type=Path)
    parser.add_argument("--allow-unpinned", action="store_true")
    parser.add_argument("--timeout", type=int, default=5)
    args = parser.parse_args()

    if args.fetch:
        _, raw = fetch_latest_dump(cache_dir=args.cache_dir, timeout=args.timeout)
    elif args.dump is not None:
        raw = args.dump.read_bytes()
    else:
        parser.error("supply a dump path or --fetch")

    dump = json.loads(raw)
    enums = enum_catalog(dump)
    props = property_catalog(dump)

    if args.emit_dir is not None:
        if not args.fetch and not args.allow_unpinned and hashlib.sha256(raw).hexdigest() != DIGEST:
            parser.exit(1, f"expected pinned Studio dump from {URL} ({DIGEST})\n")
        args.emit_dir.mkdir(parents=True, exist_ok=True)
        (args.emit_dir / "enum_items.txt").write_text(enums)
        (args.emit_dir / "properties.txt").write_text(props)
    else:
        excerpt = extract(raw)
        enum_path = EXCERPT.with_name("enum_items.txt")
        prop_path = EXCERPT.with_name("properties.txt")
        if args.check:
            if (
                excerpt != EXCERPT.read_text()
                or enums != enum_path.read_text()
                or props != prop_path.read_text()
            ):
                parser.exit(1, "checked excerpt or catalogs differ from pinned deployment\n")
        else:
            EXCERPT.write_text(excerpt)
            enum_path.write_text(enums)
            prop_path.write_text(props)
