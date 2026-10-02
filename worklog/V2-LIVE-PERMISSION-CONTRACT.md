# LIVE-PERMISSION-CONTRACT correction / supersession receipt

## Scope and authority

This candidate owns only `crates/server/tests/session_permission_live.rs` and
this worklog. It is an independent test-owner fixture correction for the live,
authenticated session-turn permission contract, not a product implementation
or acceptance claim. Worktree base: canonical SHA
`180c55eedc3aeeb52fac29cceea8b70715cba6e0`. State: **CANDIDATE**; no compiling
RED was run or frozen.

The pinned upstream authority is OpenCode commit
`95daf90670b7c039c436c85537da5fbfe2205b41` in the full read-only checkout
`/Users/mymac/Projects/opencode-upstream-reference`.

## Higher-authority correction / supersession record

An earlier evaluator assertion that the pinned V2 preferred endpoints were
global `GET /api/permission` (bare array) and global
`POST /api/permission/:requestID/reply` returning JSON boolean `true` was
mistaken: those endpoints belong to the pinned V1 compatibility API, as shown by
`packages/opencode/src/server/routes/instance/httpapi/groups/permission.ts`,
symbols `PermissionApi` / `permission.list` / `permission.reply`, lines 11-43.
They are not the V2 contract.

At exact upstream pin `95daf90670b7c039c436c85537da5fbfe2205b41`:

* `packages/protocol/src/groups/permission.ts`, `makePermissionGroup`:
  `permission.request.list` = `GET /api/permission/request`, location-scoped,
  wrapped through `Location.response(Array(...))` (lines 21-35);
  `session.permission.list` = `GET /api/session/:sessionID/permission`, response
  `{data: Array<Permission.Request>}` (lines 88-102); reply =
  `POST /api/session/:sessionID/permission/:requestID/reply` with
  `{reply: once|always|reject,message?}`, `NoContent` (lines 118-136).
* `packages/server/src/handlers/permission.ts`, handlers
  `permission.request.list`, `session.permission.list`,
  `session.permission.get`, `session.permission.reply`: global listing returns
  the V2 location envelope (17-21); session list wraps data (52-57); get and
  reply verify request.sessionID matches route sessionID and return not-found
  otherwise (59-76).
* `packages/core/src/permission.ts`, `reply`, `list`, `forSession` (220-300):
  valid enum decisions are once/always/reject; reply consumes the pending ID;
  list and per-session filtering are explicit.
* `packages/schema/src/permission.ts`, `Reply` (40): exact literals are
  `once`, `always`, `reject`.
* The executable V2 route contract at
  `packages/opencode/test/server/httpapi-exercise/index.ts` (807-869) checks
  global location `{location,data}`, session `{data}`, reply body
  `{reply:"once"}`, and missing reply 404.

Precisely superseded claims: global URL `/api/permission` -> `/api/permission/request`
with V2 location envelope; bare array -> V2 `{location,data}` for global listing
and `{data}` for session listing; global reply URL/boolean success -> V2
session-scoped reply route/enum body/NoContent. This fixture lists by session,
unwraps `data`, and uses the pinned session-scoped reply endpoint. It now
exercises both once and always. There is **no** supersession of cross-session
rejection: V2 handler explicitly checks that identity and 404s mismatches.
Missing/wrong bearer 401/403 and successful reply 204 also remain. No security
semantics are weakened or newly invented.

Prior file hashes before this correction: permission test
`bcaa8c3a6a9106234aa20f4f99af0097d5e2fd5bc40c9370b9b3c85e4ddff888`; interrupt
test `ee9029465598bf3b8d5f2b88447884f4f7e2e41b39d35e9f544d28429ada0d1c`.
Final SHA-256: permission test
`0d535c34068875f74230f3219108e8f7bf067243a423e83f9e9df9999a9c4172`; interrupt
test `e7f8371c1f8c6cbb8fd2ab8290761449931920ae6a65be9f518bc29d4c68c26d`.
The worklog is finalized in the candidate commit.

## Fixture proof and security boundary

The server's actual broker root is `std::env::current_dir()`, not
`OPENCODE_PROJECT_DIR`.  Each fixture writes its ordinary target in a disposable
`tempdir()` outside that current-directory root, and `broker_requires_human_for_target`
asserts that the real `PermissionBroker` returns `RequireHuman`.  The
`OPENCODE_PROJECT_DIR` value is retained only as provider/session fixture
configuration; it is not treated as caller authority.  The mandatory `.env`
case remains inside the disposable workspace and verifies that wildcard
permissions cannot override protection or create a file.

## Observable cases

The six public tests retain the meaningful live cases:

* pending request pauses before a file write/provider continuation; `once` and
  `always` each execute one write, one typed tool result, one continuation, and
  duplicate reply cannot replay it;
* rejection has no file side effect and no continuation;
* missing/wrong bearer leaves the request pending (401/403);
* V2 wrong-session, stale, and duplicate replies cannot consume/replay another
  request (cross-session rejection is explicitly present in the pinned handler);
* wildcard permission and forged replies cannot approve a mandatory protected
  `.env` write.

## Bounds and cleanup

Requests are capped at 128 KiB, response bodies at 256 KiB, and decoded wire
responses at 272 KiB.  Each case is bounded to 20 seconds and the suite to 90
seconds.  Provider accept/read/write work uses finite deadlines and a bounded
nonblocking accept loop.  Client connection setup retries transient macOS
listener readiness errors under one absolute five-second deadline.

Fixture setup explicitly releases the environment guard and stops/joins the
owned provider on fallible setup paths after the provider has started.  Normal
case teardown aborts and awaits Axum, joins the owned turn client, then stops
and joins the provider before assertions after cleanup.  No Cargo build, runtime
server execution, PTY, network, dependency, product, canonical, controller,
ledger, or reference changes were made by this candidate.

## Proposed verification

The integrator/test verifier should run the focused frozen command from the
canonical branch with the repository's configured Cargo limits, for example:

```text
CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 cargo test -p opencode-rk-server --test session_permission_live -- --nocapture
```

Static verification completed: `rustfmt --edition 2024 --check
crates/server/tests/session_permission_live.rs
crates/server/tests/session_interrupt_live.rs` and `git diff --check` both
passed. No Cargo/build/runtime/network commands were run, as this test owner
must not run them. Expected runtime RED remains
unestablished and pending the sole heavy writer; no test is frozen. The test
source at base has no live execution-owned permission routes/publication, but
the exact next product failure is not inferred: compilation or startup may fail
before route behavior is reached, and must be observed independently.
