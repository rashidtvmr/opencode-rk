# OpenCode-RK: five-feature and co-located worktree audit
Date: 2026-10-24 (Asia/Kolkata)
Audited checkout: /Users/mymac/Projects/opencode-rk-recovery-20261005
Current branch / HEAD: main-v2 @ 1615588b79965c12c940665b20a0bc09b5df08ed
Method: read-only source/docs/Git review; no Cargo builds, live destructive commands, product changes, merges, or cleanup.

## Worktree census
- 320 registered worktrees: 170 MERGED_ANCESTOR, 149 DIVERGED, 1 CURRENT_MAIN.
- 102 existing directories: 51 MERGED_ANCESTOR, 50 DIVERGED, 1 CURRENT_MAIN.
- 218 missing-directory/prunable registrations: 119 MERGED_ANCESTOR, 99 DIVERGED.
- 11 existing directories had uncommitted changes during the snapshot.
- Complete per-worktree CSV and Markdown reports reside in this directory.
- Ancestry only: DIVERGED does not prove missing code; a historical patch may be reimplemented on main-v2. MERGED_ANCESTOR does not imply uncommitted changes or product acceptance.

## Feature 1: /cd directory switching
Docs: tasks/NATIVE-OPENCODE-PARITY-002.md NP-01; docs/bugs/bug_2026-10-22_native_ui_and_config_import.md.
Implementation: commit a5c51bd0 (2026-10-23); crates/cli/src/native_workspace.rs; crates/cli/src/tui_entry.rs around 5420; crates/cli/src/native_completion.rs; crates/server/src/lib.rs (session creation with directory); crates/sessions/src/lib.rs create_in_directory.
Observed behavior: validates /cd argument, resolves directory, creates a directory-bound session, and binds the UI to the new session. Busy request/modal prohibits switching. This is more than a display-only command.
Remaining: NP-01 and NP-05 tracked unchecked; verify exact installed binary, real tool cwd and session/project protection boundaries through a disposable two-directory test; invalid path and concurrent action semantics. Do not reimplement before proving a missing case.
Co-located candidate: no divergent branch was identified as a newer cd implementation than main-v2.

## Feature 2: background shell execution in a secure environment
Docs: FEATURES.md REQ-044, tasks/RUN-001.md, docs/SECURITY.md.
Implementation: crates/sessions/src/runner.rs exists (RunKind::Normal and RunKind::Shell, bounded slots) even though tasks/RUN-001.md labels the work NOT STARTED. crates/tools/src/shell_tool.rs has deadlines, cancellation, process group and kill-on-drop; crates/tools/src/executor.rs requires broker for the current primary shell path; crates/server/src/lib.rs wires it. This is concrete code, not just a plan.
Remaining: a concurrent shell lane is not the same as a first-class persistent background job API with job ID, status, poll, output tail, attach, cancellation, restart, and authority. The current shell tool awaits its child and returns output. Independently prove any promised job lifecycle from the installed app.
CRITICAL: crates/security/src/os_backend.rs states enforcement_linked=false, available=false and engage() fails closed; the current tools shell executes tokio::process::Command directly. Real OS/kernel process isolation is not established by the inspected shell execution path. Do not label shell as OS-sandboxed based only on policy or env_clear.
Co-located candidates: v2/shell-cancel-contract (five branch-only commits, test source), v2/shell-owned-lifetime-live (one branch-only historical fix), plan/TOOL-SHELL-REMAINING-TEST-CONFLICTS (183 branch-only, mixed legacy broker/evidence history). Modern main-v2 already has kill_on_drop and explicit process_group cancellation, so direct cherry-picking of old patches is unsafe. Compare frozen assertions and source semantics instead.

## Feature 3: native .env, secret and system file protection
Docs: FEATURES.md REQ-027, REQ-028, REQ-030, docs/SECURITY.md, SEC-001 etc.
Implementation: crates/security/src/lib.rs: is_secret_path and is_system_path; crates/security/src/sensitive.rs; crates/security/src/sysfiles.rs; crates/security/src/tool_authorize.rs; crates/tools/src/file_ops.rs hardlink tests; PermissionBroker denies protected paths even with wildcard authority.
Remaining: guarantee real process isolation or fail closed, especially shell subprocesses / symlinks / aliases / inherited FDs, and verify current supported macOS/Ubuntu policy behavior. OS sandbox enforcement is explicitly not linked in the inspected backend. A named policy file or test-only denylist is not OS isolation.
Co-located candidates: lane/PERM-POPUP (41 branch-only commits; dirty; older security sources), v2/security-lint (3 branch-only; mechanical fixes), v2/provider-auth-security-contract (3 branch-only; tests). Prefer independent behavior comparisons, not bulk merges.

