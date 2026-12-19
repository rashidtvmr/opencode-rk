# Detailed description of every registered OpenCode-RK worktree

Snapshot source: opencode-rk-all-worktrees-2026-10-24.csv; Git HEAD from main-v2 in canonical recovery checkout.
All worktrees: **320**; ancestry: **{'DIVERGED': 149, 'MERGED_ANCESTOR': 170, 'CURRENT_MAIN': 1}**.

These are forensic Git records, not completion claims. The last three commit subjects and recent changed files explain likely purpose; old detached entries may be merge snapshots or historical frozen evidence.
Merge status is commit ancestry ONLY. A diverged tip can contain duplicate, superseded or separately reimplemented changes. NEVER mass-merge or prune these records without comparing source and preserving user work.

## Existing worktrees

### 001 — lane/PERM-POPUP
- **Path:** /Users/mymac/Projects/opencode-rk
- **Git:** HEAD 59a51346d76a64bcccef430589e2842ba05dab45 | committed 2026-10-21T22:36:33+05:30 | DIVERGED | main-only 765 | branch-only 41
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name lane/PERM-POPUP; latest commit focuses on: PERM: accessible approval popup with always-allow + /permission command
- **Recently changed paths at tip:** crates/cli/Cargo.toml, crates/cli/src/chat.rs, crates/cli/src/main.rs, crates/cli/src/native_approvals.rs
- **Recent commit history:**
  - 59a51346 2026-10-21 PERM: accessible approval popup with always-allow + /permission command
  - 6c2b725d 2026-09-28 docs: rewrite README around oc2 features, trajectory, blockers; fix USER_GUIDE stale refs
  - 96087d1d 2026-09-26 WIP: local agent-loop changes + phase1 plan docs
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 220 — integration/APP-001-FILE0600-SETUP-BASE-W1
- **Path:** /Users/mymac/Projects/integration-APP-001-FILE0600-SETUP-BASE-W1
- **Git:** HEAD 106524114decd58854fad737b5f322638739bb1c | committed 2026-09-27T19:56:45-07:00 | DIVERGED | main-only 763 | branch-only 131
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name integration/APP-001-FILE0600-SETUP-BASE-W1; latest commit focuses on: APP-001-FILE0600-SETUP-BASE-W1: assemble reviewed setup base
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/APP-001-FILE0600-SETUP-BASE-W1.md
- **Recent commit history:**
  - 10652411 2026-09-27 APP-001-FILE0600-SETUP-BASE-W1: assemble reviewed setup base
  - d59c0d17 2026-09-27 prewire/APP-001-CLI-PROVIDERS-CLEAN-W1: cli depends on opencode-rk-providers path dep - clean reapply of e068f0b on f22e0e8; verify-project ok, no cycle, lane files single commit
  - 045e7b7d 2026-09-26 test(cli): freeze APP-001-FILE0600-RED Atomic File0600 contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 221 — lane/bridge-parity
- **Path:** /Users/mymac/Projects/opencode-rk-bridge
- **Git:** HEAD 4c6f2d89f8c5f0bbc3031ec167688a3f104d1968 | committed 2026-09-23T05:03:25-07:00 | DIVERGED | main-only 765 | branch-only 40
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name lane/bridge-parity; latest commit focuses on: BRG wave2: 20/20 gate PASS — KEYS/STDIN/BUFFER/TEXTBUF/ZIGDECL/GOLDEN landed, 215 standalone tests green
- **Recently changed paths at tip:** crates/opentui-bridge/src/buffer.rs, crates/opentui-bridge/src/input.rs, crates/opentui-bridge/src/stdin_parser.rs, crates/opentui-bridge/src/text.rs
- **Recent commit history:**
  - 4c6f2d89 2026-09-23 BRG wave2: 20/20 gate PASS — KEYS/STDIN/BUFFER/TEXTBUF/ZIGDECL/GOLDEN landed, 215 standalone tests green
  - a9b0ad48 2026-09-23 BRG wave1: 13/20 lanes GREEN verified (ffi/runtime/types/mouse/tree/frame/feed/terminal/widgets/post/clipboard/layout/zigdecl/abi) — standalone rustc suites 157 tests pass; buffer/input/text left unstaged (incomplete lanes)
  - aadec4fc 2026-09-22 BASE-004: replace socket FNV digest with SHA-256
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 222 — lane/PHASE1-convergence
- **Path:** /Users/mymac/Projects/opencode-rk-convergence
- **Git:** HEAD e57d1d37b6050f217609c2c994bb9f9948841388 | committed 2026-09-22T23:12:46-07:00 | DIVERGED | main-only 765 | branch-only 72
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name lane/PHASE1-convergence; latest commit focuses on: DISC-003: PHASE1 convergence audit - 54 findings classified, marked blocked
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/DISC-003-PHASE1-CONVERGENCE.md
- **Recent commit history:**
  - e57d1d37 2026-09-22 DISC-003: PHASE1 convergence audit - 54 findings classified, marked blocked
  - 732c0465 2026-09-22 WEB-009: disconnect cancellation via pinned ShellTool future
  - 9ded2b90 2026-09-22 TOOL-012: add startup readiness handshake
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 223 — lane/PHASE1-convergence-review
- **Path:** /Users/mymac/Projects/opencode-rk-convergence-review
- **Git:** HEAD 00e2c26d2c4e1a95480afbc051ba08e7b2a231e6 | committed 2026-09-23T01:26:26-07:00 | DIVERGED | main-only 765 | branch-only 75
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name lane/PHASE1-convergence-review; latest commit focuses on: DISC-003: propose exact authority remap
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/DISC-003-AUTHORITY-REMAP-PROPOSAL.md
- **Recent commit history:**
  - 00e2c26d 2026-09-23 DISC-003: propose exact authority remap
  - 9c4fb6b3 2026-09-23 DISC-003: correct convergence audit evidence
  - b3292672 2026-09-23 DISC-003: PHASE1 convergence review - 53 findings enumerated, blocked
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 224 — DETACHED
- **Path:** /Users/mymac/Projects/opencode-rk-main-v2
- **Git:** HEAD 7256f93d1ccacdb0d9d878b0824239d2c1a48001 | committed 2026-10-05T03:34:20+05:30 | MERGED_ANCESTOR | main-only 73 | branch-only 0
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: test(storage): use issued generation in perf fixture
- **Recently changed paths at tip:** crates/storage/tests/perf_modules_v2.rs
- **Recent commit history:**
  - 7256f93d 2026-10-05 test(storage): use issued generation in perf fixture
  - 398b4414 2026-10-05 fix(storage): enforce current execution generation
  - 9054ef38 2026-10-05 test(storage): salvage execution generation RED
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.

### 225 — planning/phase1-six-waves
- **Path:** /Users/mymac/Projects/opencode-rk-phase1-plan
- **Git:** HEAD 8a91a7b49a5a1c948218ad8f176d44e015530dcb | committed 2026-09-21T14:18:58+05:30 | MERGED_ANCESTOR | main-only 763 | branch-only 0
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name planning/phase1-six-waves; latest commit focuses on: Complete-app wave 21-Sep: 27 verify lanes (20 GREEN completed + 11 diagnosed blocked), 3 integrator mod prewires, WEB-HINT + WEB-CANVAS artifacts landed — server lib 205/205, agents lib 34/34, tools lib 111/111 green, zero test edits
- **Recently changed paths at tip:** crates/agents/src/lib.rs, crates/server/src/lib.rs, tasks/completion/claims.json, web/src/components/composer-effort.test.tsx
- **Recent commit history:**
  - 8a91a7b4 2026-09-21 Complete-app wave 21-Sep: 27 verify lanes (20 GREEN completed + 11 diagnosed blocked), 3 integrator mod prewires, WEB-HINT + WEB-CANVAS artifacts landed — server lib 205/205, agents lib 34/34, tools lib 111/111 green, zero test edits
  - 767a86a8 2026-09-21 FIX lanes: CI-approval, logrotate bounds, shell paint, rules accessors, session snapshot, sqlite gate, packaging gate, mcp_config (WIP: STREAM/MCP blocked)
  - c3a24044 2026-09-20 FIX-TIMELINE: anchor-frozen page window 11/11 + shell 9/9 GREEN
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.

### 226 — main
- **Path:** /Users/mymac/Projects/opencode-rk-phase1-restored
- **Git:** HEAD 62f7eb1ba1b744604762cd022118390784be8d41 | committed 2026-09-20T19:00:42+05:30 | MERGED_ANCESTOR | main-only 766 | branch-only 0
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name main; latest commit focuses on: WIP: local review + lane scratch (unverified, do not accept)
- **Recently changed paths at tip:** REVIEW_ITERATION_2.md, crates/cli/src/ci_run.rs, crates/cli/src/tui_entry.rs, crates/cli/tests/native_daemon_flow.rs
- **Recent commit history:**
  - 62f7eb1b 2026-09-20 WIP: local review + lane scratch (unverified, do not accept)
  - cb3887d2 2026-09-20 PAR-010: differential gate 5/5 GREEN, evidence bumped, certified false honest
  - 1f7640ad 2026-09-20 feat(tools): git lane behind permission broker (DISC-110)
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.

### 227 — DETACHED
- **Path:** /Users/mymac/Projects/opencode-rk-phase1-review
- **Git:** HEAD 767a86a84376a69b2814ea959bb2c94831783768 | committed 2026-09-21T11:38:24+05:30 | MERGED_ANCESTOR | main-only 764 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name DETACHED; latest commit focuses on: FIX lanes: CI-approval, logrotate bounds, shell paint, rules accessors, session snapshot, sqlite gate, packaging gate, mcp_config (WIP: STREAM/MCP blocked)
- **Recently changed paths at tip:** crates/cli/src/ci_run.rs, crates/cli/src/diagnostics.rs, crates/cli/src/native_shell.rs, crates/server/src/rules_globs.rs
- **Recent commit history:**
  - 767a86a8 2026-09-21 FIX lanes: CI-approval, logrotate bounds, shell paint, rules accessors, session snapshot, sqlite gate, packaging gate, mcp_config (WIP: STREAM/MCP blocked)
  - c3a24044 2026-09-20 FIX-TIMELINE: anchor-frozen page window 11/11 + shell 9/9 GREEN
  - 62f7eb1b 2026-09-20 WIP: local review + lane scratch (unverified, do not accept)

### 228 — lane/PROV-023-catalog
- **Path:** /Users/mymac/Projects/opencode-rk-prov023
- **Git:** HEAD 3a271c473741d906f6cb9b123fed223936a672a7 | committed 2026-09-23T01:20:59-07:00 | DIVERGED | main-only 765 | branch-only 74
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name lane/PROV-023-catalog; latest commit focuses on: PROV-023: block unwired catalog consumer
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/PROV-023-CATALOG-REVIEW.md
- **Recent commit history:**
  - 3a271c47 2026-09-23 PROV-023: block unwired catalog consumer
  - 163f3039 2026-09-23 PROV-023: add provider catalog RED contract
  - dd7670dc 2026-09-22 WEB-009: record disconnect test race
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 229 — lane/PROV-024-fixtures
- **Path:** /Users/mymac/Projects/opencode-rk-prov024
- **Git:** HEAD 1dcc0c884dfe6ed3d73bd0412036d79b2b77943e | committed 2026-09-23T01:18:44-07:00 | DIVERGED | main-only 765 | branch-only 73
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name lane/PROV-024-fixtures; latest commit focuses on: PROV-024: add provider fixture contract RED
- **Recently changed paths at tip:** tasks/completion/claims.json, tests/bootstrap/test_prov024_provider_contracts.py, worklog/PROV-024-FIXTURE-RED.md
- **Recent commit history:**
  - 1dcc0c88 2026-09-23 PROV-024: add provider fixture contract RED
  - dd7670dc 2026-09-22 WEB-009: record disconnect test race
  - 732c0465 2026-09-22 WEB-009: disconnect cancellation via pinned ShellTool future
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 230 — main-v2
- **Path:** /Users/mymac/Projects/opencode-rk-recovery-20261005
- **Git:** HEAD 1615588b79965c12c940665b20a0bc09b5df08ed | committed 2026-10-24T10:00:49+05:30 | CURRENT_MAIN | main-only 0 | branch-only 0
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name main-v2; latest commit focuses on: fix(tui): align Home border fills and composer paint bounds
- **Recently changed paths at tip:** crates/cli/src/native_view.rs, crates/cli/src/tui_entry.rs
- **Recent commit history:**
  - 1615588b 2026-10-24 fix(tui): align Home border fills and composer paint bounds
  - 29a3711f 2026-10-24 test(native): repair installed observers and fixture cleanup
  - 26de4961 2026-10-24 fix(cli): show selected child failure before retry
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.

### 231 — recovery/core
- **Path:** /Users/mymac/Projects/opencode-rk-recovery-lanes/core
- **Git:** HEAD 74e521017bafc181b9ebfc32f3f255472bec60b3 | committed 2026-10-21T15:36:26+05:30 | MERGED_ANCESTOR | main-only 43 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name recovery/core; latest commit focuses on: fix(tui): accept macOS state aliases without following caller symlinks
- **Recently changed paths at tip:** crates/cli/src/native_ui_preferences.rs, crates/cli/tests/native_state_platform_alias.rs
- **Recent commit history:**
  - 74e52101 2026-10-21 fix(tui): accept macOS state aliases without following caller symlinks
  - c29e2fb9 2026-10-21 fix(tui): apply native appearance and coalesce reasoning by turn identity
  - 0292acd5 2026-10-21 fix(runtime): execute native tools with inode-checked effects and owned shell lifetime

### 232 — recovery/platform
- **Path:** /Users/mymac/Projects/opencode-rk-recovery-lanes/platform
- **Git:** HEAD 74e521017bafc181b9ebfc32f3f255472bec60b3 | committed 2026-10-21T15:36:26+05:30 | MERGED_ANCESTOR | main-only 43 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name recovery/platform; latest commit focuses on: fix(tui): accept macOS state aliases without following caller symlinks
- **Recently changed paths at tip:** crates/cli/src/native_ui_preferences.rs, crates/cli/tests/native_state_platform_alias.rs
- **Recent commit history:**
  - 74e52101 2026-10-21 fix(tui): accept macOS state aliases without following caller symlinks
  - c29e2fb9 2026-10-21 fix(tui): apply native appearance and coalesce reasoning by turn identity
  - 0292acd5 2026-10-21 fix(runtime): execute native tools with inode-checked effects and owned shell lifetime

### 233 — recovery/runtime
- **Path:** /Users/mymac/Projects/opencode-rk-recovery-lanes/runtime
- **Git:** HEAD 0292acd5fb36d2f7cdd52e9ea4774d30fa36c521 | committed 2026-10-21T14:11:11+05:30 | MERGED_ANCESTOR | main-only 45 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name recovery/runtime; latest commit focuses on: fix(runtime): execute native tools with inode-checked effects and owned shell lifetime
- **Recently changed paths at tip:** crates/security/src/lib.rs, crates/server/src/lib.rs, crates/server/src/run_owner.rs, crates/server/tests/agent_loop_turns.rs
- **Recent commit history:**
  - 0292acd5 2026-10-21 fix(runtime): execute native tools with inode-checked effects and owned shell lifetime
  - e56ed54a 2026-10-21 fix(providers): validate terminal buffered results before tool execution
  - 5dea9dca 2026-10-21 fix(native): isolate search focus and preserve sends with owned event journals

### 234 — recovery/ui
- **Path:** /Users/mymac/Projects/opencode-rk-recovery-lanes/ui
- **Git:** HEAD c29e2fb9b8b9708de78994e84a796af3ed20ef31 | committed 2026-10-21T15:01:45+05:30 | MERGED_ANCESTOR | main-only 44 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name recovery/ui; latest commit focuses on: fix(tui): apply native appearance and coalesce reasoning by turn identity
- **Recently changed paths at tip:** crates/cli/docs/BOX_APPEARANCE.md, crates/cli/src/main.rs, crates/cli/src/native_appearance.rs, crates/cli/src/native_box_style.rs
- **Recent commit history:**
  - c29e2fb9 2026-10-21 fix(tui): apply native appearance and coalesce reasoning by turn identity
  - 0292acd5 2026-10-21 fix(runtime): execute native tools with inode-checked effects and owned shell lifetime
  - e56ed54a 2026-10-21 fix(providers): validate terminal buffered results before tool execution

### 235 — lane/REL-002-phase1
- **Path:** /Users/mymac/Projects/opencode-rk-rel002
- **Git:** HEAD aad73f0032dbfb997f665cc7f509fa354ce0af7f | committed 2026-09-23T01:07:37-07:00 | DIVERGED | main-only 765 | branch-only 75
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name lane/REL-002-phase1; latest commit focuses on: REL-002: record strong RED freeze hash
- **Recently changed paths at tip:** worklog/REL-002-STRONG-RED.md
- **Recent commit history:**
  - aad73f00 2026-09-23 REL-002: record strong RED freeze hash
  - 27516eb3 2026-09-23 REL-002: strengthen CI release RED contract
  - aafec3aa 2026-09-22 REL-002: block RED review pending CI contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 236 — lane/SESS-008-contract
- **Path:** /Users/mymac/Projects/opencode-rk-sess008
- **Git:** HEAD 38569366021bd00cdcc79c284fcb7e7f270c149f | committed 2026-09-23T01:08:02-07:00 | DIVERGED | main-only 765 | branch-only 74
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name lane/SESS-008-contract; latest commit focuses on: SESS-008: block redundant cache caller audit
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/SESS-008-CALLER-REVIEW.md
- **Recent commit history:**
  - 38569366 2026-09-23 SESS-008: block redundant cache caller audit
  - da34ba8f 2026-09-23 SESS-008: authorized save.clone() test correction + blocker
  - 26d1bfb5 2026-09-23 SESS-008: correct compact contract test
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 237 — plan/TOOL-SHELL-REMAINING-TEST-CONFLICTS
- **Path:** /Users/mymac/Projects/opencode-rk-tool-shell-conflicts-v3
- **Git:** HEAD 45095aecf32c0ecacd3e84c45556f0923f14652d | committed 2026-09-24T04:58:24-07:00 | DIVERGED | main-only 763 | branch-only 183
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name plan/TOOL-SHELL-REMAINING-TEST-CONFLICTS; latest commit focuses on: TOOL-SHELL-REMAINING-TEST-CONFLICTS: classify disc103_t05 stale plus Immediate-loss, disc111_t04 valid-env; frozen ef56f63a unchanged
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/TOOL-SHELL-REMAINING-TEST-CONFLICTS.md
- **Recent commit history:**
  - 45095aec 2026-09-24 TOOL-SHELL-REMAINING-TEST-CONFLICTS: classify disc103_t05 stale plus Immediate-loss, disc111_t04 valid-env; frozen ef56f63a unchanged
  - b66ee388 2026-09-24 TOOL-SHELL-BROKER-REGISTRY-GREEN: deny shell at registry before permit/spawn/store
  - ed4164db 2026-09-24 TOOL-SHELL-BROKER-EXECUTOR-GREEN: gate shell execution by broker
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 238 — lane/TUI-013-corrected
- **Path:** /Users/mymac/Projects/opencode-rk-TUI-013-corrected
- **Git:** HEAD b3f2c30438b8fce288bcce9db23e4a3374198306 | committed 2026-09-29T08:54:31+05:30 | DIVERGED | main-only 705 | branch-only 1
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name lane/TUI-013-corrected; latest commit focuses on: TUI-013: implement corrected native renderer lifecycle
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/TUI-013.md
- **Recent commit history:**
  - b3f2c304 2026-09-29 TUI-013: implement corrected native renderer lifecycle
  - cacad26a 2026-09-29 record controller blocked RED fences
  - d8d4cc9e 2026-09-29 prepare all frozen RED test integration base
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 239 — lane/TUI-011-prod
- **Path:** /Users/mymac/Projects/opencode-rk-tui011
- **Git:** HEAD 606a820ec094022066008437f297b3e63bcdda7a | committed 2026-09-23T01:55:56-07:00 | DIVERGED | main-only 765 | branch-only 77
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name lane/TUI-011-prod; latest commit focuses on: TUI-011: preserve rollback backups during cleanup
- **Recently changed paths at tip:** scripts/install-oc2.sh, tasks/completion/claims.json, worklog/TUI-011-INSTALLER-SECURITY-IMPL.md
- **Recent commit history:**
  - 606a820e 2026-09-23 TUI-011: preserve rollback backups during cleanup
  - 48f95fb1 2026-09-23 TUI-011: harden installer destinations and cleanup
  - 9251cafb 2026-09-23 test(TUI-011): freeze installer security RED
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 240 — lane/UI-014-e2e
- **Path:** /Users/mymac/Projects/opencode-rk-ui014
- **Git:** HEAD f0dbf6a4c68ce696bba59bfcc35dcc7cde0f476e | committed 2026-09-23T02:19:51-07:00 | DIVERGED | main-only 765 | branch-only 73
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name lane/UI-014-e2e; latest commit focuses on: UI-014: record executable boundary blocker
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/UI-014-BEHAVIORAL-BOUNDARY.md
- **Recent commit history:**
  - f0dbf6a4 2026-09-23 UI-014: record executable boundary blocker
  - 6be9c14d 2026-09-22 UI-014: reject source-text RED
  - f4b15efc 2026-09-22 UI-014: add native caller RED audit
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 241 — v2/agent-loop-contract-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-agent-loop-contract-current
- **Git:** HEAD 17d780ff5aa06ed4710e6927d3e799683fdc6966 | committed 2026-10-01T10:18:30+05:30 | MERGED_ANCESTOR | main-only 560 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name v2/agent-loop-contract-current; latest commit focuses on: test(server): preserve agent loop text across tool round
- **Recently changed paths at tip:** crates/server/tests/agent_loop_turns.rs, worklog/V2-AGENT-LOOP-CONTRACT.md
- **Recent commit history:**
  - 17d780ff 2026-10-01 test(server): preserve agent loop text across tool round
  - 96edb1b1 2026-10-01 docs: accept owned CI mode and foundation regressions
  - 6a71db38 2026-10-01 chore(foundation): resolve mechanical clippy warnings

### 242 — v2/agents-library-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-agents-library-current
- **Git:** HEAD 72e5aa499b124937ed8e193ca0f0d2d9689b5122 | committed 2026-10-01T08:50:08+05:30 | MERGED_ANCESTOR | main-only 569 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name v2/agents-library-current; latest commit focuses on: fix(agents): resolve mechanical clippy diagnostics
- **Recently changed paths at tip:** crates/agents/src/context.rs, crates/agents/src/ultra_codegen.rs, crates/agents/src/workflow_schema.rs, worklog/V2-AGENTS-LIB-LINT.md
- **Recent commit history:**
  - 72e5aa49 2026-10-01 fix(agents): resolve mechanical clippy diagnostics
  - af3c8ca1 2026-10-01 docs: accept exact authenticated CI fixture regression gate
  - 8563c4d6 2026-10-01 style(cli): format non-streaming fixture match expression

### 243 — v2/approval-expiry-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-approval-expiry-contract
- **Git:** HEAD 8178d0b24b4691e467baad2fd6ca098c1a74c6a5 | committed 2026-10-01T03:11:29+05:30 | DIVERGED | main-only 610 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/approval-expiry-contract; latest commit focuses on: test: require real approval expiry timestamps
- **Recently changed paths at tip:** crates/storage/tests/app012_approval_retention_red.rs, worklog/V2-APPROVAL-EXPIRY-CONTRACT.md
- **Recent commit history:**
  - 8178d0b2 2026-10-01 test: require real approval expiry timestamps
  - 5e9d1f13 2026-10-01 test: freeze approval expiry and retention contract
  - 3412be67 2026-10-01 docs: accept security lint gate from actual integrated logs
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 244 — v2/approval-expiry-live
- **Path:** /Users/mymac/Projects/opencode-rk-v2-approval-expiry-live
- **Git:** HEAD 6ab4dfb7fe3d02426ef3778435b4e3c31cd27011 | committed 2026-10-01T03:36:14+05:30 | DIVERGED | main-only 607 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name v2/approval-expiry-live; latest commit focuses on: docs: move approval expiry handoff into granted worklog path
- **Recently changed paths at tip:** V2-APPROVAL-EXPIRY-LIVE.md, worklog/V2-APPROVAL-EXPIRY-LIVE.md
- **Recent commit history:**
  - 6ab4dfb7 2026-10-01 docs: move approval expiry handoff into granted worklog path
  - c8864330 2026-10-01 fix approval expiry lifetime retention
  - c84b4f74 2026-10-01 style: format approval lifetime contracts before freezing
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 245 — v2/catalog-library-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-catalog-library-current
- **Git:** HEAD 97774583c6b008581fb26cc85a11b74b9d0692a1 | committed 2026-10-01T09:03:31+05:30 | MERGED_ANCESTOR | main-only 567 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name v2/catalog-library-current; latest commit focuses on: fix(catalog): resolve library clippy diagnostics
- **Recently changed paths at tip:** crates/catalog/src/config.rs, crates/catalog/src/health.rs, worklog/V2-CATALOG-LIB-LINT.md
- **Recent commit history:**
  - 97774583 2026-10-01 fix(catalog): resolve library clippy diagnostics
  - 364c92df 2026-10-01 docs: accept integrated agents library diagnostics
  - 72e5aa49 2026-10-01 fix(agents): resolve mechanical clippy diagnostics

### 246 — v2/ci-ext-fixture-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-ci-ext-fixture-current
- **Git:** HEAD 640d1110fe8cef19192a38d3275967babffa57ff | committed 2026-10-01T08:14:51+05:30 | DIVERGED | main-only 581 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name v2/ci-ext-fixture-current; latest commit focuses on: test: harden ci extension fixture readiness
- **Recently changed paths at tip:** crates/cli/tests/ci_ext.rs, worklog/V2-CI-EXT-FIXTURE.md
- **Recent commit history:**
  - 640d1110 2026-10-01 test: harden ci extension fixture readiness
  - 4bf7dea2 2026-10-01 test: add authenticated ci extension fixture
  - 89aeaa81 2026-10-01 docs: freeze canonical direct-child lifetime RED and owned cleanup proof
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 247 — v2/ci-ext-integration-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-ci-ext-integration-ready
- **Git:** HEAD 8563c4d6442e496573b35dbef6e117ebce938ba5 | committed 2026-10-01T08:42:23+05:30 | MERGED_ANCESTOR | main-only 571 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name v2/ci-ext-integration-ready; latest commit focuses on: style(cli): format non-streaming fixture match expression
- **Recently changed paths at tip:** crates/cli/tests/ci_ext.rs, worklog/V2-CI-EXT-FIXTURE.md
- **Recent commit history:**
  - 8563c4d6 2026-10-01 style(cli): format non-streaming fixture match expression
  - 2773aa71 2026-10-01 test(cli): match omitted non-streaming Responses flag
  - 9b0051e0 2026-10-01 style(cli): match workspace fixture import order

### 248 — v2/ci-mode-fixture-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-ci-mode-fixture-current
- **Git:** HEAD 6227f1aefc88f6704f1e190d1ba74bd90044c06d | committed 2026-10-01T09:27:26+05:30 | MERGED_ANCESTOR | main-only 566 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name v2/ci-mode-fixture-current; latest commit focuses on: test(cli): bound owned CI fixture and validate actual protocol
- **Recently changed paths at tip:** crates/cli/tests/ci_mode.rs, worklog/V2-CI-MODE-FIXTURE.md
- **Recent commit history:**
  - 6227f1ae 2026-10-01 test(cli): bound owned CI fixture and validate actual protocol
  - 6eb99f1c 2026-10-01 test(cli): preserve source-only CI mode fixture candidate
  - 364c92df 2026-10-01 docs: accept integrated agents library diagnostics

### 249 — v2/ci-mode-integration-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-ci-mode-integration-ready
- **Git:** HEAD 3abcc879dd68f5cf7df413d3118d03785f86fca2 | committed 2026-10-01T09:28:41+05:30 | MERGED_ANCESTOR | main-only 563 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name v2/ci-mode-integration-ready; latest commit focuses on: docs: record current-base CI mode fixture preparation
- **Recently changed paths at tip:** worklog/V2-CI-MODE-FIXTURE.md
- **Recent commit history:**
  - 3abcc879 2026-10-01 docs: record current-base CI mode fixture preparation
  - beeaf3a9 2026-10-01 test(cli): bound owned CI fixture and validate actual protocol
  - 314d8330 2026-10-01 test(cli): preserve source-only CI mode fixture candidate

### 250 — v2/cli-mechanical-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-cli-mechanical-y52o0gi3
- **Git:** HEAD 35fa43bdc48203e818a3bb5b2411a77f17842695 | committed 2026-10-01T14:59:04+05:30 | MERGED_ANCESTOR | main-only 530 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name v2/cli-mechanical-y52o0gi3; latest commit focuses on: fix(cli): apply scoped mechanical lint repairs
- **Recently changed paths at tip:** crates/cli/src/chat.rs, crates/cli/src/composer.rs, crates/cli/src/daemon_client.rs, crates/cli/src/diagnostics.rs
- **Recent commit history:**
  - 35fa43bd 2026-10-01 fix(cli): apply scoped mechanical lint repairs
  - 8fce3791 2026-10-01 docs(convergence): integrate independently audited native receipts
  - 15179b28 2026-10-01 merge(server): integrate preverified session execution ownership

### 251 — v2/default-tui-contract-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-default-tui-contract-current
- **Git:** HEAD 9f6428c1763381d57ab83cf82a42bda284c8fd0f | committed 2026-10-01T11:59:42+05:30 | MERGED_ANCESTOR | main-only 551 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/default-tui-contract-current; latest commit focuses on: Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 9f6428c1 2026-10-01 Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current
  - fe9830b2 2026-10-01 fix(cli): fail closed on timed out terminal frames
  - af7e04d5 2026-10-01 fix(cli): harden native input framing

