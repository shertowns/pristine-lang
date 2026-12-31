#!/usr/bin/env python3
"""Offline evaluator. The model sees only the exported prompt and public feedback."""
import argparse
import collections
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import tempfile
import time

from policies import POLICIES, template

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
RUNNER = HERE.parent / "linked-runner.luau"
CONFIGS = ("baseline", "luau", "candidate")
ANALYZE_FLAGS = ("-j1", "--mode=strict", "--fflags=LuauSolverV2=true")


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def write(path, data):
    with path.open("x") as f:
        json.dump(data, f, indent=2)
        f.write("\n")


def tool_paths(args, versions):
    tools = {"lune": ROOT / "tools/.bin/lune", "analyze": ROOT / "tools/.bin/luau-analyze",
             "rojo": shutil.which("rojo"), "z3": shutil.which("z3"),
             "baseline": args.baseline.resolve(), "candidate": args.candidate.resolve()}
    for tool, path in tools.items():
        if not path or not os.access(path, os.X_OK):
            raise ValueError(f"missing executable for {tool}")
    for key, version in versions.items():
        if subprocess.check_output([tools[key], "--version"], text=True, timeout=15).strip() != "pristine " + version:
            raise ValueError(f"{key} must be pristine {version}")
    return {name: str(p) for name, p in tools.items()}


def freeze(args):
    if args.max_tokens <= 0 or args.seconds <= 0:
        raise ValueError("budgets must be positive")
    tools = tool_paths(args, {"baseline": "0.3.0", "candidate": "0.4.0"})
    attempts = []
    for repeat in range(3):
        for i, task in enumerate(POLICIES):
            order = CONFIGS[:2] if (i + repeat) % 2 == 0 else CONFIGS[1::-1]
            attempts.extend(f"{config}-{task}-{repeat + 1}" for config in order)
    attempts += [f"candidate-{task}-{n}" for n in range(1, 4) for task in POLICIES]
    args.dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    files = [RUNNER, *HERE.glob("*.py"), *HERE.glob("*.luau"), *tools.values()]
    write(args.dir / "plan.json", {
        "format": 1, "model": args.model, "reasoning": args.reasoning,
        "max_tokens": args.max_tokens, "seconds": args.seconds, "repairs": 3,
        "attempts": attempts, "salts": {name: secrets.randbelow(900000) + 10 for name in POLICIES},
        "tools": tools,
        "sha256": {str(p): digest(p) for p in files},
    })


def controls(args):
    """Run the same correct solutions and mutants without creating trial slots."""
    manifest = (ROOT / "crates/pristine/Cargo.toml").read_text()
    version = re.search(r'^version = "([^"]+)"$', manifest, re.MULTILINE)
    if not version or version[1] == "0.4.0":
        raise ValueError("expected a distinct candidate version in the crate manifest")
    versions = {"baseline": "0.4.0", "candidate": version[1]}
    tools = tool_paths(args, versions)
    # These are public regression controls. Live trials use separate private salts.
    salts = {name: 1009 + i * 1723 for i, name in enumerate(POLICIES)}
    harness = [RUNNER, *sorted(HERE.glob("*.py")), *sorted(HERE.glob("*.luau"))]

    def fingerprint():
        return {**{name: digest(path) for name, path in tools.items()},
                **{str(path.relative_to(ROOT)): digest(path) for path in harness}}

    before = fingerprint()
    result = validate({"tools": tools, "versions": versions, "salts": salts})
    if before != fingerprint():
        raise RuntimeError("an executable or harness file changed during validation")
    return {"versions": versions, "sha256": before, "salts": salts, **result}


