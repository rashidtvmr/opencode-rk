# DISC-003 - PHASE1 Convergence Audit

Session: ses_f33319188ffe45W7jd4C8he6JS
Status: blocked
Base commit: dd7670dc78e5738a8dee1ca64c308b8618e8c181
Branch: lane/PHASE1-convergence

## Objective

Audit DISC-003 convergence findings from `python3 tools/convergence_gate.py`.
Classify all findings by cause and authority path, record the classification in
this scratchpad, mark DISC-003 blocked with exact authority needs, and commit
only scratchpad + claims.json to origin lane/PHASE1-convergence.

No product code changes. No acceptance claim. No broad tests.

## Gate invocation

```
python3 tools/convergence_gate.py
```

Output: CONVERGENCE BLOCKED, total=53

The gate checks two categories:

1. **Structural source patterns** (entrypoint/daemon/security/agents/TUI/E2E wiring)
2. **Ledger claims** that are `completed` but either:
   - not in plan stories (`plan_ids()` from `completion_plan.load()` reads
     `ralph.completion.json`), or
   - have bad note markers (e.g. "no acceptance", "not accepted")

## Plan story context

The plan loader (`tools/completion_plan.py`) reads `ralph.completion.json` and
produces 109 completion stories. It does NOT read `ralph.json` directly for the
completion plan stories. The 109 plan story IDs are:

APP-001..APP-012, AUD-001..AUD-020, COORD-001..COORD-008,
DISC-101..DISC-119, MOB-001..MOB-006, NET-001..NET-015,
PAR-001..PAR-010, SHIP-001..SHIP-008, TUI-001..TUI-011.

DISC-003 is NOT a completion story. It is a DISC audit/enabler task. The plan
stories are DISC-101 through DISC-119, not DISC-003 itself.

`ralph.json` has 258 userStories. WEB-009 appears there as `accepted`, but
ralph.json acceptance is explicitly NOT release evidence per
`ralph.completion.json` contract.legacyAcceptedIsReleaseEvidence=false.

## Finding classification

### Category A: Off-plan completed claims (51 findings)

These 51 claims have `status == "completed"` but their task IDs are NOT in the
plan story set (`ralph.completion.json`). They fall into sub-classes:

#### A1: Legacy/repair/fix tasks never mapped to completion plan (21 claims)

These were GREEN lane work that predates or exists outside the completion plan:

| Task ID | Class | Authority path needed |
|---------|-------|----------------------|
| ACP-001 | acp_bridge lane | Map to AUD-009 (MCP/ACP shard) or retire |
| BASE-004 | SHA-256 daemon repair | Map to AUD-001 or BASE-005 acceptance |
| FIX-LOGROTATE | verify-only log cap | Map to OPS-005 or AUD-018 |
| FIX-LOOP-RULES | rules_globs lane | Map to LANE-LOOP or INT task |
| FIX-NATIVE-DAEMON | verify-only daemon wiring | Map to AUD-001 |
| FIX-PACKAGING | packaging identity gate | Map to OPS-006/008 |
| FIX-SANDBOX | Landlock/safety repair | Map to AUD-006 |
| FIX-SESSIONS-STUBS | snapshot fold repair | Map to AUD-003 or SESS task |
| FIX-SQLITE-GATE | sqlite allowlist | Map to AUD-007 or DB task |
| FIX-STREAM | stream flake (blocked) | Map to fix or retire |
| FIX-TIMELINE | native_timeline lane | Map to TUI task |
| G6-CHAT-DATADIR | data-dir forwarding | Map to APP-005 or TUI task |
| HEAD-001 | headless API | Map to AUD-010 or RUN task |
| HEAD-002 | session export | Map to AUD-010 or RUN task |

Root cause: These tasks were completed before the completion plan
(ralph.completion.json) was established, or are verification-only lanes that
were never assigned a one-to-one plan story ID. They produce legitimate GREEN
evidence but are orphaned from the plan graph.

Authority: The integrator/controller must reclassify each into a plan story or
confirm it is retired/retired-from-plan. No product code change can resolve an
off-plan claim.

#### A2: LANE-* tasks (14 claims)