### 252 — v2/delegation-identity
- **Path:** /Users/mymac/Projects/opencode-rk-v2-delegation-identity
- **Git:** HEAD 2f06dc6fb3f5162e6aa9cde6a6267a4f11ec00d2 | committed 2026-10-01T05:08:24+05:30 | MERGED_ANCESTOR | main-only 589 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name v2/delegation-identity; latest commit focuses on: docs: finalize delegation candidate sha
- **Recently changed paths at tip:** worklog/V2-DELEGATION-IDENTITY.md
- **Recent commit history:**
  - 2f06dc6f 2026-10-01 docs: finalize delegation candidate sha
  - 48702f31 2026-10-01 docs: record delegation identity candidate
  - 1319d591 2026-10-01 fix agents child session identity collisions

### 253 — v2/discovery-contract-fixed-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-discovery-fixed-y52o0gi3
- **Git:** HEAD c1ee03c869a987556d58867d851b0011bd3886a1 | committed 2026-10-01T17:10:13+05:30 | DIVERGED | main-only 521 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/discovery-contract-fixed-y52o0gi3; latest commit focuses on: test(server): repair DISC-101 native discovery identity contract
- **Recently changed paths at tip:** crates/server/tests/discovery_auth_red.rs, tests/e2e/discovery_identity.py, worklog/V2-DISC-101-CONTRACT.md
- **Recent commit history:**
  - c1ee03c8 2026-10-01 test(server): repair DISC-101 native discovery identity contract
  - eed9f891 2026-10-01 test(server): freeze DISC-101 native discovery contract
  - 1bd286a9 2026-10-01 merge(server): integrate preverified library quality maintenance
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 254 — v2/discovery-contract-today-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-discovery-today-y52o0gi3
- **Git:** HEAD 87b01e4e1bb500abf06ed6d3637329aa4c310563 | committed 2026-10-01T14:04:14+05:30 | DIVERGED | main-only 546 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/discovery-contract-today-y52o0gi3; latest commit focuses on: test(discovery): exercise native forged identity gate
- **Recently changed paths at tip:** crates/server/tests/discovery_auth_red.rs, tests/e2e/discovery_identity.py, worklog/V2-DISC-101-CONTRACT.md
- **Recent commit history:**
  - 87b01e4e 2026-10-01 test(discovery): exercise native forged identity gate
  - 63d02d9b 2026-10-01 test(discovery): reject forged endpoint identity
  - 0b912295 2026-10-01 test(discovery): freeze corrected auth contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 255 — v2/foundation-library-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-foundation-library-current
- **Git:** HEAD 7b8b5f6e5218802806e608b712ab0855fcd1102e | committed 2026-10-01T09:27:04+05:30 | MERGED_ANCESTOR | main-only 565 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name v2/foundation-library-current; latest commit focuses on: chore(foundation): resolve mechanical clippy warnings
- **Recently changed paths at tip:** crates/foundation/src/lib.rs, crates/foundation/src/repo_cache_store.rs, worklog/V2-FOUNDATION-LIB-LINT.md
- **Recent commit history:**
  - 7b8b5f6e 2026-10-01 chore(foundation): resolve mechanical clippy warnings
  - 35869052 2026-10-01 docs: accept catalog diagnostics and audited Mac regression
  - 97774583 2026-10-01 fix(catalog): resolve library clippy diagnostics

### 256 — v2/foundation-library-integration-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-foundation-library-integration-ready
- **Git:** HEAD 6a71db3898abde832ff4ccce023a80f3bff252f9 | committed 2026-10-01T09:33:57+05:30 | MERGED_ANCESTOR | main-only 562 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name v2/foundation-library-integration-ready; latest commit focuses on: chore(foundation): resolve mechanical clippy warnings
- **Recently changed paths at tip:** crates/foundation/src/lib.rs, crates/foundation/src/repo_cache_store.rs, worklog/V2-FOUNDATION-LIB-LINT.md
- **Recent commit history:**
  - 6a71db38 2026-10-01 chore(foundation): resolve mechanical clippy warnings
  - 3abcc879 2026-10-01 docs: record current-base CI mode fixture preparation
  - beeaf3a9 2026-10-01 test(cli): bound owned CI fixture and validate actual protocol

### 257 — lane/R1.2-security-workflow-repair
- **Path:** /Users/mymac/Projects/opencode-rk-v2-integration-y52o0gi3
- **Git:** HEAD 0c1dda250fd952a02068364d1caa21f88bc074ef | committed 2026-10-02T18:45:35+05:30 | DIVERGED | main-only 347 | branch-only 1
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name lane/R1.2-security-workflow-repair; latest commit focuses on: release: bind gates to clean exact source and trusted provenance
- **Recently changed paths at tip:** release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - 0c1dda25 2026-10-02 release: bind gates to clean exact source and trusted provenance
  - f99792c0 2026-10-02 integrate(T1): scoped storage contract — same-batch stop regression test + provenance worklogs
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 258 — DETACHED
- **Path:** /Users/mymac/Projects/opencode-rk-v2-integration-y52o0gi3/r1-3-clean
- **Git:** HEAD 41797d8e77f84d6aa5c0b33a11bdcb11e8620dbf | committed 2026-10-02T17:56:51+05:30 | MERGED_ANCESTOR | main-only 345 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: security: harden R1 release gate contracts
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/materialize_release_manifest.py, release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - 41797d8e 2026-10-02 security: harden R1 release gate contracts
  - 1b8ed868 2026-10-02 secure R1 release materialization and workflows
  - 480a2df9 2026-10-02 fix R1 template materialization fail-closed

### 259 — v2/live-interrupt-contract-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-interrupt-contract-y52o0gi3
- **Git:** HEAD 257c01e5dc2838d057fb115a2d7e25ae9ff73c81 | committed 2026-10-01T21:26:35+05:30 | MERGED_ANCESTOR | main-only 522 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/live-interrupt-contract-y52o0gi3; latest commit focuses on: test(server): recover live interrupt contract fixture
- **Recently changed paths at tip:** crates/server/tests/session_interrupt_live.rs, worklog/V2-LIVE-INTERRUPT-CONTRACT.md
- **Recent commit history:**
  - 257c01e5 2026-10-01 test(server): recover live interrupt contract fixture
  - 15b6fbb0 2026-10-01 merge(cli): integrate reviewed mechanical lint repairs
  - 35fa43bd 2026-10-01 fix(cli): apply scoped mechanical lint repairs

### 260 — DETACHED
- **Path:** /Users/mymac/Projects/opencode-rk-v2-l0-c81bf19-verify-y52o0gi3
- **Git:** HEAD c81bf19f3709ba6a02cd99e5619a03b0d47a801a | committed 2026-10-01T22:54:04+05:30 | DIVERGED | main-only 503 | branch-only 4
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: merge-engine merge-run-20261001-20261001T213133-25441 L0 bucket-06 9920c0616741 + 6e796088dc1f
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - c81bf19f 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L0 bucket-06 9920c0616741 + 6e796088dc1f
  - 9920c061 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L0 bucket-06 8d5866e32830 + e477cc420c96
  - 6e796088 2026-10-01 fix(native): reset paste mode after backend shutdown
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 261 — v2/merge-ledger-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-ledger-y52o0gi3
- **Git:** HEAD 3097644f846fc6f187925791aedd6d4924a32219 | committed 2026-10-01T15:19:43+05:30 | MERGED_ANCESTOR | main-only 537 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Built-in tools, MCP plugins, schemas and dispatch. Branch name v2/merge-ledger-y52o0gi3; latest commit focuses on: fix(convergence): verify gate evidence before recording worktree DONE
- **Recently changed paths at tip:** tools/update_worktree_merge_status.py, worklog/V2-WORKTREE-MERGE-STATUS.md
- **Recent commit history:**
  - 3097644f 2026-10-01 fix(convergence): verify gate evidence before recording worktree DONE
  - 365e715f 2026-10-01 ledger: validate product and result receipt hashes
  - e5d99da1 2026-10-01 ledger: verify nested acceptance evidence

### 262 — v2/mcp-config-test-compile
- **Path:** /Users/mymac/Projects/opencode-rk-v2-mcp-config-test-compile
- **Git:** HEAD 2db02c0dcc7b37af4a989f8c3bc8dfa427b6543e | committed 2026-10-01T04:27:49+05:30 | MERGED_ANCESTOR | main-only 598 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Built-in tools, MCP plugins, schemas and dispatch. Branch name v2/mcp-config-test-compile; latest commit focuses on: test(tools): remove unused MCP fixture iterator variable
- **Recently changed paths at tip:** crates/tools/tests/mcp_config.rs
- **Recent commit history:**
  - 2db02c0d 2026-10-01 test(tools): remove unused MCP fixture iterator variable
  - cf53c7e4 2026-10-01 test(tools): repair MCP config fixture compilation
  - de7e05fe 2026-10-01 native: stream tool turns with owned terminal input and durable text

### 263 — v2/mcp-spawn-baseline-89aeaa8
- **Path:** /Users/mymac/Projects/opencode-rk-v2-mcp-spawn-baseline-89aeaa8
- **Git:** HEAD 89aeaa81be72e4af95dc6fb39c28f54c07c92ae1 | committed 2026-10-01T07:45:18+05:30 | MERGED_ANCESTOR | main-only 581 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name v2/mcp-spawn-baseline-89aeaa8; latest commit focuses on: docs: freeze canonical direct-child lifetime RED and owned cleanup proof
- **Recently changed paths at tip:** worklog/V2-SHELL-OWNED-LIFETIME-CONTRACT.md
- **Recent commit history:**
  - 89aeaa81 2026-10-01 docs: freeze canonical direct-child lifetime RED and owned cleanup proof
  - 59dc5236 2026-10-01 test(tools): preserve strict direct-child ownership contract
  - d87ec3bf 2026-10-01 docs: accept paired native Unicode release and preserve workspace RED

### 264 — v2/native-bridge-library-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-bridge-library-current
- **Git:** HEAD 4a88077f80657f44ed439f948fcc3560cca61ad5 | committed 2026-10-01T12:11:55+05:30 | MERGED_ANCESTOR | main-only 548 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-bridge-library-current; latest commit focuses on: Merge commit '9f6428c1763381d57ab83cf82a42bda284c8fd0f' into v2/native-bridge-library-current
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 4a88077f 2026-10-01 Merge commit '9f6428c1763381d57ab83cf82a42bda284c8fd0f' into v2/native-bridge-library-current
  - 9f6428c1 2026-10-01 Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current
  - 981bb5d6 2026-10-01 fix(opentui-bridge): preserve const zoom validation

### 265 — v2/native-entrypoint-recovery
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-entrypoint-recovery
- **Git:** HEAD 3ece0394b414f87aab34700f1bb6c631566f5b3b | committed 2026-09-30T22:18:21+05:30 | DIVERGED | main-only 650 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-entrypoint-recovery; latest commit focuses on: bridge: paint persistent renderer next buffer
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/V2-NATIVE-ENTRYPOINT-RECOVERY.md
- **Recent commit history:**
  - 3ece0394 2026-09-30 bridge: paint persistent renderer next buffer
  - be7fe0af 2026-09-30 tui: repair native daemon binding and bounds
  - 47d6e38b 2026-09-30 tui: wire native interactive entrypoint to daemon
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 266 — v2/native-fixture-maintenance
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-fixture-maintenance
- **Git:** HEAD 8b5b6ef9595713db34d1a2719f84caa6c543c443 | committed 2026-09-30T21:29:48+05:30 | MERGED_ANCESTOR | main-only 676 | branch-only 0
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name v2/native-fixture-maintenance; latest commit focuses on: test: recover portable bounded native daemon PTY fixtures
- **Recently changed paths at tip:** crates/cli/tests/native_daemon_flow.rs, worklog/V2-NATIVE-CONTRACT-EVALUATION.md, worklog/V2-NATIVE-FIXTURE-MAINTENANCE.md
- **Recent commit history:**
  - 8b5b6ef9 2026-09-30 test: recover portable bounded native daemon PTY fixtures
  - f8c08e17 2026-09-30 test(cli): repair native_daemon_flow to real-PTY/default-entry contracts
  - 459c531f 2026-09-30 test(cli): repair native_daemon_flow compiler framing and bound fixture accept
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.

### 267 — v2/native-lifecycle-salvage
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-lifecycle
- **Git:** HEAD 6959f88d1e94dc489a545e51390d00de56c7257b | committed 2026-09-30T15:44:12+05:30 | DIVERGED | main-only 690 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-lifecycle-salvage; latest commit focuses on: convergence v2: own and restore native terminal raw input
- **Recently changed paths at tip:** Cargo.lock, crates/opentui-bridge/Cargo.toml, crates/opentui-bridge/src/safe_renderer.rs, crates/opentui-bridge/tests/native_terminal_lifecycle.rs
- **Recent commit history:**
  - 6959f88d 2026-09-30 convergence v2: own and restore native terminal raw input
  - 3692743b 2026-09-30 G5-NATIVE-LIFECYCLE: recover attested aarch64 dylib blob 0352894a (sha 798f30dd) + provenance
  - 2391c502 2026-09-30 G5-NATIVE-LIFECYCLE: salvage restore-once terminal lifecycle + PTY tests (native fixture absent)
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 268 — v2/native-paste-prepared-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-paste-prepared-y52o0gi3
- **Git:** HEAD 681ba084f1d1deb9ad7ec8fb6aa84598a7a85c40 | committed 2026-10-01T18:33:27+05:30 | DIVERGED | main-only 506 | branch-only 4
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-paste-prepared-y52o0gi3; latest commit focuses on: Merge commit '493956d598bcfbd59612fe216ce095e467a77175' into v2/native-paste-prepared-y52o0gi3
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 681ba084 2026-10-01 Merge commit '493956d598bcfbd59612fe216ce095e467a77175' into v2/native-paste-prepared-y52o0gi3
  - 493956d5 2026-10-01 fix(native): retain terminal cleanup ownership through exit
  - c43e12fd 2026-10-01 Merge commit '01f20dfb37ba2df696b77b6f93cc38cac43948e2' into v2/native-paste-prepared-y52o0gi3
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 269 — v2/native-portable-pty
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-portable-pty
- **Git:** HEAD ff4ec3cc234147e15adca0737248c11e7b514b29 | committed 2026-09-30T22:38:20+05:30 | MERGED_ANCESTOR | main-only 644 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name v2/native-portable-pty; latest commit focuses on: test: remove unsafe PTY controlling tty ioctl
- **Recently changed paths at tip:** tests/e2e/native_interactive_pty.py, worklog/V2-NATIVE-PORTABLE-PTY.md
- **Recent commit history:**
  - ff4ec3cc 2026-09-30 test: remove unsafe PTY controlling tty ioctl
  - 6c24d337 2026-09-30 test: make installed native PTY fixture portable
  - 6c52b419 2026-09-30 bridge: paint persistent renderer next buffer

### 270 — v2/native-provider-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-provider-contract
- **Git:** HEAD c377a96ae98fab4730b52594eb4db48088a8441f | committed 2026-10-01T01:06:19+05:30 | MERGED_ANCESTOR | main-only 638 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-provider-contract; latest commit focuses on: test: accept native nonstream Responses payloads
- **Recently changed paths at tip:** tests/e2e/native_provider_setup.py, worklog/V2-NATIVE-PROVIDER-CONTRACT.md
- **Recent commit history:**
  - c377a96a 2026-10-01 test: accept native nonstream Responses payloads
  - 51d5d6e5 2026-10-01 test: make native G2 screen observer executable
  - dc55fdc6 2026-10-01 test: observe native G2 terminal screen state

### 271 — v2/native-provider-live
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-provider-live
- **Git:** HEAD bdee47eac2e31f25a4787944a230a2ec8554e70b | committed 2026-10-01T01:19:04+05:30 | DIVERGED | main-only 637 | branch-only 6
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-provider-live; latest commit focuses on: auth: reject oversized preserved credentials without mutation
- **Recently changed paths at tip:** crates/providers/src/persisted_auth.rs, worklog/V2-NATIVE-PROVIDER-LIVE.md
- **Recent commit history:**
  - bdee47ea 2026-10-01 auth: reject oversized preserved credentials without mutation
  - 7db4a837 2026-10-01 native: present dirty cells within the interactive output budget
  - aedc2894 2026-10-01 native: complete catalogue onboarding and durable model selection
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 272 — v2/native-reset-diag-rootcause-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-reset-diag-rootcause-y52o0gi3
- **Git:** HEAD 493956d598bcfbd59612fe216ce095e467a77175 | committed 2026-10-01T18:01:04+05:30 | MERGED_ANCESTOR | main-only 523 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-reset-diag-rootcause-y52o0gi3; latest commit focuses on: fix(native): retain terminal cleanup ownership through exit
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/V2-NATIVE-BRACKETED-PASTE.md
- **Recent commit history:**
  - 493956d5 2026-10-01 fix(native): retain terminal cleanup ownership through exit
  - 01f20dfb 2026-10-01 fix(native): target owned tty for bounded paste reset
  - 6ac358e0 2026-10-01 fix(native): bound tty paste reset cleanup

### 273 — v2/native-reset-diag-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-reset-diag-y52o0gi3
- **Git:** HEAD 0efe86bb2e6c6587f4c8b8d7163ae08f521aabf4 | committed 2026-10-01T20:33:10+05:30 | DIVERGED | main-only 506 | branch-only 7
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-reset-diag-y52o0gi3; latest commit focuses on: diag(native): use process-local fallback trace path
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/V2-NATIVE-RESET-DIAGNOSTIC.md
- **Recent commit history:**
  - 0efe86bb 2026-10-01 diag(native): use process-local fallback trace path
  - 9dbcd74d 2026-10-01 diag(native): repair trace file initialization
  - 6abf5d5e 2026-10-01 diag(native): trace bracketed paste reset lifecycle
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 274 — v2/native-stream-cleanup-test
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-stream-cleanup-test
- **Git:** HEAD 86c4d232f6468b055975adc823d5ee1bf8f2689f | committed 2026-10-01T03:35:47+05:30 | MERGED_ANCESTOR | main-only 604 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-stream-cleanup-test; latest commit focuses on: test: prove native cli cleanup status
- **Recently changed paths at tip:** tests/e2e/native_stream_tool.py
- **Recent commit history:**
  - 86c4d232 2026-10-01 test: prove native cli cleanup status
  - 82a58179 2026-10-01 test: fail closed on native cleanup timeout
  - bb20d9bb 2026-10-01 test: repair native stream owned cleanup

### 275 — v2/native-stream-tool-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-stream-tool-contract
- **Git:** HEAD 8f0058b0f7747589cf0f215067d01634ea06ad7b | committed 2026-10-01T02:23:33+05:30 | DIVERGED | main-only 625 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-stream-tool-contract; latest commit focuses on: test: make native stream contract negatives and failure evidence effective
- **Recently changed paths at tip:** tests/e2e/native_stream_tool.py, worklog/V2-NATIVE-STREAM-TOOL-CONTRACT.md
- **Recent commit history:**
  - 8f0058b0 2026-10-01 test: make native stream contract negatives and failure evidence effective
  - bb8b0980 2026-10-01 test: add native streaming tool contract
  - 8cb80815 2026-10-01 docs: record executable provider gates and Web contract supersession
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 276 — v2/native-stream-tool-live
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-stream-tool-live
- **Git:** HEAD ed727a6577527fc560a6dfc736fbdb0479654f06 | committed 2026-10-01T03:28:53+05:30 | DIVERGED | main-only 616 | branch-only 17
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-stream-tool-live; latest commit focuses on: fix: reborrow native input and settle the active streaming row
- **Recently changed paths at tip:** crates/cli/src/tui_entry.rs, crates/opentui-bridge/src/safe_renderer.rs, worklog/V2-NATIVE-STREAM-TOOL-LIVE.md
- **Recent commit history:**
  - ed727a65 2026-10-01 fix: reborrow native input and settle the active streaming row
  - 3280a24e 2026-10-01 docs: record bridge-owned input buffering fix
  - fd9032be 2026-10-01 fix: read native input from bridge-owned descriptor
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 277 — v2/native-utf8-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-utf8-contract
- **Git:** HEAD cc532734033d7d9f26c7a50536b83d1d73138058 | committed 2026-10-01T05:13:41+05:30 | MERGED_ANCESTOR | main-only 593 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-utf8-contract; latest commit focuses on: test: verify Unicode fixture lifecycle and selected model readiness
- **Recently changed paths at tip:** tests/e2e/native_utf8_input.py, worklog/V2-NATIVE-UTF8-CONTRACT.md
- **Recent commit history:**
  - cc532734 2026-10-01 test: verify Unicode fixture lifecycle and selected model readiness
  - a1471b21 2026-10-01 test: harden native UTF-8 contract fixture
  - 160ffedf 2026-10-01 test: add native UTF-8 PTY contract

### 278 — v2/native-utf8-integration-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-utf8-integration-ready
- **Git:** HEAD a79ae96b93f9a0ab94ceafadcd9425db08f28027 | committed 2026-10-01T07:20:46+05:30 | MERGED_ANCESTOR | main-only 584 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-utf8-integration-ready; latest commit focuses on: fix(cli): assemble bounded native UTF-8 input scalars
- **Recently changed paths at tip:** crates/cli/src/tui_entry.rs, worklog/V2-NATIVE-UTF8-LIVE.md
- **Recent commit history:**
  - a79ae96b 2026-10-01 fix(cli): assemble bounded native UTF-8 input scalars
  - 3086fc1c 2026-10-01 docs: accept exact integrated transcript paging contract
  - 7c39feef 2026-10-01 fix(cli): freeze native transcript paging position

### 279 — v2/native-utf8-live
- **Path:** /Users/mymac/Projects/opencode-rk-v2-native-utf8-live
- **Git:** HEAD cfe6cbfdc96dbe6d3cf76b284da7e614e40c5a9a | committed 2026-10-01T05:24:29+05:30 | DIVERGED | main-only 590 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-utf8-live; latest commit focuses on: move native UTF-8 candidate worklog
- **Recently changed paths at tip:** V2-NATIVE-UTF8-LIVE.md, worklog/V2-NATIVE-UTF8-LIVE.md
- **Recent commit history:**
  - cfe6cbfd 2026-10-01 move native UTF-8 candidate worklog
  - 94e8c079 2026-10-01 fix native interactive UTF-8 input assembly
  - 47549f06 2026-10-01 test: freeze real native Unicode input and restart RED
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 280 — v2/owner-fixture-maintenance-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-owner-fixture-y52o0gi3
- **Git:** HEAD 0ec955ba412ba60a9ae0299d3fd9cdb6b9330ddd | committed 2026-10-01T15:23:21+05:30 | MERGED_ANCESTOR | main-only 520 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/owner-fixture-maintenance-y52o0gi3; latest commit focuses on: test(server): bound ownership provider fixture readiness
- **Recently changed paths at tip:** crates/server/tests/session_execution_ownership.rs, worklog/V2-OWNERSHIP-FIXTURE-MAINTENANCE.md
- **Recent commit history:**
  - 0ec955ba 2026-10-01 test(server): bound ownership provider fixture readiness
  - 1bd286a9 2026-10-01 merge(server): integrate preverified library quality maintenance
  - 15b6fbb0 2026-10-01 merge(cli): integrate reviewed mechanical lint repairs

### 281 — v2/session-owner-today-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-owner-today-y52o0gi3
- **Git:** HEAD 1f1969123a0f30257449b0d37226ab26b0513fc3 | committed 2026-10-01T13:34:49+05:30 | MERGED_ANCESTOR | main-only 543 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/session-owner-today-y52o0gi3; latest commit focuses on: fix(server): bound provider execution ownership per session
- **Recently changed paths at tip:** crates/server/src/lib.rs, worklog/V2-SESSION-EXECUTION-OWNERSHIP.md
- **Recent commit history:**
  - 1f196912 2026-10-01 fix(server): bound provider execution ownership per session
  - 75ad7b5b 2026-10-01 chore(test): ignore generated Playwright verification captures
  - 944725fc 2026-10-01 test(server): validate complete owned multi-client fixture responses

### 282 — v2/packaged-identity
- **Path:** /Users/mymac/Projects/opencode-rk-v2-packaged-identity
- **Git:** HEAD ab159b240d81a8c4b9ae75130d0f1583742ac652 | committed 2026-09-30T20:56:23+05:30 | MERGED_ANCESTOR | main-only 662 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/packaged-identity; latest commit focuses on: test: support native library in packaged fixture
- **Recently changed paths at tip:** tests/bootstrap/test_app010_packaged_cli_identity.py, worklog/V2-PACKAGED-CLI-IDENTITY-CONTRACT.md
- **Recent commit history:**
  - ab159b24 2026-09-30 test: support native library in packaged fixture
  - f5d054e3 2026-09-30 test: freeze packaged oc2 identity contract
  - 9a8732a5 2026-09-30 v2: record integrated persisted-auth and rooted-tool acceptance

### 283 — v2/native-paste-contract-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-paste-contract-y52o0gi3
- **Git:** HEAD d0376c80c944c8a802f8ad99dc02845276e2ea97 | committed 2026-10-01T15:41:41+05:30 | DIVERGED | main-only 542 | branch-only 1
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-paste-contract-y52o0gi3; latest commit focuses on: test(e2e): model wide paste glyph cells locally
- **Recently changed paths at tip:** tests/e2e/native_bracketed_paste.py, worklog/V2-NATIVE-PASTE-CONTRACT.md
- **Recent commit history:**
  - d0376c80 2026-10-01 test(e2e): model wide paste glyph cells locally
  - 0c26eab0 2026-10-01 test(e2e): harden native bracketed paste fixture
  - edd84569 2026-10-01 test(e2e): native bracketed-paste RED contract fixture
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 284 — v2/native-paste-repair-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-paste-repair-y52o0gi3
- **Git:** HEAD 6e796088dc1f522e87797960cb6fab7239adafde | committed 2026-10-01T21:23:03+05:30 | MERGED_ANCESTOR | main-only 522 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-paste-repair-y52o0gi3; latest commit focuses on: fix(native): reset paste mode after backend shutdown
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/V2-NATIVE-BRACKETED-PASTE.md
- **Recent commit history:**
  - 6e796088 2026-10-01 fix(native): reset paste mode after backend shutdown
  - 493956d5 2026-10-01 fix(native): retain terminal cleanup ownership through exit
  - 01f20dfb 2026-10-01 fix(native): target owned tty for bounded paste reset

### 285 — v2/live-permission-contract-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-permission-contract-y52o0gi3
- **Git:** HEAD 5f35e070c85c36445e4532fc71d7c0372f33606f | committed 2026-10-01T21:22:47+05:30 | MERGED_ANCESTOR | main-only 510 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name v2/live-permission-contract-y52o0gi3; latest commit focuses on: test(server): repair permission fixture compilation
- **Recently changed paths at tip:** crates/server/tests/session_permission_live.rs
- **Recent commit history:**
  - 5f35e070 2026-10-01 test(server): repair permission fixture compilation
  - 44e74291 2026-10-01 test(server): harden live permission contract fixture
  - d6eacba9 2026-10-01 docs(convergence): record server quality acceptance and census

### 286 — v2/prod-native-priority
- **Path:** /Users/mymac/Projects/opencode-rk-v2-prod-native-priority
- **Git:** HEAD fe9830b2e61c07f2aee91c9d5a29c2111b495579 | committed 2026-10-01T11:33:20+05:30 | MERGED_ANCESTOR | main-only 556 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/prod-native-priority; latest commit focuses on: fix(cli): fail closed on timed out terminal frames
- **Recently changed paths at tip:** crates/cli/src/native_input_decoder.rs
- **Recent commit history:**
  - fe9830b2 2026-10-01 fix(cli): fail closed on timed out terminal frames
  - af7e04d5 2026-10-01 fix(cli): harden native input framing
  - 4209f54b 2026-10-01 fix(cli): frame native terminal escape input

### 287 — v2/prod-native-resize
- **Path:** /Users/mymac/Projects/opencode-rk-v2-prod-native-resize
- **Git:** HEAD f8bde4923cb0f6fdf9c86cbb9341d82d50a89209 | committed 2026-10-01T12:11:30+05:30 | MERGED_ANCESTOR | main-only 546 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/prod-native-resize; latest commit focuses on: Merge commit '9f6428c1763381d57ab83cf82a42bda284c8fd0f' into v2/prod-native-resize
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - f8bde492 2026-10-01 Merge commit '9f6428c1763381d57ab83cf82a42bda284c8fd0f' into v2/prod-native-resize
  - 2b0caf47 2026-10-01 test(native): deliver kernel resize through an owned controlling PTY
  - 9f6428c1 2026-10-01 Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current

### 288 — v2/provider-auth-bound-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-provider-auth-bound-contract
- **Git:** HEAD e29a9e9e0adaf49b14295e4e2511ae81f38b0575 | committed 2026-10-01T01:08:05+05:30 | MERGED_ANCESTOR | main-only 632 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/provider-auth-bound-contract; latest commit focuses on: test: freeze oversized other-account auth contract
- **Recently changed paths at tip:** tests/bootstrap/test_native_provider_auth_control.py, worklog/V2-PROVIDER-AUTH-CONTROL-CONTRACT.md
- **Recent commit history:**
  - e29a9e9e 2026-10-01 test: freeze oversized other-account auth contract
  - 04915c07 2026-10-01 test: restore authenticated Web fixtures and freeze malformed-token RED
  - 6bb371b0 2026-10-01 test: freeze installed native auth and descriptor security RED

### 289 — v2/provider-auth-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-provider-auth-contract
- **Git:** HEAD c7947f42c807b129cf54f76b7d7aea174c3740e6 | committed 2026-09-30T19:52:55+05:30 | DIVERGED | main-only 679 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/provider-auth-contract; latest commit focuses on: test: fix auth source fixture framing
- **Recently changed paths at tip:** crates/server/tests/prov_030_auth_sources.rs, worklog/V2-PROVIDER-AUTH-SOURCES-CONTRACT.md
- **Recent commit history:**
  - c7947f42 2026-09-30 test: fix auth source fixture framing
  - cf96e149 2026-09-30 test: add installed auth source contracts
  - 539cc61f 2026-09-30 test: freeze PROV-030 persisted-auth clean RED contract (3-red/3-green)
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 290 — v2/provider-auth-security-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-provider-auth-security-contract
- **Git:** HEAD 538f848a3c73c86387497d08b4e1b3c037695263 | committed 2026-10-01T00:06:31+05:30 | DIVERGED | main-only 637 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name v2/provider-auth-security-contract; latest commit focuses on: test: freeze installed native auth and descriptor security RED
- **Recently changed paths at tip:** tests/bootstrap/test_native_provider_auth_control.py, worklog/V2-PROVIDER-AUTH-CONTROL-CONTRACT.md
- **Recent commit history:**
  - 538f848a 2026-10-01 test: freeze installed native auth and descriptor security RED
  - 54b76500 2026-09-30 test: harden native provider auth harness
  - 360ca736 2026-09-30 test: freeze native provider auth security contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 291 — v2/provider-auth-wiring