def assemble(policy, luau, body):
    # Only an expression is editable. Signatures, domains and tests are evaluator-owned.
    if not isinstance(body, str) or not 0 < len(body) <= 4096:
        raise ValueError("invalid expression length")
    allowed = set(re.findall(r"(\w+):", policy.args)) | {
        "true", "false", "if", "else", "then", "elseif", "and", "or", "not",
    }
    if (not re.fullmatch(r"[a-zA-Z0-9_{}()+*/%<>=!&|~\s-]+", body)
            or re.search(r"--|//|/\*|\*/", body)
            or not set(re.findall(r"[a-zA-Z_]\w*", body)) <= allowed):
        raise ValueError("submission must be a single expression over the declared arguments")
    return template(policy, luau).replace("__BODY__", body)


def project(code):
    def module(script):
        return {"$className": "ModuleScript", "$properties": {"Source": script}}
    def boot(service, kind):
        source = f'--!strict\nrequire(game:GetService("{service}"):WaitForChild("App"))'
        return {"$className": kind, "$properties": {"Source": source}}
    return {"name": "Policy", "tree": {
        "$className": "DataModel",
        "ReplicatedStorage": {k: {"$className": "RemoteEvent"} for k in ("Request", "Reply")},
        "ServerScriptService": {"Boot": boot("ServerScriptService", "Script"),
                                "Policy": module(code), "App": module((HERE / "server.luau").read_text())},
        "ReplicatedFirst": {"Boot": boot("ReplicatedFirst", "LocalScript"),
                            "App": module((HERE / "client.luau").read_text())},
    }}


class Reject(Exception):
    pass


def transcript(text, name, salt):
    data = json.loads(text)
    result = data.get("result") or {}
    if (data.get("schema_version") != 1 or data.get("outcome") != "passed"
            or data.get("completed") is not True or data.get("shutdown") is not True
            or result.get("task") != name or result.get("salt") != salt
            or result.get("checks", 0) < 3 or data.get("requests", 0) < 2):
        raise Reject("incomplete")
    return result["checks"]


def checked_result(raw, version, command, status):
    data = json.loads(raw)
    if (not isinstance(data, dict) or data.get("schema_version") != 1
            or data.get("compiler_version") != version or data.get("command") != command
            or not isinstance(data.get("result"), dict)):
        raise Reject("incomplete")
    result = data["result"]
    if status != 0:
        if command != "verify" or status != 1 or data.get("outcome") not in {"failed", "inconclusive"}:
            raise Reject("incomplete")
    elif data.get("outcome") != "ok":
        raise Reject("incomplete")
    if command == "check" and result.get("checked") is not True:
        raise Reject("incomplete")
    if command == "test" and (result.get("completed") != 1 or result.get("selected") != 1
                              or [t["status"] for t in result["tests"]] != ["passed"]):
        raise Reject("incomplete")
    if command == "verify":
        proofs = result.get("proofs", [])
        if len(proofs) != 1 or (proofs[0]["status"] == "proved") != (status == 0):
            raise Reject("incomplete")
        return proofs
    return result


