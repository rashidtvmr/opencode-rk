# TUI-013 raw-mode proposal review

**Review scope:** native contract/dependency feasibility only; no build, test,
PTY, browser, database, product, controller, or policy execution.  Reviewed
candidate context is the supplied `ffa52ddf4664833bca1fa30fb93ab520fb1d1747`
and published bridge registration `5312b60`; the current checkout is not treated
as authority for those frozen artifacts.

## Decision

**Approved architecture, subject to serialized dependency approval:** one
bridge-owned Rust termios guard, held by the interactive `Renderer`, with the
existing Zig ANSI/alternate-screen lifecycle unchanged.  The CLI may retain
bookkeeping (`RawModeGuard`) but must not perform a second transition.  This is
the only architecture that covers both direct bridge TUI-015 and the TUI-012
CLI journey without adding a fourth/fifth helper field or a duplicate guard.

The existing bridge is the correct owner: `safe_renderer.rs:77-91` defines a
four-field frozen helper payload plus lifecycle cells and an explicit
`!Send/!Sync` marker; `create_inner` at `:145-177` owns singleton acquisition;
`release` at `:197-219` is the one destruction path; `setup_terminal` and
`restore_terminal_modes` at `:234-267` own the Zig terminal calls; `Drop` at
`:616-619` delegates to `release`.  Additive private state must preserve that
helper layout.  A separately owned guard (or existing lifecycle representation)
must be bounded to one fixed snapshot and remain renderer-local; a global
`Mutex`/`OnceLock` is only acceptable as a singleton claim mechanism, never as
unbounded state or a second owner.

## Exact rustix 1.1.4 feasibility

The root workspace already pins `rustix = { version = "1.1.4", features =
["fs", "process"] }` at `Cargo.toml:25-35`.  `Cargo.lock:1300-1310` has exactly
rustix 1.1.4 and its existing transitive dependencies.  The bridge package
currently has no `[dependencies]` section (`crates/opentui-bridge/Cargo.toml:1-14`),
so root availability does **not** make rustix a direct bridge API.

The locally cached, exact `rustix-1.1.4` source confirms the API (no guessing):

* feature `termios` is declared as an empty feature in its manifest (`Cargo.toml:
  90,138`), and exposes `src/termios/mod.rs`;
* `rustix::termios::tcgetattr<Fd: AsFd>(fd) -> io::Result<Termios>` is in
  `src/termios/tc.rs:30`;
* `tcsetattr<Fd: AsFd>(fd, OptionalActions, &Termios) -> io::Result<()>` is in
  `src/termios/tc.rs:114`;
* `Termios` is the public `Clone` struct in `src/termios/types.rs:14`;
* `OptionalActions::{Now,Drain,Flush}` are the actual names in
  `src/termios/types.rs:1372`;
* `Termios::make_raw`/raw configuration methods are in the same implementation
  (review the exact method body before coding; do not hand-copy flags);
* `rustix::termios::isatty<Fd: AsFd>` is `src/termios/tty.rs:22`;
* if a stable owned descriptor is required, `rustix::io::dup<Fd: AsFd> ->
  io::Result<OwnedFd>` is `src/io/dup.rs:44`.  Otherwise `std::io::stdin().as_fd()`
  provides a borrowed descriptor on cfg-unix.

The API is cfg-gated for non-Windows Unix-like targets and directly supports
Darwin and Linux through the termios backend.  The facade should use explicit
`#[cfg(unix)]`/target support and fail closed elsewhere; it must not claim Linux
or other platforms until that platform's PTY evidence exists.  Do not use
`libc` as a direct API merely because it appears in the lockfile, and do not
hand-roll termios layouts/constants.

`Termios` has no unsafe ownership operation and is one fixed snapshot.  The
renderer already contains `Cell` state and a raw-pointer marker, so retaining a
`Termios` in renderer-owned state does not weaken its existing `!Send/!Sync`
contract.  The implementation should nevertheless verify auto-traits in the
normal Rust review/build lane; this review does not claim a compile result.

## Minimal dependency amendment (external patch only)

`TUI013-RAW-MODE-DEPENDENCY-PROPOSAL.patch` is intentionally **not applied**.
It proposes only this package-local addition:

```toml
[dependencies]
rustix = { workspace = true, features = ["termios"] }
```

No root version change is needed.  Because rustix 1.1.4 is already locked and
the feature is empty (no new package/version is expected), the lockfile impact
should be an added `rustix` dependency edge for
`opencode-rk-opentui-bridge`; the serialized integrator must confirm the exact
lock diff and target feature resolution before landing.  Keeping the feature
local minimizes blast radius and avoids enabling termios for every workspace
consumer.  This remains a **new direct dependency use / manifest amendment**,
not an assumed transitive API.

Adding an already-locked crate as a new direct dependency and enabling a new
feature is still dependency acceptance work under the worker contract.  It is
not self-approved by this review.  The manifest/lockfile owner must route the
small patch through the repository's dependency/ownership review, then run the
canonical repository guard.  No human approval beyond the repository's normal
serialized dependency-owner/reviewer route is evidenced in the inspected docs;
if that route requires an explicit dependency acceptance record, the integrator
must create that record rather than waive it.  Protected-path PR review follows
`docs/REPOSITORY_PROTECTION.md:44-60,87-97`: PR, `planning`, code-owner and one
independent approval; do not edit policy files to bypass it.

## Concrete implementation handoff

1. Bridge integration owner adds a private Unix termios wrapper, using
   `isatty`, `tcgetattr`, `Termios` clone and `tcsetattr(..., OptionalActions::Now,
   ...)`.  Capture before any mutation; derive raw settings from the captured
   value; restore the exact captured value.
2. Guard setup is called only for positively confirmed interactive stdio, not
   memory renderers or fake tests.  On every later setup failure, restore in
   reverse order and release the singleton.  `close`, explicit restore, and
   `Drop` are idempotent.  Restoration must occur before renderer destruction,
   while the descriptor is valid.  Never invoke `stty`, spawn a process, use a
   shell command, or manufacture a generic cooked mode.
3. Keep Zig `setupTerminal`/`restoreTerminalModes` and ANSI behavior unchanged;
   do not add an invented FFI termios symbol.  Ensure one documented order for
   Rust termios versus Zig restoration, backed by the native fixture.
4. TUI-014 owns loop/input/frame/cancellation only.  It calls the facade's
   lifecycle and does not add a CLI raw-mode transition.
5. TUI-015 remains independent and must verify real termios before/after on a
   disposable PTY, normal close, caller-scoped error, Drop, singleton
   reacquisition, non-TTY/memory behavior, and rollback.  Existing frozen tests
   are immutable; this review proposes no test edits.

## Classification and unresolved gates

The pinned TypeScript `setRawMode(true/false)` caller behavior (upstream
`packages/core/src/renderer.ts` around 3592, 4295, 4470) is **shared/legacy
compatibility behavior** to absorb natively.  Existing bridge setup/restoration
is a **partial native compatibility path**; bridge-owned process termios is the
**new requirement**.  The exact OpenTUI ordering and actual Darwin/Linux PTY
proof are not established by this static review.  Therefore this is a feasible,
decisive handoff, not GREEN or acceptance.

**Artifact SHA-1s:** the supplied prior proposal is recorded as
`a56b0dbdf0afb478d195e4ed0bc7cd13bc2f251c0b42a14c2dcae41dbb6eeda`; compute the
SHA-1 of this review and external patch after landing them in the owning lane.
Frozen TUI-015 hash supplied by the controller remains
`09fff5f534325d8df5509368a401bcaea200b1d32561981aec8edbae402cf3ef` and is not
altered here.