- **Path:** /Users/mymac/Projects/opencode-rk-v2-provider-auth-wiring
- **Git:** HEAD f9eb056a2edccc12f4fb0898f905b829ce26b4ab | committed 2026-09-30T19:56:53+05:30 | DIVERGED | main-only 676 | branch-only 6
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/provider-auth-wiring; latest commit focuses on: match upstream persisted auth source selection
- **Recently changed paths at tip:** crates/providers/src/persisted_auth.rs, worklog/V2-PERSISTED-PROVIDER-IMPL.md
- **Recent commit history:**
  - f9eb056a 2026-09-30 match upstream persisted auth source selection
  - 18efa2b9 2026-09-30 test: fix auth source fixture framing
  - 9fcfe0ed 2026-09-30 test: add installed auth source contracts
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 292 — v2/provider-lint
- **Path:** /Users/mymac/Projects/opencode-rk-v2-provider-lint
- **Git:** HEAD bbdfff2a0033621c771bcb5f89c09df5a55df5a7 | committed 2026-10-01T05:10:47+05:30 | MERGED_ANCESTOR | main-only 591 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/provider-lint; latest commit focuses on: fix providers clippy diagnostics
- **Recently changed paths at tip:** crates/providers/src/account_setup.rs, crates/providers/src/auth.rs, crates/providers/src/auth_commands.rs, crates/providers/src/auth_profile.rs
- **Recent commit history:**
  - bbdfff2a 2026-10-01 fix providers clippy diagnostics
  - f6e2d3b0 2026-10-01 docs: record workspace format candidate
  - 5156176b 2026-10-01 chore: format workspace Rust sources

### 293 — diag/S1-provider-sequential-streams
- **Path:** /Users/mymac/Projects/opencode-rk-v2-provider-sequential-streams
- **Git:** HEAD 0ebb7509e7ba58bca727211a99e27061eb9ae75c | committed 2026-10-02T16:58:24+05:30 | DIVERGED | main-only 348 | branch-only 2
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name diag/S1-provider-sequential-streams; latest commit focuses on: test: add close-delimited S1 stream controls
- **Recently changed paths at tip:** crates/providers/tests/responses_sequential_streams.rs, worklog/S1-PROVIDER-SEQUENTIAL-STREAMS.md
- **Recent commit history:**
  - 0ebb7509 2026-10-02 test: add close-delimited S1 stream controls
  - 511d84ca 2026-10-02 test: diagnose sequential responses streams
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 294 — v2/native-resize-luna-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-resize-luna-y52o0gi3
- **Git:** HEAD 2e7c9a35cb78a9ba12b4d2387b3ba99cfb77a5d9 | committed 2026-10-01T14:03:16+05:30 | MERGED_ANCESTOR | main-only 541 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-resize-luna-y52o0gi3; latest commit focuses on: fix(native): confine unavailable geometry handling to size query
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs
- **Recent commit history:**
  - 2e7c9a35 2026-10-01 fix(native): confine unavailable geometry handling to size query
  - 4f75c154 2026-10-01 fix(native): preserve non-Unix geometry fallback and headless queries
  - f64aa5ce 2026-10-01 fix(native): propagate live terminal resize

### 295 — v2/native-resize-today-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-resize-today-y52o0gi3
- **Git:** HEAD f8bde4923cb0f6fdf9c86cbb9341d82d50a89209 | committed 2026-10-01T12:11:30+05:30 | MERGED_ANCESTOR | main-only 546 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-resize-today-y52o0gi3; latest commit focuses on: Merge commit '9f6428c1763381d57ab83cf82a42bda284c8fd0f' into v2/prod-native-resize
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - f8bde492 2026-10-01 Merge commit '9f6428c1763381d57ab83cf82a42bda284c8fd0f' into v2/prod-native-resize
  - 2b0caf47 2026-10-01 test(native): deliver kernel resize through an owned controlling PTY
  - 9f6428c1 2026-10-01 Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current

### 296 — v2/salvage-preservation
- **Path:** /Users/mymac/Projects/opencode-rk-v2-salvage-preservation
- **Git:** HEAD 3fd4b81443787deafb1dbb02890b241b4bb70772 | committed 2026-09-30T14:56:28+05:30 | MERGED_ANCESTOR | main-only 687 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Built-in tools, MCP plugins, schemas and dispatch. Branch name v2/salvage-preservation; latest commit focuses on: convergence v2: preserve staged-only work and refuse unsafe snapshots
- **Recently changed paths at tip:** docs/CONVERGENCE_V2_SALVAGE.md, docs/convergence-v2-salvage.json, tests/bootstrap/test_convergence_v2_preservation.py, tools/convergence_v2_salvage.py
- **Recent commit history:**
  - 3fd4b814 2026-09-30 convergence v2: preserve staged-only work and refuse unsafe snapshots
  - 81dadbbf 2026-09-30 V2-SALVAGE-PRESERVATION: fail-closed novelty, merge-only PENDING, split staged/unstaged preservation, portable sensitive matcher
  - 171bbb72 2026-09-30 V2-SALVAGE-PRESERVATION: frozen-authority inventory, patch-id novelty, dirty preservation

### 297 — v2/security-lint
- **Path:** /Users/mymac/Projects/opencode-rk-v2-security-lint
- **Git:** HEAD 3634145d6661b31421529d27e45dba24395d73d7 | committed 2026-10-01T02:22:38+05:30 | DIVERGED | main-only 618 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name v2/security-lint; latest commit focuses on: fix: complete security path conversion cleanup
- **Recently changed paths at tip:** crates/security/src/tool_authorize.rs, worklog/V2-SECURITY-LINT.md
- **Recent commit history:**
  - 3634145d 2026-10-01 fix: complete security path conversion cleanup
  - 85dc1e62 2026-10-01 docs: record security lint candidate
  - 482e5a13 2026-10-01 chore: clear security crate clippy warnings
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 298 — v2/server-library-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-server-library-current
- **Git:** HEAD 353821578700cf9b22ef1b429042f41989f756cc | committed 2026-10-01T10:19:30+05:30 | MERGED_ANCESTOR | main-only 558 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name v2/server-library-current; latest commit focuses on: test(server): preserve agent loop text across tool round
- **Recently changed paths at tip:** crates/server/tests/agent_loop_turns.rs, worklog/V2-AGENT-LOOP-CONTRACT.md
- **Recent commit history:**
  - 35382157 2026-10-01 test(server): preserve agent loop text across tool round
  - ae99bf4b 2026-10-01 fix(server): use the available vector macro for artifact controls
  - 78d968f3 2026-10-01 chore(server): fix library clippy diagnostics

### 299 — v2/server-quality-y52o0gi3
- **Path:** /Users/mymac/Projects/opencode-rk-v2-server-quality-y52o0gi3
- **Git:** HEAD ce400481a036d7aa684b94352658797df19420b7 | committed 2026-10-01T15:00:59+05:30 | MERGED_ANCESTOR | main-only 527 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/server-quality-y52o0gi3; latest commit focuses on: fix(server): port preserved library quality maintenance
- **Recently changed paths at tip:** crates/server/src/acp_session.rs, crates/server/src/clients.rs, crates/server/src/daemon.rs, crates/server/src/lib.rs
- **Recent commit history:**
  - ce400481 2026-10-01 fix(server): port preserved library quality maintenance
  - 7628b61d 2026-10-01 test(native): integrate independently repaired bracketed paste contract
  - 0c26eab0 2026-10-01 test(e2e): harden native bracketed paste fixture

### 300 — v2/session-owner-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-session-owner-contract
- **Git:** HEAD 787cd8d383f25369309e31f8868ea60169eea7f4 | committed 2026-10-01T09:41:30+05:30 | DIVERGED | main-only 570 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/session-owner-contract; latest commit focuses on: test(server): validate complete owned multi-client fixture responses
- **Recently changed paths at tip:** crates/server/tests/session_execution_ownership.rs, worklog/V2-SESSION-OWNERSHIP-CONTRACT.md
- **Recent commit history:**
  - 787cd8d3 2026-10-01 test(server): validate complete owned multi-client fixture responses
  - 593852d4 2026-10-01 test(server): correct live ownership fixture bounds
  - 17f16272 2026-10-01 test(server): add session ownership contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 301 — v2/session-owner-contract-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-session-owner-contract-ready
- **Git:** HEAD 2a9903ebcdbb2406238a1110b1cbb48ebdf53438 | committed 2026-10-01T09:42:55+05:30 | DIVERGED | main-only 561 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/session-owner-contract-ready; latest commit focuses on: test(server): validate complete owned multi-client fixture responses
- **Recently changed paths at tip:** crates/server/tests/session_execution_ownership.rs, worklog/V2-SESSION-OWNERSHIP-CONTRACT.md
- **Recent commit history:**
  - 2a9903eb 2026-10-01 test(server): validate complete owned multi-client fixture responses
  - b6bee3a7 2026-10-01 test(server): correct live ownership fixture bounds
  - 6bbf0a09 2026-10-01 test(server): add session ownership contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 302 — v2/sessions-lint-current
- **Path:** /Users/mymac/Projects/opencode-rk-v2-sessions-lint-current
- **Git:** HEAD a75b761dab23e58f49f93ec0ebb3a2f1fc0fc9c3 | committed 2026-10-01T07:49:48+05:30 | DIVERGED | main-only 583 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/sessions-lint-current; latest commit focuses on: chore(sessions): finish mechanical clippy fixes
- **Recently changed paths at tip:** crates/sessions/src/branch_v2.rs, crates/sessions/src/lib.rs, crates/sessions/src/query.rs, crates/sessions/src/share_merge.rs
- **Recent commit history:**
  - a75b761d 2026-10-01 chore(sessions): finish mechanical clippy fixes
  - a5254ee0 2026-10-01 chore(sessions): apply mechanical clippy fixes
  - d87ec3bf 2026-10-01 docs: accept paired native Unicode release and preserve workspace RED
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 303 — v2/sessions-lint-integration-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-sessions-lint-integration-ready
- **Git:** HEAD 0f01432793a599b312226b522c479a757ab34f5e | committed 2026-10-01T08:00:59+05:30 | MERGED_ANCESTOR | main-only 578 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/sessions-lint-integration-ready; latest commit focuses on: chore(sessions): preserve legacy share secret constructor
- **Recently changed paths at tip:** crates/sessions/src/share_merge.rs, worklog/V2-SESSIONS-LINT.md
- **Recent commit history:**
  - 0f014327 2026-10-01 chore(sessions): preserve legacy share secret constructor
  - e5e02894 2026-10-01 style(sessions): match rustfmt layout without changing query tests
  - bc7a49f6 2026-10-01 chore(sessions): repair complete library diagnostics with frozen contracts

### 304 — v2/shell-cancel-contract
- **Path:** /Users/mymac/Projects/opencode-rk-v2-shell-cancel-contract
- **Git:** HEAD efa0b13667f1ec6ec3fd3c47bce4c141ec0db6c6 | committed 2026-10-01T07:30:24+05:30 | DIVERGED | main-only 588 | branch-only 5
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name v2/shell-cancel-contract; latest commit focuses on: test: confirm live child before timeout and bound PID marker proof
- **Recently changed paths at tip:** crates/tools/tests/shell_owned_lifetime.rs, worklog/V2-SHELL-OWNED-LIFETIME-CONTRACT.md
- **Recent commit history:**
  - efa0b136 2026-10-01 test: confirm live child before timeout and bound PID marker proof
  - 5260e479 2026-10-01 tighten shell lifetime contract probes
  - e360fccf 2026-10-01 record shell lifetime contract red evidence
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 305 — v2/shell-owned-lifetime-live
- **Path:** /Users/mymac/Projects/opencode-rk-v2-shell-owned-lifetime-live
- **Git:** HEAD 5c6fd500d46cec9c7248f2f91ddc0336c33ad08b | committed 2026-10-01T07:50:22+05:30 | DIVERGED | main-only 581 | branch-only 1
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name v2/shell-owned-lifetime-live; latest commit focuses on: fix tools shell child ownership on cancellation
- **Recently changed paths at tip:** crates/tools/src/shell_tool.rs, worklog/V2-SHELL-OWNED-LIFETIME-LIVE.md
- **Recent commit history:**
  - 5c6fd500 2026-10-01 fix tools shell child ownership on cancellation
  - 89aeaa81 2026-10-01 docs: freeze canonical direct-child lifetime RED and owned cleanup proof
  - 59dc5236 2026-10-01 test(tools): preserve strict direct-child ownership contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 306 — v2/storage-lint
- **Path:** /Users/mymac/Projects/opencode-rk-v2-storage-lint
- **Git:** HEAD d099194edc1afb87adb1f1e10eab80e969aab2aa | committed 2026-10-01T04:29:43+05:30 | DIVERGED | main-only 600 | branch-only 1
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/storage-lint; latest commit focuses on: chore(storage): satisfy clippy diagnostics
- **Recently changed paths at tip:** crates/storage/src/approvals_v2.rs, crates/storage/src/content_addr_v2.rs, crates/storage/src/execution_v2.rs, crates/storage/src/fork_v2.rs
- **Recent commit history:**
  - d099194e 2026-10-01 chore(storage): satisfy clippy diagnostics
  - de7e05fe 2026-10-01 native: stream tool turns with owned terminal input and durable text
  - 85dfa9df 2026-10-01 docs: accept approval expiry salvage and freeze executable stream cleanup
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 307 — v2/tools-lint
- **Path:** /Users/mymac/Projects/opencode-rk-v2-tools-lint
- **Git:** HEAD 2e596577d02f9d65e43bef6e16561e0ef789b84b | committed 2026-10-01T07:49:06+05:30 | DIVERGED | main-only 586 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Built-in tools, MCP plugins, schemas and dispatch. Branch name v2/tools-lint; latest commit focuses on: fix(tools): reuse rooted observer alias
- **Recently changed paths at tip:** crates/tools/src/file_ops.rs, worklog/V2-TOOLS-LINT.md
- **Recent commit history:**
  - 2e596577 2026-10-01 fix(tools): reuse rooted observer alias
  - cf6e9629 2026-10-01 fix(tools): keep lint cleanup MSRV compatible
  - 3b43b205 2026-10-01 chore(tools): repair mechanical clippy diagnostics
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 308 — v2/tools-owned-current-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-tools-owned-current-ready
- **Git:** HEAD e1acd5258fed50b1f79f54b412921266f07dc8ed | committed 2026-10-01T08:13:50+05:30 | MERGED_ANCESTOR | main-only 576 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name v2/tools-owned-current-ready; latest commit focuses on: fix(tools): reclaim owned shell children and repair library diagnostics
- **Recently changed paths at tip:** crates/tools/src/executor.rs, crates/tools/src/file_ops.rs, crates/tools/src/git_lane.rs, crates/tools/src/hooks_bridge.rs
- **Recent commit history:**
  - e1acd525 2026-10-01 fix(tools): reclaim owned shell children and repair library diagnostics
  - a6b188ea 2026-10-01 docs: accept exact session maintenance and preserve owned fixture RED
  - 0f014327 2026-10-01 chore(sessions): preserve legacy share secret constructor

### 309 — v2/tools-owned-integration-ready
- **Path:** /Users/mymac/Projects/opencode-rk-v2-tools-owned-integration-ready
- **Git:** HEAD 88437098be650f27eeffe6db2c177134b238bf34 | committed 2026-10-01T08:08:34+05:30 | DIVERGED | main-only 581 | branch-only 3
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Built-in tools, MCP plugins, schemas and dispatch. Branch name v2/tools-owned-integration-ready; latest commit focuses on: test(tools): use portable MCP crash fixture path
- **Recently changed paths at tip:** crates/tools/src/mcp_spawn.rs, worklog/V2-MCP-CRASH-FIXTURE.md
- **Recent commit history:**
  - 88437098 2026-10-01 test(tools): use portable MCP crash fixture path
  - 35779c7a 2026-10-01 fix(tools): bind direct-child lifetime to the shell execution owner
  - e06bbd5d 2026-10-01 chore(tools): apply reviewed MSRV-compatible library diagnostics
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 310 — v2/transcript-paging
- **Path:** /Users/mymac/Projects/opencode-rk-v2-transcript-paging
- **Git:** HEAD 5c6f9cb05f6997423da62c8edca8df07a4754103 | committed 2026-10-01T05:38:52+05:30 | DIVERGED | main-only 587 | branch-only 1
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/transcript-paging; latest commit focuses on: fix(cli): freeze native transcript paging position
- **Recently changed paths at tip:** crates/cli/src/native_transcript.rs, worklog/V2-NATIVE-TRANSCRIPT-PAGING.md
- **Recent commit history:**
  - 5c6f9cb0 2026-10-01 fix(cli): freeze native transcript paging position
  - 06eadf18 2026-10-01 docs: accept exact identity and provider diagnostic gates
  - 7ffdc6e1 2026-10-01 fix providers clippy diagnostics
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 311 — v2/typed-contract-maintenance
- **Path:** /Users/mymac/Projects/opencode-rk-v2-typed-contract-maintenance
- **Git:** HEAD 88923f185975482c24ad2ef8d589200954eaea74 | committed 2026-09-30T16:43:24+05:30 | DIVERGED | main-only 690 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/typed-contract-maintenance; latest commit focuses on: test(storage): correct DB-022 typed history contract
- **Recently changed paths at tip:** crates/storage/tests/typed_tool_history_http.rs, worklog/V2-TYPED-CONTRACT-MAINTENANCE.md
- **Recent commit history:**
  - 88923f18 2026-09-30 test(storage): correct DB-022 typed history contract
  - 6291cafb 2026-09-30 fix(turns): durably admit and replay typed tool history
  - fc2d201f 2026-09-30 convergence v2: fix package scheduling and acceptance authority
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 312 — v2/typed-history-wiring
- **Path:** /Users/mymac/Projects/opencode-rk-v2-typed-history
- **Git:** HEAD 6291cafbfbb16824c577f4d530e4371c96be7455 | committed 2026-09-30T16:34:43+05:30 | DIVERGED | main-only 690 | branch-only 1
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/typed-history-wiring; latest commit focuses on: fix(turns): durably admit and replay typed tool history
- **Recently changed paths at tip:** crates/providers/src/responses.rs, crates/server/src/lib.rs, crates/sessions/src/lib.rs, crates/storage/src/lib.rs
- **Recent commit history:**
  - 6291cafb 2026-09-30 fix(turns): durably admit and replay typed tool history
  - fc2d201f 2026-09-30 convergence v2: fix package scheduling and acceptance authority
  - 48088113 2026-09-29 assemble storage boundary verification candidate
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 313 — v2/ubuntu-installer-closure
- **Path:** /Users/mymac/Projects/opencode-rk-v2-ubuntu-installer
- **Git:** HEAD 7a06cc89feb8a694063356dcfdfe34798deee353 | committed 2026-09-30T20:28:51+05:30 | DIVERGED | main-only 683 | branch-only 4
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/ubuntu-installer-closure; latest commit focuses on: installer: restore binary and native library on replacement failure
- **Recently changed paths at tip:** scripts/install-oc2.sh, worklog/V2-UBUNTU-INSTALLER.md
- **Recent commit history:**
  - 7a06cc89 2026-09-30 installer: restore binary and native library on replacement failure
  - 13616a44 2026-09-30 test: freeze installer signal replacement contract
  - 33a934fa 2026-09-30 test(installer): freeze paired rollback failure
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 314 — v2/web-auth-fixture
- **Path:** /Users/mymac/Projects/opencode-rk-v2-web-auth-fixture
- **Git:** HEAD 0076bfb32103c778786ba4e567807912c1e20bf9 | committed 2026-10-01T01:17:32+05:30 | MERGED_ANCESTOR | main-only 633 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name v2/web-auth-fixture; latest commit focuses on: test: align web auth fixture error payload
- **Recently changed paths at tip:** web/src/lib/api.auth.test.ts, worklog/V2-WEB-AUTH-FIXTURE.md
- **Recent commit history:**
  - 0076bfb3 2026-10-01 test: align web auth fixture error payload
  - de6b81d8 2026-10-01 test: preserve accepted browser auth and execute both Web runners
  - 45ed3737 2026-10-01 web: fail closed on malformed auth fragments

### 315 — v2/web-mechanical-build
- **Path:** /Users/mymac/Projects/opencode-rk-v2-web-mechanical
- **Git:** HEAD 78f585c8b428b24b06793a91c6e7c303657f0bfd | committed 2026-09-30T14:25:12+05:30 | MERGED_ANCESTOR | main-only 689 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/web-mechanical-build; latest commit focuses on: V2-WEB-MECHANICAL-BUILD: remove 5 compiler-flagged unused imports in canvas-model.test.ts (TS6133); test bodies byte-identical
- **Recently changed paths at tip:** web/src/lib/canvas-model.test.ts, worklog/V2-WEB-MECHANICAL-BUILD.md
- **Recent commit history:**
  - 78f585c8 2026-09-30 V2-WEB-MECHANICAL-BUILD: remove 5 compiler-flagged unused imports in canvas-model.test.ts (TS6133); test bodies byte-identical
  - fc2d201f 2026-09-30 convergence v2: fix package scheduling and acceptance authority
  - 48088113 2026-09-29 assemble storage boundary verification candidate

### 316 — v2/web-tool-stream
- **Path:** /Users/mymac/Projects/opencode-rk-v2-web-tool-stream
- **Git:** HEAD 81fddef90bb29ec4e217b40153ec720557e5188b | committed 2026-09-30T21:08:43+05:30 | MERGED_ANCESTOR | main-only 673 | branch-only 0
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name v2/web-tool-stream; latest commit focuses on: test: prove browser typed history across settled turns and restart
- **Recently changed paths at tip:** tests/e2e/web_tool_journey_fixture.py, worklog/V2-WEB-REAL-BROWSER-FIXTURE.md
- **Recent commit history:**
  - 81fddef9 2026-09-30 test: prove browser typed history across settled turns and restart
  - c665fd61 2026-09-30 test: harden G6 browser fixture validation
  - ebd319b8 2026-09-30 test: add bounded real browser web journey fixture

### 317 — v2/workspace-format
- **Path:** /Users/mymac/Projects/opencode-rk-v2-workspace-format
- **Git:** HEAD b046ca453a5e3edbe5b30bf53ccc42be9d04c074 | committed 2026-10-01T04:50:21+05:30 | DIVERGED | main-only 595 | branch-only 2
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name v2/workspace-format; latest commit focuses on: docs: record workspace format candidate
- **Recently changed paths at tip:** worklog/V2-WORKSPACE-FORMATTING-PATHS.json, worklog/V2-WORKSPACE-FORMATTING.md
- **Recent commit history:**
  - b046ca45 2026-10-01 docs: record workspace format candidate
  - 3fb53b00 2026-10-01 chore: format workspace Rust sources
  - ed6e7873 2026-10-01 chore(storage): satisfy clippy diagnostics
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 318 — lane/WEB-006-integration
- **Path:** /Users/mymac/Projects/opencode-rk-web006-integrate
- **Git:** HEAD de560e83680a9a02c85e32841c0978f09e27da47 | committed 2026-09-23T00:25:25-07:00 | DIVERGED | main-only 765 | branch-only 73
- **Disk:** exists | status DIRTY | prune flag False
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name lane/WEB-006-integration; latest commit focuses on: DISC-003: PHASE1 convergence review - 53 findings enumerated, blocked
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/DISC-003-CONVERGENCE-REVIEW.md
- **Recent commit history:**
  - de560e83 2026-09-23 DISC-003: PHASE1 convergence review - 53 findings enumerated, blocked
  - dd7670dc 2026-09-22 WEB-009: record disconnect test race
  - 732c0465 2026-09-22 WEB-009: disconnect cancellation via pinned ShellTool future
- **Integration warning:** uncommitted changes exist; never infer those changes are merged or delete this worktree.
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 319 — lane/WEB-006-readiness
- **Path:** /Users/mymac/Projects/opencode-rk-web006-readiness
- **Git:** HEAD e579d3818b6fda6fc36bd89ad546b031e3fdb0f0 | committed 2026-09-22T01:06:23-07:00 | DIVERGED | main-only 765 | branch-only 41
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name lane/WEB-006-readiness; latest commit focuses on: WEB-006: bounded descriptor-readiness wait on serve AlreadyRunning path
- **Recently changed paths at tip:** crates/cli/src/main.rs, tasks/completion/claims.json, worklog/WEB-006-READINESS.md
- **Recent commit history:**
  - e579d381 2026-09-22 WEB-006: bounded descriptor-readiness wait on serve AlreadyRunning path
  - 434f438d 2026-09-22 WEB-006: repair startup readiness RED harness
  - 6aadfcb5 2026-09-22 WEB-006: add startup readiness RED test
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 320 — lane/WEB-009-test-replacement
- **Path:** /Users/mymac/Projects/opencode-rk-web009-test
- **Git:** HEAD 8ecf29524adf721857030fbdd698596a06ebf4ce | committed 2026-09-23T01:04:21-07:00 | DIVERGED | main-only 765 | branch-only 74
- **Disk:** exists | status CLEAN | prune flag False
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name lane/WEB-009-test-replacement; latest commit focuses on: WEB-009: preserve bounded verifier evidence
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/WEB-009-DISCONNECT-REPLACEMENT-VERIFY.md
- **Recent commit history:**
  - 8ecf2952 2026-09-23 WEB-009: preserve bounded verifier evidence
  - c1eea8a7 2026-09-22 WEB-009: replace racy disconnect test
  - dd7670dc 2026-09-22 WEB-009: record disconnect test race
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

## Missing worktree directories (prunable historical metadata)

### 002 — DETACHED
- **Path:** /private/tmp/r1-4-test-worktree
- **Git:** HEAD 0c1dda250fd952a02068364d1caa21f88bc074ef | committed 2026-10-02T18:45:35+05:30 | DIVERGED | main-only 347 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: release: bind gates to clean exact source and trusted provenance
- **Recently changed paths at tip:** release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - 0c1dda25 2026-10-02 release: bind gates to clean exact source and trusted provenance
  - f99792c0 2026-10-02 integrate(T1): scoped storage contract — same-batch stop regression test + provenance worklogs
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 003 — DETACHED
- **Path:** /private/tmp/wmainv2
- **Git:** HEAD 180c55eedc3aeeb52fac29cceea8b70715cba6e0 | committed 2026-10-02T01:25:45+05:30 | MERGED_ANCESTOR | main-only 449 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: chore: refresh merge strategy ledger
- **Recently changed paths at tip:** worklog/MERGE-STRATEGY-20261001.md, worklog/V2-WORKTREE-MERGE-STATUS.md
- **Recent commit history:**
  - 180c55ee 2026-10-02 chore: refresh merge strategy ledger
  - 4d1c42f7 2026-10-02 docs(strategy): record phase merge reduction and cleanup
  - 82308b90 2026-10-02 chore(plan): remove process-only phase1 transfer artifacts

### 004 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/oc2-repair-base
- **Git:** HEAD d542fc0c021d27bf6985576f79972b8240c4fa92 | committed 2026-09-29T16:30:40+05:30 | MERGED_ANCESTOR | main-only 696 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name DETACHED; latest commit focuses on: register provider auth discovery and request lanes
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency
  - cdd3ccbc 2026-09-29 register storage boundary regression lanes

### 005 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/oc2-verify-stg
- **Git:** HEAD 2798d151dd20f05408cb600384f0a944c6576600 | committed 2026-09-29T19:58:14+05:30 | MERGED_ANCESTOR | main-only 693 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: clarify Ubuntu acceptance evidence wording
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite

### 006 — lane/DB-022
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode-db-022
- **Git:** HEAD d3b442ec99813c2878bcb41d2632ba669c00807f | committed 2026-09-29T00:44:22+05:30 | DIVERGED | main-only 763 | branch-only 132
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name lane/DB-022; latest commit focuses on: lane DB-022: author real HTTP typed history RED candidate
- **Recently changed paths at tip:** crates/storage/tests/typed_tool_history_http.rs, tasks/completion/claims.json, worklog/DB-022.md
- **Recent commit history:**
  - d3b442ec 2026-09-29 lane DB-022: author real HTTP typed history RED candidate
  - 10652411 2026-09-27 APP-001-FILE0600-SETUP-BASE-W1: assemble reviewed setup base
  - d59c0d17 2026-09-27 prewire/APP-001-CLI-PROVIDERS-CLEAN-W1: cli depends on opencode-rk-providers path dep - clean reapply of e068f0b on f22e0e8; verify-project ok, no cycle, lane files single commit
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 007 — lane/DB-022-corrected
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode-db-022-corrected
- **Git:** HEAD 2e73e42b5f368dac185a10318ae65447990e1596 | committed 2026-09-29T08:06:55+05:30 | DIVERGED | main-only 709 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name lane/DB-022-corrected; latest commit focuses on: lane DB-022: record real focused RED receipt
- **Recently changed paths at tip:** crates/storage/tests/typed_tool_history_http.rs, worklog/DB-022.md
- **Recent commit history:**
  - 2e73e42b 2026-09-29 lane DB-022: record real focused RED receipt
  - 018c9c5a 2026-09-29 lane DB-022: record corrected validation boundary
  - 6a3f27fe 2026-09-29 lane DB-022: tighten exact output and request assertions
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 008 — docs/decision-authority-policy
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/AGENTS-decision-policy
- **Git:** HEAD 78930a81a1244925d4ecfe0d22b8ba291c333a61 | committed 2026-09-29T18:32:59+05:30 | DIVERGED | main-only 696 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name docs/decision-authority-policy; latest commit focuses on: document decision authority escalation policy
- **Recently changed paths at tip:** AGENTS.md
- **Recent commit history:**
  - 78930a81 2026-09-29 document decision authority escalation policy
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 009 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP012-merge-68eda8ad
- **Git:** HEAD 806c247afc5fb633b8dd72616841a6e82aeb783a | committed 2026-09-28T16:35:45+05:30 | MERGED_ANCESTOR | main-only 729 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 806c247a 2026-09-28 TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
  - b1c865e7 2026-09-28 DISC-003: refresh manifest plan hash
  - debb9278 2026-09-28 backlog-validator: preserve source-backed accounting review candidate

