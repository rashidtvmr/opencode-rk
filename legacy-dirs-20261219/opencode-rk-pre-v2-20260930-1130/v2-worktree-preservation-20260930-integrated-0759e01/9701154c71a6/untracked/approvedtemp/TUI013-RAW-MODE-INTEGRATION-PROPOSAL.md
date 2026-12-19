# TUI-013 raw-mode integration proposal

**Status:** integration proposal only; no product, test, policy, controller, registry,
or dependency files were changed.  This document is not an acceptance claim.

## Decision

Adopt a single native terminal-state owner: the Rust `opentui-bridge::Renderer`
facade owns the process stdin/stdout terminal guard for the lifetime of the
interactive renderer.  `tui_entry` owns the renderer value, but does not call a
second raw-mode implementation.  The facade performs, in order:

1. capability-broker-approved TTY checks for the already-open process stdio;
2. capture of the exact original termios for the input fd;
3. native OpenTUI `setupTerminal` (which remains the owner of the pinned Zig
   ANSI/alternate-screen protocol);
4. the Rust raw-input guard transition, if and only if the input is a TTY; and
5. restoration of the saved termios, followed by OpenTUI terminal restoration,
   optional mouse/Kitty teardown, and renderer destruction, each at most once.

The exact ordering (and whether OpenTUI itself changes termios on the pinned
build) must be established by the native runtime fixture before implementation
is called green.  The important ownership rule is not negotiable: there must
be one guard, not a CLI guard plus a renderer guard.  A CLI-only termios guard
is explicitly rejected.  It cannot make the frozen TUI-015 bridge-direct
journey pass and leaves the TUI-013 -> TUI-014 lifecycle/deadlock boundary
unresolved.

The implementation should be a small native-only module in the bridge facade
(the integration owner should choose whether that is an additive private
module or the existing `safe_renderer.rs`), with the existing public renderer
API retained.  The frozen helper layout remains unchanged: do not add fields to
or reorder the four-field helper representation.  The saved termios and
armed/restored state therefore belong in the approved lifecycle state already
represented by that helper (or in a separately allocated, single-owner guard),
not in a changed frozen helper ABI.  The owner remains `!Send`/`!Sync` and the
global single-renderer claim remains bounded to one process renderer.

## Evidence and classification

Evidence was inspected against candidate `ffa52ddf4664833bca1fa30fb93ab520fb1d1747`
and the published TUI-015 registration commit `5312b60` (the root checkout is
divergent and is not authority for the pinned upstream source).

* `tasks/completion/local.json:25-27` (published task cards) defines TUI-013 as
  the native renderer setup/frame/input/restoration/Drop slice, TUI-014 as the
  native interactive caller, and TUI-015 as independent runtime verification
  through the public `Renderer` API.  This makes terminal restoration a shared
  contract, not a CLI-only implementation detail.
* `crates/opentui-bridge/src/safe_renderer.rs:70-122` defines the owned native
  handle, the single-owner claim, and the existing lifecycle state.  Its
  `Renderer::create_inner` (`:135-174`) claims and releases the singleton;
  `setup_terminal` (`:230-249`) currently calls native setup; and `release`
  (`:190-215`) currently disables optional modes, calls
  `restoreTerminalModes`, then destroys the handle.  The current state tracks
  whether this wrapper initialized those modes, but does not save/restore
  process termios.
* `crates/opentui-bridge/src/renderer.rs:35-78` is the audited FFI surface.
  `setupTerminal` and `restoreTerminalModes` are existing pinned native ABI
  calls.  The proposal does **not** invent a native Zig termios symbol or
  translate the ANSI implementation; Zig remains the owner of its ANSI
  protocol.
* `crates/cli/src/terminal_host.rs:1-48,182-250` explicitly says that its
  `RawModeGuard` only records an obligation and performs no terminal syscall.
  `crates/cli/src/shutdown.rs:90-154` likewise accepts a caller closure and
  cannot itself restore terminal state.  These are compatibility bookkeeping,
  not a second raw-mode owner.
* `crates/cli/src/app_start.rs:1-20,108-139` correctly fails closed when
  stdio is not positively known to be a TTY.  The real native caller must pass
  that decision into the renderer facade; it must not independently enter raw
  mode.
* The pinned upstream behavior cited by the task is `packages/native/src/lib.zig`
  (pinned OpenTUI source `c01292fd0837bafd07ce458c74416b2b375a41ab`, ANSI
  terminal implementation around lines 1112-1145) and
  `packages/core/src/renderer.ts` around lines 3592, 4295, and 4470, where
  `setRawMode(true/false)` is called.  Those TypeScript calls are relevant
  caller behavior.  Native Rust must absorb that caller responsibility in the
  facade rather than dismissing it as unrelated.  The Zig ANSI behavior stays
  unchanged.

Current code is therefore a partial/native compatibility path: the bridge owns
the renderer and OpenTUI restoration, while Rust does not yet own the process
termios transition.  The new requirement is a faithful native Rust replacement
for the TypeScript caller's raw-mode responsibility, with safer bounded
ownership.  It is not evidence that Linux is supported merely because the
development host is macOS.

## Observable contract

### Success

On a positively confirmed input/output TTY, renderer setup captures the original
termios and enters the native interactive state.  A byte can be consumed without
a newline, frames and bounded resize continue, and `close`/Drop restore the
exact captured termios and OpenTUI modes before destroying the handle.  Repeated
restore, close, and Drop are idempotent; a subsequent renderer can acquire the
singleton claim.

### Failure and non-TTY behavior