LANE-APPSTART-VIEW, LANE-AUTH-401, LANE-AUTODRIVE-CLAMP, LANE-CHAT-ORIGIN,
LANE-CI-CAPS, LANE-DESC-STALE, LANE-FILE-AUTHZ, LANE-LOOP-CAP, LANE-MAIN-ONCE2,
LANE-ONBOARD-SETUP, LANE-PROV-FALLBACK, LANE-RALPH-MAX2, LANE-SHELL-AUTHZ,
LANE-SRV-ROUTER, LANE-TIMELINE-LAND, LANE-TOOL-PERM, LANE-TRANSCRIPT-LAND,
LANE-TUI-HOST, LANE-TURN-SETTLE, LANE-WEB-HONEST

Root cause: Lane-scoped tasks are internal integration lanes, not plan stories.
They were marked completed but have no corresponding plan story ID.

Authority: Either map each LANE-* to a plan story, or acknowledge these are
integration glue outside the mandatory plan and exclude them from the ledger
completion set.

#### A3: Task IDs that exist in ralph.json but not in completion plan (15 claims)

OPS-009, PROV-018, PROV-019, PROV-020, PROV-021, PROV-022, REL-003,
RUN-001, SDK-001, SDK-002, SYNC-001, SYNC-002, TOOL-012, TOOL-018, TOOL-019,
WEB-004, WEB-005, WEB-006

These IDs exist in ralph.json userStories (mostly "accepted") but are NOT in
the completion plan stories. The plan stories come from ralph.completion.json
which only includes DISC-101..119, not legacy ralph.json stories.

Root cause: The completion plan (ralph.completion.json) has a subset of 109
stories that do not include these legacy ralph.json IDs. Claims for these IDs
exist but are orphaned from the plan graph.

Authority: The controller must decide whether to add these to the completion
plan stories or retire them. ralph.json "accepted" status is explicitly not
release evidence per the completion contract.

### Category B: Completed claims admitting non-acceptance (2 findings)

| Task ID | Bad marker | Note excerpt |
|---------|-----------|--------------|
| AUD-017 | "no acceptance" | "...plan-check SPEC OK 109/258/545; zero test edits, no acceptance" |
| AUD-020 | "no acceptance" | "...verdict no acceptance; zero test edits" |

Root cause: These audit tasks were marked completed but their own completedNote
admits "no acceptance". Per CONVERGENCE.md: "A parent task cannot be complete
while its own note says... no acceptance."

Authority: These must be reopened or reclassified. An audit that explicitly
states "no acceptance" cannot carry a "completed" status.

### Category C: WEB-009 false completion (1 finding, separate from gate)

WEB-009 is NOT in the gate output because it currently has `status: "blocked"`,
not `status: "completed"`. However, the task requires classifying this as a
finding.

#### WEB-009 classification

- **Status in claims.json**: blocked (not completed)
- **blockedNote**: "Frozen disconnect test SHA 95fbe83a is nondeterministic:
  it disconnects on tool_call before opaque fixture PID publication is
  synchronized..."
- **Task card** (tasks/WEB-009.md): Status: "IN PROGRESS / NOT ACCEPTED"
- **FEATURES.md** (line 47/WEB-009 row): Shows "accepted" in the controller
  sync table
- **ralph.json**: WEB-009 userStory status: "accepted"
- **But**: ralph.json acceptance is explicitly NOT release evidence.
- **Worklogs** (WEB-009-DISCONNECT-GREEN.md, WEB-009-RUNTIME-INTEGRATION.md,
  WEB-009-POLICY-INTEGRATION.md, WEB-009-EVENTS-INTEGRATION.md): All clearly
  state "parent remains NOT ACCEPTED" and list remaining mandatory gaps
  (durable tool/reference persistence, accessibility producer/UI contracts,
  browser-disconnect cancellation, citations).

#### WEB-009 authority analysis

WEB-009 is "accepted" in ralph.json and FEATURES.md but "NOT ACCEPTED" in:
- tasks/WEB-009.md (explicit user-observable outcome card)
- All four WEB-009 worklogs (explicit "parent remains NOT ACCEPTED")
- claims.json (blocked, not completed)