### 010 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/app012-reg-review
- **Git:** HEAD d7bc401e08c2c7883527951e5adbb9ecbc715406 | committed 2026-09-28T23:35:04+05:30 | MERGED_ANCESTOR | main-only 710 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: TEMP integrate verified TUI native projection
- **Recently changed paths at tip:** crates/cli/build.rs, crates/opentui-bridge/build.rs, crates/opentui-bridge/src/safe_renderer.rs, tests/e2e/macos_loader.rs
- **Recent commit history:**
  - d7bc401e 2026-09-28 TEMP integrate verified TUI native projection
  - b52b5651 2026-09-28 TEMP finalize APP015 verified combined candidate
  - 5b9172c7 2026-09-28 TEMP APP015 corrected AUTHWEB verification tree

### 011 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP012-registration-review
- **Git:** HEAD 260356596ce810f3d32ec762d22370bdaab85702 | committed 2026-09-28T18:11:04+05:30 | MERGED_ANCESTOR | main-only 728 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: APP-012: freeze installed restart RED journey
- **Recently changed paths at tip:** tasks/completion/claims.json, tests/e2e/local_application.rs, worklog/APP-012.md
- **Recent commit history:**
  - 26035659 2026-09-28 APP-012: freeze installed restart RED journey
  - 806c247a 2026-09-28 TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
  - b1c865e7 2026-09-28 DISC-003: refresh manifest plan hash

### 012 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP012-registration-review-a79
- **Git:** HEAD a79b61c66c298d0eb4c2dc9c12e9196aed00d512 | committed 2026-09-28T18:16:38+05:30 | MERGED_ANCESTOR | main-only 728 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name DETACHED; latest commit focuses on: register APP-002 scoped macOS repair children
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - a79b61c6 2026-09-28 register APP-002 scoped macOS repair children
  - 806c247a 2026-09-28 TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
  - b1c865e7 2026-09-28 DISC-003: refresh manifest plan hash

### 013 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP012-registration-review-v2
- **Git:** HEAD a79b61c66c298d0eb4c2dc9c12e9196aed00d512 | committed 2026-09-28T18:16:38+05:30 | MERGED_ANCESTOR | main-only 728 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name DETACHED; latest commit focuses on: register APP-002 scoped macOS repair children
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - a79b61c6 2026-09-28 register APP-002 scoped macOS repair children
  - 806c247a 2026-09-28 TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
  - b1c865e7 2026-09-28 DISC-003: refresh manifest plan hash

### 014 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/app012-rk-eval-3227b28
- **Git:** HEAD 3227b28e6dbaf604d8557768a8732407c5750181 | committed 2026-09-27T08:36:49-07:00 | MERGED_ANCESTOR | main-only 748 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name DETACHED; latest commit focuses on: APP-012: root live server file writes
- **Recently changed paths at tip:** crates/server/src/lib.rs, tasks/completion/claims.json, worklog/APP-012-SERVER-ROOT-W2.md
- **Recent commit history:**
  - 3227b28e 2026-09-27 APP-012: root live server file writes
  - 0289aefc 2026-09-27 lane APP-012 root anchor fix
  - 8b72e848 2026-09-27 TEST-ONLY RED(APP-012-ROOT-ANCHOR-RED-W1): root anchor must equal approved project dir; observer fd (dev,ino) vs cwd mismatch; existing 14 file_ops untouched; frozen block SHA256 c3c81f71 base 68bd351

### 015 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP012-v3-review-full
- **Git:** HEAD 28e894f4bdfe9c56fa1604cc115259f64f62d733 | committed 2026-09-28T21:03:33+05:30 | MERGED_ANCESTOR | main-only 723 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name DETACHED; latest commit focuses on: APP-014: correct evidence scope/provenance; record independent scoped PASS; complete claim
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/APP-014-convergence.txt, worklog/APP-014-green-cargo-metadata.txt, worklog/APP-014-green-metadata-host.err
- **Recent commit history:**
  - 28e894f4 2026-09-28 APP-014: correct evidence scope/provenance; record independent scoped PASS; complete claim
  - 5893d3f7 2026-09-28 APP-014: add server rustix lock edge (structural lock prewire)
  - bec346b2 2026-09-28 APP-013: correct review receipt provenance and manifest hashes

### 016 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP012-v5-indrev/tree
- **Git:** HEAD d7bc401e08c2c7883527951e5adbb9ecbc715406 | committed 2026-09-28T23:35:04+05:30 | MERGED_ANCESTOR | main-only 710 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: TEMP integrate verified TUI native projection
- **Recently changed paths at tip:** crates/cli/build.rs, crates/opentui-bridge/build.rs, crates/opentui-bridge/src/safe_renderer.rs, tests/e2e/macos_loader.rs
- **Recent commit history:**
  - d7bc401e 2026-09-28 TEMP integrate verified TUI native projection
  - b52b5651 2026-09-28 TEMP finalize APP015 verified combined candidate
  - 5b9172c7 2026-09-28 TEMP APP015 corrected AUTHWEB verification tree

### 017 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/app012-v5-reg-prep
- **Git:** HEAD d7bc401e08c2c7883527951e5adbb9ecbc715406 | committed 2026-09-28T23:35:04+05:30 | MERGED_ANCESTOR | main-only 710 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: TEMP integrate verified TUI native projection
- **Recently changed paths at tip:** crates/cli/build.rs, crates/opentui-bridge/build.rs, crates/opentui-bridge/src/safe_renderer.rs, tests/e2e/macos_loader.rs
- **Recent commit history:**
  - d7bc401e 2026-09-28 TEMP integrate verified TUI native projection
  - b52b5651 2026-09-28 TEMP finalize APP015 verified combined candidate
  - 5b9172c7 2026-09-28 TEMP APP015 corrected AUTHWEB verification tree

### 018 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/app015v2
- **Git:** HEAD 5b9172c7a35a264623a4b0baf2412bd1075e0abd | committed 2026-09-28T21:26:28+05:30 | MERGED_ANCESTOR | main-only 712 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name DETACHED; latest commit focuses on: TEMP APP015 corrected AUTHWEB verification tree
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 5b9172c7 2026-09-28 TEMP APP015 corrected AUTHWEB verification tree
  - b29cc0e5 2026-09-28 APP-015 fix: cfg-gate rustix PID probe for Windows compile
  - f188dd6a 2026-09-28 TEMP APP015 AUTHWEB prospective merge

### 019 — lane/APP-016-SAME-BATCH-STOP-REGRESSION
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP016-same-batch-author
- **Git:** HEAD dd5143ad37a2502f47d36d9e58789df0c28273f7 | committed 2026-09-29T20:45:06+05:30 | DIVERGED | main-only 693 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name lane/APP-016-SAME-BATCH-STOP-REGRESSION; latest commit focuses on: test: fix same-batch provider stream control
- **Recently changed paths at tip:** crates/storage/tests/typed_tool_history_same_batch_stop.rs, worklog/APP-016-SAME-BATCH-STOP-REGRESSION.md
- **Recent commit history:**
  - dd5143ad 2026-09-29 test: fix same-batch provider stream control
  - 44d6126f 2026-09-29 docs: record same-batch handoff and push blocker
  - 584beaf4 2026-09-29 test: bound same-batch regression handshake
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 020 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/APP017-INDEPENDENT-RUNTIME/worktree
- **Git:** HEAD ebf36d37922f5a30dd44ca9819bec5229a5e01ef | committed 2026-09-29T16:08:00+05:30 | MERGED_ANCESTOR | main-only 698 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name DETACHED; latest commit focuses on: APP-017: harden PTY readiness evidence
- **Recently changed paths at tip:** crates/cli/tests/startup_readiness.rs, worklog/APP-017.md
- **Recent commit history:**
  - ebf36d37 2026-09-29 APP-017: harden PTY readiness evidence
  - 78dac525 2026-09-29 APP-017: author startup readiness black-box RED
  - 62f6fed4 2026-09-29 proposal: make startup readiness RED checkpoint nonblocking

### 021 — review/TUI013-DEPENDENCY-CLEAN
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/approvedtemp/TUI013-dependency-clean
- **Git:** HEAD d0886596c6ac034816775781fcb0531c47c81145 | committed 2026-09-29T14:10:10+05:30 | DIVERGED | main-only 704 | branch-only 10
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name review/TUI013-DEPENDENCY-CLEAN; latest commit focuses on: TUI013: propose bridge-local rustix termios dependency
- **Recently changed paths at tip:** Cargo.lock, crates/opentui-bridge/Cargo.toml
- **Recent commit history:**
  - d0886596 2026-09-29 TUI013: propose bridge-local rustix termios dependency
  - ffa52ddf 2026-09-29 lane TUI-015: diagnose uncaptured child lifecycle markers
  - 6aad5d30 2026-09-29 lane TUI-015: pass explicit native loader fixture to child
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 022 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/AUTH-RED-prerequisite-integration
- **Git:** HEAD 691709c46785a78a563f173a3d90a9d570c4bbfb | committed 2026-09-29T18:46:46+05:30 | MERGED_ANCESTOR | main-only 695 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: remove stale PROV-030 seam prerequisite
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency

### 023 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/AUTH-registration-integration
- **Git:** HEAD d542fc0c021d27bf6985576f79972b8240c4fa92 | committed 2026-09-29T16:30:40+05:30 | MERGED_ANCESTOR | main-only 696 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name DETACHED; latest commit focuses on: register provider auth discovery and request lanes
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency
  - cdd3ccbc 2026-09-29 register storage boundary regression lanes

### 024 — lane/PROV-030-author-v4
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/AUTH-request-red-author-v4
- **Git:** HEAD 4c307043091232939d8df6ac43ba45c66147d381 | committed 2026-09-29T19:58:47+05:30 | DIVERGED | main-only 695 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name lane/PROV-030-author-v4; latest commit focuses on: test: register PROV-030 persisted auth RED candidate
- **Recently changed paths at tip:** crates/server/tests/prov_025_request_auth.rs, tasks/completion/claims.json, worklog/PROV-030.md
- **Recent commit history:**
  - 4c307043 2026-09-29 test: register PROV-030 persisted auth RED candidate
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 025 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/authweb-prep
- **Git:** HEAD 806c247afc5fb633b8dd72616841a6e82aeb783a | committed 2026-09-28T16:35:45+05:30 | MERGED_ANCESTOR | main-only 729 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name DETACHED; latest commit focuses on: TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 806c247a 2026-09-28 TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad
  - b1c865e7 2026-09-28 DISC-003: refresh manifest plan hash
  - debb9278 2026-09-28 backlog-validator: preserve source-backed accounting review candidate

### 026 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/authweb-prep-a79
- **Git:** HEAD f3bda35276bc3856c794f8101bf194130289697f | committed 2026-09-28T19:53:48+05:30 | MERGED_ANCESTOR | main-only 720 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name DETACHED; latest commit focuses on: TEMP AUTHWEB prospective merge for verification
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - f3bda352 2026-09-28 TEMP AUTHWEB prospective merge for verification
  - a79b61c6 2026-09-28 register APP-002 scoped macOS repair children
  - 806c247a 2026-09-28 TEMPORARY APP012 verification merge (local only, do not push/land): staging b1c865e + APP012 3227b28e = tree 68eda8ad

### 027 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/authweb-web-build
- **Git:** HEAD b52b5651d1f5c10bd2ac13ead7da7e26fd9b7d41 | committed 2026-09-28T21:34:29+05:30 | MERGED_ANCESTOR | main-only 711 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: TEMP finalize APP015 verified combined candidate
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/APP-015.md
- **Recent commit history:**
  - b52b5651 2026-09-28 TEMP finalize APP015 verified combined candidate
  - 5b9172c7 2026-09-28 TEMP APP015 corrected AUTHWEB verification tree
  - b29cc0e5 2026-09-28 APP-015 fix: cfg-gate rustix PID probe for Windows compile

### 028 — v2/C1-specification-ready
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/C1-installed-default-entrypoint
- **Git:** HEAD db975b186f4fe20d180fe2bbf530903187f6b71c | committed 2026-10-02T14:23:13+05:30 | DIVERGED | main-only 351 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name v2/C1-specification-ready; latest commit focuses on: test(cli): make default entrypoint journey portable and macOS-gated
- **Recently changed paths at tip:** crates/cli/tests/installed_default_entrypoint.rs, worklog/C1-SPECIFICATION-READY.md
- **Recent commit history:**
  - db975b18 2026-10-02 test(cli): make default entrypoint journey portable and macOS-gated
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
  - e6f235fb 2026-10-02 History-only preservation: bfa974ffa17302cd91af7403a2850608cb06e996
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 029 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/c1-native-startup-1790948952
- **Git:** HEAD 656fbf814e07ded64196727f35be55239b38d831 | committed 2026-10-02T19:28:17+05:30 | MERGED_ANCESTOR | main-only 338 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: fix(cli): enforce bounded daemon readiness loop
- **Recently changed paths at tip:** crates/cli/src/chat.rs
- **Recent commit history:**
  - 656fbf81 2026-10-02 fix(cli): enforce bounded daemon readiness loop
  - 04f16fd5 2026-10-02 feat(cli): reuse shared daemon across native clients
  - 15db75ec 2026-10-02 docs: record C1 native rerun and N6 control

### 030 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/C1-test-owner-1790942952
- **Git:** HEAD 15db75ec0fe88790398f2ff19e9cd8760a5d9a5c | committed 2026-10-02T18:24:54+05:30 | MERGED_ANCESTOR | main-only 340 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: docs: record C1 native rerun and N6 control
- **Recently changed paths at tip:** worklog/C1-test-owner.md
- **Recent commit history:**
  - 15db75ec 2026-10-02 docs: record C1 native rerun and N6 control
  - 7130b03e 2026-10-02 test(cli): use bounded exclusive native fixture roots
  - e80ce680 2026-10-02 docs: record C1 frozen contract and RED evidence

### 031 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/C1-test-owner-1790942952-d92
- **Git:** HEAD d92a2a7d5bb32e9d32569cb40ede3899e1ab4b91 | committed 2026-10-03T01:02:43+05:30 | DIVERGED | main-only 433 | branch-only 10
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: fix(server): settle permission-gated tool batches safely
- **Recently changed paths at tip:** crates/security/src/lib.rs, crates/server/src/lib.rs, crates/server/src/run_owner.rs, crates/tools/src/file_ops.rs
- **Recent commit history:**
  - d92a2a7d 2026-10-03 fix(server): settle permission-gated tool batches safely
  - 42c7bd79 2026-10-03 test(storage): restore accepted same-batch stop contract
  - 79cff620 2026-10-03 test(security): freeze ask approval contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 032 — v2/C1N7-clean-20261002
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/C1N7-clean-20261002
- **Git:** HEAD b6284a8440d801da1bb8cad152b4b51ce70cc7fe | committed 2026-10-02T20:12:34+05:30 | MERGED_ANCESTOR | main-only 272 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/C1N7-clean-20261002; latest commit focuses on: fix(cli): resolve native compiler compatibility errors
- **Recently changed paths at tip:** Cargo.lock, crates/cli/Cargo.toml, crates/cli/src/tui_entry.rs, worklog/C1-compiler-compatibility.md
- **Recent commit history:**
  - b6284a84 2026-10-02 fix(cli): resolve native compiler compatibility errors
  - 37c4fe0f 2026-10-02 release: refresh native bracketed paste pin
  - b18ed34a 2026-10-02 Merge commit 'ea86ca51ffeea2f9355de88e83c8d3373ac1332e' into v2/C1N7-prepared-20261002

### 033 — v2/C1N7-prepared-20261002
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/C1N7-prepared-20261002
- **Git:** HEAD bce6d9f7697fa2c58aa1085d84d166a4d3a4fa45 | committed 2026-10-02T19:52:41+05:30 | DIVERGED | main-only 274 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name v2/C1N7-prepared-20261002; latest commit focuses on: chore(release): freeze prepared source revision in gate manifest
- **Recently changed paths at tip:** release/release-gates.manifest.template.json
- **Recent commit history:**
  - bce6d9f7 2026-10-02 chore(release): freeze prepared source revision in gate manifest
  - a45528ea 2026-10-02 chore(release): pin prepared C1 N7 native gate inputs
  - b18ed34a 2026-10-02 Merge commit 'ea86ca51ffeea2f9355de88e83c8d3373ac1332e' into v2/C1N7-prepared-20261002
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 034 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/cli-storage-contract-wave
- **Git:** HEAD 6dcabf83dbfb0e254b91ba4656562d91b3210d09 | committed 2026-10-02T15:12:26+05:30 | DIVERGED | main-only 350 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: test: prepare CLI and storage contract-only wave
- **Recently changed paths at tip:** crates/cli/tests/installed_default_entrypoint.rs, crates/storage/tests/typed_tool_history_same_batch_stop.rs, worklog/APP-016-SAME-BATCH-STOP-REGRESSION.md, worklog/C1-SPECIFICATION-READY.md
- **Recent commit history:**
  - 6dcabf83 2026-10-02 test: prepare CLI and storage contract-only wave
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 035 — G0-agent-role-runtime-contract-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/controller-safe-20261002-2025-40743
- **Git:** HEAD 7424198e5a14650ba6facdd91852388ab2379e39 | committed 2026-10-03T06:00:52+05:30 | MERGED_ANCESTOR | main-only 135 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name G0-agent-role-runtime-contract-safe; latest commit focuses on: remove unused rustup capability option
- **Recently changed paths at tip:** release/run_release_gates.py
- **Recent commit history:**
  - 7424198e 2026-10-03 remove unused rustup capability option
  - 42b2e0d0 2026-10-03 bind release runtime capabilities after provenance checks
  - 61a66ea7 2026-10-03 repair release runtime gate bindings

### 036 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-facade-alias-fixture-test-owner-safe
- **Git:** HEAD 064b0c6ac5ac0aa6ca2cb86417b38045bb698428 | committed 2026-10-05T09:15:42+05:30 | DIVERGED | main-only 73 | branch-only 5
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: test(storage): open hardlink fixture before alias creation
- **Recently changed paths at tip:** crates/storage/tests/facade_ownership_generation.rs
- **Recent commit history:**
  - 064b0c6a 2026-10-05 test(storage): open hardlink fixture before alias creation
  - 472481c0 2026-10-05 storage: reject unfenced hardlink aliases
  - d410e136 2026-10-05 test(storage): freeze facade hardlink alias contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 037 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-facade-alias-repair-safe
- **Git:** HEAD 472481c05c48f637424a2c50e1291e86f24df3d9 | committed 2026-10-05T08:33:28+05:30 | DIVERGED | main-only 73 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: storage: reject unfenced hardlink aliases
- **Recently changed paths at tip:** crates/storage/src/facade.rs
- **Recent commit history:**
  - 472481c0 2026-10-05 storage: reject unfenced hardlink aliases
  - d410e136 2026-10-05 test(storage): freeze facade hardlink alias contract
  - 57c35eac 2026-10-05 storage: enforce facade ownership generation
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 038 — APP012-facade-hardlink-test-owner-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-facade-hardlink-test-owner-safe
- **Git:** HEAD d410e136e140ebc8d74b2a3a5228a831027b5183 | committed 2026-10-05T08:06:10+05:30 | DIVERGED | main-only 73 | branch-only 3
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name APP012-facade-hardlink-test-owner-safe; latest commit focuses on: test(storage): freeze facade hardlink alias contract
- **Recently changed paths at tip:** crates/storage/tests/facade_ownership_generation.rs
- **Recent commit history:**
  - d410e136 2026-10-05 test(storage): freeze facade hardlink alias contract
  - 57c35eac 2026-10-05 storage: enforce facade ownership generation
  - 6ae29319 2026-10-05 test(storage): freeze facade ownership generation contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 039 — app012-facade-msrv-lock-repair-1791175823
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-facade-msrv-lock-repair-safe
- **Git:** HEAD 0f38dedb3029adfae3a339edfcebac5d5737d677 | committed 2026-10-05T11:28:53+05:30 | DIVERGED | main-only 73 | branch-only 7
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name app012-facade-msrv-lock-repair-1791175823; latest commit focuses on: storage: map fs2 contention on MSRV
- **Recently changed paths at tip:** Cargo.lock, crates/storage/src/facade.rs
- **Recent commit history:**
  - 0f38dedb 2026-10-05 storage: map fs2 contention on MSRV
  - 687af01d 2026-10-05 storage: use fs2 lock API for MSRV
  - 064b0c6a 2026-10-05 test(storage): open hardlink fixture before alias creation
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 040 — generation-enforcement-salvage-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-generation-enforcement-salvage-safe
- **Git:** HEAD 398b44148237a8391911f42faae3d2aaed99fcf9 | committed 2026-10-05T03:25:54+05:30 | MERGED_ANCESTOR | main-only 74 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name generation-enforcement-salvage-safe; latest commit focuses on: fix(storage): enforce current execution generation
- **Recently changed paths at tip:** crates/storage/src/execution_v2.rs
- **Recent commit history:**
  - 398b4414 2026-10-05 fix(storage): enforce current execution generation
  - 9054ef38 2026-10-05 test(storage): salvage execution generation RED
  - 31dd9330 2026-10-05 fix(security): deny hardlink aliases via resolved target metadata

### 041 — facade-ownership-prerequisite-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-generation-perf-fixture-test-owner-safe
- **Git:** HEAD 57c35eac7ed09d0925d7e19b91a7df6112fa1845 | committed 2026-10-05T07:18:13+05:30 | DIVERGED | main-only 73 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name facade-ownership-prerequisite-safe; latest commit focuses on: storage: enforce facade ownership generation
- **Recently changed paths at tip:** crates/storage/src/facade.rs, crates/storage/src/schema_v2.rs
- **Recent commit history:**
  - 57c35eac 2026-10-05 storage: enforce facade ownership generation
  - 6ae29319 2026-10-05 test(storage): freeze facade ownership generation contract
  - 7256f93d 2026-10-05 test(storage): use issued generation in perf fixture
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 042 — APP012-protected-hardlink-salvage-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-protected-hardlink-salvage-safe
- **Git:** HEAD 31dd9330d991452cbb1dc8a0030f692d3babdc79 | committed 2026-10-05T01:19:00+05:30 | MERGED_ANCESTOR | main-only 76 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name APP012-protected-hardlink-salvage-safe; latest commit focuses on: fix(security): deny hardlink aliases via resolved target metadata
- **Recently changed paths at tip:** crates/security/src/lib.rs
- **Recent commit history:**
  - 31dd9330 2026-10-05 fix(security): deny hardlink aliases via resolved target metadata
  - 8271d1f4 2026-10-05 test(APP012): import exact compound hardlink diagnostic regression (blob 3782d5b2)
  - 45a9f681 2026-10-05 fix(security): deny multi-link file aliases at mandatory protection

### 043 — recovery-child-bound-red-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/APP012-recovery-child-bound-red-safe
- **Git:** HEAD 4ecb0375d60e04b2ba856a1676b9ef1d45add462 | committed 2026-10-05T06:04:20+05:30 | DIVERGED | main-only 73 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name recovery-child-bound-red-safe; latest commit focuses on: test(storage): freeze APP-012 bounded recovery RED
- **Recently changed paths at tip:** crates/storage/tests/app012_recovery_child_bound_red.rs
- **Recent commit history:**
  - 4ecb0375 2026-10-05 test(storage): freeze APP-012 bounded recovery RED
  - 7256f93d 2026-10-05 test(storage): use issued generation in perf fixture
  - 398b4414 2026-10-05 fix(storage): enforce current execution generation
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 044 — browser-resume-rotation-frozen-red-1791173728
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/Browser-resume-rotation-frozen-red-safe
- **Git:** HEAD 5efc8712f2d07ac65eacc368d9c2f5cb1475b8cb | committed 2026-10-05T09:48:01+05:30 | DIVERGED | main-only 73 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name browser-resume-rotation-frozen-red-1791173728; latest commit focuses on: test(server): assert browser rotation invalidates old lease
- **Recently changed paths at tip:** crates/server/src/browser_resume.rs
- **Recent commit history:**
  - 5efc8712 2026-10-05 test(server): assert browser rotation invalidates old lease
  - 8d50141a 2026-10-05 test(server): prepare deterministic browser rotation red
  - 7256f93d 2026-10-05 test(storage): use issued generation in perf fixture
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 045 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/C1-verify
- **Git:** HEAD b6284a8440d801da1bb8cad152b4b51ce70cc7fe | committed 2026-10-02T20:12:34+05:30 | MERGED_ANCESTOR | main-only 272 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: fix(cli): resolve native compiler compatibility errors
- **Recently changed paths at tip:** Cargo.lock, crates/cli/Cargo.toml, crates/cli/src/tui_entry.rs, worklog/C1-compiler-compatibility.md
- **Recent commit history:**
  - b6284a84 2026-10-02 fix(cli): resolve native compiler compatibility errors
  - 37c4fe0f 2026-10-02 release: refresh native bracketed paste pin
  - b18ed34a 2026-10-02 Merge commit 'ea86ca51ffeea2f9355de88e83c8d3373ac1332e' into v2/C1N7-prepared-20261002

### 046 — daemon-socket-current-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/daemon-socket-current-train-safe
- **Git:** HEAD d2735a53fc707241805851bed26178d0093082ee | committed 2026-10-03T07:59:32+05:30 | DIVERGED | main-only 135 | branch-only 5
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name daemon-socket-current-train-safe; latest commit focuses on: chore(server): prepare daemon socket train on current base
- **Recently changed paths at tip:** Cargo.lock, crates/server/src/daemon.rs
- **Recent commit history:**
  - d2735a53 2026-10-03 chore(server): prepare daemon socket train on current base
  - 54c7249e 2026-10-03 Merge commit '8152ffa60b642c36491499217e7e1c317d467985' into daemon-socket-current-train-safe
  - 8152ffa6 2026-10-03 fix(server): preserve raw daemon socket identity
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 047 — custody/daemon-socket-path-repair-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/daemon-socket-path-repair-safe
- **Git:** HEAD bdb507e9f81a3fc63124fe72b2bafc9c8cf9f267 | committed 2026-10-03T04:57:14+05:30 | DIVERGED | main-only 139 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name custody/daemon-socket-path-repair-safe; latest commit focuses on: test: preserve daemon socket path regression
- **Recently changed paths at tip:** crates/server/tests/daemon_long_path.rs
- **Recent commit history:**
  - bdb507e9 2026-10-03 test: preserve daemon socket path regression
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 048 — daemon-socket-path-repair-safe-v2
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/daemon-socket-path-repair-safe-v2
- **Git:** HEAD 8152ffa60b642c36491499217e7e1c317d467985 | committed 2026-10-03T07:12:48+05:30 | DIVERGED | main-only 139 | branch-only 3
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name daemon-socket-path-repair-safe-v2; latest commit focuses on: fix(server): preserve raw daemon socket identity
- **Recently changed paths at tip:** crates/server/src/daemon.rs
- **Recent commit history:**
  - 8152ffa6 2026-10-03 fix(server): preserve raw daemon socket identity
  - 9116d2f6 2026-10-03 fix(server): shorten daemon socket paths safely
  - bdb507e9 2026-10-03 test: preserve daemon socket path regression
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 049 — custody/daemon-socket-regression-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/daemon-socket-regression-train-safe
- **Git:** HEAD bdb507e9f81a3fc63124fe72b2bafc9c8cf9f267 | committed 2026-10-03T04:57:14+05:30 | DIVERGED | main-only 139 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name custody/daemon-socket-regression-20261002-40743; latest commit focuses on: test: preserve daemon socket path regression
- **Recently changed paths at tip:** crates/server/tests/daemon_long_path.rs
- **Recent commit history:**
  - bdb507e9 2026-10-03 test: preserve daemon socket path regression
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 050 — v2/discovery-dead-pid-test-salvage-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/Discovery-dead-pid-test-salvage-safe
- **Git:** HEAD 5e79fea3d9053f992b209767c499345e92d625c9 | committed 2026-10-05T06:55:55+05:30 | DIVERGED | main-only 73 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name v2/discovery-dead-pid-test-salvage-safe; latest commit focuses on: test(cli): reject dead pid discovery descriptor
- **Recently changed paths at tip:** crates/cli/tests/startup_readiness.rs
- **Recent commit history:**
  - 5e79fea3 2026-10-05 test(cli): reject dead pid discovery descriptor
  - d017068a 2026-10-05 test(cli): cover dead PID descriptor refusal
  - 7256f93d 2026-10-05 test(storage): use issued generation in perf fixture
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 051 — G1-endpoint-and-fixture-current-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G1-endpoint-and-fixture-current-train-safe
- **Git:** HEAD 066b8658af2295283187f4a4308863eae63dbe2d | committed 2026-10-03T19:28:29+05:30 | MERGED_ANCESTOR | main-only 107 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-endpoint-and-fixture-current-train-safe; latest commit focuses on: test(server): make long socket fixture path deterministic
- **Recently changed paths at tip:** crates/server/tests/daemon_socket_runtime.rs
- **Recent commit history:**
  - 066b8658 2026-10-03 test(server): make long socket fixture path deterministic
  - b2a08bb4 2026-10-03 fix(server): preflight unsafe daemon endpoints
  - 4dbcbf8e 2026-10-03 test(server): prepare frozen daemon runtime contract on current base