def evaluate(plan, config, name, body, salt, cache):
    tools = plan["tools"]
    policy = POLICIES[name]
    luau = config == "luau"
    v1 = config == "candidate" or config in plan.get("versions", {})
    result = {"accepted": False, "behavior_passed": False, "compiler_calls": 0, "compiler_ms": 0.0}
    try:
        try:
            code = assemble(policy, luau, body)
        except ValueError as exc:
            result["feedback"] = str(exc)
            raise Reject("interface") from exc
        with tempfile.TemporaryDirectory() as work:
            folder = Path(work)
            env = dict(os.environ, PRISTINE_PROOF_CACHE=str(Path(cache).resolve()), PRISTINE_API_DUMP_OFFLINE="1",
                       PRISTINE_LUNE=tools["lune"], PRISTINE_Z3_TIMEOUT_MS="3000",
                       PATH=str(Path(tools["z3"]).parent) + os.pathsep + os.environ["PATH"])
            def call(tool, stage, *args):
                start = time.monotonic()
                p = subprocess.run([tools[tool], *args], cwd=folder, env=env, text=True,
                                   timeout=15, capture_output=True)
                if tool in CONFIGS or tool == "analyze":
                    result["compiler_calls"] += 1
                    result["compiler_ms"] += (time.monotonic() - start) * 1000
                if v1 and stage in ("check", "test", "proof") and (p.returncode == 0 or stage == "proof"):
                    expected = plan.get("versions", {}).get(config, "0.4.0")
                    return checked_result(p.stdout, expected, args[0], p.returncode)
                if p.returncode:
                    if stage == "proof" and p.returncode == 1:
                        return p.stderr
                    result["feedback"] = (p.stdout + p.stderr)[:4096]
                    if stage == "scenario" and "policy mismatch " + name in p.stdout:
                        raise Reject("behavior")
                    raise Reject(stage)
                return p.stdout

            module = folder / "solution.luau"
            if luau:
                module.write_text(code)
            else:
                (folder / "main.pr").write_text(code)
                flag = "--json=v1" if v1 else "--json"

                call(config, "check", "check", "main.pr", flag)
                tests = call(config, "test", "test", "main.pr", flag)
                if not v1:
                    tests = json.loads(tests)
                    tests = tests.get("result", tests)
                if (tests.get("passed") != 1 or tests.get("failed") != 0
                        or [t["name"] for t in tests["tests"]] != ["public example"]):
                    raise Reject("incomplete")
                proofs = call(config, "proof", "verify", "main.pr", flag)
                if not v1:
                    proofs = json.loads(proofs)
                result["proofs"] = proofs
                if [r["function"] for r in proofs] != ["decide"]:
                    raise Reject("incomplete")
                result["obligations_met"] = proofs[0]["status"] == "proved"
                call(config, "emit", "emit", "main.pr", "--release", "-o", module)
            source = module.read_text()
            if "--!strict" not in source.splitlines()[:3]:
                raise Reject("strict")
            call("analyze", "strict", *ANALYZE_FLAGS, module)
            write(folder / "pilot.project.json", project(source))
            call("rojo", "infra", "build", "pilot.project.json", "-o", "pilot.rbxlx")
            raw = call("lune", "scenario", "run", RUNNER, "pilot.rbxlx", "2",
                       HERE / "oracle.luau", name, str(salt))
            result["checks"] = transcript(raw, name, salt)
            result["behavior_passed"] = True
            result["artifact_sha256"] = digest(module)
            if not result.get("obligations_met", True):
                raise Reject("proof")
            result["accepted"] = True
    except Reject as exc:
        result["failure"] = str(exc)
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError) as exc:
        result.update(failure="infra", feedback=str(exc))
    return result


def analyze_hosts(plan):
    # Model Roblox globals only for static analysis. Lune runs the original scripts.
    with tempfile.TemporaryDirectory() as d:
        for node in project("")["tree"].values():
            if not isinstance(node, dict):
                continue
            for entry in node.values():
                if not isinstance(entry, dict) or "$properties" not in entry:
                    continue
                src = entry["$properties"]["Source"]
                if src:
                    file = Path(d) / "host.luau"
                    shim = "local game: any = nil\n"
                    if "require(" in src:
                        shim += "local require: any = nil\n"
                    file.write_text(src.replace("--!strict\n", "--!strict\n" + shim, 1))
                    subprocess.run([plan["tools"]["analyze"], *ANALYZE_FLAGS, file], check=True, timeout=15)