This is a **disconnect-only evidence false-positive pattern**: the disconnect
sub-contract was made GREEN (runtime_wiring_disconnect_http tests pass), but
the full WEB-009 outcome (reasoning summary, tool activity, references,
accessibility, persistence fidelity) is not complete. The worklogs explicitly
state the parent remains NOT ACCEPTED.

The FEATURES.md "accepted" sync for WEB-009 (line 47) is stale relative to
tasks/WEB-009.md which says "IN PROGRESS / NOT ACCEPTED". This is a
controller-acceptance sync discrepancy: either FEATURES.md is wrong, or
tasks/WEB-009.md is wrong. Per PLAN.md and CONVERGENCE.md, the task card and
worklogs are authoritative; ralph.json/FEATURES.md acceptance is not release
evidence.

Root cause: Disconnect-only sub-evidence (GREEN on runtime_wiring_disconnect_http)
was treated as if it were WEB-009 completion. The frozen disconnect test itself
is also nondeterministic (PID publication race), which is separately recorded
as a blockedNote.

Authority needed: The integrator/controller must reconcile the
FEATURES.md vs tasks/WEB-009.md status discrepancy. WEB-009 cannot be marked
complete until:
1. Durable tool-call/reference persistence contracts exist (T01/T03/T05)
2. Accessibility UI contracts (T02/T03) are implemented
3. The nondeterministic frozen disconnect test (SHA 95fbe83a) is fixed or
   replaced with a deterministic version

### Category D: Potential validator false positive (0 findings)

No false positives were identified. All 53 gate findings are legitimate:
- 51 off-plan completed claims are verifiable via claims.json status + plan ID
  set
- 2 bad-note markers (AUD-017, AUD-020) are verbatim strings in completedNote

## Summary table

| Category | Count | Description |
|----------|-------|-------------|
| A1 | 14 | Legacy/repair/fix tasks off-plan (ACP-001, BASE-004, FIX-*, etc.) |
| A2 | 19 | LANE-* integration lane tasks off-plan |
| A3 | 15 | Tasks in ralph.json but not in completion plan (OPS-009, PROV-*, etc.) |
| B | 2 | Completed claims with "no acceptance" marker (AUD-017, AUD-020) |
| C | 1 | WEB-009 false completion from disconnect-only evidence (blocked, not completed) |
| D | 0 | Potential false positives |
| **Total** | **52** | (A1+A2+A3+B = 51 gate findings) + C (WEB-009, not in gate) = 52 distinct findings |

Note: The gate output reports 53 findings (51 off-plan + 2 bad-note). The
task brief mentions 54 findings (53 + WEB-009). WEB-009 is not in the gate
output because it is `blocked` not `completed`, but it is classified separately
as finding C per the task requirements. The discrepancy (54 vs 53 in gate) is
because the gate only checks completed claims; WEB-009 is blocked.

## DISC-003 blocking authority

DISC-003 (this task) requires the following authority to proceed:

1. **Controller acceptance sync**: The FEATURES.md "accepted" status for
   WEB-004, WEB-005, WEB-006 (and WEB-009) must be reconciled with task cards
   that say "NOT ACCEPTED" or "IN PROGRESS". These claims are off-plan because
   the completion plan (ralph.completion.json) does not include legacy ralph.json
   story IDs. Authority: integrator to add these to completion plan or retire.

2. **Bad-note claims**: AUD-017 and AUD-020 must be moved from `completed` to
   either `blocked` or have their notes updated to remove "no acceptance"
   markers. Authority: the owning sessions or orchestrator.

3. **LANE-* tasks**: 19 LANE-* tasks marked completed are off-plan. Either
   map to plan stories or classify as integration glue. Authority: integrator.

4. **DISC-003 itself**: Cannot be completed while convergence gate is blocked.
   DISC-003 is an audit/enabler with no completion plan story. It is claimable
   and has been claimed, but cannot reach `completed` status until the 53
   upstream findings are resolved by the controller.

## Decisions

- No product code changes made.
- No acceptance claim for DISC-003.
- DISC-003 marked blocked with exact authority needs above.
- Only scratchpad + claims.json are committed and pushed.