### 052 — G1-endpoint-rejection-repair-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G1-endpoint-rejection-repair-safe
- **Git:** HEAD b2a08bb4b06314d9e6cd6ec73e84c24e64ae1671 | committed 2026-10-03T18:54:16+05:30 | MERGED_ANCESTOR | main-only 108 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-endpoint-rejection-repair-safe; latest commit focuses on: fix(server): preflight unsafe daemon endpoints
- **Recently changed paths at tip:** crates/server/src/daemon.rs
- **Recent commit history:**
  - b2a08bb4 2026-10-03 fix(server): preflight unsafe daemon endpoints
  - 4dbcbf8e 2026-10-03 test(server): prepare frozen daemon runtime contract on current base
  - 4e7419b1 2026-10-03 bind release gates to current native runner

### 053 — G1-final-lint-repair-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G1-final-lint-repair-safe
- **Git:** HEAD 5bcea2cecb491c9de449b97fd45135482154ec85 | committed 2026-10-03T20:34:31+05:30 | DIVERGED | main-only 106 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-final-lint-repair-safe; latest commit focuses on: fix(server): remove unnecessary pid lock mutability
- **Recently changed paths at tip:** crates/server/src/daemon.rs
- **Recent commit history:**
  - 5bcea2ce 2026-10-03 fix(server): remove unnecessary pid lock mutability
  - d318d402 2026-10-03 fix(server): resolve baseline clippy diagnostics
  - 066b8658 2026-10-03 test(server): make long socket fixture path deterministic
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 054 — G1-linux-fixture-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G1-linux-fixture-maintenance-safe
- **Git:** HEAD 1ca48c6641e49fc1c00e7c6185c7d62ce370416c | committed 2026-10-03T19:04:04+05:30 | DIVERGED | main-only 109 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-linux-fixture-maintenance-safe; latest commit focuses on: test(server): make long socket fixture path deterministic
- **Recently changed paths at tip:** crates/server/tests/daemon_socket_runtime.rs
- **Recent commit history:**
  - 1ca48c66 2026-10-03 test(server): make long socket fixture path deterministic
  - 4dbcbf8e 2026-10-03 test(server): prepare frozen daemon runtime contract on current base
  - 4e7419b1 2026-10-03 bind release gates to current native runner
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 055 — G1-runtime-red-current-base-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G1-runtime-red-current-base-safe
- **Git:** HEAD a0bdd37c06c520e1712cf38a0b6e98a2cb860314 | committed 2026-10-03T10:13:23+05:30 | DIVERGED | main-only 112 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-runtime-red-current-base-safe; latest commit focuses on: test(server): make daemon socket contracts portable
- **Recently changed paths at tip:** crates/server/tests/daemon_socket_runtime.rs
- **Recent commit history:**
  - a0bdd37c 2026-10-03 test(server): make daemon socket contracts portable
  - f2347c3f 2026-10-03 chore(history): preserve final qualified original exact-delta tip
  - 0be4924a 2026-10-03 chore(history): preserve qualified original exact-delta tips
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 056 — G6-async-fixture-final-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G6-async-fixture-final-train-safe
- **Git:** HEAD a4cf64a598bbe1461e9fcfb15a6af1f468695659 | committed 2026-10-03T21:44:58+05:30 | MERGED_ANCESTOR | main-only 103 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name G6-async-fixture-final-train-safe; latest commit focuses on: test(server): use async mutex for activity fixture env lock
- **Recently changed paths at tip:** crates/server/tests/session_turn_activity_api.rs
- **Recent commit history:**
  - a4cf64a5 2026-10-03 test(server): use async mutex for activity fixture env lock
  - ac42eba6 2026-10-03 fix(server): remove unnecessary pid lock mutability
  - 2fdff4fa 2026-10-03 feat(g6): add browser resume authentication

### 057 — G6-auth-compatibility-tests-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G6-auth-compatibility-tests-safe
- **Git:** HEAD 40ff2f5b12834b5f4b46c027ec7e967e453f6a0b | committed 2026-10-03T19:22:16+05:30 | DIVERGED | main-only 139 | branch-only 10
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name G6-auth-compatibility-tests-safe; latest commit focuses on: test(web): align auth contracts with browser resume
- **Recently changed paths at tip:** web/src/lib/api.auth.test.mjs, web/src/lib/api.direct-auth.test.mjs, web/src/lib/api.refresh-auth.test.mjs
- **Recent commit history:**
  - 40ff2f5b 2026-10-03 test(web): align auth contracts with browser resume
  - 95022b69 2026-10-03 fix(server): make auth request mutable
  - c9873639 2026-10-03 feat(server): add browser resume capabilities
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 058 — G6-browser-resume-implementation-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G6-browser-resume-implementation-safe
- **Git:** HEAD a7798e9c70e3a965f7fe19488a13afe9026c5056 | committed 2026-10-03T19:08:03+05:30 | DIVERGED | main-only 139 | branch-only 10
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name G6-browser-resume-implementation-safe; latest commit focuses on: fix(server): import request body trait
- **Recently changed paths at tip:** crates/server/src/daemon_auth.rs
- **Recent commit history:**
  - a7798e9c 2026-10-03 fix(server): import request body trait
  - 95022b69 2026-10-03 fix(server): make auth request mutable
  - c9873639 2026-10-03 feat(server): add browser resume capabilities
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 059 — G6-current-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G6-current-train-safe
- **Git:** HEAD 2fdff4fa649a146d70c77da8a3debdf04c35d5ea | committed 2026-10-03T20:26:56+05:30 | MERGED_ANCESTOR | main-only 105 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name G6-current-train-safe; latest commit focuses on: feat(g6): add browser resume authentication
- **Recently changed paths at tip:** crates/server/src/browser_resume.rs, crates/server/src/daemon_auth.rs, crates/server/src/lib.rs, crates/server/tests/browser_resume_auth.rs
- **Recent commit history:**
  - 2fdff4fa 2026-10-03 feat(g6): add browser resume authentication
  - d318d402 2026-10-03 fix(server): resolve baseline clippy diagnostics
  - 066b8658 2026-10-03 test(server): make long socket fixture path deterministic

### 060 — G6-final-verification-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/G6-final-verification-train-safe
- **Git:** HEAD ac42eba635620543999105beb851f2dea790bb36 | committed 2026-10-03T20:44:15+05:30 | MERGED_ANCESTOR | main-only 104 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G6-final-verification-train-safe; latest commit focuses on: fix(server): remove unnecessary pid lock mutability
- **Recently changed paths at tip:** crates/server/src/daemon.rs
- **Recent commit history:**
  - ac42eba6 2026-10-03 fix(server): remove unnecessary pid lock mutability
  - 2fdff4fa 2026-10-03 feat(g6): add browser resume authentication
  - d318d402 2026-10-03 fix(server): resolve baseline clippy diagnostics

### 061 — N1-R1-current-base-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/N1-R1-current-base-train-safe
- **Git:** HEAD 4e7419b1d4774bc6e65b957142c92222dec0154f | committed 2026-10-03T16:04:13+05:30 | MERGED_ANCESTOR | main-only 110 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name N1-R1-current-base-train-safe; latest commit focuses on: bind release gates to current native runner
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, release/verify-native-utf8.py
- **Recent commit history:**
  - 4e7419b1 2026-10-03 bind release gates to current native runner
  - dabb2713 2026-10-03 chore(native): import verified lifecycle artifacts
  - f2347c3f 2026-10-03 chore(history): preserve final qualified original exact-delta tip

### 062 — salvage/shell-owned-group-timeout-product-20261005
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/Shell-owned-group-timeout-product-repair-safe
- **Git:** HEAD 0b77eb9033fd4ca60307318116e26d9dc3be7885 | committed 2026-10-05T11:38:09+05:30 | DIVERGED | main-only 73 | branch-only 5
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name salvage/shell-owned-group-timeout-product-20261005; latest commit focuses on: feat(tools): public execute timeout, bounded drain, owned process group
- **Recently changed paths at tip:** crates/tools/Cargo.toml, crates/tools/src/shell_tool.rs
- **Recent commit history:**
  - 0b77eb90 2026-10-05 feat(tools): public execute timeout, bounded drain, owned process group
  - 29706d59 2026-10-05 test(tools): pass helper pid path to timeout fixture
  - 496ef128 2026-10-05 tests: format shell lifetime fixtures
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 063 — salvage/db022-decoder-framing-test-only-20261005
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/E/Typed-tool-stream-framing-salvage-test-safe
- **Git:** HEAD 29c557bb3d6e630c5adfb65247dab4ab0afe5fc0 | committed 2026-10-05T09:59:29+05:30 | DIVERGED | main-only 73 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name salvage/db022-decoder-framing-test-only-20261005; latest commit focuses on: test(storage): restore original chunked assertion on real failed stream response
- **Recently changed paths at tip:** crates/storage/tests/typed_tool_history_http.rs
- **Recent commit history:**
  - 29c557bb 2026-10-05 test(storage): restore original chunked assertion on real failed stream response
  - dbced1f0 2026-10-05 test(storage): salvage tip decoder framing predicates into decoded_chunked_body helper
  - 7256f93d 2026-10-05 test(storage): use issued generation in perf fixture
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 064 — custody/format-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/format-safe
- **Git:** HEAD f87d7058c92d3977778f7fa3713aabe2eef9e1bf | committed 2026-10-02T21:42:23+05:30 | MERGED_ANCESTOR | main-only 271 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name custody/format-safe-20261002-40743; latest commit focuses on: style: format baseline Rust files
- **Recently changed paths at tip:** crates/cli/tests/linux_native_installer_contract.rs, crates/cli/tests/startup_readiness.rs, crates/sessions/src/compaction.rs, crates/sessions/tests/compaction_interior.rs
- **Recent commit history:**
  - f87d7058 2026-10-02 style: format baseline Rust files
  - b6284a84 2026-10-02 fix(cli): resolve native compiler compatibility errors
  - 37c4fe0f 2026-10-02 release: refresh native bracketed paste pin

### 065 — G0-agent-role-runtime-red-current-base-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G0-agent-role-runtime-red-current-base-safe
- **Git:** HEAD 1fe1f99f9c3bbd62f98c5713c006b03a55d43313 | committed 2026-10-03T16:54:09+05:30 | DIVERGED | main-only 112 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name G0-agent-role-runtime-red-current-base-safe; latest commit focuses on: test(server): add agent role runtime RED contracts
- **Recently changed paths at tip:** crates/server/tests/agent_roles.rs
- **Recent commit history:**
  - 1fe1f99f 2026-10-03 test(server): add agent role runtime RED contracts
  - f2347c3f 2026-10-03 chore(history): preserve final qualified original exact-delta tip
  - 0be4924a 2026-10-03 chore(history): preserve qualified original exact-delta tips
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 066 — G1-activity-fixture-lock-repair-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-activity-fixture-lock-repair-safe
- **Git:** HEAD 368a23c50cf74042b6668f17b77c538f0689e0c1 | committed 2026-10-03T21:38:28+05:30 | DIVERGED | main-only 106 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name G1-activity-fixture-lock-repair-safe; latest commit focuses on: test(server): use async mutex for activity fixture env lock
- **Recently changed paths at tip:** crates/server/tests/session_turn_activity_api.rs
- **Recent commit history:**
  - 368a23c5 2026-10-03 test(server): use async mutex for activity fixture env lock
  - 5bcea2ce 2026-10-03 fix(server): remove unnecessary pid lock mutability
  - d318d402 2026-10-03 fix(server): resolve baseline clippy diagnostics
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 067 — G1-daemon-runtime-current-base-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-daemon-runtime-current-base-train-safe
- **Git:** HEAD 5a32a7d1d0c46b6c503206c3b3351f6e19e6cd87 | committed 2026-10-03T17:05:41+05:30 | DIVERGED | main-only 112 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-daemon-runtime-current-base-train-safe; latest commit focuses on: test(server): prepare frozen daemon runtime contract on current base
- **Recently changed paths at tip:** Cargo.lock, crates/server/Cargo.toml, crates/server/src/daemon.rs, crates/server/tests/daemon_long_path.rs
- **Recent commit history:**
  - 5a32a7d1 2026-10-03 test(server): prepare frozen daemon runtime contract on current base
  - f2347c3f 2026-10-03 chore(history): preserve final qualified original exact-delta tip
  - 0be4924a 2026-10-03 chore(history): preserve qualified original exact-delta tips
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 068 — G1-daemon-runtime-integrated-base-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-daemon-runtime-integrated-base-train-safe
- **Git:** HEAD 4dbcbf8ed41b8157767c446a28c17c41070c54a5 | committed 2026-10-03T17:51:57+05:30 | MERGED_ANCESTOR | main-only 109 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-daemon-runtime-integrated-base-train-safe; latest commit focuses on: test(server): prepare frozen daemon runtime contract on current base
- **Recently changed paths at tip:** Cargo.lock, crates/server/Cargo.toml, crates/server/src/daemon.rs, crates/server/tests/daemon_long_path.rs
- **Recent commit history:**
  - 4dbcbf8e 2026-10-03 test(server): prepare frozen daemon runtime contract on current base
  - 4e7419b1 2026-10-03 bind release gates to current native runner
  - dabb2713 2026-10-03 chore(native): import verified lifecycle artifacts

### 069 — G1-G6-complete-maintenance-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-G6-complete-maintenance-train-safe
- **Git:** HEAD a41b363452fca6c6592df53dd03056c1e2d4193c | committed 2026-10-04T00:20:01+05:30 | MERGED_ANCESTOR | main-only 92 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name G1-G6-complete-maintenance-train-safe; latest commit focuses on: test(server): replace late-init with if-expression in poll
- **Recently changed paths at tip:** crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - a41b3634 2026-10-04 test(server): replace late-init with if-expression in poll
  - 193aea93 2026-10-03 test(server): qualify retained inactive scenario annotations
  - 7fc5dc9c 2026-10-03 test(server): scope last_poll binding inside poll loop

### 070 — G1-G6-native-web-maintenance-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-G6-native-web-maintenance-train-safe
- **Git:** HEAD 7d494e9ac7ff731351263f8e54a828e8bc0ce94a | committed 2026-10-04T00:12:25+05:30 | MERGED_ANCESTOR | main-only 96 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name G1-G6-native-web-maintenance-train-safe; latest commit focuses on: fix(server): remove unused rules injector import
- **Recently changed paths at tip:** crates/server/src/rules_inject.rs
- **Recent commit history:**
  - 7d494e9a 2026-10-04 fix(server): remove unused rules injector import
  - 8197153f 2026-10-03 fix(server): clean rules injector clippy warnings
  - bf9d851f 2026-10-03 test(server): use public module paths and fix mechanical clippy lints

### 071 — G1-G6-x64-browser-assets-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-G6-x64-browser-assets-train-safe
- **Git:** HEAD c9d2fa3187ae035d08102f782a7a3ec61529df16 | committed 2026-10-03T23:49:07+05:30 | MERGED_ANCESTOR | main-only 99 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name G1-G6-x64-browser-assets-train-safe; latest commit focuses on: build(web): refresh offline production bundle
- **Recently changed paths at tip:** crates/server/web_dist/assets/index-BUFkk7Km.js, crates/server/web_dist/assets/index-C41S0GuX.js, crates/server/web_dist/index.html
- **Recent commit history:**
  - c9d2fa31 2026-10-03 build(web): refresh offline production bundle
  - 8bb91e44 2026-10-03 feat(native): import verified x64 OpenTUI artifact
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard

### 072 — G1-G6-x64-native-import-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-G6-x64-native-import-train-safe
- **Git:** HEAD 8bb91e449f60fbffc28052b60d09b86f8d4855b5 | committed 2026-10-03T23:34:29+05:30 | MERGED_ANCESTOR | main-only 100 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name G1-G6-x64-native-import-train-safe; latest commit focuses on: feat(native): import verified x64 OpenTUI artifact
- **Recently changed paths at tip:** crates/opentui-bridge/native/artifacts.json, crates/opentui-bridge/native/lib/x86_64-unknown-linux-gnu/libopentui.so
- **Recent commit history:**
  - 8bb91e44 2026-10-03 feat(native): import verified x64 OpenTUI artifact
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
  - 871e328d 2026-10-03 fix(server): restore redacted Debug for daemon auth types

### 073 — G1-runtime-clippy-verification-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G1-runtime-clippy-verification-train-safe
- **Git:** HEAD d318d40273b7a521593028367d7dd7fe3bb20e00 | committed 2026-10-03T19:51:11+05:30 | MERGED_ANCESTOR | main-only 106 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name G1-runtime-clippy-verification-train-safe; latest commit focuses on: fix(server): resolve baseline clippy diagnostics
- **Recently changed paths at tip:** crates/server/src/app_runtime.rs, crates/server/src/clients.rs, crates/server/src/lib.rs, crates/server/src/remote_pty.rs
- **Recent commit history:**
  - d318d402 2026-10-03 fix(server): resolve baseline clippy diagnostics
  - 066b8658 2026-10-03 test(server): make long socket fixture path deterministic
  - b2a08bb4 2026-10-03 fix(server): preflight unsafe daemon endpoints

### 074 — G6-auth-clippy-repair-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-auth-clippy-repair-safe
- **Git:** HEAD 871e328db4395503b77659cc15a02e1e6a766a44 | committed 2026-10-03T22:38:20+05:30 | MERGED_ANCESTOR | main-only 102 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name G6-auth-clippy-repair-safe; latest commit focuses on: fix(server): restore redacted Debug for daemon auth types
- **Recently changed paths at tip:** crates/server/src/browser_resume.rs, crates/server/src/daemon_auth.rs
- **Recent commit history:**
  - 871e328d 2026-10-03 fix(server): restore redacted Debug for daemon auth types
  - a4cf64a5 2026-10-03 test(server): use async mutex for activity fixture env lock
  - ac42eba6 2026-10-03 fix(server): remove unnecessary pid lock mutability

### 075 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-browser-resume-contract-safe
- **Git:** HEAD 356d65c7d8dabf02b43402f3cbd72a7676eef05b | committed 2026-10-03T16:54:28+05:30 | DIVERGED | main-only 139 | branch-only 7
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name DETACHED; latest commit focuses on: test(server): repair browser resume HTTP fixture
- **Recently changed paths at tip:** crates/server/tests/browser_resume_auth.rs
- **Recent commit history:**
  - 356d65c7 2026-10-03 test(server): repair browser resume HTTP fixture
  - 3dc1f542 2026-10-03 test: refine browser resume contract evidence
  - fa1e4b50 2026-10-03 test: add browser resume authorization contract evidence
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 076 — G6-marker-readiness-fingerprint-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-marker-readiness-fingerprint-safe
- **Git:** HEAD 0d1398fd235465225735e904279887203c886fb8 | committed 2026-10-04T04:39:15+05:30 | MERGED_ANCESTOR | main-only 86 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name G6-marker-readiness-fingerprint-safe; latest commit focuses on: test(e2e): pin reviewed browser driver fingerprint
- **Recently changed paths at tip:** tests/e2e/web_browser_gate.py
- **Recent commit history:**
  - 0d1398fd 2026-10-04 test(e2e): pin reviewed browser driver fingerprint
  - f713e92b 2026-10-04 test(e2e): retry marker readiness on ENOENT
  - 23cddb99 2026-10-04 build(web): activate transcript text leaf assets

### 077 — G6-marker-readiness-test-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-marker-readiness-test-maintenance-safe
- **Git:** HEAD f713e92b21406c0269862c09aadcf37c39b1d161 | committed 2026-10-04T04:26:13+05:30 | MERGED_ANCESTOR | main-only 87 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name G6-marker-readiness-test-maintenance-safe; latest commit focuses on: test(e2e): retry marker readiness on ENOENT
- **Recently changed paths at tip:** tests/e2e/web_browser_journey.mjs
- **Recent commit history:**
  - f713e92b 2026-10-04 test(e2e): retry marker readiness on ENOENT
  - 23cddb99 2026-10-04 build(web): activate transcript text leaf assets
  - 50148acd 2026-10-04 fix(web): render transcript message text in dedicated leaf span

### 078 — G6-permission-ui-assets-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-permission-ui-assets-train-safe
- **Git:** HEAD ac725f5f60f4b61e048ac81b70ad96f12f8cfe1e | committed 2026-10-04T01:39:19+05:30 | MERGED_ANCESTOR | main-only 90 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name G6-permission-ui-assets-train-safe; latest commit focuses on: build(web): activate repaired permission UI assets
- **Recently changed paths at tip:** crates/server/web_dist/assets/index-C41S0GuX.js, crates/server/web_dist/assets/index-CjLNe1JJ.css, crates/server/web_dist/assets/index-DiCdyZQ4.css, crates/server/web_dist/assets/index-DtjLXB4Q.js
- **Recent commit history:**
  - ac725f5f 2026-10-04 build(web): activate repaired permission UI assets
  - 4d9e0e59 2026-10-04 feat(web): add pending permission dock with session-owned controllers
  - a41b3634 2026-10-04 test(server): replace late-init with if-expression in poll

### 079 — g6-permission-ui-repair
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-permission-ui-repair-safe
- **Git:** HEAD 4d9e0e595998e3a02440b8021cae0beb35c8883a | committed 2026-10-04T01:25:55+05:30 | MERGED_ANCESTOR | main-only 91 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name g6-permission-ui-repair; latest commit focuses on: feat(web): add pending permission dock with session-owned controllers
- **Recently changed paths at tip:** web/src/App.tsx, web/src/index.css
- **Recent commit history:**
  - 4d9e0e59 2026-10-04 feat(web): add pending permission dock with session-owned controllers
  - a41b3634 2026-10-04 test(server): replace late-init with if-expression in poll
  - 193aea93 2026-10-03 test(server): qualify retained inactive scenario annotations

### 080 — custody/G6-permission-ui-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-permission-ui-safe
- **Git:** HEAD 482d480012718d51407465e63b69b8ede4a0ac3e | committed 2026-10-03T05:32:33+05:30 | DIVERGED | main-only 139 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name custody/G6-permission-ui-20261002-40743; latest commit focuses on: fix(web): repair transcript boundary and permission lifetimes
- **Recently changed paths at tip:** crates/server/web_dist/assets/index-CC4ezSup.js, crates/server/web_dist/assets/index-Dh2n7rJs.js, crates/server/web_dist/index.html, web/src/App.tsx
- **Recent commit history:**
  - 482d4800 2026-10-03 fix(web): repair transcript boundary and permission lifetimes
  - 394353e0 2026-10-03 build(web): validate permission UI assets
  - c9f14b25 2026-10-03 fix(web): poll owned pending permissions over HTTP
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 081 — G6-provider-auth-fixture-lint-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-provider-auth-fixture-lint-safe
- **Git:** HEAD d3bda4672a41e4fa0603b59dcd223b9f758a6a35 | committed 2026-10-03T23:35:15+05:30 | DIVERGED | main-only 101 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name G6-provider-auth-fixture-lint-safe; latest commit focuses on: fix(server): clean rules injector clippy warnings
- **Recently changed paths at tip:** crates/server/src/rules_inject.rs, crates/server/tests/rules_inject.rs
- **Recent commit history:**
  - d3bda467 2026-10-03 fix(server): clean rules injector clippy warnings
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
  - 871e328d 2026-10-03 fix(server): restore redacted Debug for daemon auth types
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 082 — G6-release-fingerprint-closure-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-release-fingerprint-closure-safe
- **Git:** HEAD 0802445294fe3c03ce417399c55fa1a6132256ea | committed 2026-10-04T05:15:59+05:30 | MERGED_ANCESTOR | main-only 85 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name G6-release-fingerprint-closure-safe; latest commit focuses on: test(release): refreeze G6 browser fingerprints
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, tests/bootstrap/test_release_runtime_binding.py
- **Recent commit history:**
  - 08024452 2026-10-04 test(release): refreeze G6 browser fingerprints
  - 0d1398fd 2026-10-04 test(e2e): pin reviewed browser driver fingerprint
  - f713e92b 2026-10-04 test(e2e): retry marker readiness on ENOENT

### 083 — custody/G6-runner-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-runner-contract-safe
- **Git:** HEAD 3d4efe8cb6e4fde55022a456400e3ec91bc252a8 | committed 2026-10-03T02:46:45+05:30 | DIVERGED | main-only 272 | branch-only 5
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name custody/G6-runner-20261002-40743; latest commit focuses on: test(e2e): label frozen semantic G6 red receipts
- **Recently changed paths at tip:** tests/e2e/web_browser_gate.py
- **Recent commit history:**
  - 3d4efe8c 2026-10-03 test(e2e): label frozen semantic G6 red receipts
  - 0b50163c 2026-10-03 fix(test): preserve browser semantic red on fixture exit
  - 82461ff4 2026-10-03 fix(test): retain receipt after early runner failure
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 084 — custody/G6-test-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-test-safe
- **Git:** HEAD f18ad2fe90e4ea44c031549fb3494551733f68eb | committed 2026-10-02T21:38:53+05:30 | DIVERGED | main-only 272 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name custody/G6-test-safe-20261002-40743; latest commit focuses on: test(e2e): replace rejected G6 drafts with owned browser journey
- **Recently changed paths at tip:** tests/e2e/web_browser_journey.mjs, tests/e2e/web_tool_journey_fixture.py
- **Recent commit history:**
  - f18ad2fe 2026-10-02 test(e2e): replace rejected G6 drafts with owned browser journey
  - b6284a84 2026-10-02 fix(cli): resolve native compiler compatibility errors
  - 37c4fe0f 2026-10-02 release: refresh native bracketed paste pin
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 085 — G6-transcript-leaf-assets-train-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-transcript-leaf-assets-train-safe
- **Git:** HEAD 23cddb99ec50686091d264894b597529f1a30b53 | committed 2026-10-04T02:51:48+05:30 | MERGED_ANCESTOR | main-only 88 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name G6-transcript-leaf-assets-train-safe; latest commit focuses on: build(web): activate transcript text leaf assets
- **Recently changed paths at tip:** crates/server/web_dist/assets/index-5ae5cQCi.js, crates/server/web_dist/assets/index-DtjLXB4Q.js, crates/server/web_dist/index.html
- **Recent commit history:**
  - 23cddb99 2026-10-04 build(web): activate transcript text leaf assets
  - 50148acd 2026-10-04 fix(web): render transcript message text in dedicated leaf span
  - ac725f5f 2026-10-04 build(web): activate repaired permission UI assets

### 086 — g6-transcript-text-leaf-repair
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G6-transcript-text-leaf-repair-safe
- **Git:** HEAD 50148acd6fd89970f19bb0d76e5524bb7f3ae50e | committed 2026-10-04T02:39:17+05:30 | MERGED_ANCESTOR | main-only 89 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name g6-transcript-text-leaf-repair; latest commit focuses on: fix(web): render transcript message text in dedicated leaf span
- **Recently changed paths at tip:** web/src/App.tsx
- **Recent commit history:**
  - 50148acd 2026-10-04 fix(web): render transcript message text in dedicated leaf span
  - ac725f5f 2026-10-04 build(web): activate repaired permission UI assets
  - 4d9e0e59 2026-10-04 feat(web): add pending permission dock with session-owned controllers

### 087 — G7-owner-binding-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G7-owner-binding-maintenance-safe
- **Git:** HEAD f94978a2de1b68afda9dd52773964acdcdfcb27b | committed 2026-10-04T06:44:17+05:30 | MERGED_ANCESTOR | main-only 84 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name G7-owner-binding-maintenance-safe; latest commit focuses on: test(g7): bind primary client owner after terminal checks
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, tests/bootstrap/test_release_runtime_binding.py, tests/e2e/ubuntu_installed_golden.py
- **Recent commit history:**
  - f94978a2 2026-10-04 test(g7): bind primary client owner after terminal checks
  - 08024452 2026-10-04 test(release): refreeze G6 browser fingerprints
  - 0d1398fd 2026-10-04 test(e2e): pin reviewed browser driver fingerprint

### 088 — G7-primary-role-tracking-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G7-primary-role-tracking-maintenance-safe
- **Git:** HEAD 34665e4eae4bef4c4938230509d2de417642f872 | committed 2026-10-04T08:09:46+05:30 | MERGED_ANCESTOR | main-only 81 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name G7-primary-role-tracking-maintenance-safe; latest commit focuses on: test(g7): track only primary client launches
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, tests/bootstrap/test_release_runtime_binding.py, tests/e2e/ubuntu_installed_golden.py
- **Recent commit history:**
  - 34665e4e 2026-10-04 test(g7): track only primary client launches
  - 6999d31d 2026-10-04 test(g7): track latest primary PTY across restart
  - 00159e2e 2026-10-04 test(g7): inspect wrapped terminal script argv

### 089 — G7-request-evidence-reader-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G7-request-evidence-reader-maintenance-safe
- **Git:** HEAD cefc8c50f405139ee26c64e3183a636ddef5c860 | committed 2026-10-04T08:25:36+05:30 | MERGED_ANCESTOR | main-only 80 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name G7-request-evidence-reader-maintenance-safe; latest commit focuses on: test(g7): count recorded provider request evidence
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, tests/bootstrap/test_release_runtime_binding.py, tests/e2e/ubuntu_installed_golden.py
- **Recent commit history:**
  - cefc8c50 2026-10-04 test(g7): count recorded provider request evidence
  - 34665e4e 2026-10-04 test(g7): track only primary client launches
  - 6999d31d 2026-10-04 test(g7): track latest primary PTY across restart

### 090 — G7-restart-pty-tracking-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G7-restart-pty-tracking-maintenance-safe
- **Git:** HEAD 6999d31d14528f8cf63609a06314d9952ad59927 | committed 2026-10-04T07:47:43+05:30 | MERGED_ANCESTOR | main-only 82 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name G7-restart-pty-tracking-maintenance-safe; latest commit focuses on: test(g7): track latest primary PTY across restart
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, tests/bootstrap/test_release_runtime_binding.py, tests/e2e/ubuntu_installed_golden.py
- **Recent commit history:**
  - 6999d31d 2026-10-04 test(g7): track latest primary PTY across restart
  - 00159e2e 2026-10-04 test(g7): inspect wrapped terminal script argv
  - f94978a2 2026-10-04 test(g7): bind primary client owner after terminal checks

