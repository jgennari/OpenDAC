# Repository cleanup guard

Run [`./scripts/check-cleanup.sh`](../../scripts/check-cleanup.sh) for an offline check of the working copies of Git-tracked files. The [host suite](../../scripts/check.sh) and [CI formatting job](../../.github/workflows/check.yml) run it before Rust checks. Stage new files with Git to include them in a local scan.

The guard reports the path, line and rule for recognized Python scripts, interpreter calls, setup steps and dependency files, as well as retired profile, binary, build and package names. It checks active source, scripts and configuration. Historical documentation, fixture directories and vendored code are outside the scan. USB product labels, menu UI text and codec bitrates can appear in active sources.

The Nano image reader retains literal labels from saved slots. For another compatibility reader or a test that asserts rejection of a retired name, append `// cleanup-guard: allow legacy reader` or `// cleanup-guard: allow legacy rejection fixture` on the relevant line. Shell and configuration files can use `#` comments. These exceptions apply only to naming rules.

The check uses filename and line patterns. Computed command names, indirect dependencies and syntax outside the recognized forms require review. Run the fixture test with `sh scripts/tests/check-cleanup.sh`. It builds a temporary Git repository and checks accepted cases, rejected cases and unstaged edits to tracked files. It requires Git, a POSIX shell, awk and the host utilities already available to the host suite.
