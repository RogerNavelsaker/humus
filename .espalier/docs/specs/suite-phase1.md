# Humus Phase 1 provenance, stats, and local lock migration

Implement and verify Humus Phase 1 provenance and integrity audit (#2), suite output stats (#5), and secure local lock migration, preserving existing stored records and Turso-disabled dependency behavior.

## Pinned coordination references

- Home PR #27 at its pinned revision: https://github.com/RogerNavelsaker/home/commit/e7e96af220b406279a1c0c968d5a28e836cbb476
- Home implementation spec at `e7e96af220b406279a1c0c968d5a28e836cbb476`: https://github.com/RogerNavelsaker/home/blob/e7e96af220b406279a1c0c968d5a28e836cbb476/docs/plans/suite-phase1-spec.md
- Home Espalier records (`suite-phase1`, `suite-phase1-rollout`) at that same commit: https://github.com/RogerNavelsaker/home/blob/e7e96af220b406279a1c0c968d5a28e836cbb476/.espalier/specs.jsonl and https://github.com/RogerNavelsaker/home/blob/e7e96af220b406279a1c0c968d5a28e836cbb476/.espalier/plans.jsonl
- Home coordinator seeds `main-2b7200` and `main-55b710` at that same commit: https://github.com/RogerNavelsaker/home/blob/e7e96af220b406279a1c0c968d5a28e836cbb476/.seeds/issues.jsonl

`main-55b710` is a Home coordinator seed ID, not a Git revision. Its actual merged Rhizome revision is a separate 40-hex SHA that remains pending until the coordinator seed records it. Candidate Rhizome revisions are for local development only. Before source verification, pin `Cargo.toml` to the actual SHA, update `Cargo.lock`, and verify with `cargo metadata --locked` that the locked Rhizome source resolves to the same exact SHA. Preserve existing stored Humus records and the `default-features = false` non-Turso runtime; non-Turso `doctor` remains available with `index_fresh: false` and `schema_version: null`.

Lock acceptance follows the Home contract: canonicalize the effective Humus data directory and explicit `--repo-root` / `--humus-root` paths at entry when present. `doctor` probes `doctor.probe` under the canonicalized state locks directory using an Exclusive symlink-safe lock, reports probe failures, and removes the probe file after probing.