### 091 — custody/G7-test-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G7-test-safe
- **Git:** HEAD 06df5045b9803552ba9fdb328547235260125166 | committed 2026-10-02T22:58:36+05:30 | DIVERGED | main-only 272 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name custody/G7-test-safe-20261002-40743; latest commit focuses on: fix(e2e): use NUL byte escape in Git -z status parsing
- **Recently changed paths at tip:** tests/e2e/ubuntu_installed_golden.py
- **Recent commit history:**
  - 06df5045 2026-10-02 fix(e2e): use NUL byte escape in Git -z status parsing
  - 02eadfaa 2026-10-02 test(e2e): complete Ubuntu installed golden gate
  - b6284a84 2026-10-02 fix(cli): resolve native compiler compatibility errors
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 092 — G7-tracking-guard-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/G7-tracking-guard-maintenance-safe
- **Git:** HEAD 00159e2e61bd0a0448218ed62ada970a4e43c1ec | committed 2026-10-04T07:16:56+05:30 | MERGED_ANCESTOR | main-only 83 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name G7-tracking-guard-maintenance-safe; latest commit focuses on: test(g7): inspect wrapped terminal script argv
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, tests/bootstrap/test_release_runtime_binding.py, tests/e2e/ubuntu_installed_golden.py
- **Recent commit history:**
  - 00159e2e 2026-10-04 test(g7): inspect wrapped terminal script argv
  - f94978a2 2026-10-04 test(g7): bind primary client owner after terminal checks
  - 08024452 2026-10-04 test(release): refreeze G6 browser fingerprints

### 093 — custody/N1-canonical-train-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/N1-canonical-train-safe
- **Git:** HEAD ee93c81065a566d5a19023ea772cb62768aa9bec | committed 2026-10-03T04:29:48+05:30 | DIVERGED | main-only 139 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name custody/N1-canonical-train-20261002-40743; latest commit focuses on: chore: bind native artifacts and notices to canonical train
- **Recently changed paths at tip:** crates/opentui-bridge/native/NOTICES, crates/opentui-bridge/native/artifacts.json, crates/opentui-bridge/native/lib/aarch64-apple-darwin/libopentui.dylib, crates/opentui-bridge/native/lib/aarch64-unknown-linux-gnu/libopentui.so
- **Recent commit history:**
  - ee93c810 2026-10-03 chore: bind native artifacts and notices to canonical train
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 094 — custody/N1-native-activation-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/N1-native-activation-safe
- **Git:** HEAD 51b5fe3de64d280130d0becd4468ba680307ad1c | committed 2026-10-03T02:31:13+05:30 | DIVERGED | main-only 145 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name custody/N1-native-activation-20261002-40743; latest commit focuses on: Complete pinned uucode native notices
- **Recently changed paths at tip:** crates/opentui-bridge/native/NOTICES, crates/opentui-bridge/native/artifacts.json, crates/opentui-bridge/native/sbom.json
- **Recent commit history:**
  - 51b5fe3d 2026-10-03 Complete pinned uucode native notices
  - 95e5e4aa 2026-10-03 build(native): activate source-bound OpenTUI artifacts
  - 789badd0 2026-10-02 Merge commit 'd35f3d30bc6f717610a261cd902501cc1b56ed55' into custody/R1-integrated-prep-20261002-40743
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 095 — custody/N1-native-portability-test-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/N1-native-portability-test-safe
- **Git:** HEAD 02d7ec5aeca00584bfb157cd4b4cbf0e6add45d8 | committed 2026-10-03T05:21:20+05:30 | DIVERGED | main-only 139 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name custody/N1-native-portability-test-20261002-40743; latest commit focuses on: test: make native lifecycle fixture platform portable
- **Recently changed paths at tip:** crates/opentui-bridge/tests/native_terminal_lifecycle.rs
- **Recent commit history:**
  - 02d7ec5a 2026-10-03 test: make native lifecycle fixture platform portable
  - ee93c810 2026-10-03 chore: bind native artifacts and notices to canonical train
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 096 — custody/N1-pty-observation-final-format-20261002
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/N1-pty-observation-final-format-safe
- **Git:** HEAD 52180251584764da98718fbcbb351fb52e94db20 | committed 2026-10-03T07:45:45+05:30 | DIVERGED | main-only 139 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name custody/N1-pty-observation-final-format-20261002; latest commit focuses on: test: format native lifecycle fixture
- **Recently changed paths at tip:** crates/opentui-bridge/tests/native_terminal_lifecycle.rs
- **Recent commit history:**
  - 52180251 2026-10-03 test: format native lifecycle fixture
  - 3e155b0a 2026-10-03 test: close PTY marker observation race
  - 02d7ec5a 2026-10-03 test: make native lifecycle fixture platform portable
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 097 — custody/N1-pty-observation-repair-20261002
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/N1-pty-observation-repair-safe
- **Git:** HEAD 3e155b0ab4bbe7d37e59decd3cc7236e8a2719fc | committed 2026-10-03T07:15:46+05:30 | DIVERGED | main-only 139 | branch-only 3
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name custody/N1-pty-observation-repair-20261002; latest commit focuses on: test: close PTY marker observation race
- **Recently changed paths at tip:** crates/opentui-bridge/tests/native_terminal_lifecycle.rs
- **Recent commit history:**
  - 3e155b0a 2026-10-03 test: close PTY marker observation race
  - 02d7ec5a 2026-10-03 test: make native lifecycle fixture platform portable
  - ee93c810 2026-10-03 chore: bind native artifacts and notices to canonical train
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 098 — persistent-daemon-terminal-lifetime-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/PERSISTENT-DAEMON-terminal-lifetime-safe
- **Git:** HEAD 85ae7432bbb745d9c42879e0fae01b7f8bb0c975 | committed 2026-10-04T11:19:57+05:30 | DIVERGED | main-only 80 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name persistent-daemon-terminal-lifetime-safe; latest commit focuses on: test(cli): freeze persistent daemon terminal lifetime
- **Recently changed paths at tip:** crates/cli/tests/daemon_terminal_persistence.rs
- **Recent commit history:**
  - 85ae7432 2026-10-04 test(cli): freeze persistent daemon terminal lifetime
  - cefc8c50 2026-10-04 test(g7): count recorded provider request evidence
  - 34665e4e 2026-10-04 test(g7): track only primary client launches
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 099 — custody/R1-integrated-prep-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-integrated-prep
- **Git:** HEAD 789badd0526313966c28b6b80a19769a8608d00d | committed 2026-10-02T23:35:10+05:30 | MERGED_ANCESTOR | main-only 145 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name custody/R1-integrated-prep-20261002-40743; latest commit focuses on: Merge commit 'd35f3d30bc6f717610a261cd902501cc1b56ed55' into custody/R1-integrated-prep-20261002-40743
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 789badd0 2026-10-02 Merge commit 'd35f3d30bc6f717610a261cd902501cc1b56ed55' into custody/R1-integrated-prep-20261002-40743
  - 7c944757 2026-10-02 Merge commit '96552faec4ffd876889a2c07b201475dcb8c34cc' into custody/R1-integrated-prep-20261002-40743
  - d35f3d30 2026-10-02 fix: repair R1 release workflow contract

### 100 — custody/R1-platform-provenance-repair-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-platform-provenance-repair-safe
- **Git:** HEAD 68d2b76f6b655c0f1c601ae37b86149a19680def | committed 2026-10-03T00:49:25+05:30 | MERGED_ANCESTOR | main-only 142 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name custody/R1-platform-provenance-repair-20261002-40743; latest commit focuses on: fix: bind mac/web provenance to distinct controller-selected artifacts
- **Recently changed paths at tip:** .github/workflows/release-gates.yml
- **Recent commit history:**
  - 68d2b76f 2026-10-03 fix: bind mac/web provenance to distinct controller-selected artifacts
  - 64492a0d 2026-10-03 test: tighten provenance selector identity checks
  - 461734b6 2026-10-03 test: freeze platform provenance selection defect

### 101 — branchcustody/R1-platform-provenance-test-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-platform-provenance-test-safe
- **Git:** HEAD 64492a0d53016e773f1779937b35a196eaea6a2a | committed 2026-10-03T00:35:02+05:30 | MERGED_ANCESTOR | main-only 143 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name branchcustody/R1-platform-provenance-test-20261002-40743; latest commit focuses on: test: tighten provenance selector identity checks
- **Recently changed paths at tip:** tests/release-gates/test_platform_provenance_selection.py
- **Recent commit history:**
  - 64492a0d 2026-10-03 test: tighten provenance selector identity checks
  - 461734b6 2026-10-03 test: freeze platform provenance selection defect
  - 789badd0 2026-10-02 Merge commit 'd35f3d30bc6f717610a261cd902501cc1b56ed55' into custody/R1-integrated-prep-20261002-40743

### 102 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-product-verify
- **Git:** HEAD d9fa8aca293e3711b57a11ef01fd3e6e73b0a96a | committed 2026-10-02T21:28:59+05:30 | MERGED_ANCESTOR | main-only 342 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: Bind release artifacts to trusted provenance
- **Recently changed paths at tip:** release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - d9fa8aca 2026-10-02 Bind release artifacts to trusted provenance
  - 6b898e0d 2026-10-02 test(release): expose receipt artifact cross-binding holes
  - 2817d210 2026-10-02 security: bind release gates to trusted provenance

### 103 — custody/R1-repair-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-repair-safe
- **Git:** HEAD d9fa8aca293e3711b57a11ef01fd3e6e73b0a96a | committed 2026-10-02T21:28:59+05:30 | MERGED_ANCESTOR | main-only 342 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name custody/R1-repair-safe-20261002-40743; latest commit focuses on: Bind release artifacts to trusted provenance
- **Recently changed paths at tip:** release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - d9fa8aca 2026-10-02 Bind release artifacts to trusted provenance
  - 6b898e0d 2026-10-02 test(release): expose receipt artifact cross-binding holes
  - 2817d210 2026-10-02 security: bind release gates to trusted provenance

### 104 — R1-runtime-binding-repair-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-runtime-binding-base-safe
- **Git:** HEAD 28d3a0b9b4128f631c8a6cbd5a8201ab2351e42b | committed 2026-10-03T04:39:16+05:30 | MERGED_ANCESTOR | main-only 138 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name R1-runtime-binding-repair-20261002-40743; latest commit focuses on: test: freeze release runtime binding contracts
- **Recently changed paths at tip:** tests/bootstrap/test_release_runtime_binding.py, tests/e2e/ubuntu_installed_golden.py, tests/e2e/web_browser_gate.py, tests/e2e/web_browser_journey.mjs
- **Recent commit history:**
  - 28d3a0b9 2026-10-03 test: freeze release runtime binding contracts
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency

### 105 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-runtime-binding-integrated-gate-checkout
- **Git:** HEAD 7424198e5a14650ba6facdd91852388ab2379e39 | committed 2026-10-03T06:00:52+05:30 | MERGED_ANCESTOR | main-only 135 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: remove unused rustup capability option
- **Recently changed paths at tip:** release/run_release_gates.py
- **Recent commit history:**
  - 7424198e 2026-10-03 remove unused rustup capability option
  - 42b2e0d0 2026-10-03 bind release runtime capabilities after provenance checks
  - 61a66ea7 2026-10-03 repair release runtime gate bindings

### 106 — R1-runtime-binding-repair-safe-fresh-v2
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-runtime-binding-repair-safe-fresh-v2
- **Git:** HEAD 7424198e5a14650ba6facdd91852388ab2379e39 | committed 2026-10-03T06:00:52+05:30 | MERGED_ANCESTOR | main-only 135 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name R1-runtime-binding-repair-safe-fresh-v2; latest commit focuses on: remove unused rustup capability option
- **Recently changed paths at tip:** release/run_release_gates.py
- **Recent commit history:**
  - 7424198e 2026-10-03 remove unused rustup capability option
  - 42b2e0d0 2026-10-03 bind release runtime capabilities after provenance checks
  - 61a66ea7 2026-10-03 repair release runtime gate bindings

### 107 — custody/R1-runtime-binding-test-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-runtime-binding-test-safe
- **Git:** HEAD cc7ad69d198cc6711bdee36d97f592f6b2ddea82 | committed 2026-10-03T04:11:36+05:30 | DIVERGED | main-only 139 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name custody/R1-runtime-binding-test-20261002-40743; latest commit focuses on: test: correct R1 runtime binding red contract
- **Recently changed paths at tip:** tests/bootstrap/test_release_runtime_binding.py
- **Recent commit history:**
  - cc7ad69d 2026-10-03 test: correct R1 runtime binding red contract
  - 41bee946 2026-10-03 test: freeze R1 release runtime binding red contract
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 108 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-verify
- **Git:** HEAD 6b898e0d89de10ec95a3c9856e7b43c38305c0ee | committed 2026-10-02T21:21:17+05:30 | MERGED_ANCESTOR | main-only 343 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: test(release): expose receipt artifact cross-binding holes
- **Recently changed paths at tip:** tests/release-gates/test_receipt_validation.py
- **Recent commit history:**
  - 6b898e0d 2026-10-02 test(release): expose receipt artifact cross-binding holes
  - 2817d210 2026-10-02 security: bind release gates to trusted provenance
  - 41797d8e 2026-10-02 security: harden R1 release gate contracts

### 109 — custody/R1-workflow-repair-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-workflow-repair-safe
- **Git:** HEAD d35f3d30bc6f717610a261cd902501cc1b56ed55 | committed 2026-10-02T23:26:43+05:30 | MERGED_ANCESTOR | main-only 339 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name custody/R1-workflow-repair-20261002-40743; latest commit focuses on: fix: repair R1 release workflow contract
- **Recently changed paths at tip:** .github/workflows/release-gates.yml
- **Recent commit history:**
  - d35f3d30 2026-10-02 fix: repair R1 release workflow contract
  - 96552fae 2026-10-02 test: accept pinned checkout fallback syntax
  - 39d11101 2026-10-02 test: validate R1 workflow provenance wiring

### 110 — custody/R1-workflow-test-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/R1-workflow-test-safe
- **Git:** HEAD 96552faec4ffd876889a2c07b201475dcb8c34cc | committed 2026-10-02T23:05:52+05:30 | MERGED_ANCESTOR | main-only 340 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name custody/R1-workflow-test-safe-20261002-40743; latest commit focuses on: test: accept pinned checkout fallback syntax
- **Recently changed paths at tip:** tests/release-gates/test_workflow_validation.py
- **Recent commit history:**
  - 96552fae 2026-10-02 test: accept pinned checkout fallback syntax
  - 39d11101 2026-10-02 test: validate R1 workflow provenance wiring
  - d9fa8aca 2026-10-02 Bind release artifacts to trusted provenance

### 111 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/r1-worktree-b628
- **Git:** HEAD b6284a8440d801da1bb8cad152b4b51ce70cc7fe | committed 2026-10-02T20:12:34+05:30 | MERGED_ANCESTOR | main-only 272 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: fix(cli): resolve native compiler compatibility errors
- **Recently changed paths at tip:** Cargo.lock, crates/cli/Cargo.toml, crates/cli/src/tui_entry.rs, worklog/C1-compiler-compatibility.md
- **Recent commit history:**
  - b6284a84 2026-10-02 fix(cli): resolve native compiler compatibility errors
  - 37c4fe0f 2026-10-02 release: refresh native bracketed paste pin
  - b18ed34a 2026-10-02 Merge commit 'ea86ca51ffeea2f9355de88e83c8d3373ac1332e' into v2/C1N7-prepared-20261002

### 112 — release-native-current-binding-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/release-native-current-binding-safe
- **Git:** HEAD 80998a7bc1012729c4a40294a7911300a3e4afec | committed 2026-10-03T08:01:40+05:30 | DIVERGED | main-only 135 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name release-native-current-binding-safe; latest commit focuses on: bind release gates to current native runner
- **Recently changed paths at tip:** release/release-gates.manifest.template.json, release/verify-native-utf8.py
- **Recent commit history:**
  - 80998a7b 2026-10-03 bind release gates to current native runner
  - 7424198e 2026-10-03 remove unused rustup capability option
  - 42b2e0d0 2026-10-03 bind release runtime capabilities after provenance checks
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 113 — custody/S1-ask-contract-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/S1-ask-contract-safe
- **Git:** HEAD 79cff62028d3ec88110c56e90165ef13d307721d | committed 2026-10-03T00:32:55+05:30 | DIVERGED | main-only 433 | branch-only 8
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name custody/S1-ask-contract-20261002-40743; latest commit focuses on: test(security): freeze ask approval contract
- **Recently changed paths at tip:** crates/security/tests/human_approval_ask_adversarial.rs
- **Recent commit history:**
  - 79cff620 2026-10-03 test(security): freeze ask approval contract
  - a13f6e2a 2026-10-03 repair live permission approval and cancellation plumbing
  - 2498e8ea 2026-10-02 test: diagnose S1 interrupt pending lifecycle
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 114 — custody/S1-canonical-train-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/S1-canonical-train-safe
- **Git:** HEAD 5c36ceac5c8509e5f4a2ecc22400fcb74537e9f6 | committed 2026-10-03T03:02:40+05:30 | MERGED_ANCESTOR | main-only 140 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name custody/S1-canonical-train-20261002-40743; latest commit focuses on: chore: declare security test tempfile dependency
- **Recently changed paths at tip:** Cargo.lock, crates/security/Cargo.toml
- **Recent commit history:**
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency
  - ea527b54 2026-10-03 fix: integrate scoped approval and interruption settlement
  - 68d2b76f 2026-10-03 fix: bind mac/web provenance to distinct controller-selected artifacts

### 115 — custody/S1-contract-restoration-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/S1-contract-restoration-safe
- **Git:** HEAD 34b983caecb77b14e69b79af913df6fa23146214 | committed 2026-10-03T03:40:23+05:30 | MERGED_ANCESTOR | main-only 139 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name custody/S1-contract-restoration-20261002-40743; latest commit focuses on: test(server): restore frozen session contracts
- **Recently changed paths at tip:** crates/server/tests/session_interrupt_live.rs, crates/server/tests/session_permission_live.rs
- **Recent commit history:**
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency
  - ea527b54 2026-10-03 fix: integrate scoped approval and interruption settlement

### 116 — custody/S1-final-repair-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/S1-final-repair-safe
- **Git:** HEAD d92a2a7d5bb32e9d32569cb40ede3899e1ab4b91 | committed 2026-10-03T01:02:43+05:30 | DIVERGED | main-only 433 | branch-only 10
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name custody/S1-final-repair-20261002-40743; latest commit focuses on: fix(server): settle permission-gated tool batches safely
- **Recently changed paths at tip:** crates/security/src/lib.rs, crates/server/src/lib.rs, crates/server/src/run_owner.rs, crates/tools/src/file_ops.rs
- **Recent commit history:**
  - d92a2a7d 2026-10-03 fix(server): settle permission-gated tool batches safely
  - 42c7bd79 2026-10-03 test(storage): restore accepted same-batch stop contract
  - 79cff620 2026-10-03 test(security): freeze ask approval contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 117 — custody/S1-repair-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/S1-repair-safe
- **Git:** HEAD a13f6e2acc3c581936b9b49dace9331023261dbb | committed 2026-10-03T00:16:26+05:30 | DIVERGED | main-only 433 | branch-only 7
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name custody/S1-repair-safe-20261002-40743; latest commit focuses on: repair live permission approval and cancellation plumbing
- **Recently changed paths at tip:** crates/security/src/lib.rs, crates/server/src/lib.rs, crates/server/src/run_owner.rs, crates/tools/src/file_ops.rs
- **Recent commit history:**
  - a13f6e2a 2026-10-03 repair live permission approval and cancellation plumbing
  - 2498e8ea 2026-10-02 test: diagnose S1 interrupt pending lifecycle
  - 936ba215 2026-10-02 test: complete S1 adversarial permission controls
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 118 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/S1-verify
- **Git:** HEAD 2498e8ea2f67de40b9ed472eafd6fbc5234cf104 | committed 2026-10-02T22:24:38+05:30 | DIVERGED | main-only 433 | branch-only 6
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name DETACHED; latest commit focuses on: test: diagnose S1 interrupt pending lifecycle
- **Recently changed paths at tip:** crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - 2498e8ea 2026-10-02 test: diagnose S1 interrupt pending lifecycle
  - 936ba215 2026-10-02 test: complete S1 adversarial permission controls
  - 37a812a2 2026-10-02 test: freeze independent adversarial audit fixtures
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 119 — WouterE/server-clippy-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-clippy-maintenance-safe
- **Git:** HEAD a1b01e940bda6727533fd2cba9a855d303f7bfe1 | committed 2026-10-03T19:36:48+05:30 | DIVERGED | main-only 110 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name WouterE/server-clippy-maintenance-safe; latest commit focuses on: fix(server): resolve baseline clippy diagnostics
- **Recently changed paths at tip:** crates/server/src/app_runtime.rs, crates/server/src/clients.rs, crates/server/src/lib.rs, crates/server/src/remote_pty.rs
- **Recent commit history:**
  - a1b01e94 2026-10-03 fix(server): resolve baseline clippy diagnostics
  - 4e7419b1 2026-10-03 bind release gates to current native runner
  - dabb2713 2026-10-03 chore(native): import verified lifecycle artifacts
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 120 — WouterE/server-public-module-test-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-public-module-test-maintenance-safe
- **Git:** HEAD e315331b1fe1bb61fa220d7e8d0dcf7da8aa48a5 | committed 2026-10-03T23:43:46+05:30 | DIVERGED | main-only 101 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name WouterE/server-public-module-test-maintenance-safe; latest commit focuses on: test(server): use public module paths and fix mechanical clippy lints
- **Recently changed paths at tip:** crates/server/tests/acp_bridge.rs, crates/server/tests/acp_files.rs, crates/server/tests/chat_composer.rs, crates/server/tests/control_decode.rs
- **Recent commit history:**
  - e315331b 2026-10-03 test(server): use public module paths and fix mechanical clippy lints
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
  - 871e328d 2026-10-03 fix(server): restore redacted Debug for daemon auth types
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 121 — server-rules-injector-final-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-rules-injector-final-maintenance-safe
- **Git:** HEAD 1fb480a7126153105ac6d010200d8a3c4dd3de58 | committed 2026-10-04T00:00:58+05:30 | DIVERGED | main-only 101 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name server-rules-injector-final-maintenance-safe; latest commit focuses on: fix(server): remove unused rules injector import
- **Recently changed paths at tip:** crates/server/src/rules_inject.rs
- **Recent commit history:**
  - 1fb480a7 2026-10-04 fix(server): remove unused rules injector import
  - d3bda467 2026-10-03 fix(server): clean rules injector clippy warnings
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 122 — server-rules-injector-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-rules-injector-maintenance-safe
- **Git:** HEAD d3bda4672a41e4fa0603b59dcd223b9f758a6a35 | committed 2026-10-03T23:35:15+05:30 | DIVERGED | main-only 101 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name server-rules-injector-maintenance-safe; latest commit focuses on: fix(server): clean rules injector clippy warnings
- **Recently changed paths at tip:** crates/server/src/rules_inject.rs, crates/server/tests/rules_inject.rs
- **Recent commit history:**
  - d3bda467 2026-10-03 fix(server): clean rules injector clippy warnings
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
  - 871e328d 2026-10-03 fix(server): restore redacted Debug for daemon auth types
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 123 — server-s1-fixture-final-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-s1-fixture-final-safe
- **Git:** HEAD 3ade003ebeaad0e4ca583abd4f5a76438e564596 | committed 2026-10-04T00:11:31+05:30 | DIVERGED | main-only 101 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name server-s1-fixture-final-safe; latest commit focuses on: test(server): replace late-init with if-expression in poll
- **Recently changed paths at tip:** crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - 3ade003e 2026-10-04 test(server): replace late-init with if-expression in poll
  - d10df81d 2026-10-03 test(server): qualify retained inactive scenario annotations
  - 032a03fa 2026-10-03 test(server): scope last_poll binding inside poll loop
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 124 — server-s1-fixture-maintenance-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-s1-fixture-maintenance-safe
- **Git:** HEAD 3eb915e293ac21bcf7aa16d3f798d0216e3f503e | committed 2026-10-03T23:45:39+05:30 | DIVERGED | main-only 101 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name server-s1-fixture-maintenance-safe; latest commit focuses on: test(server): clear baseline Clippy on S1 fixture maintenance
- **Recently changed paths at tip:** crates/server/tests/session_interrupt_live.rs, crates/server/tests/session_permission_live.rs, crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - 3eb915e2 2026-10-03 test(server): clear baseline Clippy on S1 fixture maintenance
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
  - 871e328d 2026-10-03 fix(server): restore redacted Debug for daemon auth types
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 125 — server-s1-fixture-poll-scope-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-s1-fixture-poll-scope-safe
- **Git:** HEAD 032a03fa85a4be57e380ead02b84a80aa4fa1aa1 | committed 2026-10-03T23:52:15+05:30 | DIVERGED | main-only 101 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name server-s1-fixture-poll-scope-safe; latest commit focuses on: test(server): scope last_poll binding inside poll loop
- **Recently changed paths at tip:** crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - 032a03fa 2026-10-03 test(server): scope last_poll binding inside poll loop
  - 3eb915e2 2026-10-03 test(server): clear baseline Clippy on S1 fixture maintenance
  - 11910aae 2026-10-03 test(server): drop uncalled auth helper and collapse transfer-encoding guard
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 126 — server-s1-fixture-qualified-safe
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/server-s1-fixture-qualified-safe
- **Git:** HEAD d10df81d8acb48b55dd13a448d12a904daf39bfc | committed 2026-10-03T23:58:39+05:30 | DIVERGED | main-only 101 | branch-only 3
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name server-s1-fixture-qualified-safe; latest commit focuses on: test(server): qualify retained inactive scenario annotations
- **Recently changed paths at tip:** crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - d10df81d 2026-10-03 test(server): qualify retained inactive scenario annotations
  - 032a03fa 2026-10-03 test(server): scope last_poll binding inside poll loop
  - 3eb915e2 2026-10-03 test(server): clear baseline Clippy on S1 fixture maintenance
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 127 — custody/session-fixture-salvage-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/session-fixture-salvage-safe
- **Git:** HEAD 40aade7cd7c5945eae2deedede528f2f6ab376e5 | committed 2026-10-03T02:45:44+05:30 | DIVERGED | main-only 142 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name custody/session-fixture-salvage-20261002-40743; latest commit focuses on: test: salvage agent_roles and daemon_long_path isolated test candidates (PREPARED_NOT_EXECUTED)
- **Recently changed paths at tip:** crates/server/tests/agent_roles.rs, crates/server/tests/daemon_long_path.rs
- **Recent commit history:**
  - 40aade7c 2026-10-03 test: salvage agent_roles and daemon_long_path isolated test candidates (PREPARED_NOT_EXECUTED)
  - 68d2b76f 2026-10-03 fix: bind mac/web provenance to distinct controller-selected artifacts
  - 64492a0d 2026-10-03 test: tighten provenance selector identity checks
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 128 — custody/session-fixture-train-verify-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/session-fixture-train-verify-safe
- **Git:** HEAD 26eeaa51d979bed1d43f7eb675e20ff0a6776bdc | committed 2026-10-03T04:46:42+05:30 | DIVERGED | main-only 139 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Subagent execution, delegation, handoffs, follow-ups and background tasks. Branch name custody/session-fixture-train-verify-20261002-40743; latest commit focuses on: test(server): restore isolated agent role and daemon path tests
- **Recently changed paths at tip:** crates/server/tests/agent_roles.rs, crates/server/tests/daemon_long_path.rs
- **Recent commit history:**
  - 26eeaa51 2026-10-03 test(server): restore isolated agent role and daemon path tests
  - 34b983ca 2026-10-03 test(server): restore frozen session contracts
  - 5c36ceac 2026-10-03 chore: declare security test tempfile dependency
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 129 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/Shell-lifetime-test-owner-safe
- **Git:** HEAD 496ef128ca59c72643a1f9154c67c266d49ad8fb | committed 2026-10-05T07:59:12+05:30 | DIVERGED | main-only 73 | branch-only 3
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name DETACHED; latest commit focuses on: tests: format shell lifetime fixtures
- **Recently changed paths at tip:** crates/tools/tests/shell_tool_bounds.rs, crates/tools/tests/shell_tool_process_tree.rs
- **Recent commit history:**
  - 496ef128 2026-10-05 tests: format shell lifetime fixtures
  - 6df132ea 2026-10-05 tests: make shell lifetime fixtures self bounded
  - 4ed708af 2026-10-05 test: make shell lifecycle fixture cleanup ownership-safe
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 130 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/convergence-fast-20261002-40743/Shell-timeout-fixture-argument-repair-safe
- **Git:** HEAD 29706d595b1f9f219cfc25cc050db1b5d8f5334c | committed 2026-10-05T09:07:38+05:30 | DIVERGED | main-only 73 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name DETACHED; latest commit focuses on: test(tools): pass helper pid path to timeout fixture
- **Recently changed paths at tip:** crates/tools/tests/shell_tool_bounds.rs
- **Recent commit history:**
  - 29706d59 2026-10-05 test(tools): pass helper pid path to timeout fixture
  - 496ef128 2026-10-05 tests: format shell lifetime fixtures
  - 6df132ea 2026-10-05 tests: make shell lifetime fixtures self bounded
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 131 — lane/D1-discovery-integration-y52o0gi3
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/D1-discovery-integr-y52o0gi3
- **Git:** HEAD 259570ba7eb59a2b39b4cce75cd55eda8fc24336 | committed 2026-10-02T14:51:16+05:30 | MERGED_ANCESTOR | main-only 350 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name lane/D1-discovery-integration-y52o0gi3; latest commit focuses on: sessions: add pinned upstream compaction interior policy
- **Recently changed paths at tip:** crates/sessions/src/compaction.rs, crates/sessions/src/lib.rs, crates/sessions/tests/compaction_interior.rs, worklog/P1-COMPACTION-INTERIOR.md
- **Recent commit history:**
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
  - e6f235fb 2026-10-02 History-only preservation: bfa974ffa17302cd91af7403a2850608cb06e996

