"""Reproduce the checked excerpt from the official Studio deployment file."""
import argparse
import hashlib
import json
from pathlib import Path

BUILD = "version-7f4fdf0456f844a4"
URL = f"https://setup.rbxcdn.com/{BUILD}-API-Dump.json"
DIGEST = "87d2254558b271f700130cceaf05d77486a7821c6b1c5504997eaa0253bbb50d"
MEMBERS = {
    "Object": {"ClassName"}, "Instance": {"GetAttribute", "GetChildren", "Clone", "Parent", "WaitForChild", "Name", "IsDescendantOf"},
    "Players": {"GetPlayers", "PlayerAdded", "PlayerRemoving"},
    "Player": {"Kick", "UserId", "Character"}, "PVInstance": {"GetPivot","PivotTo"}, "Model": set(), "Folder": set(), "AudioPlayer": {"IsPlaying"},
    "Camera": {"CameraType", "CFrame"}, "Workspace": {"CurrentCamera"},
    "ValueBase": set(), "ObjectValue": {"Value"},
    "MarketplaceService": {"ProcessReceipt"},
    "WorldRoot": {"Blockcast"}, "RunService": {"Heartbeat", "BindToRenderStep", "UnbindFromRenderStep"},
    "AnalyticsService": {"LogCustomEvent"},
    "GlobalDataStore": {"UpdateAsync"}, "DataStore": set(),
}
EXCERPT = Path(__file__).with_name("api.json")


def enum_catalog(dump):
    families = {"EasingStyle", "EasingDirection", "KeyCode", "FontWeight", "FontStyle",
                "Material", "HighlightDepthMode", "TextXAlignment"}
    rows = []
    for family in dump["Enums"]:
        if family["Name"] in families:
            for item in family["Items"]:
                # Only a single source identifier can follow Enum.Family.
                aliases = [name for name in item.get("LegacyNames", []) if name.isascii() and name.isidentifier()]
                rows.append([family["Name"], item["Value"], item["Name"], *aliases])
    return "".join(" ".join(map(str, row)) + "\n" for row in rows)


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
    return json.dumps(dict(Version=dump["Version"], Classes=classes), indent=2, sort_keys=True) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dump", type=Path)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    raw = args.dump.read_bytes()
    excerpt = extract(raw)
    enums = enum_catalog(json.loads(raw))
    enum_path = EXCERPT.with_name("enum_items.txt")
    if args.check:
        if excerpt != EXCERPT.read_text() or enums != enum_path.read_text():
            parser.exit(1, "checked excerpt differs from pinned deployment\n")
    else:
        EXCERPT.write_text(excerpt)
        enum_path.write_text(enums)
