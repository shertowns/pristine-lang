# Stage 1 paired debit evaluation

Give the participant [the shared prompt](PROMPT.md) and either [the Pristine starter](language/starter.pr) or [the roblox-ts starter](roblox-ts/starter.ts). For evaluation, the participant edits the starter in place. The control and mutant files are completed fixtures for checking the evaluation itself.

## Reproduce from a clean checkout

Use Rust, Python, Node and npm on a supported platform. The checkout supplies the Pristine compiler. The setup script pins Lune 0.11.2 and verifies its release archive. The npm lockfile pins roblox-ts 3.0.0, TypeScript 5.5.3, the Roblox declarations and their dependencies.

From the repository root, run

```sh
sh tools/setup-lune.sh
npm ci --prefix evaluation/debit/roblox-ts --ignore-scripts --no-audit --no-fund
python3 evaluation/debit/run.py both verify
```

To grade an implementation, run the command for its starter

```sh
python3 evaluation/debit/run.py pristine starter
python3 evaluation/debit/run.py roblox-ts starter
```

Both starters initially compile and return -1 for every input. Select `control` or `mutant` in place of `starter` to grade an individual fixture. Grading exits zero only when all cases pass.

## Behavioural mutation check

Each compiler emits Luau. Lune loads the resulting module and compares its return value against the hand-authored [case table](cases.json). For Pristine, the runner also calls the reference interpreter on every row and requires it to agree with Luau. All eight cases must pass for each control. Each mutant changes only the affordability comparison from `>=` to `>`. It must compile, then return -1 instead of 0 on exactly two rows, `exact-balance` and `empty-free`. The `one-too-high` denial must still pass.

The `verify` command requires these precise outcomes. Compiler errors, runtime errors and incomplete results fail verification. This records a behavioural failure independently of the compiler diagnostic rejection fixtures.

## Independent trials

Four independent submissions passed all eight behavioral checks on their first attempt.
