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
    excerpt = extract(args.dump.read_bytes())
    if args.check:
        if excerpt != EXCERPT.read_text():
            parser.exit(1, "checked excerpt differs from pinned deployment\n")
    else:
        EXCERPT.write_text(excerpt)
