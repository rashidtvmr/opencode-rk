# Branch investigation: prod/native-tui-parity (b53a492)

## Claim
Read-only investigation of `origin/prod/native-tui-parity` (b53a492198c0d453650ed1192cb4fdb2838462ba) vs local HEAD (7938791ba76645115e418928a728869b48beb73b) and origin/main (8a91a7b49a5a1c948218ad8f176d44e015530dcb).

## Scope (per task)
Packaging/install/native artifacts, manifests/SBOM, CI, frozen tests, installed E2E, controller/claims, release receipts. No edits/commits/pushes/Cargo/Nomad.

## SHAs
- HEAD (detached): 7938791ba76645115e418928a728869b48beb73b
- origin/main: 8a91a7b49a5a1c948218ad8f176d44e015530dcb (ANCESTOR of HEAD; HEAD = origin/main + 16 commits)
- origin/prod/native-tui-parity: b53a492198c0d453650ed1192cb4fdb2838462ba

## Branch diff vs HEAD — in-scope files touched
Only THREE files in-scope are modified by the branch:
1. scripts/install-oc2.sh          (-- 271 lines; stripped rollback/transaction/native/symlink/archive-validation)
2. tests/bootstrap/test_tui011_installer_security.py   (DELETED, 264 lines)
3. tests/bootstrap/test_tui011_installer_native_closure.py (DELETED, 223 lines)

Plus worklog/FIX-PACKAGING.md (docs only).
All .github/, config/, fixtures/, tools/, crates/, Cargo.toml changes: NONE in this branch diff.

## Key evidence (file:line)
- scripts/install-oc2.sh @ HEAD (7938791): full repaired impl (cleanup():65-76, rollback_install():78-101,
  on_signal()/traps:103-113, uninstall() 115-136 with native_dir/native_target + symlink rejection 119-122,
  archive tar -tzf/tar -tvzf validation 176-222, probe 227-246, identity gates --version 272-288 & --help 290-306,
  transaction_active 1/0, native_tmp/native_backup 319-365).
- Branch b53a492 install-oc2.sh: 0 occurrences of 'rollback|transaction|libopentui|native_target|symlink|MAX_ARCHIVE';
  native handling removed; identity gate only on --version (no --help gate); native library install removed.
- Tests at HEAD: test_tui011_installer_security.py blob (3 cases, all PASS at HEAD per `python3 -m unittest`);
  test_tui011_installer_native_closure.py blob (5 cases, all PASS at HEAD).
- Branch b53a492: both test files DELETED (`cat-file` path 'exists on disk, but not in b53a492'; exit 128).
- .github/workflows/ci.yml @ HEAD & branch: NO reference to tools/check_release_tdd.py or REL-002.
  (REL-002 branch worklog: test_ci_calls_release_validator is RED — missing CI caller.)
- tools/check_release_tdd.py exists at HEAD (11.8K). fixtures/release-tdd/{frozen.json,receipts,gates} present.
- tests/bootstrap/test_rel002_release_tdd.py exists at HEAD (23.2K); test_ci_calls_release_validator FAILS
  at HEAD: "planning job must contain exactly one executable release-validator invocation; found 0".

## Reusable slices
- install-oc2.sh is ALREADY the full repaired GREEN implementation at HEAD (7938791) — TUI-011 done & wired.
  Nothing to implement here; branch REGRESSES it.
- check_release_tdd.py + fixtures/release-tdd/ present and functional; REL-002 test runs; only missing CI caller.

## Test weakening
- Branch DELETES two frozen installer test files (security RED + native closure). This is test removal,
  not weakening — removes coverage of symlink rejection, native closure atomicity, temp/backup cleanup,
  and fault-injection restore. Violates immutable-test rule (AGENTS.md / docs/TDD.md).
- install-oc2.sh regressed: removes native library installation, symlink-dir refusal, archive member
  type validation, bounded payload checks, backup/rollback on signal/transaction failure.

## macOS vs Linux installed journey
- install-oc2.sh is cross-platform (detect_platform linux-x64/arm64|macos-x64/arm64, .so/.dylib suffix).
  At HEAD: real installable journey present (checksum gate, identity gates, transactional upgrade/rollback).
- Branch strips macOS/libopentui native closure entirely -> native TUI lib no longer installed on either OS.
- No actual built `oc2` binary artifact present in repo (source only); installed E2E relies on archive fixture.

## Unsigned boundary
- install-oc2.sh performs NO signing/notarization/SBOM/checksum-from-release provenance. SHA-256 is
  caller-supplied (--checksum). This is the pre-existing unsigned boundary (matches FIX-PACKAGING.md
  "no production validator / manifest / release receipt"; blocked parent gaps: rpath, cross-arch,
  SBOM/license closure, checksum provenance, signing/notarization).
- REL-002 test_ci_calls_release_validator is the gating contract for release-verifiable receipts; currently
  RED at HEAD because ci.yml lacks the caller.

## Convergence
- python3 tools/convergence_gate.py NOT in task scope (no Cargo/Nomad/builds run). Lane gate PASSED for
  unrelated lanes (gc_v2/admission_v2/execution_v2/approvals_v2/snapshot_v2/import_v2/quota_v2/retention_v2).
  test:integration_v2/test:import_v2/test:quota_v2/test:perf_modules_v2 UNRUN.
- Convergence hard boundary (CONVERGENCE.md): installed oc2 journey — branch b53a492 moves AWAY from the
  real daemon/TUI engine (no Rust/product changes here), but regresses the installer that installs it.
  The branch is TUI-render-side only; installer regression is orthogonal and damaging.

## Verdict
Branch b53a492 must NOT land as-is: deletes frozen installer tests + regresses install-oc2.sh security
(rollback, symlink refusal, native closure, archive validation). REL-002 CI caller remains RED on both
HEAD and branch. No positive packaging/CI/SBOM/makefile changes in branch. No edits made by this subagent.
