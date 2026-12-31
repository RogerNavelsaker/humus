# Humus Phase 1 local rollout

Deliver Humus provenance/audit, stats, and symlink-safe lock migration; then verify the exact merged Rhizome revision in Cargo.toml and Cargo.lock before handing verified source to nixpkg-humus.

1. Implement Humus #2 provenance and deterministic audit per the Home spec pinned at `e7e96af220b406279a1c0c968d5a28e836cbb476`, preserving existing note/frontmatter records.
2. Implement Humus #5 stats against shared Rhizome output contracts; use candidate Rhizome only for local development.
3. Migrate Humus locks to `acquire_nofollow` with 5-second timeout mapping. Canonicalize the effective Humus data directory and explicit provenance roots at entry. Make `doctor` probe `locks/doctor.probe` through Exclusive `acquire_nofollow`, remove the probe afterward, and preserve the `default-features = false` non-Turso runtime.
4. Wait for coordinator seed `main-55b710` to record the separate actual merged 40-hex Rhizome SHA. Update the `Cargo.toml` revision, regenerate/update `Cargo.lock`, verify `cargo metadata --locked` resolves the same exact SHA, and record the Humus source commit.
5. Hand the verified Humus source commit, actual Rhizome SHA, and manifest/lockfile verification evidence to `nixpkg-humus`. The package lane starts only after verified source and the shared pin.
6. Restore `doCheck` in `nixpkg-humus`; record package revision, `cargoHash`, lock changes, Nix command/result, and channel evidence.
