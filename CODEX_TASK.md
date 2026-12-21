# Continue this project on Jack's Windows PC

You are implementing MoleDisk, an original native Rust storage manager and
whole-drive space analyser. Review README.md and ROADMAP.md before editing.
Use the provided source as untested starting point, not production-ready code.

Work in ordered build → test → review → adapt loops:
1. Install/use Rust MSVC and Windows SDK if already approved, build release and
   run tests. Fix compilation. Capture UI screenshots and benchmark CSV.
2. Verify read-only disk inventory against Windows native providers and a
   disposable VHDX; validate FFI/ABI structures against SDK headers.
3. Profile baseline. Design and implement a read-only NTFS/MFT backend plus
   incremental USN cache with exact, documented accounting. Fuzz parsing.
   Compare with WizTree and TreeSize using matched metrics; report actual numbers.
4. Implement treemap, drilldown, instant filter, health and diagnostics.
5. Only after review, implement bounded partition operations using documented
   Windows Storage APIs and a separately elevated helper. Test destructive
   operations only on disposable VHDX or VM. Never write to actual physical disks
   as part of testing, never disable Windows security protections.
6. Iterate on performance from measured bottlenecks, profile each change,
   preserve correctness, and save a release artifact and test report.

Use Git version control, make small commits, keep the original Windows Disk
Management usable, and do not claim "fastest" without reproducible evidence.