def validate(plan):
    analyze_hosts(plan)
    count = 0
    for config in CONFIGS:
        for name, policy in POLICIES.items():
            for control, bodies in ((True, policy.correct), (False, policy.mutant)):
                with tempfile.TemporaryDirectory() as d:
                    answers = [evaluate(plan, config, name, bodies[config == "luau"], salt, Path(d))
                               for salt in (0, plan["salts"][name])]
                public, hidden = answers
                if (not public["accepted"] or hidden["accepted"] != control
                        or (not control and hidden["failure"] != "behavior")
                        or (control and hidden["checks"] <= public["checks"])):
                    raise RuntimeError(f"{config} {name} correct={control}: {answers}")
                count += 1
    for invalid in ("", "{}", '{"completed":true}', '{"completed":true,"outcome":"passed"}'):
        try:
            transcript(invalid, "inventory", 1)
        except (ValueError, Reject):
            continue
        raise RuntimeError("empty or incomplete result passed")
    for invalid in ("used } test \"escape\" {", "used //", "requires false", "return 0", ""):
        try:
            assemble(POLICIES["inventory"], False, invalid)
        except ValueError:
            continue
        raise RuntimeError("protected test or contract edit passed")
    return {"controls": count // 2, "mutants_rejected": count // 2, "public_and_hidden_runs": count * 2}


def prompt(plan, attempt):
    cfg, task, _ = attempt.split("-")
    policy = POLICIES[task]
    luau = cfg == "luau"
    repair = task in ("purchase", "correction", "listener")
    source = template(policy, luau)
    if repair:
        source = source.replace("__BODY__", policy.mutant[luau])
    return {"id": attempt, "language": "strict Luau" if luau else "Pristine",
            "instructions": policy.brief + " Return just the replacement expression. "
            "Use the declared parameters, conditionals, integer and boolean operations only.",
            "mode": "repair" if repair else "generate", "source": source,
            "requires": policy.requires, "ensures": policy.ensures,
            "public": f"decide({policy.example}) == {policy.expected}",
            "limits": {k: plan[k] for k in ("max_tokens", "seconds", "repairs")}}


def score(plan, trace):
    attempt = trace["id"]
    if attempt not in plan["attempts"] or any(trace[k] != plan[k] for k in ("model", "reasoning")):
        raise ValueError("unplanned attempt or model")
    cfg, name, _ = attempt.split("-")
    rounds = trace["rounds"]
    if not isinstance(rounds, list) or not 1 <= len(rounds) <= plan["repairs"] + 1:
        raise ValueError("missing submission or too many repair rounds")
    if type(trace["elapsed_ms"]) is not int or trace["elapsed_ms"] <= 0:
        raise ValueError("missing elapsed time")
    totals = collections.Counter()
    for r in rounds:
        if set(r) != {"body", "input_tokens", "output_tokens"}:
            raise ValueError("unexpected submission fields")
        for field in ("input_tokens", "output_tokens"):
            if type(r[field]) is not int or r[field] <= 0:
                raise ValueError("invalid accounting")
            totals[field] += r[field]
    over = (sum(totals.values()) > plan["max_tokens"]
            or trace["elapsed_ms"] > plan["seconds"] * 1000)
    with tempfile.TemporaryDirectory() as d:
        # Reconstruct the public repair loop with a single per-attempt cache.
        public = [evaluate(plan, cfg, name, r["body"], 0, Path(d)) for r in rounds]
    def judge(index):
        if not public[index]["behavior_passed"]:
            return public[index]
        with tempfile.TemporaryDirectory() as d:
            return evaluate(plan, cfg, name, rounds[index]["body"], plan["salts"][name], Path(d))
    first = judge(0)
    final = first if len(rounds) == 1 else judge(-1)
    if over:
        final = dict(final, accepted=False, behavior_passed=False, failure="budget")
        if len(rounds) == 1:
            first = final
    return {"trace": trace, "first": first, "final": final, "public": public,
            "repairs": len(rounds) - 1, **totals, "elapsed_ms": trace["elapsed_ms"],
            "compiler_calls": sum(x["compiler_calls"] for x in public),
            "compiler_ms": sum(x["compiler_ms"] for x in public)}


def summarize(plan, results):
    missing = [key for key in plan["attempts"] if key not in results]
    report = {"complete": not missing, "missing": missing, "configurations": {}, "paired": {}}
    for config in CONFIGS:
        rows = [r for key, r in results.items() if key.startswith(config + "-")]
        passed = sum(r["final"]["accepted"] for r in rows)
        stats = {k: sum(row[k] for row in rows) for k in (
            "input_tokens", "output_tokens", "elapsed_ms", "compiler_calls", "compiler_ms", "repairs")}
        stats.update(attempts=len(rows), accepted=passed, first=sum(r["first"]["accepted"] for r in rows),
                     behavior_passed=sum(r["final"]["behavior_passed"] for r in rows),
                     infrastructure_errors=sum(any(a.get("failure") == "infra" for a in
                        [*r["public"], r["first"], r["final"]]) for r in rows),
                     tokens_per_accepted=(stats["input_tokens"] + stats["output_tokens"]) / passed if passed else None,
                     failures=collections.Counter(r["final"]["failure"] for r in rows if not r["final"]["accepted"]))
        stats["tasks"] = {}
        for task in POLICIES:
            matching = [r for r in rows if r["trace"]["id"].split("-")[1] == task]
            stats["tasks"][task] = {"attempts": len(matching), **{
                stage: sum(r[stage]["accepted"] for r in matching) for stage in ("first", "final")}}
        report["configurations"][config] = stats
    for other in ("baseline", "luau"):
        pairs = collections.Counter()
        for key, row in results.items():
            if key.startswith("candidate-") and (match := results.get(key.replace("candidate", other))):
                delta = int(row["final"]["behavior_passed"]) - int(match["final"]["behavior_passed"])
                pairs[{1: "wins", 0: "ties", -1: "losses"}[delta]] += 1
        report["paired"][other] = pairs
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    checks = sub.add_parser("controls", help="run offline release controls without scheduling model trials")
    checks.add_argument("--baseline", required=True, type=Path)
    checks.add_argument("--candidate", required=True, type=Path)
    for action in ("freeze", "validate", "prompt", "feedback", "score", "report"):
        p = sub.add_parser(action)
        p.add_argument("dir", type=Path)
        if action == "freeze":
            p.add_argument("--baseline", required=True, type=Path)
            p.add_argument("--candidate", required=True, type=Path)
            p.add_argument("--model", required=True)
            p.add_argument("--reasoning", required=True)
            p.add_argument("--max-tokens", type=int, default=16000)
            p.add_argument("--seconds", type=int, default=180)
        if action in ("prompt", "feedback"):
            p.add_argument("id")
        if action in ("feedback", "score"):
            p.add_argument("file", type=Path)
    args = parser.parse_args()
    if args.action == "controls":
        print(json.dumps(controls(args), indent=2))
        return
    if args.action == "freeze":
        freeze(args)
        return
    plan = json.loads((args.dir / "plan.json").read_text())
    for path, expected in plan["sha256"].items():
        if digest(path) != expected:
            raise SystemExit(f"frozen tool or harness changed: {path}")
    if args.action == "validate":
        result = validate(plan)
        result["plan_sha256"] = digest(args.dir / "plan.json")
        write(args.dir / "validated.json", result)
    else:
        validated = json.loads((args.dir / "validated.json").read_text())
        if digest(args.dir / "plan.json") != validated["plan_sha256"]:
            raise SystemExit("plan changed after validation")
        if args.action in ("prompt", "feedback"):
            if args.id not in plan["attempts"]:
                parser.error("unknown attempt")
            if args.action == "prompt":
                result = prompt(plan, args.id)
            else:
                config, name, _ = args.id.split("-")
                result = evaluate(plan, config, name, args.file.read_text(), 0, args.dir / "cache" / args.id)
        else:
            saved = {k: json.loads(path.read_text()) for k in plan["attempts"]
                     if (path := args.dir / (k + ".json")).is_file()}
            if args.action == "score":
                trace = json.loads(args.file.read_text())
                next_id = next((k for k in plan["attempts"] if k not in saved), None)
                if trace["id"] != next_id:
                    parser.error(f"expected {next_id}")
                result = score(plan, trace)
                write(args.dir / (next_id + ".json"), result)
                result = {"recorded": next_id}
            else:
                result = summarize(plan, saved)
    print(json.dumps(result, indent=2))
    if args.action == "report" and not result["complete"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
