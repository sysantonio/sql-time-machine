# Choosing a query regression budget

A quick query can still become expensive. For example, the synthetic
`orders` plans increase shared reads from 13 to 4,400 blocks. To isolate
that change, allow up to 100 ms of added latency and 1,000 extra reads.

```sh
sql-time-machine \
  --before examples/before.json --after examples/after.json \
  --min-ms 100 --max-read-blocks-increase 1000 \
  --max-temp-blocks-increase 0 --redact --json
```

The command exits **1**. The relevant report fields are shown here.

```json
{
  "schema_version": 1,
  "redacted": true,
  "delta_ms": 81.5,
  "delta_read_blocks": 4387.0,
  "delta_temp_blocks": 0.0,
  "timing_failed": false,
  "failed": true,
  "reasons": ["shared_read_increase"]
}
```

The observed scan change is still in `scan_changes`. Add `--fail-on-scan`
only if that observation should also block the change.

## Calibrate with repeated runs

1. Capture the same read-only statement twice on an unchanged build. Use
   separate files for each execution and representative parameter values.
   Control cache state, statistics, data volume and background activity.
2. Compare the two groups. Investigate the range and `mad_ms` on each side.
   Median absolute deviation is the median distance from the median time.
   A group of 9, 10 and 60 ms has a median of 10 ms and a MAD of 1 ms.
   The upper end of the range still matters.
3. Set allowances from observed variation and the workload's cost limits.
   Require enough independent captures to make the comparison useful.
   The following numbers are illustrative.

```sh
sql-time-machine \
  --before baseline/1.json --before baseline/2.json --before baseline/3.json \
  --after candidate/1.json --after candidate/2.json --after candidate/3.json \
  --min-samples 3 --max-percent 15 --min-ms 8 \
  --max-read-blocks-increase 100 --max-temp-blocks-increase 0 \
  --json --redact > comparison.json
```

The tool counts supplied files. Repeating a file does not provide new
evidence. One sample always has a MAD of zero. Neither a small MAD nor a
passing budget establishes statistical significance or identifies a cause.

## What each rule measures

| Option | Default | Policy |
| --- | --- | --- |
| `--min-samples N` | 1 | Require at least N observations on **each** side. |
| `--max-percent P`, `--min-ms M` | 20 and 5 | Fail if the median time increases by more than **both** P percent of baseline and M milliseconds. With zero baseline only the absolute limit applies. |
| `--max-read-blocks-increase N` | Disabled | Permit up to N additional median root `Shared Read Blocks`. |
| `--max-temp-blocks-increase N` | Disabled | Permit up to N additional median root `Temp Written Blocks`. |
| `--fail-on-scan` | Disabled | Block an observed switch from indexed to sequential access for a matched relation and alias in the two representative plans. |

Time and counter changes are **after minus before**. Each median is
calculated independently across all measurements on its own side. Even
sample counts can produce a half-block value. Equality passes. No child
buffer counters are added to their parent's counters. Shared reads may
come from the OS cache. Temporary writes can accompany a spill, but the
counter alone cannot identify which operator caused it.

If **any** run lacks a root counter, its group median and associated delta
are `null`. An enabled limit then blocks the comparison. Disabled limits
tolerate missing measurements. For both counters use
`EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` with summary output enabled.

The plan under each group's `plan` key is the observed lower central sample
by time, with ties resolved in input order. Its individual buffer counts
can differ from `median_shared_read` or `median_temp_written`. Review
individual runs for intermittent plan changes.

## Consume reports in CI

Use `schema_version` to check compatibility and `tool_version` to identify
the build. A valid report includes all applicable blockers in `reasons`.

| Code | What to review |
| --- | --- |
| `insufficient_samples` | Collect additional captures. |
| `timing` | Both time allowances were exceeded. |
| `shared_read_missing` or `temp_written_missing` | Recapture missing metrics before drawing a conclusion. |
| `shared_read_increase` or `temp_written_increase` | The median counter increased beyond its allowance. |
| `scan_change` | Review the matched access paths and filters in the original plans. |

Exit **0** means `failed: false` with an empty reasons list. Exit **1**
means `failed: true`, including policy failures due to insufficient evidence.
Exit **2** indicates invalid options, invalid input or I/O failure. Discard
any partial output on that path. Preserve the command's exit status when
piping a report to another process.

## Sharing and limits

`--redact` omits relation, schema and alias fields in JSON and human output.
Unrecognized node labels appear as `Other`. Object matching happens before
redaction. Timings, operation types and row counts remain visible. Treat
the original plans, command line and any retained operational data as
sensitive. Redaction does not modify the inputs.

The CLI accepts 1–256 regular files per side, 8 MiB per file, 64 MiB in
total and 8,192 plan nodes per sample. Deep nesting also depends on the JSON
parser's depth limit. Block counts and allowances are nonnegative integers
up to 4,503,599,627,370,495, preserving exact half-block medians in JSON
consumers using double precision.

Since v0.3, the CLI requires a distinct canonical path for each supplied plan, across both groups. Reusing the same file is incomplete (exit 2), not an additional measurement. This does not prove independence of copied files or equivalent workloads, and the library/WASM API does not enforce filesystem identity.
