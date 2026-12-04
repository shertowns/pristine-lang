#!/bin/sh
set -eu
cd "$(dirname "$0")"
lake build
lake build Pristine.SchedulerExamples Pristine.ScopeCloseExamples
test_dir=$(mktemp -d)
trap 'rm -rf "$test_dir"' EXIT
lake env lean Audit.lean > "$test_dir/axioms.txt"
diff -u fixtures/axioms.txt "$test_dir/axioms.txt"
lake exe kernelExamples > "$test_dir/sequential.jsonl"
diff -u fixtures/sequential.jsonl "$test_dir/sequential.jsonl"
