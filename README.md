# SQL Time Machine

**Catch a slow PostgreSQL query before merging a change.** Compare saved
`EXPLAIN ANALYZE` plans, set a latency budget and see which tables changed
access paths. The Rust CLI runs offline. It reads local JSON files and needs
no database credentials.

## Try a regression

Use stable Rust and Cargo. The first build fetches the dependencies unless
they are already cached.

```sh
git clone https://github.com/sysantonio/sql-time-machine.git
cd sql-time-machine
cargo test --locked
cargo install --locked --path .
sql-time-machine --before examples/before.json --after examples/after.json
```

The [before](examples/before.json) and [after](examples/after.json) plans are
synthetic. The command deliberately exits **1**.

| Evidence from the sample | Before | After |
| --- | ---: | ---: |
| Execution time | 4.0 ms | 85.5 ms |
| Shared blocks read | 13 | 4,400 |
| Access to `orders` | Index Scan | Seq Scan |
| Rows returned by the scan | 50 | 3,200 |

The second plan inserts a sort between the limit and the scan. Comparing
nodes by position would pair the old index scan with the new sort. SQL Time
Machine matches the executed scans by schema, relation and alias instead.
The new scan returned **20×** its estimated 160 rows. Check whether an index
still supports both the filter and the requested ordering, then inspect the
statistics behind that estimate.

## Verify with a live PostgreSQL instance

The [integration job](.github/workflows/test.yml) creates a disposable table with
40,000 rows in PostgreSQL 16. It captures the same lookup with and without an
index, checks the CLI exit code and asserts that the changed relation is
`orders`. The scan check stays independent of timing noise on the CI runner.

## Use your own query

Capture the same read-only query on each version in a controlled test
database. The following example assumes an existing `orders` table and your
usual `psql` connection settings. **PostgreSQL executes the statement when
you request ANALYZE.** Save each run to a separate file.

```sh
psql -XAtv ON_ERROR_STOP=1 -c \
  'EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)
   SELECT id FROM orders WHERE customer_id = 42
   ORDER BY created_at DESC LIMIT 50' > before-1.json
```

Use comparable data, parameters, settings, cache state and concurrent load.
Repeat each flag for additional runs. Both groups can have different sizes.

```sh
sql-time-machine \
  --before before-1.json --before before-2.json --before before-3.json \
  --after after-1.json --after after-2.json --after after-3.json \
  --max-percent 15 --min-ms 8 --json > comparison.json
```

Each file must contain one JSON plan, either PostgreSQL's single-element
array or the enclosed object. The root `Plan`, node types and statement
`Execution Time` are required. Keep raw plans private. They can contain
literal values. Reports omit predicates and SQL text but retain identifiers.

## Set a CI budget

The latency check fails only when the increase in median execution time
**exceeds both** `--max-percent` (default 20) and `--min-ms` (default 5).
A change from 1 ms to 3 ms passes the default budget. A change from 100 ms
to 121 ms fails. Equality passes. With a zero baseline, the absolute limit
applies and `delta_percent` is `null`.

Add `--fail-on-scan` to fail independently on an observed switch from indexed
access to a sequential scan. This rule is opt-in because a sequential scan
may be faster, especially when retrieving much of a table.

| Exit | Meaning | Output |
| --- | --- | --- |
| 0 | Within budget | Report on stdout |
| 1 | Timing or scan policy failed | Report on stdout |
| 2 | Invalid arguments, invalid plan or I/O failure | Diagnostic on stderr |

With `--json`, inspect `failed`, `timing_failed`, `delta_ms`, `delta_percent`
and `scan_changes`. The `before` and `after` objects include medians, ranges,
sample counts and the plan evidence. See [integration tests](tests/comparison.rs)
for assertions on both the JSON and process exit codes.

## Interpret the evidence

- **Sampling.** Only the time check uses both full sets of measurements. Each
  side's plan evidence comes from the lower central observation sorted by
  execution time, breaking ties by input order. `representative_input` is
  one-based. A single representative can miss intermittent plans. Medians
  alone cannot establish statistical significance.
- **Scans.** The matcher recognizes index, index-only and bitmap heap scans.
  It skips never-executed nodes, missing loop counts and mixed indexed and
  sequential access under one key. Changed aliases can prevent a match.
  Without schema names, same-named tables may be conflated. A changed
  access path does not establish that an index was dropped.
- **Buffers.** Root hit, read and temporary block counters already include
  children. Missing values remain `null`. Shared reads can be satisfied by
  the operating system cache.
- **Rows.** Compare estimated and actual rows **per loop**. A node returning
  one row in each of 100 loops can exactly match a one-row estimate.
  `row_errors` includes ratios of at least 10× in either direction, plus
  mismatches involving zero with an undefined ratio. Skipped nodes and
  missing metrics are excluded. Rounding and early termination under a
  limit can distort these numbers.

The [plan reader](src/plan.rs) extracts evidence and the [comparison
logic](src/lib.rs) applies the budget. The caller is responsible for pairing
comparable statements and protecting the files.
