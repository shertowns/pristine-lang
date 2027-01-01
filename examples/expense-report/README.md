# Expense report

[Group signed cents by category](src/lib.pr) with `report` for TSV or `csv_report` for CSV. Refunds reduce the total. Malformed rows, invalid quotes and overflow return an error without a partial report. Record numbers start at one.

Run from the repository root with [r-engine](../../CONTRIBUTING.md#tool-setup) for release tests.

```sh
pristine run examples/expense-report demo
pristine test examples/expense-report --json=v1 --root-only --fail-empty
pristine test examples/expense-report --release
pristine lint examples/expense-report
pristine fuzz examples/expense-report --seed 42 --runs 10 --backend both --release
```

The demo sorts the categories alphabetically.

```text
Lunch 8.25
Train 9.99
```

Pass a quoted Pristine string in Bash or Zsh. The refund brings the total to `Ok(Books 12.50)`.

```sh
pristine run examples/expense-report report '"Books\t1500\nBooks\t-250"'
```

Quoted CSV categories can contain commas.

```sh
pristine run examples/expense-report csv_report '"\"Lunch, team\",990\nTaxi,-50"'
```

The [manifest](pristine.toml) imports `arrays` as `seq`. See the [package guide](../../std/README.md) for parsing and numeric limits.
