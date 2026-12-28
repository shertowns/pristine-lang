# Offline policy evaluation

The release controls check six bounded programming tasks in the current Pristine compiler, a fixed baseline and strict Luau. The harness makes no model requests. Run it in the evaluator's checkout. The author sees only an exported prompt, the matching language reference and public feedback in a separate workspace. Keep this directory, the frozen plan, private inputs, assertions and scores out of that workspace.

Each submission supplies one expression for a fixed decision function. Inventory, rewards and revision handling start with an empty body. Duplicate purchases, movement correction and listener lifetime start with a seeded error. The evaluator owns the domain, contract, function signature, public example, two-client transport, state and shutdown. This measures small policy decisions. It cannot establish productivity on whole packages, resource management or authoring a protocol from scratch.

## Offline release controls

Use Python 3.10+, the repository’s pinned Lune and Luau analyzer, Rojo 7 and Z3. Set `BASELINE` to the Pristine 0.4.0 executable. The candidate must report the version in the current crate manifest. This command checks both Pristine binaries through the v1 CLI and runs the same six policies in strict Luau. It uses reproducible public inputs, records tool and harness hashes and creates no trial slots.

```sh
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine
python3 -m unittest discover -s tools/pilot
python3 tools/pilot/pilot.py controls --baseline "$BASELINE" --candidate target/release/pristine
```

Require 18 correct solutions, 18 mutants rejected by the intended behavior check and 72 completed runs. The result measures the evaluator’s controls. It says nothing about model performance.

## Reproduce the original 0.3.0 and 0.4.0 comparison

Set `OLD` and `NEW` to the two historical executables respectively. From the repository root run

```sh
work=$(mktemp -d)
plan="$work/comparison"
python3 tools/pilot/pilot.py freeze "$plan" --baseline "$OLD" \
  --candidate "$NEW" --model gpt-6.3-astra --reasoning xhigh
python3 tools/pilot/pilot.py validate "$plan"
```

Freeze creates the comparison directory and records executable and harness hashes, randomized private inputs, attempt order, model, reasoning level and budgets. Refreeze in a new directory if the files change. Use the same binaries throughout. The defaults are 16,000 input plus output tokens and 180 seconds per attempt. Validation runs both correct and defective controls on public and private cases in separate processes. Require 18 correct controls and 18 defects rejected by their intended private checks. Validation also rejects malformed transcripts and protected edits. It records no model attempts.

## Interface for an external controller

The controller enforces fresh model contexts, token and wall-time caps and isolation. It must meter input tokens including feedback, preserve the original expression from each submission and supply truthful per-round usage. The offline scorer cannot verify metering or isolation. Give both Pristine versions their matching compact reference. Grant no access to the evaluator workspace. Run the two baselines in the alternating order in `plan.json` before the candidate. Keep private feedback and all scores out of the model context.

- `prompt DIR ID` returns the public prompt for an ID such as `baseline-inventory-1`. The editable expression uses only the listed arguments, integers, booleans, conditionals and operators.
- `feedback DIR ID BODY_FILE` accepts a file containing just the expression. Return its public observations to the author. Limit each attempt to its first submission and three repairs. A distinct initially empty proof cache is used per ID.
- `score DIR TRACE_FILE` takes the next completed trace. Each trace is a JSON object with `id`, `model`, `reasoning`, positive integer `elapsed_ms` and an array `rounds`. Every round contains exactly `body`, `input_tokens` and `output_tokens`. The scorer reconstructs public feedback and separately tests the first and final submissions on private inputs. Only the ID is printed. The full trace is saved once, inside the evaluator directory.
- `report DIR` returns JSON and exits nonzero while any of the 54 planned traces are missing. A partial report is diagnostic only. Pairwise wins and losses compare behavior. Pristine acceptance also requires the declared proof. Token cost counts failures in the numerator and returns null for zero accepted changes. Compiler counts and timings are from replaying public submissions, separate from controller-reported elapsed time.

All commands use the prefix `python3 tools/pilot/pilot.py`. The scenario loads the actual emitted release module or strict Luau implementation into the same server application, checks responses using two independent client instances, and verifies shutdown. The imperative transport and surrounding application are fixed. Hidden cases vary player events, amounts or limits. Use new task variants before making a general claim.