## Feature 4: deny rm -rf . and rm -rf / (and variants)
Docs: FEATURES.md REQ-025, REQ-026, SEC-016, SEC-018; docs/SECURITY.md.
Implementation: crates/security/src/lib.rs: classify_destructive_argv -> classify_rm -> is_broad_delete_target; flags recursive+force with . or /, * and several forms; system directories are separately protected. crates/security/src/shell_denylist.rs adds risky-command pattern contracts.
Specific audit finding: is_broad_delete_target matches "*", "./*", ".", "..", "../", "/" and root-cwd patterns, but does not explicitly list "./". That proves a classifier-coverage gap for the alternate spelling, NOT an executed exploit of the whole tool stack. Canonicalization, symlinks, wrappers, option permutations, current cwd, nested shell strings, and destination context need fail-closed, no-side-effect integration tests. The broker treats opaque bash -c commands as human-required, not automatically as a parsed destructive argv; verify manual-only destructive guarantees cannot be defeated by blanket approval.
Do NOT test destructive commands on the host; use pure classifier tests and safe disposable fixture sandboxes.
Co-located candidates: historical TOOL-SHELL broker regression worktree and lane/PERM-POPUP may hold additional assertions; main-v2 contains more recent mandatory broker enforcement already. Audit those tests, not their bulk history.

## Feature 5: native RTK
Docs: docs/proposals/RTK-RES-01-rtk-research.md, RTK-SLICE-01/02/03, tasks/TOOL-019/020/023.md, tasks/REL-007.md. Central FEATURES.md does not currently list RTK/REQ-039 explicitly even though implementation/proposal files exist.
Implementation: crates/tools/src/rtk_core.rs, rtk_pass.rs, rtk_testfilter.rs and associated crates/tools/tests/rtk_*.rs. crates/tools/src/lib.rs exports them.
Critical gap: no caller referencing RTK filter APIs was found in actual crates/cli/src, crates/server/src, crates/agents/src or tools shell/executor production dispatch. A scan of divergent worktree HEADs likewise found no RTK callsites in these runtime entrypoints. The modules are currently reusable library functionality, NOT verified first-class shell execution integration.
Co-located candidates: v2/tools-lint and v2/tools-owned-integration-ready include RTK formatting/tool changes but no visible end-to-end RTK dispatch path. Do not mistake their divergent commits for working product RTK.
Next acceptance: route live command completion through opt-in/native RTK, preserve exit code/stderr/raw/unknown commands, support per-call and global disable, account bytes, verify actual provider-visible tool output against deterministic samples and the installed binary.

## Root causes: why documented features did not automatically finish
1. FEATURES.md is an older generated mirror of Ralph requirements/status; task statuses conflict with the filesystem (e.g. RUN-001 NOT STARTED though runner.rs exists). Its legacy accepted values are not modern installed acceptance receipts.
2. RTK remains proposal/task material and does not appear in the central FEATURES.md requirement index; having compilable isolated modules does not register the missing production dispatcher as a failing product gate.
3. docs/CONVERGENCE.md and current AGENTS.md use failure-driven integration, one writer and authoritative exact-SHA product gates; merely mentioning a feature in a document does not schedule a worker or certify end-to-end execution.
4. Historical lanes and patch receipts can be marked done for tests and module integration while their real installed journey remains unproven.
5. Multiple diverged branches contain obsolete implementations that would conflict with newer main-v2 code. A blind merge could regress security and native UX.

## Recommended action priorities
P0: Close the shell OS-isolation gap or explicitly disable any claim of secure/background shell execution until an OS-isolated backend is available and verified on supported OSes. Enforce no-effect security gates at the real caller.
P0: Freeze a comprehensive destructive-command test matrix for rm variants, cwd/path aliases, symlink and wrapper/opaque shell cases and verify real broker+effect outcomes in disposable fixtures.
P1: Wire RTK filters into the real tool output path and add installed provider-payload acceptance.
P1: Complete the background shell job lifecycle if the intended requirement is detached work rather than merely concurrent shell execution.
P1: Reconcile /cd requirements with existing implementation, verify real tool CWD and installed TUI in disposable sessions.
P1: Create a feature registry tracking documented->source wired->focused tests->installed golden journey->release accepted; generate/refresh FEATURES.md from actual current authority, not historical flags.
P2: Selectively salvage tests or minimal patches from the co-located worktrees after source and contract comparison; do not mass merge or prune.

No existing branch, workspace, app, user database or worktree metadata was modified by this audit.
