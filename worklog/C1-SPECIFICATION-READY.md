# C1 — installed default-entrypoint specification-ready candidate

- **Package:** C1 / Gemini `SPECIFICATION_READY`
- **Base:** `ddff2e6d617f2c70f60ed046f7af7636087f1d61`
- **Candidate:** pending commit (this worktree)
- **Owned paths:** `crates/cli/tests/installed_default_entrypoint.rs`, this worklog only.
- **Scope boundary:** no CLI product source, native, server, storage, provider, or lockfile edits.

## Contract assembly

The test was structurally sourced from candidate `15381e3e4d99c622201ecc89aa0b3391c5854203` (candidate blob `68735d2df1f4dd31e5c7a5768da8f0b1ee970d98`) rather than rewritten from prose. Its file-level macOS cfg was removed. The portable disposable-HOME lifecycle test remains at crate root and preserves both empty-directory and post-cleanup nonexistence assertions. The rich PTY implementation, helpers, imports, and five journeys are inside `#[cfg(target_os = "macos")] mod macos_pty`.

Preserved macOS assertions include:

1. bare no-command native route/setup markers and rejection of compatibility/manual routes;
2. unauthenticated API `401`, bearer API `200`, health, singleton backend PID reuse, and shared-daemon survival after first client exit;
3. missing-credential in-app setup, with no offline/manual instruction or secret leakage;
4. nonempty native frame, title, alternate-screen enter/restore, and no legacy fallback;
5. deterministic rerun for the same executable/revision.

The fixture uses cleared environment, explicit disposable `HOME`, `OPENCODE_RK_HOME`, data directory, loopback address, bounded output, PID/counter-derived roots, and Drop cleanup. Descriptor absence is tolerated; process cleanup treats an already-gone process (including ESRCH) as success through bounded `kill -0`/signal handling. No user database or credentials are touched.

## Shared-family disposition

The shared-73 reference family is mapped as evidence only: `15381e3e` (rich source candidate), `26da8743` (same journey implementation lineage), and formatting descendants `3fb53b00`/`5156176b`. These refs are not merged or accepted by this package. This candidate supersedes neither their Git history nor any product branches; canonical landing remains parent-controlled.

## Verification

- `rustfmt --edition 2021 crates/cli/tests/installed_default_entrypoint.rs`: passed.
- `git diff --check`: passed.
- `cargo test --manifest-path /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/C1-installed-default-entrypoint/Cargo.toml --test installed_default_entrypoint --no-run --offline --locked` with `CARGO_BUILD_JOBS=2`: passed on the installed `aarch64-apple-darwin` host; workspace emitted known 452 warnings, not treated as a gate.
- Semantic PTY journeys were not run: packaging/product fixture availability and canonical integration are parent gates.
- No cargo/rustc process was active at the one-time preflight check.

Remaining gate: parent must integrate this exact candidate and rerun the package's required product/PTY journey on the integrated SHA; this candidate is not product-accepted.