* A non-TTY or unknown descriptor fails closed before raw-mode mutation.  Memory
  renderers and existing non-native/fake tests retain their current behavior;
  they must not attempt termios or require a real PTY.
* A failed termios read, unsupported platform, failed native handle creation,
  or failed setup returns a stable bridge error and restores any state already
  changed.  No shell `stty`, subprocess, inherited environment, or process-wide
  signal trick is used.
* Invalid dimensions/handles remain `ZeroSize`/`InvalidHandle`; no unrelated
  daemon, provider, or process path is called.
* A render/read error follows the same owned cleanup path.  No automatic replay
  of an ambiguous setup or restore side effect occurs.
* Drop restoration is guaranteed for normal return and Rust unwinding only.
  `panic=abort`, SIGKILL, power loss, and kernel failure remain explicit
  unfixable ceilings; the caller must not claim stronger cleanup.

The termios snapshot is one fixed native struct per live renderer (no queue or
retained output).  Event and frame bounds remain those already documented by
`terminal_host` and `safe_renderer`; PTY verification must retain at most 1 MiB
child output and a bounded timeout as specified by TUI-015.

## Permission, platform, and dependency boundary

Opening/using process stdio is an explicit terminal capability and must pass the
existing permission broker.  The implementation must use a typed Rust OS API
with a borrowed/duplicated raw fd only for the lifetime of the guard, and must
restore the exact original termios, not manufacture a generic “cooked” mode.
No direct secret-file access, broad inherited environment, shell-string
concatenation, hidden JS runtime, or per-renderer process is permitted.

The workspace declares `rustix = 1.1.4` with only `fs, process` in the root
`Cargo.toml:34`; `Cargo.lock` contains rustix/libc transitively, but a
transitive crate is not an available direct API.  `crossterm`, `nix`, and a
direct termios crate are not declared workspace dependencies.  Consequently
the preferred implementation is **rustix 1.1.4 with its explicitly reviewed
termios feature(s)**, added to the owning crate through the serialized manifest
integration lane, only if its published API covers macOS and Linux targets.
The integrator must verify the exact feature/API and lock delta first.  No
worker may edit `Cargo.toml`/`Cargo.lock` or self-approve dependency acceptance
in this proposal lane.  If rustix cannot provide the required cross-platform
typed API, stop and submit a minimal dependency-acceptance proposal for the
already-reviewed alternative; do not hand-roll C structs, ABI constants, or
`tcflags`.

The first runtime proof is macOS (the actual development platform).  Linux and
any other claimed platform require their own native PTY/termios run before
being advertised.  This proposal does not claim either platform beyond the
source/API review.

## Required integration amendments (minimal and explicit)

1. **TUI-013 scope amendment:** authorize the bridge facade to own process
   stdio termios in addition to the existing OpenTUI handle lifecycle.  This is
   within the card's “terminal setup ... restoration and Drop cleanup” outcome,
   but it is a shared contract change because the current helper is bookkeeping
   only.  Protected controller state must record the amendment; no frozen test
   is reclassified or edited.
2. **TUI-014 caller amendment:** make `tui_entry` call the facade's single
   setup/restore lifecycle and remove/avoid any independent raw-mode transition.
   TUI-014 keeps ownership of the interactive loop, input byte reads, frame
   dispatch, and cancellation; it does not own terminal restoration.
3. **TUI-015 verification amendment:** the direct bridge PTY test must inspect
   real termios before/after and exercise both normal close and an actual
   caller-scoped error.  It remains a test-only owned file and must not gain a
   production fault hook or FFI mock.
4. **Dependency amendment (only if needed):** the serialized integrator records
   the exact rustix feature and lockfile delta, routes it through the repository
   dependency-acceptance/ownership review, and then runs the repository guard.
   This proposal itself does not bypass that policy.

The exact controller freeze and ownership receipts named by the delegation
(`approvedtemp/TUI015-CONTROLLER-FREEZE.md` and
`approvedtemp/TUI015-RAW-OWNERSHIP-REVIEW.md`) must remain immutable.  If their
contents prohibit this shared owner, the conflict is a protected contract
review: the controller must approve the scope amendment or split a new repair
card.  It is not permissible to “solve” the conflict by changing the freeze,
reclassifying TUI-015, or shipping a CLI-only guard.

## Staged evidence plan (no false completion)

1. **RED:** the trusted controller freezes a compiling PTY test that fails on
   the current bridge because termios is not restored/observed through the
   public facade.  Record the frozen hash and command; do not edit the existing
   frozen tests or weaken selectors.  TUI-015's existing valid runtime baseline
   remains evidence, not acceptance.
2. **Implementation:** one integration owner adds the typed OS wrapper and
   facade ownership, then one TUI-014 owner wires the real caller.  Preserve
   four-field helper layout, singleton `!Send`/`!Sync` invariants, bounded input,
   and OpenTUI ABI declarations.
3. **GREEN:** independently run TUI-015 through a disposable PTY and run the
   frozen TUI-012 journey.  Verify setup, byte input, resize, normal close,
   error cleanup, Drop cleanup, singleton reacquisition, and exact termios
   restoration on the actual host platform.  Run the smallest focused command
   first and use `CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1`; DB-019 remains the
   independent heavy validation lane and is not run here.
4. **Integration:** rerun both frozen journeys on the exact integrated commit,
   run the repository/dependency guards, and have the independent verifier
   decide acceptance.  Until that occurs, TUI-013/TUI-014/TUI-015 remain open.

This proposal is decisive: the feasible implementation is a single
bridge-owned native termios guard plus the existing Zig ANSI lifecycle, with
TUI-014 reduced to caller orchestration.  CLI-only termios ownership is not a
complete solution and must not be used as a workaround.
