# DiskForge development stages

Goal: a correctness-first, fast Windows storage utility, with actual measured
comparisons to current tools, not marketing claims. Never use a real personal
disk for destructive tests.

| Stage | Implemented / next | Gates |
|---|---|---|
| 0.1 | Read-only baseline, release pipeline, verified-download updater | CI tests, installer smoke |
| 0.2 | Rebrand, batched directory engine, tree index, search, treemap, history and scan comparison | Parser bounds, nested totals, native hardlinks, history roundtrip, real Windows installer |
| 0.3 | Implemented source: experimental read-only direct MFT/USN diagnostics, parser validation, health and verified duplicates | Independent fixtures, synthetic/corrupt records, no raw device writes |
| 0.4 | Local persisted index, conservative journal reconciliation, adaptive workers, read-only file benchmark, cache controls | Reconciliation testing, invalidation, privacy |
| 0.5 | Physical allocation map, partition operation planning, benchmark optimisation | Cold/warm equal-scope comparisons, ETW profiling |
| 0.6 | Extension filtering, CSV export, live journal staleness monitor, isolated typed operation helper, bigger benchmarks | Supported/unsupported reporting |
| 0.7 | Resize, volume label and drive letter via validated elevated Windows Storage provider helper | Explicit preview, protected volumes blocked, fresh disk identity revalidation, destructive tests only on disposable VHDX; no blind raw writes |

| 0.8 | Create-after, format/delete with exact destructive confirmation, optional Explorer integration | Mandatory isolated VHD validation of all six operations, fixture file preservation |

Future stages are not delivered just because they appear here. Partition operations are available only after the disposable VHD gate passes; all scanning stays read-only. Use an
optional narrow elevated helper rather than an always-privileged GUI. Preserve
backward compatibility for the updater and never downgrade or replace a
published release.
