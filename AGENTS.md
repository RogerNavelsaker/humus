# humus Agent Guide

- Implement changes in task worktrees, not `main`.
- Use `rhizome` (`92a17b9c` / `a792b7a2`) for `OutputArgs` (`--format table|json|toon`, `--robot`, `--quiet`), `Envelope`, `ExitCode`, `FileLock`, `capabilities`, `completions`, and `ui::table`.
- Verify with `CARGO_BUILD_JOBS=2 cargo test </dev/null` before opening a PR.
