"""Run a trusted linked fixture with a deadline, checked transcript and replay."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
LIMIT = 9007199254740991
OPERATIONS = {"deliver", "delay", "drop", "duplicate", "restart"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def encode(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, sort_keys=True,
                      separators=(",", ":")).encode()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def pairs(items):
    result = {}
    for key, value in items:
        require(key not in result, f"duplicate JSON key {key}")
        result[key] = value
    return result


def decode(raw):
    value = json.loads(raw, object_pairs_hook=pairs)
    encode(value)  # Reject nonfinite JSON extensions and unpaired surrogates.
    return value


def schedule(raw, case):
    doc = decode(raw)
    require(isinstance(doc, dict) and isinstance(doc.get(case), dict), "unknown case")
    steps = doc[case].get("steps")
    require(isinstance(steps, list) and 1 <= len(steps) <= 256, "expected 1 to 256 steps")
    for i, row in enumerate(steps, 1):
        require(isinstance(row, list) and row and isinstance(row[0], str) and row[0],
                f"invalid step {i}")
        for value in row[1:]:
            require(type(value) in (str, bool) or type(value) is int and abs(value) <= LIMIT,
                    f"invalid operand at step {i}")
        op = row[0]
        if op in OPERATIONS:
            require(len(row) > 1 and type(row[1]) is int and row[1] > 0, f"invalid ID at {i}")
        if op == "deliver":
            require(3 <= len(row) <= 5 and isinstance(row[2], str) and row[2]
                    and (len(row) < 4 or type(row[3]) is int)
                    and (len(row) < 5 or isinstance(row[4], str) and row[4]), f"bad delivery at {i}")
    program = encode({"case": case, "steps": steps})
    require(len(program) <= 65536, "schedule exceeds 64 KiB")
    return steps, program.decode()


def sequence(value):
    # Lune's JSON codec cannot distinguish an empty array from an empty object.
    if value == {}:
        return []
    require(isinstance(value, list), "expected an array in the trace")
    return value


def check_trace(row, case, steps):
    """Independently account for every event in a claimed successful run."""
    require(row["completed"] is True and row["shutdown"] is True and row["omitted"] == 0,
            "incomplete run or truncated trace")
    log = row["schedule"]
    require(log["case"] == case and log["instructions"] == len(steps), "wrong schedule")
    observations = sequence(log["observations"])
    actions = sequence(log["actions"])
    require(len(observations) == len(steps) and len(actions) <= 512, "unused steps or excess work")
    require(log["digest"] == digest(encode(log["actions"])), "wrong action digest")
    pending, delivered, dropped, sends = {}, [], [], []
    offset = tick = last_id = checks = 0
    closed = False
    for i, (words, obs) in enumerate(zip(steps, observations), 1):
        op = words[0]
        require(obs["index"] == i and obs["operation"] == op and obs["state"],
                f"observation mismatch at {i}")
        if "expected" in obs:
            require(obs["label"] == words[1] and encode(obs["expected"]) == encode(words[2:])
                    and encode(obs["actual"]) == encode(words[2:]), f"unchecked expectation at {i}")
            checks += 1
        if op == "shutdown":
            require(not closed, "multiple shutdowns")
            closed = True
        explicit = []
        while offset < len(actions) and actions[offset]["instruction"] == i:
            action = actions[offset]
            offset += 1
            kind, key = action["action"], action.get("id")
            if kind != "queue":
                require(kind == op and op in OPERATIONS and not explicit, f"unplanned action at {i}")
                explicit.append(kind)
            if kind in ("queue", "duplicate"):
                last_id += 1
                require(key == last_id, f"unexpected event ID at {i}")
                event = {k: action[k] for k in ("remote", "direction", "player", "generation",
                          "payload_sha256") if k in action}
                require(event["direction"] in ("to_server", "to_client", "host"), "unknown direction")
                if kind == "duplicate":
                    require(action["source"] == words[1] and event == pending[words[1]][1],
                            f"changed duplicate at {i}")
                elif event["direction"] != "host":
                    require(len(event["payload_sha256"]) == 64 and event["generation"] > 0,
                            f"missing payload or generation at {i}")
                    sends.append((event["direction"], event["remote"], event["player"], closed))
                pending[key] = (tick, event)
            elif kind == "restart":
                require(action["player"] == row["players"][words[1]-1], "wrong restart")
            else:
                require(key == words[1] and key in pending, f"unexpected event at {i}")
                due, event = pending[key]
                if kind == "delay":
                    require(words[2] > 0 and due + words[2] == action["due"], f"bad deadline at {i}")
                    pending[key] = (action["due"], event)
                elif kind == "drop":
                    dropped.append(key)
                    del pending[key]
                else:
                    require(kind == "deliver" and (due, key) == min((v[0], k) for k, v in pending.items()),
                            f"delivery order mismatch at {i}")
                    user = words[3] if len(words) > 3 else None
                    require(event["remote"] == words[2] and event.get("player") == user
                            and obs["event"] == event, f"routing mismatch at {i}")
                    tick = due
                    delivered.append(key)
                    del pending[key]
            require(action["tick"] == tick, f"inconsistent action time at {i}")
        require(explicit == ([op] if op in OPERATIONS else []), f"unplanned action at {i}")
        require(obs["tick"] == tick and obs["pending"] == len(pending), f"wrong state at {i}")
    require(offset == len(actions) and not pending and not log.get("pending_ids")
            and log["pending"] == 0 and log["tick"] == tick, "unaccounted work")
    require(sequence(log["delivered_ids"]) == delivered and sequence(log["dropped_ids"]) == dropped,
            "inconsistent delivery totals")
    events = sequence(row.get("events", []))
    require([(e["direction"], e["remote"], e["player"], e["after_shutdown"]) for e in events]
            == sends, "missing or unplanned sends")
    require(row["requests"] == sum(s[0] == "to_server" for s in sends) and
            row["responses"] == sum(s[0] == "to_client" for s in sends), "inconsistent wire counts")
    require(closed and checks and row["result"]["checks"] == checks and
            row["result"]["instructions"] == len(steps) and
            encode(row["result"]["final"]) == encode(observations[-1]["state"]), "missing checks or shutdown")


def trace(row):
    # Bind each observation to the sends, deliveries and recipient at that step.
    log = row.get("schedule", {})
    failure = row.get("error", {}).get("instruction")
    items = list(sequence(log.get("observations", [])))
    if failure:
        items.append(failure)
    actions = sequence(log.get("actions", []))
    hashes = [digest(encode([obs, [a for a in actions if a.get("instruction") == obs["index"]]]))
              for obs in items]
    hashes.append(digest(encode({k: row.get(k) for k in ("outcome", "completed", "shutdown",
                    "requests", "responses", "events", "error", "result", "schedule")})))
    return hashes


def failure(outcome, issue, message):
    return {"schema_version": 1, "completed": False, "shutdown": False, "outcome": outcome,
            "error": {"issue": issue, "message": str(message), "precision": "unavailable"}}


def run(args):
    paths = {k: getattr(args, k).resolve() for k in ("place", "scenario", "schedule", "lune", "runner")}
    require(args.level in (0, 1, 2) and 0 < args.timeout <= 120, "invalid level or timeout")
    files = {k: p.read_bytes() for k, p in paths.items()}
    manifest = {k: digest(raw) for k, raw in files.items()}
    manifest.update(wrapper=digest(Path(__file__).read_bytes()), case=args.case, level=args.level,
                    timeout=args.timeout)
    fingerprint = digest(encode(manifest))
    if args.replay_fingerprint and args.replay_fingerprint != fingerprint:
        return failure("invalid_input", "stale_replay", "artifact, driver, schedule or options changed")
    require(bool(args.replay_fingerprint) == bool(args.expected_trace), "incomplete replay arguments")
    steps, payload = schedule(files["schedule"], args.case)
    argv = [str(paths["lune"]), "run", str(paths["runner"]), str(paths["place"]),
            str(args.level), str(paths["scenario"]), "--schedule-v1", payload]
    try:
        proc = subprocess.run(argv, capture_output=True, timeout=args.timeout)
        row = decode(proc.stdout)
        require(type(row) is dict and row["schema_version"] == 1 and row["level"] == args.level,
                "invalid runner output")
        passed = row["outcome"] == "passed"
        require(proc.returncode == (0 if passed else 1) and row["completed"] is passed,
                "inconsistent runner exit or completion")
        if passed:
            check_trace(row, args.case, steps)
        else:
            require(isinstance(row["error"]["message"], str), "missing failure detail")
        hashes = trace(row)
    except subprocess.TimeoutExpired:
        row = failure("incomplete", "timeout", "linked execution exceeded the deadline")
        hashes = trace(row)
    except (ValueError, KeyError, TypeError, IndexError, AttributeError) as error:
        row = failure("incomplete", "invalid_transcript", error)
        hashes = trace(row)
    require(all(digest(p.read_bytes()) == manifest[k] for k, p in paths.items()),
            "input changed during execution")
    rerun = [sys.executable, str(Path(__file__).resolve()), str(paths["place"]), str(args.level),
             str(paths["scenario"]), str(paths["schedule"]), args.case, "--timeout", str(args.timeout),
             "--lune", str(paths["lune"]), "--runner", str(paths["runner"]),
             "--replay-fingerprint", fingerprint, "--expected-trace", ".".join(hashes)]
    replay = {"argv": rerun, "fingerprint": fingerprint, "inputs": manifest}
    if args.expected_trace:
        expected = args.expected_trace.split(".")
        replay["matches"] = hashes == expected
        if not replay["matches"]:
            first = next((i for i, (a, b) in enumerate(zip(hashes, expected), 1) if a != b),
                         min(len(hashes), len(expected)) + 1)
            # Each transcript ends in a summary, even if a timeout or
            # assertion left the rest of the schedule unexecuted.
            step = first < min(len(hashes), len(expected)) and first <= len(steps)
            replay["first_divergence"] = {
                "index": first, "operation": steps[first-1][0] if step else "summary",
                "expected": expected[first-1] if first <= len(expected) else None,
                "actual": hashes[first-1] if first <= len(hashes) else None,
            }
            row["outcome"], row["completed"] = "diverged", False
    row["replay"] = replay
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("place", type=Path)
    parser.add_argument("level", type=int)
    parser.add_argument("scenario", type=Path)
    parser.add_argument("schedule", type=Path)
    parser.add_argument("case")
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--runner", type=Path, default=HERE / "linked-runner.luau")
    parser.add_argument("--lune", type=Path, default=Path(os.environ.get("PRISTINE_LUNE") or
                        (HERE / ".bin/lune" if (HERE / ".bin/lune").exists() else
                         shutil.which("lune") or "lune")))
    parser.add_argument("--replay-fingerprint")
    parser.add_argument("--expected-trace")
    args = parser.parse_args()
    try:
        row = run(args)
    except (ValueError, OSError, RecursionError, OverflowError) as error:
        row = failure("invalid_input", "invalid_input", error)
    print(encode(row).decode())
    return 0 if row["outcome"] == "passed" and row["completed"] is True else 1


if __name__ == "__main__":
    sys.exit(main())