### 132 — D1-real-discovery-auth
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/d1-real-disc-auth
- **Git:** HEAD e23d9953f153183fc9f456b9f4937e79095ad97b | committed 2026-10-02T15:39:04+05:30 | MERGED_ANCESTOR | main-only 349 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name D1-real-discovery-auth; latest commit focuses on: test(D1): real discovery+auth e2e for daemon_client discover_from_path
- **Recently changed paths at tip:** crates/cli/src/daemon_client.rs, worklog/D1-REAL-DISCOVERY-AUTH.md
- **Recent commit history:**
  - e23d9953 2026-10-02 test(D1): real discovery+auth e2e for daemon_client discover_from_path
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d

### 133 — lane/D1-review-fix-e23
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/D1-review-fix-e23
- **Git:** HEAD c64a5d2b9ec7b3770c6e6ffac100a460e42d9c2e | committed 2026-10-02T15:53:53+05:30 | MERGED_ANCESTOR | main-only 348 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name lane/D1-review-fix-e23; latest commit focuses on: test(D1): review fix - unique PID+counter temp root with panic-safe guard
- **Recently changed paths at tip:** crates/cli/src/daemon_client.rs, worklog/D1-REAL-DISCOVERY-AUTH.md
- **Recent commit history:**
  - c64a5d2b 2026-10-02 test(D1): review fix - unique PID+counter temp root with panic-safe guard
  - e23d9953 2026-10-02 test(D1): real discovery+auth e2e for daemon_client discover_from_path
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy

### 134 — lane/DB-019-review-candidate
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB-019
- **Git:** HEAD f7dea8f7708519fe27aa5d3a419dae591ae15968 | committed 2026-09-29T10:36:47+05:30 | DIVERGED | main-only 707 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name lane/DB-019-review-candidate; latest commit focuses on: DB-019: stream bounded history metadata
- **Recently changed paths at tip:** crates/storage/src/lib.rs
- **Recent commit history:**
  - f7dea8f7 2026-09-29 DB-019: stream bounded history metadata
  - 344bac74 2026-09-29 DB-019: persist typed history candidate
  - 46029ece 2026-09-29 prepare DB021 DB022 RED test candidates
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 135 — lane/DB-021
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB-021
- **Git:** HEAD de77c37ae477234c4ee324f3e3fba25ce6bdfce8 | committed 2026-09-29T07:25:38+05:30 | DIVERGED | main-only 709 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name lane/DB-021; latest commit focuses on: DB-021: add typed history migration RED tests
- **Recently changed paths at tip:** crates/storage/tests/typed_history.rs, tasks/completion/claims.json, worklog/DB-021.md
- **Recent commit history:**
  - de77c37a 2026-09-29 DB-021: add typed history migration RED tests
  - cc3a409e 2026-09-29 register APP012 typed history RED lanes
  - d7bc401e 2026-09-28 TEMP integrate verified TUI native projection
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 136 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/db-red-integration
- **Git:** HEAD 46029ece25aa0bf409033881f9eb6f415f438858 | committed 2026-09-29T08:29:07+05:30 | MERGED_ANCESTOR | main-only 707 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: prepare DB021 DB022 RED test candidates
- **Recently changed paths at tip:** crates/storage/tests/typed_history.rs, crates/storage/tests/typed_tool_history_http.rs, worklog/DB-021.md, worklog/DB-022.md
- **Recent commit history:**
  - 46029ece 2026-09-29 prepare DB021 DB022 RED test candidates
  - d1ab680a 2026-09-29 register native interactive repair lanes
  - cc3a409e 2026-09-29 register APP012 typed history RED lanes

### 137 — lane/DB-019-metadata-repair
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB019-clean-repair
- **Git:** HEAD 3fbbc6646db5c35e1dc5171b57840e27f86f10cd | committed 2026-09-29T13:33:08+05:30 | DIVERGED | main-only 707 | branch-only 7
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name lane/DB-019-metadata-repair; latest commit focuses on: DB-019: fix shared round query borrowing
- **Recently changed paths at tip:** crates/storage/src/lib.rs, worklog/DB-019.md
- **Recent commit history:**
  - 3fbbc664 2026-09-29 DB-019: fix shared round query borrowing
  - 1c670330 2026-09-29 DB-019: share retained round identities
  - 852d6c2b 2026-09-29 DB-019: charge round identity once per history
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 138 — proposal/DB019-component-test-registration
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB019-component-test-registration
- **Git:** HEAD 94b6ec80c979c655725a8be2d7953185c219fa26 | committed 2026-09-29T14:22:14+05:30 | DIVERGED | main-only 702 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Model/provider registry, authentication, streaming and provider integration. Branch name proposal/DB019-component-test-registration; latest commit focuses on: DB-023: prepare test-author base on DB-019 source
- **Recently changed paths at tip:** crates/storage/src/lib.rs, worklog/DB-019.md
- **Recent commit history:**
  - 94b6ec80 2026-09-29 DB-023: prepare test-author base on DB-019 source
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration
  - e8f84a06 2026-09-29 DB-023: register typed-history component test proposal
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 139 — integration/DB019-VERIFIED-CANDIDATE
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB019-integration
- **Git:** HEAD 80c06210695e13f43eff5375b105a1aaa3ea7dd8 | committed 2026-09-29T13:51:07+05:30 | DIVERGED | main-only 704 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name integration/DB019-VERIFIED-CANDIDATE; latest commit focuses on: DB-019: publish verified integration candidate
- **Recently changed paths at tip:** crates/storage/src/lib.rs, external/DB019-INTEGRATION-RECEIPT.md, external/db019-v9-lib.log, external/db019-v9-typed_history.log
- **Recent commit history:**
  - 80c06210 2026-09-29 DB-019: publish verified integration candidate
  - 5312b60b 2026-09-29 TUI-015: register native renderer lifecycle verification proposal
  - cacad26a 2026-09-29 record controller blocked RED fences
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 140 — integration/DB022-correction
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB022-correction-integration
- **Git:** HEAD 61d473ab6e2967069fd1f23acbd7219518d7b7c6 | committed 2026-09-29T18:38:50+05:30 | DIVERGED | main-only 696 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name integration/DB022-correction; latest commit focuses on: apply approved DB-022 stream assertion correction
- **Recently changed paths at tip:** crates/storage/tests/typed_tool_history_http.rs
- **Recent commit history:**
  - 61d473ab 2026-09-29 apply approved DB-022 stream assertion correction
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 141 — lane/DB-023
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/DB023-author
- **Git:** HEAD f92124e27ab59c4ec3841777653d52466b7d1b27 | committed 2026-09-29T15:21:11+05:30 | DIVERGED | main-only 702 | branch-only 6
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name lane/DB-023; latest commit focuses on: DB-023: apply structured empty-round correction
- **Recently changed paths at tip:** crates/storage/tests/typed_history_component.rs, worklog/DB-023.md
- **Recent commit history:**
  - f92124e2 2026-09-29 DB-023: apply structured empty-round correction
  - d0055620 2026-09-29 DB-023: apply approved empty-round assertion correction
  - cb88d3a6 2026-09-29 DB-023: cover positive incomplete tool round
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 142 — integration/FEATURE-CANDIDATE-DB019-DB023
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/FEATURE-INTEGRATION-SPINE
- **Git:** HEAD c58850daefb39e3793121ce8dff3fb5cc5c6babe | committed 2026-09-29T14:54:13+05:30 | MERGED_ANCESTOR | main-only 700 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name integration/FEATURE-CANDIDATE-DB019-DB023; latest commit focuses on: DB-023: cover positive incomplete tool round
- **Recently changed paths at tip:** crates/storage/tests/typed_history_component.rs, worklog/DB-023.md
- **Recent commit history:**
  - c58850da 2026-09-29 DB-023: cover positive incomplete tool round
  - 1ccde620 2026-09-29 DB-019: fix shared round query borrowing
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration

### 143 — integration/FEATURE-STORAGE-GREEN-v1
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/FEATURE-STORAGE-GREEN-v1
- **Git:** HEAD 51caadd7e25ee0c3d13152ecdceea1fb69ee0c1e | committed 2026-09-29T15:28:19+05:30 | MERGED_ANCESTOR | main-only 697 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name integration/FEATURE-STORAGE-GREEN-v1; latest commit focuses on: integrate storage typed history GREEN component
- **Recently changed paths at tip:** tasks/completion/claims.json
- **Recent commit history:**
  - 51caadd7 2026-09-29 integrate storage typed history GREEN component
  - 94defec0 2026-09-29 DB-023: apply structured empty-round correction
  - 4cb28549 2026-09-29 DB-019: fix shared round query borrowing

### 144 — h2-history-preserve
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/h2-worktree
- **Git:** HEAD b34d16ecebfee31036ce17bb0e3ab5a937dc5ea9 | committed 2026-10-02T19:02:42+05:30 | MERGED_ANCESTOR | main-only 308 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name h2-history-preserve; latest commit focuses on: Merge commit 'f34aa4f123ff506e893a8e69759ccda619a9789b' into h2-history-preserve
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - b34d16ec 2026-10-02 Merge commit 'f34aa4f123ff506e893a8e69759ccda619a9789b' into h2-history-preserve
  - 38f30158 2026-10-02 Merge commit '1a34d5e618741e7337a288ebbd96c4d13de5bfb2' into h2-history-preserve
  - 20f9b18b 2026-10-02 Merge commit '7ab94b84b4469b45033948d590b8e41e84c4283f' into h2-history-preserve

### 145 — lane/APP-012-phase1-v2
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/lane-APP-012-phase1-v2
- **Git:** HEAD 8422a9efcf25a5fc857f200abc5ce2c4e622220f | committed 2026-09-30T07:23:50+05:30 | DIVERGED | main-only 763 | branch-only 17
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name lane/APP-012-phase1-v2; latest commit focuses on: APP-012: record native artifact compile blocker
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/APP-012.md
- **Recent commit history:**
  - 8422a9ef 2026-09-30 APP-012: record native artifact compile blocker
  - cbc3968e 2026-09-30 coord(APP-012): reopen after approved test-path correction
  - 429f9359 2026-09-30 plan(APP-012): wire golden journey to Cargo test target
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 146 — lane/SHIP-001-workflow-v2
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/lane-SHIP-001-workflow-v2
- **Git:** HEAD ddbc99f612614862884b1c40385dc1be122c8a8e | committed 2026-09-30T07:26:57+05:30 | DIVERGED | main-only 763 | branch-only 19
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name lane/SHIP-001-workflow-v2; latest commit focuses on: review(SHIP-001): reject unsafe workflow candidate
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/SHIP-001.md
- **Recent commit history:**
  - ddbc99f6 2026-09-30 review(SHIP-001): reject unsafe workflow candidate
  - f369ebdb 2026-09-30 lane(SHIP-001): release workflow real subset - 22 pins, locked triple builds, SBOM/provenance, real sign+fail-closed; frozen 4/6 pass, T04/T05 installer blocked
  - 81a06296 2026-09-30 coord(SHIP-001): reopen fail-closed workflow implementation
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 147 — lane/SHIP-004-phase1
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/lane-SHIP-004-phase1
- **Git:** HEAD e477cc420c96015bee990a991a38a45a1dd209d0 | committed 2026-09-30T01:18:17+05:30 | DIVERGED | main-only 763 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name lane/SHIP-004-phase1; latest commit focuses on: SHIP-004: correct stale-proof RED contract
- **Recently changed paths at tip:** tasks/completion/claims.json, tests/release/full_scope/test_full_scope.py, worklog/SHIP-004.md
- **Recent commit history:**
  - e477cc42 2026-09-30 SHIP-004: correct stale-proof RED contract
  - 1b72b196 2026-09-30 SHIP-004 RED: full-scope release proof 5/5 fail for missing evidence (sha a567d2f5) — blocked pending implementation/freeze authority
  - 8a91a7b4 2026-09-21 Complete-app wave 21-Sep: 27 verify lanes (20 GREEN completed + 11 diagnosed blocked), 3 integrator mod prewires, WEB-HINT + WEB-CANVAS artifacts landed — server lib 205/205, agents lib 34/34, tools lib 111/111 green, zero test edits
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 148 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/LINUX-installer-registration
- **Git:** HEAD 115facc2f3366c8bdbe45774dd9b03af69ebc0f6 | committed 2026-09-29T14:20:35+05:30 | MERGED_ANCESTOR | main-only 702 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: DB-023: narrow fork scope in registration
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration
  - e8f84a06 2026-09-29 DB-023: register typed-history component test proposal
  - 5312b60b 2026-09-29 TUI-015: register native renderer lifecycle verification proposal

### 149 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/LINUX-registration-additive-resume
- **Git:** HEAD 62f6fed44c410c9b6d53f1ef619fe483522070d0 | committed 2026-09-29T15:12:57+05:30 | MERGED_ANCESTOR | main-only 700 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name DETACHED; latest commit focuses on: proposal: make startup readiness RED checkpoint nonblocking
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 62f6fed4 2026-09-29 proposal: make startup readiness RED checkpoint nonblocking
  - 9663a63f 2026-09-29 proposal: register authenticated startup readiness lanes
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration

### 150 — v2/live-permission-interrupt-correction-y52o0gi3
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/live-permission-interrupt-correction-y52o0gi3
- **Git:** HEAD 4fa46232fdb0840b052d24194a85765a23a53b09 | committed 2026-10-02T08:17:51+05:30 | DIVERGED | main-only 449 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name v2/live-permission-interrupt-correction-y52o0gi3; latest commit focuses on: test(server): correct live permission and interrupt contracts
- **Recently changed paths at tip:** crates/server/tests/session_interrupt_live.rs, crates/server/tests/session_permission_live.rs, worklog/V2-LIVE-INTERRUPT-CONTRACT.md, worklog/V2-LIVE-PERMISSION-CONTRACT.md
- **Recent commit history:**
  - 4fa46232 2026-10-02 test(server): correct live permission and interrupt contracts
  - 180c55ee 2026-10-02 chore: refresh merge strategy ledger
  - 4d1c42f7 2026-10-02 docs(strategy): record phase merge reduction and cleanup
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 151 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/merge-policy-unblock-180-y52o0gi3/preclear-luna-round2/candidate
- **Git:** HEAD 096169461f5c356fa0b969bd5f8199f3ad1b1d4a | committed 2026-09-23T23:47:28-07:00 | DIVERGED | main-only 763 | branch-only 182
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: POLICY-STRUCTURED-DELEGATION-WORKER-CORRECTION: align WORKER.md with canonical AGENTS.md verifier corrections
- **Recently changed paths at tip:** .agents/WORKER.md, tasks/completion/claims.json, worklog/POLICY-STRUCTURED-DELEGATION-WORKER-CORRECTION.md
- **Recent commit history:**
  - 09616946 2026-09-23 POLICY-STRUCTURED-DELEGATION-WORKER-CORRECTION: align WORKER.md with canonical AGENTS.md verifier corrections
  - a0acefa7 2026-09-23 Land VERIFY-LANDING completion: status in-progress->completed with evidence note (session ses_f2de883efffe5RnnnwTfZQ0Yn4)
  - 9875f621 2026-09-23 POLICY-STRUCTURED-DELEGATION-AGENTS-CORRECTION: land structured delegation prompt corrections
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 152 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/merge-policy-unblock-180-y52o0gi3/worktree
- **Git:** HEAD 3a3b4b9fa0e8a211996704b2c5f1a6df65ad7330 | committed 2026-10-02T10:09:45+05:30 | DIVERGED | main-only 449 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: docs: add policy-preclear frontier merge adapter
- **Recently changed paths at tip:** docs/MERGE_STRATEGY.md, tools/merge-policy-unblock/merge_frontier_driver.py
- **Recent commit history:**
  - 3a3b4b9f 2026-10-02 docs: add policy-preclear frontier merge adapter
  - 180c55ee 2026-10-02 chore: refresh merge strategy ledger
  - 4d1c42f7 2026-10-02 docs(strategy): record phase merge reduction and cleanup
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 153 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/merge-run-20261001-20261001T213133-25441/worktrees/final-combined-308fcdd-verify
- **Git:** HEAD 308fcdd1f31ef52256273710c2787b28cf3eafdc | committed 2026-10-01T23:31:21+05:30 | MERGED_ANCESTOR | main-only 468 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: merge-engine merge-run-20261001-20261001T213133-25441 L4 pair-00-final-accounting-v3-run2 23383d18e09b + 93bc1cb7cd62
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 308fcdd1 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L4 pair-00-final-accounting-v3-run2 23383d18e09b + 93bc1cb7cd62
  - 23383d18 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L1 pair-02 3c6a2ae51c45 + b6edc28a8532
  - 93bc1cb7 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L0 bucket-08 7d459872b29c + 7153bb34dcb9

### 154 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/merge-run-20261001-20261001T213133-25441/worktrees/L1-174685f-verify
- **Git:** HEAD 174685f5f7796a799d5a88342dd1264d6a2b1d09 | committed 2026-10-01T23:00:26+05:30 | DIVERGED | main-only 497 | branch-only 13
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: merge-engine merge-run-20261001-20261001T213133-25441 L1 pair-03 c81bf19f3709 + 79b48cd99790
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 174685f5 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L1 pair-03 c81bf19f3709 + 79b48cd99790
  - c81bf19f 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L0 bucket-06 9920c0616741 + 6e796088dc1f
  - 79b48cd9 2026-10-01 merge-engine merge-run-20261001-20261001T213133-25441 L0 bucket-07 6533f317e40f + 5f35e070c85c
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 155 — v2/merge-ready-20261001-y52o0gi3
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/merge-run-20261001-20261001T213133-25441/worktrees/merge-ready-20261001
- **Git:** HEAD 180c55eedc3aeeb52fac29cceea8b70715cba6e0 | committed 2026-10-02T01:25:45+05:30 | MERGED_ANCESTOR | main-only 449 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name v2/merge-ready-20261001-y52o0gi3; latest commit focuses on: chore: refresh merge strategy ledger
- **Recently changed paths at tip:** worklog/MERGE-STRATEGY-20261001.md, worklog/V2-WORKTREE-MERGE-STATUS.md
- **Recent commit history:**
  - 180c55ee 2026-10-02 chore: refresh merge strategy ledger
  - 4d1c42f7 2026-10-02 docs(strategy): record phase merge reduction and cleanup
  - 82308b90 2026-10-02 chore(plan): remove process-only phase1 transfer artifacts

### 156 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/merge-run-20261001-20261001T213133-25441/worktrees/post-retry-d8489d63baf569ab749aaa48cbe7e23bdde6db39-verify
- **Git:** HEAD d8489d63baf569ab749aaa48cbe7e23bdde6db39 | committed 2026-10-02T00:16:02+05:30 | MERGED_ANCESTOR | main-only 452 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: merge-engine retry final-pass-v1 189fc21fc814 + 257c01e5dc28
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - d8489d63 2026-10-02 merge-engine retry final-pass-v1 189fc21fc814 + 257c01e5dc28
  - 189fc21f 2026-10-02 merge-engine retry final-pass-v1 31e8d5a62cc2 + 6e796088dc1f
  - 31e8d5a6 2026-10-02 merge-engine retry final-pass-v1 246faa3f25d7 + 5f35e070c85c

### 157 — candidate/N1-native-terminal-reset-last
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/N1-native-terminal-reset-last
- **Git:** HEAD ee8dc3a7a029f3f1b17d838579bbdefecd18b4ed | committed 2026-10-02T14:23:43+05:30 | DIVERGED | main-only 351 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name candidate/N1-native-terminal-reset-last; latest commit focuses on: fix(native): write paste reset after terminal restoration
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/N1-NATIVE-RESET-ORDER.md
- **Recent commit history:**
  - ee8dc3a7 2026-10-02 fix(native): write paste reset after terminal restoration
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
  - e6f235fb 2026-10-02 History-only preservation: bfa974ffa17302cd91af7403a2850608cb06e996
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 158 — candidate/N2-native-output-drain
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/N2-native-output-drain
- **Git:** HEAD 925c240574f1f741158563541edb18b3cd460a81 | committed 2026-10-02T15:02:24+05:30 | DIVERGED | main-only 351 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name candidate/N2-native-output-drain; latest commit focuses on: fix(native): drain terminal reset output before release
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/N2-NATIVE-OUTPUT-DRAIN.md
- **Recent commit history:**
  - 925c2405 2026-10-02 fix(native): drain terminal reset output before release
  - ee8dc3a7 2026-10-02 fix(native): write paste reset after terminal restoration
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 159 — diag/N4-native-reset-channel
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/N4-native-reset-channel
- **Git:** HEAD 1b97404dc401849148918d5abb5bba776428b01c | committed 2026-10-02T15:00:49+05:30 | DIVERGED | main-only 351 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name diag/N4-native-reset-channel; latest commit focuses on: fix(native): drain terminal reset output before release
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/N2-NATIVE-OUTPUT-DRAIN.md
- **Recent commit history:**
  - 1b97404d 2026-10-02 fix(native): drain terminal reset output before release
  - ee8dc3a7 2026-10-02 fix(native): write paste reset after terminal restoration
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 160 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/n7-native-observer
- **Git:** HEAD ea86ca51ffeea2f9355de88e83c8d3373ac1332e | committed 2026-10-02T19:17:07+05:30 | MERGED_ANCESTOR | main-only 342 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name DETACHED; latest commit focuses on: test: treat PTY EOF as terminal observer completion
- **Recently changed paths at tip:** tests/e2e/native_bracketed_paste.py, worklog/N7-private-observer-evidence.md
- **Recent commit history:**
  - ea86ca51 2026-10-02 test: treat PTY EOF as terminal observer completion
  - f6a73d01 2026-10-02 test: drain native PTY while child exits
  - be659402 2026-10-02 Merge commit 'c64a5d2b9ec7b3770c6e6ffac100a460e42d9c2e' into integration/T1-D1-20261002

### 161 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/native-accept-180
- **Git:** HEAD 180c55eedc3aeeb52fac29cceea8b70715cba6e0 | committed 2026-10-02T01:25:45+05:30 | MERGED_ANCESTOR | main-only 449 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: chore: refresh merge strategy ledger
- **Recently changed paths at tip:** worklog/MERGE-STRATEGY-20261001.md, worklog/V2-WORKTREE-MERGE-STATUS.md
- **Recent commit history:**
  - 180c55ee 2026-10-02 chore: refresh merge strategy ledger
  - 4d1c42f7 2026-10-02 docs(strategy): record phase merge reduction and cleanup
  - 82308b90 2026-10-02 chore(plan): remove process-only phase1 transfer artifacts

### 162 — v2/native-reset-diag-current-20261001
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/native-reset-diag-current
- **Git:** HEAD bf9d2ac00deb1a39c02f166cebd42cf3b232f1fe | committed 2026-10-02T09:19:45+05:30 | DIVERGED | main-only 449 | branch-only 5
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name v2/native-reset-diag-current-20261001; latest commit focuses on: diag(native): trace current reset lifecycle
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs
- **Recent commit history:**
  - bf9d2ac0 2026-10-02 diag(native): trace current reset lifecycle
  - dbb6412a 2026-10-02 Merge commit '4fa46232fdb0840b052d24194a85765a23a53b09' into v2/prepared-combined-20261001
  - 324a83de 2026-10-02 Merge commit '73966a40118df538c5dc5ce4577ded6fb48f964d' into v2/prepared-combined-20261001
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 163 — v2/P1-provider-session-y52o0gi3
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/P1-provider-session-y52o0gi3
- **Git:** HEAD 259570ba7eb59a2b39b4cce75cd55eda8fc24336 | committed 2026-10-02T14:51:16+05:30 | MERGED_ANCESTOR | main-only 350 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name v2/P1-provider-session-y52o0gi3; latest commit focuses on: sessions: add pinned upstream compaction interior policy
- **Recently changed paths at tip:** crates/sessions/src/compaction.rs, crates/sessions/src/lib.rs, crates/sessions/tests/compaction_interior.rs, worklog/P1-COMPACTION-INTERIOR.md
- **Recent commit history:**
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
  - e6f235fb 2026-10-02 History-only preservation: bfa974ffa17302cd91af7403a2850608cb06e996

### 164 — integration/phase1-completion-20260929
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/phase1-integration
- **Git:** HEAD d382fdfd8966052c81ef7ad10a56d87314ab8a73 | committed 2026-09-30T07:27:35+05:30 | DIVERGED | main-only 763 | branch-only 19
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name integration/phase1-completion-20260929; latest commit focuses on: review(SHIP-001): reject unsafe workflow candidate
- **Recently changed paths at tip:** tasks/completion/claims.json, worklog/SHIP-001.md
- **Recent commit history:**
  - d382fdfd 2026-09-30 review(SHIP-001): reject unsafe workflow candidate
  - 008c87d4 2026-09-30 APP-012: record native artifact compile blocker
  - 81a06296 2026-09-30 coord(SHIP-001): reopen fail-closed workflow implementation
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 165 — v2/prepared-combined-20261001
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/prepared-v2-1790910767
- **Git:** HEAD dbb6412ace66f4cd32620be700cb6dc9b399d450 | committed 2026-10-02T08:42:59+05:30 | DIVERGED | main-only 449 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name v2/prepared-combined-20261001; latest commit focuses on: Merge commit '4fa46232fdb0840b052d24194a85765a23a53b09' into v2/prepared-combined-20261001
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - dbb6412a 2026-10-02 Merge commit '4fa46232fdb0840b052d24194a85765a23a53b09' into v2/prepared-combined-20261001
  - 324a83de 2026-10-02 Merge commit '73966a40118df538c5dc5ce4577ded6fb48f964d' into v2/prepared-combined-20261001
  - 4fa46232 2026-10-02 test(server): correct live permission and interrupt contracts
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 166 — proposal/DISC-120-installer-rollback
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/proposal-DISC-120-installer-rollback
- **Git:** HEAD 9bae192704343a26398174b794280064645edde4 | committed 2026-09-30T07:10:53+05:30 | DIVERGED | main-only 763 | branch-only 18
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name proposal/DISC-120-installer-rollback; latest commit focuses on: proposal(DISC-120): stage installer rollback repair task
- **Recently changed paths at tip:** tasks/completion/discovered.json
- **Recent commit history:**
  - 9bae1927 2026-09-30 proposal(DISC-120): stage installer rollback repair task
  - 81a06296 2026-09-30 coord(SHIP-001): reopen fail-closed workflow implementation
  - cbc3968e 2026-09-30 coord(APP-012): reopen after approved test-path correction
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 167 — proposal/DISC-121-native-artifacts
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/proposal-DISC-121-native-artifacts
- **Git:** HEAD 6cb5b88d340c24390d0f38232a4b6d432c7c90bc | committed 2026-09-30T07:25:57+05:30 | DIVERGED | main-only 763 | branch-only 19
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name proposal/DISC-121-native-artifacts; latest commit focuses on: proposal(DISC-121): register native artifact repair
- **Recently changed paths at tip:** tasks/completion/discovered.json
- **Recent commit history:**
  - 6cb5b88d 2026-09-30 proposal(DISC-121): register native artifact repair
  - 008c87d4 2026-09-30 APP-012: record native artifact compile blocker
  - 81a06296 2026-09-30 coord(SHIP-001): reopen fail-closed workflow implementation
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 168 — proposal/ledger-reconciliation
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/proposal-ledger-reconciliation
- **Git:** HEAD eff9dbd9b2c1a5a8b2a2c78724ca07d6b87644b7 | committed 2026-09-30T09:12:23+05:30 | DIVERGED | main-only 763 | branch-only 23
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name proposal/ledger-reconciliation; latest commit focuses on: plan: slice Phase 1 from 21 independent review sessions
- **Recently changed paths at tip:** worklog/PHASE1-21-REVIEW-PLAN.md
- **Recent commit history:**
  - eff9dbd9 2026-09-30 plan: slice Phase 1 from 21 independent review sessions
  - ae40106b 2026-09-30 review: correct installer ownership and rollback design
  - 56f055e6 2026-09-30 review: independently reproduce native candidate frozen failures
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 169 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/PROV025-registration
- **Git:** HEAD 115facc2f3366c8bdbe45774dd9b03af69ebc0f6 | committed 2026-09-29T14:20:35+05:30 | MERGED_ANCESTOR | main-only 702 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: DB-023: narrow fork scope in registration
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration
  - e8f84a06 2026-09-29 DB-023: register typed-history component test proposal
  - 5312b60b 2026-09-29 TUI-015: register native renderer lifecycle verification proposal

### 170 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/prov030-red-verify-001
- **Git:** HEAD 2798d151dd20f05408cb600384f0a944c6576600 | committed 2026-09-29T19:58:14+05:30 | MERGED_ANCESTOR | main-only 693 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: clarify Ubuntu acceptance evidence wording
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite

### 171 — r1-1-template-materialization
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-1-template-materialization
- **Git:** HEAD 480a2df9ed0df3ce485343fe81bbc584b423eb1f | committed 2026-10-02T16:08:16+05:30 | MERGED_ANCESTOR | main-only 347 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name r1-1-template-materialization; latest commit focuses on: fix R1 template materialization fail-closed
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/receipts.py, release/release-gates.manifest.template.json, release/run_release_gates.py
- **Recent commit history:**
  - 480a2df9 2026-10-02 fix R1 template materialization fail-closed
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy

### 172 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-2-security-workflow
- **Git:** HEAD 1b8ed868922a3bbb0d9b96dd9daa4606fba6b917 | committed 2026-10-02T16:38:18+05:30 | MERGED_ANCESTOR | main-only 346 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: secure R1 release materialization and workflows
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/materialize_release_manifest.py, release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - 1b8ed868 2026-10-02 secure R1 release materialization and workflows
  - 480a2df9 2026-10-02 fix R1 template materialization fail-closed
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915

### 173 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-3-successor
- **Git:** HEAD 1b8ed868922a3bbb0d9b96dd9daa4606fba6b917 | committed 2026-10-02T16:38:18+05:30 | MERGED_ANCESTOR | main-only 346 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: secure R1 release materialization and workflows
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/materialize_release_manifest.py, release/receipts.py, release/run_release_gates.py
- **Recent commit history:**
  - 1b8ed868 2026-10-02 secure R1 release materialization and workflows
  - 480a2df9 2026-10-02 fix R1 template materialization fail-closed
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915

