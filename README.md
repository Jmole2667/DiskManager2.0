# DiskForge — Windows storage manager and space analyser

Formerly MoleDisk. A native Rust Windows storage utility in active development.

## Install

The installer optionally adds Analyse with DiskForge to Explorer folder and drive menus, without replacing system utilities.

Get the [latest stable Windows x64 installer](https://github.com/Jmole2667/DiskManager2.0/releases/latest).
The new installer is named `DiskForge-Setup.exe`; the identical legacy-named
asset `MoleDisk-Setup.exe` remains available so 0.1 installations can migrate
through their original automatic updater. The per-user install location and
application ID are retained; no second installation is needed. Builds are
currently unsigned, so verify the GitHub release and its SHA-256 before installing.

## Current source features (0.8)

- Native Windows disk/volume discovery and proportional partition display.
- Read-only native batched directory enumeration (FILE_ID_EXTD_DIR_INFO),
  with an explicit portable walker and fallback for unsupported providers.
- Full parent-indexed folder/file tree; logical size, known allocated bytes,
  file counts, known duplicate hardlink accounting, reparse and error counts.
- Navigable proportional treemap, virtualised largest-file and filename search,
  scan cancellation, asynchronous scanning/search.
- Local storage history for completed scans without access errors. History can
  be disabled or cleared in Settings.
- Read-only scan-engine comparison. These comparisons may be affected by the
  filesystem cache and are not evidence of world-leading performance.
- Installer, automatic stable updates and local settings.
- User-initiated full-file SHA-256 duplicate verification (no deletion).
- Read-only NVMe SMART log, device temperature and failure prediction queries.
- Experimental elevated NTFS diagnostics: USN journal checkpoint/enumeration,
  checked V2/V3 record parsing and direct MFT extent reading with validated
  geometry, update sequence fixups and mapping-pair bounds. CLI only; the MFT
  diagnostic counts records and exposes partial stream totals only for self-contained, uncompressed file metadata. Unsupported cases are counted as unknown; no complete filesystem size claim.

- Optional, versioned local index snapshots (512 MiB limit) with stale-state
  warnings, safe journal reconciliation for existing unaliased files, and a
  full-rescan requirement for unsupported changes.
- Volume-aware bounded worker pools: rotating, nonrotating and unknown devices.
- Read-only sequential and random file-level throughput and latency tests.

- Read-only volume cluster allocation heatmap (elevation may be required).
- Windows Storage provider partition resize, volume label, drive-letter changes, create-after, format and delete, with protected/ambiguous targets blocked and exact identity revalidated after explicit administrator approval.
- Separate CI-only disposable VHD validation of provider operations.

- Filename extension filters and explicit non-overwriting CSV report export.
- Opt-in running-app USN checkpoint monitor for supported volumes; marks
  the snapshot stale when changes occur. No persistent background service.
- Larger automated equal-scope performance fixture and peak working set
  reporting from the Windows CLI.
- A separate elevated helper handles typed partition requests, tested before each release on a disposable VHD.

## Important limitations

Scans, health, map and benchmarks are read-only. Partition writes are limited to healthy, mounted, unencrypted GPT NTFS data partitions on non-system disks. Create-after requires a verified contiguous free extent immediately after a selected data partition; it creates and formats only the newly allocated partition. Format and delete are permanently destructive and require an exact typed phrase plus administrator and helper confirmation. Initializing blank disks, MBR, system disks, partition moving and encrypted volumes are not supported. Back up before any change: no guaranteed rollback. No individual-file cleanup or raw disk sector writes.
The direct MFT reader is experimental and not the production size scanner.
Incremental updates currently handle only existing unaliased file data changes on a stable full-volume NTFS index with an accessible journal; namespace changes, journal gaps, unknown IDs and subfolder scans require a full rescan. There is no background service. File throughput tests use the OS cache, not raw or uncached disk benchmarks. Unknown allocation is not fabricated; known allocation counts each valid
file identity once per scan. Folder-attributed allocation is not reclaimable
space, and totals exclude skipped/inaccessible entries and filesystem metadata.
The directory walker records logical bytes only. Live scans are not snapshots.

## Automatic updates

Installed standard-user copies check the public GitHub stable release channel
on startup and every 15 minutes while running. They reject older versions,
download over HTTPS, verify the GitHub SHA-256 digest and size, and install
when idle without unsaved scan results. Pending updates can be applied in
Settings. Elevated and portable copies do not auto-update. Disable automatic
updates in Settings. There is no background service, scheduled task or account
sign-in. SHA-256 verifies the download against GitHub release metadata, not
an independently signed publisher identity.

## Build and test

Windows 10/11 x64, stable Rust MSVC toolchain and Visual Studio Build Tools.

```powershell
cargo test --release --all-targets
cargo build --release --bins
.\target\release\moledisk.exe
.\target\release\md-bench.exe index "C:\Users"
.\target\release\md-bench.exe walk "C:\Users"
.\target\release\md-bench.exe scan "C:\Users"
# Only in an elevated shell, read-only NTFS diagnostics:
.\target\release\md-bench.exe journal C:
.\target\release\md-bench.exe mft C:
.\target\release\md-bench.exe allocation C:
.\target\release\md-bench.exe plan 1 2
```

GitHub Actions tests on Windows, builds release executables and Inno Setup
installer, smoke-tests installer and uninstaller, uploads checksums and
publishes only when Cargo.toml contains a new stable version. A failed build or disposable VHD partition validation
cannot publish. The existing binary names remain internal compatibility names.

Keep scan history and indexes local; no file contents or telemetry are uploaded.
Do not use synthetic timing numbers as performance claims.
