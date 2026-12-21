# MoleDisk — Windows storage manager + space analyser

**Early read-only prototype.** No partition writes or MFT acceleration are implemented;
there are no comparative performance measurements yet.

## Install and update

Download `MoleDisk-Setup.exe` from the [latest stable release](https://github.com/Jmole2667/DiskManager2.0/releases/latest).
The installer targets 64-bit Windows 10/11, installs per user, adds a Start
Menu shortcut, and includes an uninstaller. It does not require administrator
rights. It is not Authenticode-signed; Windows may show an unknown-publisher
warning. Verify the release and its SHA-256 before installing.

The installed standard-user copy checks the public GitHub stable release channel
on startup and every 15 minutes while running. It only accepts a newer stable
version, downloads the exact installer over HTTPS, verifies GitHub's SHA-256
asset digest and byte count, then installs and restarts when idle with no scan
results to lose. When a scan is running or results are displayed it stages the
update, offering **Install & restart** once the scan is done. It checks again next
launch if you close before updating. Automatic updates can be disabled in the
sidebar; elevated or portable copies do not update automatically. No GitHub
credentials, persistent service, or Windows scheduled task is required.

The digest verifies bytes against GitHub's release metadata, not an independent
publisher signature. The release account and workflow are trusted; protect them
with strong authentication. A failed check does not install anything.
Update installation logs are written to `%LOCALAPPDATA%\MoleDisk\update.log`.

## Release workflow

On pushes to `main` and manual dispatch, GitHub Actions tests, compiles the x64
release, builds an Inno Setup installer, smoke-tests installation/uninstallation,
and uploads the installer and SHA-256 checksum. The publish job creates a stable
release, using the version in `Cargo.toml`, only if that version has not already
been published. Pull requests build and test but cannot publish.

For a new release, increment the package version in `Cargo.toml` (e.g.
`0.1.0` to `0.1.1`), commit changes, and push to main. Existing releases are never
overwritten by this workflow. Each update reaches installed copies through the
same stable channel.

## Build and run on Windows x64
Requirements: Windows 10/11, Rust stable MSVC toolchain, Visual Studio Build
Tools with Desktop development with C++, and access to crates.io.

In PowerShell from this directory:
```powershell
.\build.ps1
.\target\release\moledisk.exe
```
If PowerShell policy does not allow scripts, use these individual commands:
```powershell
cargo test
cargo build --release
.\target\release\moledisk.exe
```
Run as a standard user first. If Windows denies read access to disk layouts,
launch as administrator **only after reviewing the source/build origin**.
Do not disable Windows security software. Missing/denied data is marked unknown.

The **Windows build and release** workflow builds and tests on a Windows runner.

## What's included
- GPU-rendered egui desktop UI, dark palette, original layout, virtualised scan list.
- Background native Windows discovery: physical drives via QueryDosDevice,
  all volume GUIDs via FindFirstVolume/FindNextVolume, volume mount paths, capacity,
  drive extent relationships, read-only physical disk partition IOCTLs.
- Known GPT/MBR partitions render proportional to disk capacity; unknown maps
  are never labelled unallocated. Layout and extents use checked parsers of the
  Windows x64/ARM64 ABI. No partition, format, drive-letter or disk-write operations.
- Background baseline space scan: parallel root-level jobs, streaming nested
  directory iterators, cached Windows directory-entry metadata where available,
  batched progress counters, cancellation, no following reparse points.
- Scan summaries report **logical file sizes** only; hard links can be counted
  more than once, compressed/sparse/cloud files differ from allocated size, and
  access errors and reparse-point skips mean totals can be incomplete.
- Headless benchmark executable for inventory and directory scanning.
- Synthetic fixture parser tests and a small filesystem scan unit test.
- Native calls can wait on a failing/removable drive; UI remains responsive, but
  a refresh is not yet independently cancellable per device.

## Benchmark (baseline)
Use a normal PowerShell console and run these commands (release builds only):
```powershell
.\target\release\md-bench.exe inventory
.\target\release\md-bench.exe scan "C:\Users"
```
Outputs CSV timings/counters. Test on disposable folders first. Capture cold and
warm runs on the same machine, volume, directory and permission level. Comparing
logical-size walker results to WizTree allocated-size totals is not valid.
