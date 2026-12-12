# SQL Time Machine

[![PostgreSQL and cross-platform checks](https://github.com/sysantonio/sql-time-machine/actions/workflows/test.yml/badge.svg)](https://github.com/sysantonio/sql-time-machine/actions/workflows/test.yml)

[Try the browser edition](https://sysantonio.github.io/migration-guard/) · [Download](https://github.com/sysantonio/sql-time-machine/releases) · [Calibration guide](docs/budgets.md) · [Builds](https://github.com/sysantonio/sql-time-machine/actions/workflows/test.yml) · [Migration Guard](https://github.com/sysantonio/migration-guard)

**Catch a slow PostgreSQL query before merging a change.** Compare saved
`EXPLAIN ANALYZE` plans, set a latency budget and see which tables changed
access paths. The Rust CLI runs offline. It reads local JSON files and needs
no database credentials.

## Decide when a change should block a release

In addition to median time, version 0.2 checks the **number of measurements**, **shared blocks read** and **temporary blocks written**. Set a limit only when you have a reason to enforce it. If a required counter is missing, the report explains why the comparison cannot pass. Use `--redact` to remove schema, table and alias names from the output.

| Task | Where to start |
| --- | --- |
| Tune limits against normal variation | [Calibrate on repeated captures](docs/budgets.md#calibrate-with-repeated-runs) |
| Gate a database change in CI | [Reason codes and exit status](docs/budgets.md#consume-reports-in-ci) |
| Review a change alongside its SQL | [Companion migration checks](https://github.com/sysantonio/migration-guard) |

## Try a regression

Prebuilt ZIP archives are produced for Linux x86-64, Windows x86-64 and macOS on Apple silicon. Each archive contains the executable, the sample plans and documentation. Verify its SHA-256 against the companion checksum before extracting. The binaries are unsigned.

To build locally, use stable Rust and Cargo. The first build fetches the dependencies unless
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
literal values. By default the report retains identifiers. Use `--redact` before sharing and review remaining operational metrics.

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
| 1 | A budget failed or required evidence was unavailable | Report on stdout |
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

## v0.3: stronger evidence

Scan regression checks use every supplied plan, not just the median-time representative. When the observed baseline uses indexed-only access and any candidate run uses sequential-only access for the same relation and alias, the report includes the number of affected runs. `--fail-on-scan` blocks that regression even if the median time is unchanged. Existing mixed/ sequential baseline access and unexecuted nodes are not new regressions. Use comparable repeated workloads; this is observed evidence, not proof of causation. Duplicate JSON object keys (including escaped equivalents) are rejected. No plan is executed by this tool.

The native CLI rejects reuse of the same canonical file path within or across groups (including relative aliases and symlinks). It cannot verify capture provenance or detect all copies/hard links; independent workloads are the caller's responsibility. The library/WASM interface compares supplied values and cannot verify file identity.

See the [v0.3.0 release notes](RELEASE_NOTES_0.3.0.md) for changed comparison semantics and supported platforms. Download verified archives from the Releases page; compare the accompanying SHA-256 checksum before running a binary.

## v0.4 visual plan evidence

The JSON report includes `before.plan.tree` and `after.plan.tree`: up to 128 preorder nodes with IDs, parent IDs, allowlisted operation names, per-loop row counts and loops. `tree_truncated` indicates display truncation; the comparison still analyzes every supported node. The representative trees illustrate structure, not a proof of node equivalence or causal attribution. No relation, alias, filter or expression is included in these tree fields, even in an unredacted report. View them in the [SQL Change Review browser](https://sysantonio.github.io/migration-guard/).

## v0.5 recommendations

Reports include `recommendations` with stable codes, priority and fixed investigation guidance. They are derived from measured access changes, budget failures, sample counts, representative row-estimation errors and observed p95. The p95 is nearest-rank; tail advice requires at least 20 samples per side and does not change the median-based gate. Advice is not a generated SQL fix or evidence of causation. Validate any change in an isolated rehearsal. The redacted fields can be used by a coding agent without revealing raw plan expressions.

### v0.5.1 validation candidate

`cargo run --locked --release --example benchmark` measures parsing and comparison of 512 generated plans (65,536 nodes). CI also records peak RSS. The combined node cap is enforced by the library and during native ingestion; a larger cohort returns an error, not PASS. More than 8,192 distinct scan changes are likewise incomplete. WASM rejects duplicate/unknown request keys and out-of-range minimum sample counts. Measurements are hardware-dependent and not production guarantees.
