# DiskForge performance and development roadmap

Goal: one Windows disk-management tool offering very fast drive discovery,
partition management, health data and whole-drive space analysis. Measure the
performance before claiming faster than another application.

## Stage 0: compile, test, verify on Windows
- Use Windows 11 x64 native host and the CI runner. Fix compile failures before
  feature changes. Check actual ABI sizes/offsets against Windows headers on
  x64/ARM64; use checked/safe wrappers and malformed-buffer fuzz tests.
- Compare disk/partition/volume mapping against Get-Disk, Get-Partition,
  Get-Volume and Disk Management. Include GPT, MBR, no-letter volumes, SATA,
  NVMe, removable media, Storage Spaces, BitLocker, offline/read-only disks,
  USB bridges, virtual hard disks and multi-disk extents. Missing data is unknown.
- Tests must run as standard user and with read-only elevation; no real disk writes.
- Verify UI at 100%, 125%, 150%, multi-monitor; resize and rapid-refresh behaviour.
- Publish signed/reproducible binaries and lock dependencies after build validation.

## Stage 1: latency and enumeration
- Separate fast cache-backed inventory from slower device property/health queries.
- Show stale cached values marked stale until platform refresh completes.
- Query independent devices concurrently with a bounded worker budget.
- Device notifications for arrival/removal; reconcile stable identities (unique
  ID, serial/path, partition GUID and volume GUID), never rely only on disk number.
- Isolate slow device operations with per-device deadlines and asynchronous I/O
  or process isolation. Never block UI on a storage driver.
- Record launch-to-first-frame, time-to-first-disk and fully reconciled inventory,
  per-device latency, P50/P95, peak working set and idle CPU.
- Aspirational targets on Jack's Windows PC: first frame <200 ms warm;
  cached inventory <100 ms; native refresh <500 ms on typical healthy SSDs.
  Hardware, power state and OS load may prevent these targets; not measurements.

## Stage 2: high-speed native NTFS analysis
Approach: metadata-first. Use official FSCTL APIs for drive and USN volume
metadata where available. FSCTL_ENUM_USN_DATA enumerates file reference/name
records but does NOT return file lengths. Do not claim it alone is a complete
size scan. A raw MFT reader is optional, strictly read-only and can be validated
against the filesystem; do not assume the MFT is contiguous.

- Read-only direct NTFS metadata backend: explore safe sequential batched MFT
  reads, handle fragmented MFT runs, fixups, attribute lists, resident and
  nonresident streams, sparse/compressed files, file IDs and sequence numbers,
  hard links, alternate data streams. Bounds-check every byte and reject invalid
  metadata. Handle encrypted/offline volumes with safe fallback.
- For changes during the scan, reconcile with the existing USN journal;
  checkpoint journal ID and USN, detect journal reset/wrap and rescan.
  Do not create, delete or modify journals automatically.
- Accurate accounting: separate logical, allocated and unique allocated size;
  use file IDs to avoid double-counting hard links under a declared attribution
  policy. Report inaccessible files, junctions, symlinks and incomplete scans.
- Compact arena/string storage, integer file IDs, hash-based parent reconstruction,
  parallel parsing and aggregation, bounded memory; experiment with SIMD only
  where profiling proves a measurable gain.
- Tune I/O by media type (sequential on HDD, bounded parallel reads on SSD/NVMe),
  avoid unnecessary system calls and per-file allocations, no unbounded threads.
- Implement fast FindFirstFileExW/FindNextFileW LARGE_FETCH fallback for FAT/exFAT,
  network shares and unavailable raw-volume reads; dynamic directory scheduling.
- Store versioned per-volume metadata index and apply incremental USN changes;
  display cached results as stale, never present partial data as complete.
- Build directory drilldown, treemap, file extension filter, biggest files,
  duplicate candidates and export. Default to non-destructive operations.
- Bench against WizTree (allocated sizes must match), TreeSize and Explorer:
  fixed synthetic corpora of 10k, 100k, 1m and 5m files; same NTFS volume,
  privileges and exclusions, SSD/HDD; test cold/warm/changed snapshots.
  Report elapsed, files/s, peak RAM, bytes read and correctness discrepancies.
  Goal: outperform competitors where possible, never announce fastest without data.

## Stage 3: hardware metadata
- Slow SMART/NVMe requests are isolated from inventory and labelled by source.
- Temperature, lifetime writes, power-on time, wear, media errors, health,
  interface speed and partition alignment. USB bridge limitations marked.
- Read only; no firmware flashing, no secure erase, no unsafe benchmarking.

## Stage 4: full partition management (explicitly gated)
Use Windows Storage Management Provider (MSFT_Disk, MSFT_Partition,
MSFT_Volume), not hand-written partition-table sector writes. Use a separate
minimal elevated helper for approved operations, with typed request validation.
- Initially implement drive-letter changes and labels on disposable VHDX only.
- Then supported create/shrink/extend/format/delete operations via native provider.
- Re-query actual disk GUID/unique ID/serial, partition ID and geometry before
  commit; detect stale plans and fail closed. Never target by disk number alone.
- Stage a plan and show exact disk model, identity, size, affected partition,
  data loss, available capacity and consequences. Require explicit per-operation
  confirmation; no auto-delete, auto-format, or automatic "cleanup".
- Block boot/system/recovery/EFI/BitLocker and ambiguous disks by default.
  Offer Windows-native supported operations and explain limitations.
- Destructive integration tests ONLY on disposable virtual disks, never on a user's
  actual physical disk. Check backup/restore and failure interruption paths.
- No promise of rollback after format/delete; irreversible operations stay explicit.
- Verify after each step against provider and native layout; audit changes.

## Stage 5: integration
- Installer and safe association for optional launch shortcuts (e.g. own app shortcut).
- Keep built-in Disk Management available; no protected system file replacement.
- Explore integration with Windows menu entry points only after compatibility testing.
- Add optional VHD management, read-only disk diagnostics and export.

## Source references (Microsoft)
- IOCTL_DISK_GET_DRIVE_LAYOUT_EX:
  https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-ioctl_disk_get_drive_layout_ex
- Volume management control codes:
  https://learn.microsoft.com/en-us/windows/desktop/FileIO/volume-management-control-codes
- Windows Storage Management API:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/storage/windows-storage-management-api-portal
- FSCTL_ENUM_USN_DATA:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ni-ntifs-fsctl_enum_usn_data
