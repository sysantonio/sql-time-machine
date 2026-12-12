# SQL Time Machine v0.3.0

This release strengthens the offline PostgreSQL EXPLAIN comparison engine and remains compatible with report schema v1 and the WebAssembly integration.

- Compare indexed-to-sequential access changes across every captured run, not only a representative median sample. Reports include frequency evidence.
- Reject ambiguous duplicate JSON keys, invalid timings and repeated canonical file paths in the CLI.
- Preserve redacted reports, independent time and I/O budgets and sample-count gates.
- Validate on real PostgreSQL 16, native Rust and WebAssembly; distribute tested Linux x86_64, Windows x86_64 and macOS ARM64 binaries with SHA-256 checksums.

Scan gating can block intermittent regressions that v0.2.0 did not detect. Distinct filenames do not prove independent measurements. This tool compares saved plans; it does not connect to a database or guarantee production performance. See the calibration guide and test workflow before relying on a gate.

The code's license remains unchanged. This release is not a security certification or general-availability enterprise guarantee.
