"""Generate (never execute) a one-use Studio DataStore integration probe."""
import argparse
from pathlib import Path
import hashlib
import subprocess
import tempfile
import uuid
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parent


def experience_id(value):
    n = int(value)
    if not 0 < n <= 9007199254740991:
        raise argparse.ArgumentTypeError("expected an exact, positive Roblox ID")
    return n


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("--place-id", required=True, type=experience_id)
    parser.add_argument("--universe-id", required=True, type=experience_id)
    parser.add_argument("--profile", action="store_true", help="exercise std/roblox/profile in a unique test scope")
    parser.add_argument("--output", "-o", required=True, type=Path)
    args = parser.parse_args()
    project = ROOT / ("profile-recovery" if args.profile else "recovery")
    with tempfile.TemporaryDirectory() as work:
        place = Path(work) / "probe.rbxlx"
        subprocess.run([args.compiler.resolve(), "build", project, "--rojo",
                        project / "recovery.project.json", "--release", "-o", place],
                       check=True, timeout=60)
        modules = ET.parse(place).findall('.//Item[@class="ModuleScript"]')
        if len(modules) != 1 or modules[0].findtext('Properties/*[@name="Name"]') != "Recovery":
            raise ValueError("unexpected recovery place")
        source = modules[0].findtext('Properties/*[@name="Source"]')
        if not source or "datastoreGetFresh" not in source or "datastoreUpdate" not in source:
            raise ValueError("missing linked service operations")
    run = uuid.uuid4().hex
    harness = project.with_suffix(".luau").read_text()
    probe = harness.replace("PLACE_ID", str(args.place_id)).replace("UNIVERSE_ID", str(args.universe_id))
    if args.profile:
        # Exact under Luau's number representation, outside ordinary player IDs.
        user = str(10**13 + int(run[:11], 16))
        probe = probe.replace("SYNTHETIC_USER", user)
    probe = probe.replace("RUN_ID", run).replace("-- LINKED_MODULE", source)
    with args.output.open("x") as f:
        f.write(probe)
    if args.profile:
        print("Temporary profile scope", "p_" + run, "key", "User_" + user)
    else:
        print("Temporary keys", "ok_" + run, "bad_" + run)
    print("Module SHA-256", hashlib.sha256(source.encode()).hexdigest())


if __name__ == "__main__":
    main()
