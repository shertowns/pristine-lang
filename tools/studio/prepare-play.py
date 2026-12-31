"""Build a local-only Studio Play fixture for the linked purchase protocol."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
PLAY = HERE / "play"
SUITE = HERE.parents[1] / "crates/pristine/tests/fixtures/transactions"


def build(compiler, root, release):
    for name in ("server", "client", "protocol"):
        package = root / name
        (package / "src").mkdir(parents=True)
        for file in ("pristine.toml", "src/lib.pr"):
            shutil.copyfile(SUITE / "linked" / name / file, package / file)
    with (root / "server/src/lib.pr").open("a", encoding="utf-8") as server:
        for path in (SUITE / "purchase.pr", PLAY / "profile.pr"):
            server.write("\n" + path.read_text(encoding="utf-8"))

    project = json.loads((SUITE / "linked/shop.project.json").read_text(encoding="utf-8"))
    project["name"] = "PristineTransport"
    workspace = project["tree"].setdefault("Workspace", {})
    workspace.setdefault("$properties", {})["UseNewLuauTypeSolver"] = "Enabled"
    for realm, parent, kind in [("server", "ServerScriptService", "Script"),
                                ("client", "ReplicatedFirst", "LocalScript")]:
        source = (PLAY / f"Host.{realm}.luau").read_text(encoding="utf-8")
        project["tree"][parent]["TransportProbe"] = {
            "$className": kind, "$properties": {"Source": source},
        }
    project_file = root / "transport.project.json"
    project_file.write_text(json.dumps(project), encoding="utf-8")
    place = root / "transport.rbxlx"
    flags = ["--release"] if release else []
    tests = subprocess.run([compiler, "test", "server", "--json=v1", "--root-only", "--fail-empty"],
                           cwd=root, stdout=subprocess.PIPE, timeout=60)
    if tests.returncode:
        raise SystemExit(tests.stdout.decode("utf-8"))
    report = json.loads(tests.stdout)
    result = report["result"]
    if report["outcome"] != "ok" or not 0 < result["selected"] == result["completed"] == result["passed"]:
        raise SystemExit("incomplete server fixture tests")
    subprocess.run([compiler, "build", "server", "--client", "client", "--rojo", project_file,
                    "-o", place, *flags], cwd=root, check=True, timeout=60)
    return place.read_bytes()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compiler", type=Path)
    parser.add_argument("-o", "--output", required=True, type=Path)
    parser.add_argument("--dev", action="store_true", help="use development emission")
    args = parser.parse_args()
    if args.output.suffix != ".rbxlx" or args.output.exists():
        parser.error("choose a new .rbxlx output file")
    with tempfile.TemporaryDirectory() as work:
        data = build(args.compiler.resolve(), Path(work), not args.dev)
    with args.output.open("xb") as out:
        out.write(data)
    print("Local Studio Play", args.output, "SHA-256", hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    main()