### 174 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-4-release-gates
- **Git:** HEAD 2817d210e3afdaeee6c4cf110d637b693dbe1bf5 | committed 2026-10-02T19:08:58+05:30 | MERGED_ANCESTOR | main-only 344 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: security: bind release gates to trusted provenance
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/receipts.py, release/run_release_gates.py, tests/release-gates/test_receipt_validation.py
- **Recent commit history:**
  - 2817d210 2026-10-02 security: bind release gates to trusted provenance
  - 41797d8e 2026-10-02 security: harden R1 release gate contracts
  - 1b8ed868 2026-10-02 secure R1 release materialization and workflows

### 175 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-4-test-owner
- **Git:** HEAD 2817d210e3afdaeee6c4cf110d637b693dbe1bf5 | committed 2026-10-02T19:08:58+05:30 | MERGED_ANCESTOR | main-only 344 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: security: bind release gates to trusted provenance
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/receipts.py, release/run_release_gates.py, tests/release-gates/test_receipt_validation.py
- **Recent commit history:**
  - 2817d210 2026-10-02 security: bind release gates to trusted provenance
  - 41797d8e 2026-10-02 security: harden R1 release gate contracts
  - 1b8ed868 2026-10-02 secure R1 release materialization and workflows

### 176 — integration/r1-static-20261002154915
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-integration-20261002154915
- **Git:** HEAD f5f440d8f4ea7085409a06f10343494945fef6c0 | committed 2026-10-02T15:49:15+05:30 | MERGED_ANCESTOR | main-only 348 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name integration/r1-static-20261002154915; latest commit focuses on: Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy
  - 703b6d6f 2026-10-02 feat(release): exact-SHA gate contract driver for mac/web/ubuntu tool gates (R1)

### 177 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/r1-post-f5f440d8f4ea7085409a06f10343494945fef6c0
- **Git:** HEAD f5f440d8f4ea7085409a06f10343494945fef6c0 | committed 2026-10-02T15:49:15+05:30 | MERGED_ANCESTOR | main-only 348 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - f5f440d8 2026-10-02 Merge branch 'refs/heads/v2/r1-release-gates' into integration/r1-static-20261002154915
  - 259570ba 2026-10-02 sessions: add pinned upstream compaction interior policy
  - 703b6d6f 2026-10-02 feat(release): exact-SHA gate contract driver for mac/web/ubuntu tool gates (R1)

### 178 — custody/R1-test-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/R1-test-safe-20261002-2025-40743
- **Git:** HEAD 6b898e0d89de10ec95a3c9856e7b43c38305c0ee | committed 2026-10-02T21:21:17+05:30 | MERGED_ANCESTOR | main-only 343 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name custody/R1-test-safe-20261002-40743; latest commit focuses on: test(release): expose receipt artifact cross-binding holes
- **Recently changed paths at tip:** tests/release-gates/test_receipt_validation.py
- **Recent commit history:**
  - 6b898e0d 2026-10-02 test(release): expose receipt artifact cross-binding holes
  - 2817d210 2026-10-02 security: bind release gates to trusted provenance
  - 41797d8e 2026-10-02 security: harden R1 release gate contracts

### 179 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/S1-candidate-9dc74a25-independent-audit
- **Git:** HEAD 37a812a2e314b795fbb33d8616daf61f0bc743a1 | committed 2026-10-02T19:37:09+05:30 | DIVERGED | main-only 433 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name DETACHED; latest commit focuses on: test: freeze independent adversarial audit fixtures
- **Recently changed paths at tip:** Cargo.lock, crates/security/Cargo.toml, crates/security/tests/human_approval_adversarial.rs, crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - 37a812a2 2026-10-02 test: freeze independent adversarial audit fixtures
  - 289742ac 2026-10-02 test: make adversarial live regressions genuine
  - 372e7e92 2026-10-02 test: add adversarial approval and live lifecycle contracts
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 180 — v2/S1-live-permission-interrupt
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/S1-live-permission-interrupt
- **Git:** HEAD 9dc74a25a272bd79bd80684bd75a87dbdf9667c5 | committed 2026-10-02T17:23:39+05:30 | DIVERGED | main-only 433 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name v2/S1-live-permission-interrupt; latest commit focuses on: repair live permission approval and interrupt semantics
- **Recently changed paths at tip:** crates/security/src/lib.rs, crates/server/src/lib.rs, crates/server/src/run_owner.rs, crates/server/tests/session_interrupt_live.rs
- **Recent commit history:**
  - 9dc74a25 2026-10-02 repair live permission approval and interrupt semantics
  - 06804a07 2026-10-02 Merge commit '8b5b6ef9595713db34d1a2719f84caa6c543c443' into HEAD
  - 3be7cf09 2026-10-02 Merge commit '2db02c0dcc7b37af4a989f8c3bc8dfa427b6543e' into HEAD
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 181 — custody/S1-test-safe-20261002-40743
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/S1-test-safe-20261002-2025-40743
- **Git:** HEAD 2498e8ea2f67de40b9ed472eafd6fbc5234cf104 | committed 2026-10-02T22:24:38+05:30 | DIVERGED | main-only 433 | branch-only 6
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Authenticated daemon, HTTP/event protocol and live session transport. Branch name custody/S1-test-safe-20261002-40743; latest commit focuses on: test: diagnose S1 interrupt pending lifecycle
- **Recently changed paths at tip:** crates/server/tests/support/s1_adversarial.rs
- **Recent commit history:**
  - 2498e8ea 2026-10-02 test: diagnose S1 interrupt pending lifecycle
  - 936ba215 2026-10-02 test: complete S1 adversarial permission controls
  - 37a812a2 2026-10-02 test: freeze independent adversarial audit fixtures
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 182 — lane/COORD008-STARTUP-REGISTRATION
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STARTUP-readiness-registration
- **Git:** HEAD 62f6fed44c410c9b6d53f1ef619fe483522070d0 | committed 2026-09-29T15:12:57+05:30 | MERGED_ANCESTOR | main-only 700 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name lane/COORD008-STARTUP-REGISTRATION; latest commit focuses on: proposal: make startup readiness RED checkpoint nonblocking
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 62f6fed4 2026-09-29 proposal: make startup readiness RED checkpoint nonblocking
  - 9663a63f 2026-09-29 proposal: register authenticated startup readiness lanes
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration

### 183 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STORAGE-boundary-dag-correction
- **Git:** HEAD 4accfca9b158ccf227dff3fe99f21edbcb566654 | committed 2026-09-29T16:18:47+05:30 | MERGED_ANCESTOR | main-only 697 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: remove unsatisfiable storage repair dependency
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency
  - cdd3ccbc 2026-09-29 register storage boundary regression lanes
  - 1c1a64f6 2026-09-29 register Linux native installer lanes

### 184 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STORAGE-boundary-registration
- **Git:** HEAD cdd3ccbc7b867d991eb473ca718e01415b42a218 | committed 2026-09-29T16:09:19+05:30 | MERGED_ANCESTOR | main-only 698 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: register storage boundary regression lanes
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - cdd3ccbc 2026-09-29 register storage boundary regression lanes
  - 1c1a64f6 2026-09-29 register Linux native installer lanes
  - 62f6fed4 2026-09-29 proposal: make startup readiness RED checkpoint nonblocking

### 185 — lane/DB-019-BOUNDARY-REPAIR
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STORAGE-boundary-repair-candidate
- **Git:** HEAD 7ee1b807de2817301b7d4e75d93a3bafec9104a9 | committed 2026-09-29T16:41:25+05:30 | DIVERGED | main-only 697 | branch-only 4
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name lane/DB-019-BOUNDARY-REPAIR; latest commit focuses on: DB-019: record repair decisions
- **Recently changed paths at tip:** worklog/DB-019-BOUNDARY-REPAIR.md
- **Recent commit history:**
  - 7ee1b807 2026-09-29 DB-019: record repair decisions
  - df970bed 2026-09-29 DB-019: retain bounded history metadata charge
  - 14cfd109 2026-09-29 DB-019: enforce typed history boundaries
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 186 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STORAGE-verification-candidate
- **Git:** HEAD 3ced89a87ba1f7a8416d6830b79bd7187406d392 | committed 2026-09-29T16:47:32+05:30 | MERGED_ANCESTOR | main-only 695 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: assemble storage boundary verification candidate
- **Recently changed paths at tip:** crates/storage/src/lib.rs, crates/storage/tests/typed_history_boundary_regression.rs, crates/storage/tests/typed_history_component.rs, worklog/DB-019-BOUNDARY-REPAIR.md
- **Recent commit history:**
  - 3ced89a8 2026-09-29 assemble storage boundary verification candidate
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency

### 187 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STORAGE51-boundary-independent
- **Git:** HEAD 51caadd7e25ee0c3d13152ecdceea1fb69ee0c1e | committed 2026-09-29T15:28:19+05:30 | MERGED_ANCESTOR | main-only 697 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: integrate storage typed history GREEN component
- **Recently changed paths at tip:** tasks/completion/claims.json
- **Recent commit history:**
  - 51caadd7 2026-09-29 integrate storage typed history GREEN component
  - 94defec0 2026-09-29 DB-023: apply structured empty-round correction
  - 4cb28549 2026-09-29 DB-019: fix shared round query borrowing

### 188 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/STORAGE51-boundary-red
- **Git:** HEAD 51caadd7e25ee0c3d13152ecdceea1fb69ee0c1e | committed 2026-09-29T15:28:19+05:30 | MERGED_ANCESTOR | main-only 697 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: integrate storage typed history GREEN component
- **Recently changed paths at tip:** tasks/completion/claims.json
- **Recent commit history:**
  - 51caadd7 2026-09-29 integrate storage typed history GREEN component
  - 94defec0 2026-09-29 DB-023: apply structured empty-round correction
  - 4cb28549 2026-09-29 DB-019: fix shared round query borrowing

### 189 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/T1-D1-integrated-verify-20261002
- **Git:** HEAD be659402cbc99a4ffdedbfdc461ea754036a9f46 | committed 2026-10-02T17:18:30+05:30 | MERGED_ANCESTOR | main-only 344 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: Merge commit 'c64a5d2b9ec7b3770c6e6ffac100a460e42d9c2e' into integration/T1-D1-20261002
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - be659402 2026-10-02 Merge commit 'c64a5d2b9ec7b3770c6e6ffac100a460e42d9c2e' into integration/T1-D1-20261002
  - f99792c0 2026-10-02 integrate(T1): scoped storage contract — same-batch stop regression test + provenance worklogs
  - c64a5d2b 2026-10-02 test(D1): review fix - unique PID+counter temp root with panic-safe guard

### 190 — integration/T1-D1-20261002
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/T1-D1-integration-20261002
- **Git:** HEAD be659402cbc99a4ffdedbfdc461ea754036a9f46 | committed 2026-10-02T17:18:30+05:30 | MERGED_ANCESTOR | main-only 344 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name integration/T1-D1-20261002; latest commit focuses on: Merge commit 'c64a5d2b9ec7b3770c6e6ffac100a460e42d9c2e' into integration/T1-D1-20261002
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - be659402 2026-10-02 Merge commit 'c64a5d2b9ec7b3770c6e6ffac100a460e42d9c2e' into integration/T1-D1-20261002
  - f99792c0 2026-10-02 integrate(T1): scoped storage contract — same-batch stop regression test + provenance worklogs
  - c64a5d2b 2026-10-02 test(D1): review fix - unique PID+counter temp root with panic-safe guard

### 191 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TH-51ca
- **Git:** HEAD 51caadd7e25ee0c3d13152ecdceea1fb69ee0c1e | committed 2026-09-29T15:28:19+05:30 | MERGED_ANCESTOR | main-only 697 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: integrate storage typed history GREEN component
- **Recently changed paths at tip:** tasks/completion/claims.json
- **Recent commit history:**
  - 51caadd7 2026-09-29 integrate storage typed history GREEN component
  - 94defec0 2026-09-29 DB-023: apply structured empty-round correction
  - 4cb28549 2026-09-29 DB-019: fix shared round query borrowing

### 192 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TH-c588
- **Git:** HEAD c58850daefb39e3793121ce8dff3fb5cc5c6babe | committed 2026-09-29T14:54:13+05:30 | MERGED_ANCESTOR | main-only 700 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name DETACHED; latest commit focuses on: DB-023: cover positive incomplete tool round
- **Recently changed paths at tip:** crates/storage/tests/typed_history_component.rs, worklog/DB-023.md
- **Recent commit history:**
  - c58850da 2026-09-29 DB-023: cover positive incomplete tool round
  - 1ccde620 2026-09-29 DB-019: fix shared round query borrowing
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration

### 193 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TH-staging-62f6fed
- **Git:** HEAD 62f6fed44c410c9b6d53f1ef619fe483522070d0 | committed 2026-09-29T15:12:57+05:30 | MERGED_ANCESTOR | main-only 700 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name DETACHED; latest commit focuses on: proposal: make startup readiness RED checkpoint nonblocking
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 62f6fed4 2026-09-29 proposal: make startup readiness RED checkpoint nonblocking
  - 9663a63f 2026-09-29 proposal: register authenticated startup readiness lanes
  - 115facc2 2026-09-29 DB-023: narrow fork scope in registration

### 194 — lane/TUI-012-pty-red
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TUI-012-wt
- **Git:** HEAD 5a9db78c2111e0cae80493618e09fc147bbd8d3f | committed 2026-09-29T08:12:48+05:30 | DIVERGED | main-only 708 | branch-only 3
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name lane/TUI-012-pty-red; latest commit focuses on: test TUI-012 assert product terminal restoration before cleanup
- **Recently changed paths at tip:** tests/e2e/native_interactive_pty.py, worklog/TUI-012.md
- **Recent commit history:**
  - 5a9db78c 2026-09-29 test TUI-012 assert product terminal restoration before cleanup
  - 7ee9e42a 2026-09-29 test TUI-012 correct PTY input and cleanup contract
  - eb469299 2026-09-29 test TUI-012 native interactive PTY RED contract
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 195 — integration/TUI003-REPAIR-REGISTRATION
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/tui003-reg-prep
- **Git:** HEAD ff7f44b84a4e89a850780d12605bd559a0598405 | committed 2026-09-29T07:44:15+05:30 | DIVERGED | main-only 708 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name integration/TUI003-REPAIR-REGISTRATION; latest commit focuses on: propose one-time reviewed test import exception
- **Recently changed paths at tip:** AGENTS.md
- **Recent commit history:**
  - ff7f44b8 2026-09-29 propose one-time reviewed test import exception
  - d1ab680a 2026-09-29 register native interactive repair lanes
  - cc3a409e 2026-09-29 register APP012 typed history RED lanes
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 196 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/tui011-rpath-prep
- **Git:** HEAD 7153bb34dcb95666463d436eaf5d2a17fec85e80 | committed 2026-09-28T22:55:51+05:30 | MERGED_ANCESTOR | main-only 721 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: TEMP TUI001 default foreground native projection
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs
- **Recent commit history:**
  - 7153bb34 2026-09-28 TEMP TUI001 default foreground native projection
  - 363db3cd 2026-09-28 TEMP TUI011 macOS native loader projection
  - 28e894f4 2026-09-28 APP-014: correct evidence scope/provenance; record independent scoped PASS; complete claim

### 197 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/tui012-combined
- **Git:** HEAD f1d7bb53de6a49b2468b16de9f1e8b938998d8f4 | committed 2026-09-29T08:39:10+05:30 | MERGED_ANCESTOR | main-only 707 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Tool shell execution, PTY lifetime, cancellation or process ownership. Branch name DETACHED; latest commit focuses on: prepare frozen TUI012 native PTY candidate
- **Recently changed paths at tip:** tests/e2e/native_interactive_pty.py, worklog/TUI-012.md
- **Recent commit history:**
  - f1d7bb53 2026-09-29 prepare frozen TUI012 native PTY candidate
  - d1ab680a 2026-09-29 register native interactive repair lanes
  - cc3a409e 2026-09-29 register APP012 typed history RED lanes

### 198 — review/TUI013-RUSTIX-TERMIOS-PROPOSAL
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TUI013-dependency-prep
- **Git:** HEAD 36953b19ae810f95d27b6e2d851bdf86b3c21e1d | committed 2026-09-29T14:04:50+05:30 | DIVERGED | main-only 704 | branch-only 10
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name review/TUI013-RUSTIX-TERMIOS-PROPOSAL; latest commit focuses on: TUI013: prepare rustix termios dependency proposal
- **Recently changed paths at tip:** Cargo.lock, TUI013-DEPENDENCY-PREP.md, crates/opentui-bridge/Cargo.toml
- **Recent commit history:**
  - 36953b19 2026-09-29 TUI013: prepare rustix termios dependency proposal
  - ffa52ddf 2026-09-29 lane TUI-015: diagnose uncaptured child lifecycle markers
  - 6aad5d30 2026-09-29 lane TUI-015: pass explicit native loader fixture to child
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 199 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/tui013-integration-prep
- **Git:** HEAD 2cd6cdbe437d155f677b0a836aeb0144be0385b4 | committed 2026-09-29T09:07:57+05:30 | MERGED_ANCESTOR | main-only 704 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: prepare TUI013 reviewed component candidate
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/TUI-013.md
- **Recent commit history:**
  - 2cd6cdbe 2026-09-29 prepare TUI013 reviewed component candidate
  - cacad26a 2026-09-29 record controller blocked RED fences
  - d8d4cc9e 2026-09-29 prepare all frozen RED test integration base

### 200 — lane/TUI-013-repair
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TUI013-repair
- **Git:** HEAD 100875f7ac51b1633e329aa7900992aafb5d0c46 | committed 2026-09-29T10:13:27+05:30 | DIVERGED | main-only 704 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name lane/TUI-013-repair; latest commit focuses on: TUI-013: track renderer modes from construction
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/TUI-013.md
- **Recent commit history:**
  - 100875f7 2026-09-29 TUI-013: track renderer modes from construction
  - 733876c7 2026-09-29 TUI-013: preserve frozen renderer helpers
  - 5312b60b 2026-09-29 TUI-015: register native renderer lifecycle verification proposal
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 201 — lane/TUI-015
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TUI015-author
- **Git:** HEAD ffa52ddf4664833bca1fa30fb93ab520fb1d1747 | committed 2026-09-29T13:19:35+05:30 | DIVERGED | main-only 704 | branch-only 9
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name lane/TUI-015; latest commit focuses on: lane TUI-015: diagnose uncaptured child lifecycle markers
- **Recently changed paths at tip:** crates/opentui-bridge/tests/native_terminal_lifecycle.rs, worklog/TUI-015.md
- **Recent commit history:**
  - ffa52ddf 2026-09-29 lane TUI-015: diagnose uncaptured child lifecycle markers
  - 6aad5d30 2026-09-29 lane TUI-015: pass explicit native loader fixture to child
  - 06b21503 2026-09-29 lane TUI-015: fix integration test crate alias
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 202 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TUI015-reg-prep
- **Git:** HEAD 5312b60be2b4a5bb635dfb67946aee4630076712 | committed 2026-09-29T09:37:14+05:30 | MERGED_ANCESTOR | main-only 704 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: TUI-015: register native renderer lifecycle verification proposal
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 5312b60b 2026-09-29 TUI-015: register native renderer lifecycle verification proposal
  - cacad26a 2026-09-29 record controller blocked RED fences
  - d8d4cc9e 2026-09-29 prepare all frozen RED test integration base

### 203 — tui015-testbase-projection
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/TUI015-testbase
- **Git:** HEAD f92aa529cec55c068d27466c37af20cda51f62b9 | committed 2026-09-29T10:00:51+05:30 | DIVERGED | main-only 704 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name tui015-testbase-projection; latest commit focuses on: prepare TUI013 reviewed component candidate
- **Recently changed paths at tip:** crates/opentui-bridge/src/safe_renderer.rs, worklog/TUI-013.md
- **Recent commit history:**
  - f92aa529 2026-09-29 prepare TUI013 reviewed component candidate
  - 5312b60b 2026-09-29 TUI-015: register native renderer lifecycle verification proposal
  - cacad26a 2026-09-29 record controller blocked RED fences
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 204 — docs/receipt-durability-20261001
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/v2-docs-receipt-durability
- **Git:** HEAD 225b6f9def7df7c19e9ae94f38f6488e3654387b | committed 2026-10-01T13:19:27+05:30 | MERGED_ANCESTOR | main-only 548 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name docs/receipt-durability-20261001; latest commit focuses on: DOCS_RECEIPT_DURABILITY audit hash
- **Recently changed paths at tip:** worklog/V2-CONVERGENCE-20261001.md
- **Recent commit history:**
  - 225b6f9d 2026-10-01 DOCS_RECEIPT_DURABILITY audit hash
  - 8fb04b11 2026-10-01 DOCS_RECEIPT_DURABILITY nested audit
  - 8769ef50 2026-10-01 DOCS_RECEIPT_DURABILITY

### 205 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/v2-native-baseline-3692743
- **Git:** HEAD 3692743b0c2fd717efcabd7b491a4e48b7d46c1e | committed 2026-09-30T14:13:13+05:30 | DIVERGED | main-only 690 | branch-only 2
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: G5-NATIVE-LIFECYCLE: recover attested aarch64 dylib blob 0352894a (sha 798f30dd) + provenance
- **Recently changed paths at tip:** crates/opentui-bridge/native/lib/aarch64-apple-darwin/libopentui.dylib, worklog/V2-NATIVE-LIFECYCLE.md
- **Recent commit history:**
  - 3692743b 2026-09-30 G5-NATIVE-LIFECYCLE: recover attested aarch64 dylib blob 0352894a (sha 798f30dd) + provenance
  - 2391c502 2026-09-30 G5-NATIVE-LIFECYCLE: salvage restore-once terminal lifecycle + PTY tests (native fixture absent)
  - fc2d201f 2026-09-30 convergence v2: fix package scheduling and acceptance authority
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 206 — v2/r1-release-gates
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/v2-r1-release-gates-r1
- **Git:** HEAD 703b6d6fd4c9eac8d3f7812fffe65672c9c5e8bc | committed 2026-10-02T14:43:27+05:30 | MERGED_ANCESTOR | main-only 350 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** React web UI, HTTP browser authentication and web turn rendering. Branch name v2/r1-release-gates; latest commit focuses on: feat(release): exact-SHA gate contract driver for mac/web/ubuntu tool gates (R1)
- **Recently changed paths at tip:** .github/workflows/release-gates.yml, release/receipts.py, release/release-gates.manifest.template.json, release/run_release_gates.py
- **Recent commit history:**
  - 703b6d6f 2026-10-02 feat(release): exact-SHA gate contract driver for mac/web/ubuntu tool gates (R1)
  - ddff2e6d 2026-10-02 History-only preservation: d51711ecb35d27ce2496fec000bec420f8dc015d
  - e6f235fb 2026-10-02 History-only preservation: bfa974ffa17302cd91af7403a2850608cb06e996

### 207 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/v2-today-convergence-y52o0gi3
- **Git:** HEAD 9f6428c1763381d57ab83cf82a42bda284c8fd0f | committed 2026-10-01T11:59:42+05:30 | MERGED_ANCESTOR | main-only 551 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current
- **Recently changed paths at tip:** Not available / merge commit
- **Recent commit history:**
  - 9f6428c1 2026-10-01 Merge commit 'fe9830b2e61c07f2aee91c9d5a29c2111b495579' into v2/default-tui-contract-current
  - fe9830b2 2026-10-01 fix(cli): fail closed on timed out terminal frames
  - af7e04d5 2026-10-01 fix(cli): harden native input framing

### 208 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/verify-candidate
- **Git:** HEAD 07a57c9f670a7c4a632c377b48db1fafa099e14b | committed 2026-09-29T20:46:49+05:30 | MERGED_ANCESTOR | main-only 692 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name DETACHED; latest commit focuses on: repair completion registry task identifiers
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 07a57c9f 2026-09-29 repair completion registry task identifiers
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites

### 209 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/verify-staging
- **Git:** HEAD 2798d151dd20f05408cb600384f0a944c6576600 | committed 2026-09-29T19:58:14+05:30 | MERGED_ANCESTOR | main-only 693 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: clarify Ubuntu acceptance evidence wording
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite

### 210 — wave/1-staging
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/wave-1-staging
- **Git:** HEAD cacad26a2af5c88ef9708108ac4163cbb68a5222 | committed 2026-09-29T08:44:20+05:30 | MERGED_ANCESTOR | main-only 705 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name wave/1-staging; latest commit focuses on: record controller blocked RED fences
- **Recently changed paths at tip:** tasks/completion/claims.json
- **Recent commit history:**
  - cacad26a 2026-09-29 record controller blocked RED fences
  - d8d4cc9e 2026-09-29 prepare all frozen RED test integration base
  - 46029ece 2026-09-29 prepare DB021 DB022 RED test candidates

### 211 — wave1-fixture-correction-luna
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/wave1-candidate-luna
- **Git:** HEAD 744f963f2fe08164ed8703fd6ce862916d81016a | committed 2026-10-02T15:08:11+05:30 | DIVERGED | main-only 351 | branch-only 6
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** SQLite, durable typed history, session ownership and replay. Branch name wave1-fixture-correction-luna; latest commit focuses on: test: correct wave1 installed fixture assumptions
- **Recently changed paths at tip:** crates/cli/tests/installed_default_entrypoint.rs, crates/storage/tests/typed_tool_history_same_batch_stop.rs, worklog/WAVE1-FIXTURE-CORRECTION-LUNA.md
- **Recent commit history:**
  - 744f963f 2026-10-02 test: correct wave1 installed fixture assumptions
  - b3164496 2026-10-02 test(storage): add same-batch typed history stop regression
  - e7d750a4 2026-10-02 merge: integrate C1 installed default entrypoint fixture
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 212 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/WAVE20-chain-corrected
- **Git:** HEAD 600cbfc88af2cbf14149d2ff9e8fe0f0deeb50f8 | committed 2026-09-29T19:52:36+05:30 | MERGED_ANCESTOR | main-only 694 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Native OpenTUI renderer, terminal input, dialogs and navigation. Branch name DETACHED; latest commit focuses on: correct same-batch RED registration prerequisites
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes

### 213 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/WAVE20-landing-check
- **Git:** HEAD 2798d151dd20f05408cb600384f0a944c6576600 | committed 2026-09-29T19:58:14+05:30 | MERGED_ANCESTOR | main-only 693 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: clarify Ubuntu acceptance evidence wording
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite

### 214 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/WAVE20-registry-id-repair
- **Git:** HEAD 07a57c9f670a7c4a632c377b48db1fafa099e14b | committed 2026-09-29T20:46:49+05:30 | MERGED_ANCESTOR | main-only 692 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name DETACHED; latest commit focuses on: repair completion registry task identifiers
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 07a57c9f 2026-09-29 repair completion registry task identifiers
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites

### 215 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/WAVE20-same-batch-integration
- **Git:** HEAD 08dd5c145e7fb5e6986526ba9418a740dd2f1aa5 | committed 2026-09-29T19:47:51+05:30 | MERGED_ANCESTOR | main-only 695 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Branch reconciliation, acceptance ledger, recovery and merge orchestration. Branch name DETACHED; latest commit focuses on: register same-batch APP-016 stop regression
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 08dd5c14 2026-09-29 register same-batch APP-016 stop regression
  - d542fc0c 2026-09-29 register provider auth discovery and request lanes
  - 4accfca9 2026-09-29 remove unsatisfiable storage repair dependency

### 216 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/wave20-staging
- **Git:** HEAD cacad26a2af5c88ef9708108ac4163cbb68a5222 | committed 2026-09-29T08:44:20+05:30 | MERGED_ANCESTOR | main-only 705 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Work package requiring manual scope interpretation from branch name and commits. Branch name DETACHED; latest commit focuses on: record controller blocked RED fences
- **Recently changed paths at tip:** tasks/completion/claims.json
- **Recent commit history:**
  - cacad26a 2026-09-29 record controller blocked RED fences
  - d8d4cc9e 2026-09-29 prepare all frozen RED test integration base
  - 46029ece 2026-09-29 prepare DB021 DB022 RED test candidates

### 217 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/WAVE20-ubuntu-wording-integration
- **Git:** HEAD 2798d151dd20f05408cb600384f0a944c6576600 | committed 2026-09-29T19:58:14+05:30 | MERGED_ANCESTOR | main-only 693 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: clarify Ubuntu acceptance evidence wording
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite

### 218 — review/WEB-CANVAS-IMPORT-EXCEPTION-v2
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/web-policy-v2
- **Git:** HEAD cd020cb121109cf4a85790a8d97cc74d509fe45b | committed 2026-09-29T07:46:25+05:30 | DIVERGED | main-only 709 | branch-only 1
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Permissions, sandbox policy, protected-file handling or authorization. Branch name review/WEB-CANVAS-IMPORT-EXCEPTION-v2; latest commit focuses on: propose reviewed one-time test import exception v2
- **Recently changed paths at tip:** AGENTS.md
- **Recent commit history:**
  - cd020cb1 2026-09-29 propose reviewed one-time test import exception v2
  - cc3a409e 2026-09-29 register APP012 typed history RED lanes
  - d7bc401e 2026-09-28 TEMP integrate verified TUI native projection
- **Integration warning:** branch has unique commits by ancestry. Compare with current implementation and tests before any selective salvage.

### 219 — DETACHED
- **Path:** /private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/stack-verify-retry
- **Git:** HEAD 2798d151dd20f05408cb600384f0a944c6576600 | committed 2026-09-29T19:58:14+05:30 | MERGED_ANCESTOR | main-only 693 | branch-only 0
- **Disk:** missing | status MISSING | prune flag True | gitdir file points to non-existent location
- **Purpose (inferred):** Build/install, gate testing, release artifacts and platform compatibility. Branch name DETACHED; latest commit focuses on: clarify Ubuntu acceptance evidence wording
- **Recently changed paths at tip:** tasks/completion/local.json
- **Recent commit history:**
  - 2798d151 2026-09-29 clarify Ubuntu acceptance evidence wording
  - 600cbfc8 2026-09-29 correct same-batch RED registration prerequisites
  - 691709c4 2026-09-29 remove stale PROV-030 seam prerequisite

## Additional safety note

No Git metadata, branches, worktrees or existing app files were modified to create this report; only new external audit reports under the audit-reports directory were written.
