# Expense report

Each input row contains a category and signed cents. Use `report` for tab-separated input or `csv_report` for CSV. [The program](src/lib.pr) reads rows with a one-based record number, groups them by category and sorts the categories. Refunds reduce the total. Invalid quoting, malformed rows and overflowing subtotals produce an error and no partial report.

From the repository root, run the reference interpreter and the release build.

```sh
cargo build --locked -p pristine
target/debug/pristine run examples/expense-report demo
target/debug/pristine test examples/expense-report --json=v1 --root-only --fail-empty
target/debug/pristine test examples/expense-report --release
target/debug/pristine lint examples/expense-report
target/debug/pristine fuzz examples/expense-report --seed 42 --runs 10 --backend both --release
```

The demo prints

```text
Lunch 8.25
Train 9.99
```

Try another batch in Bash or Zsh. The CLI prints `Ok(Books 12.50)` with the signed amounts combined. Pass the input as a quoted Pristine string literal.

```sh
target/debug/pristine run examples/expense-report report '"Books\t1500\nBooks\t-250"'
```

The CSV version also accepts a quoted category containing a comma.

```sh
target/debug/pristine run examples/expense-report csv_report '"\"Lunch, team\",990\nTaxi,-50"'
```

The [manifest](pristine.toml) imports `arrays` as `seq` and pulls in `math` through `stats`. See the [package guide](../../std/README.md) for parsing, error handling and numeric limits.
