# Evidence snapshot — 2026-12-19 (pre-deletion preservation)

Local repositories `/Users/mymac/Projects/opencode-rk`,
`/Users/mymac/Projects/opencode-rk-recovery-20261005` and
`/Users/mymac/Projects/opencode-rk-recovery-lanes` were deleted after this
snapshot. This branch preserves the small, irreplaceable artifacts.

## Contents

- `release-artifact-3c549bfa/` — verified release artifact:
  `install/bin/oc2` (sha256 `8ec92ea24944bd25...`), `install/lib/libopentui.dylib`,
  `build.json`, `oc2-macos-arm64.tar.gz`, `phase1-judge.json` (2026-12-03 run
  proving `native_interactive_pty` / `native_paste_reset_installed` were red at
  base `3c549bfa`), judge-evidence dirs.
- `candidate-product-20261208/` — the 3 uncommitted product fixes:
  `product-fixes.patch` (187 lines, sha256 `2224ee478b0d...`),
  `candidate-sha.txt` -> commit `6e386b4a0e5c5372ff107e5c7a4e2ef89d73707e`
  (parent `fa21904b`, also pushed as `archive/product-candidate-6e386b4a`).
- `transition-receipts-20261208/` — independent reviewer receipts
  (security + test) for capability `bootstrap-repair-8f6d55858630589b`
  (hook observer widening + validator fix, landed `b4272abb`) and
  `observer-correction-f3b50f718e63288a` (corrected Ctrl-C fixtures, landed
  `fa21904b`).
- `recovery-state-capability-archive/`, `recovery-state-*-receipts-*` —
  capability/receipt provenance JSONs for earlier transitions.
- `recovery-state-policy.json` — hash pins only (no capability token).

## Deliberately excluded

- `canonical-write.token` (live capability secret).
- Bulk evidence piles: `.git/recovery-evidence` (13 G of process logs) and
  `.git/delivery-state/workspaces` (18 G, 122 managed-workspace checkouts —
  derivable from pushed branches).
- Build caches (`target/`, `node_modules`, `.next`, `.gradle`, `Pods`) —
  all reproducible.
