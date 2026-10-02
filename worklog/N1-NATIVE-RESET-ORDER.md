# N1 native bracketed-paste reset ordering candidate

**Status: CANDIDATE; heavy release/PTy gate pending. No canonical landing.**

## Package and revision

- Package/gate: N1 / G5 native terminal reset ordering.
- Requested clean base: `ddff2e6d617f2c70f60ed046f7af7636087f1d61`.
- Candidate branch: `candidate/N1-native-terminal-reset-last`.
- Candidate SHA: `cb844529c73db1fb87c24624e2a742d841bb7717`.
- Changed paths: `crates/opentui-bridge/src/safe_renderer.rs` and this receipt.
- No diagnostic instrumentation, fixture edits, private output paths, or native
  ABI changes are included.

## Exact source/trace findings

`crates/opentui-bridge/src/safe_renderer.rs` (base behavior):

- `restore_terminal_input`, lines 121–157, does `tcsetattr(&input.fd,
  OptionalActions::Now, &input.original)` at 130–131 (`TCSANOW`; no output
  drain/discard action). On macOS, lines 132–149 conditionally call
  `tcflush(&input.fd, QueueSelector::IFlush)` (146–147), and only when the
  original attributes did not contain `PENDIN` and current attributes do. This
  is input-queue-only. The old bool parameter could drop the owned descriptor.
- Native destroy is the unchanged two-argument `destroyRenderer(handle, true)`
  call. At pinned native fork commit
  `c01292fd0837bafd07ce458c74416b2b375a41ab`, `packages/native/src/lib.zig`
  1227–1232 calls `token.ptr.destroy()` then `flushTerminalInput()`; lines
  1235–1255 implement that as `tcflush(0, tciflush)` on macOS (`tciflush = 1`)
  and Linux (`tciflush = 0`). It is not `TCIOFLUSH` or `TCOFLUSH`.
- The pinned fork's `packages/native/src/renderer.zig` 464–472 performs the
  shutdown sequence, calls backend deinit (which joins its render thread), and
  then terminal deinit. `destroyRenderer` performs its input flush after that
  call returns.
- There is no post-reset `TCIOFLUSH`/`TCOFLUSH` or other output-discard call in
  the inspected Rust or pinned Zig path. The observed old ordering had a
  conditional *input* flush possible after the fallback write, not an output
  flush. Thus this trace does not prove an output queue discard; it proves the
  reset write happened before final kernel input restoration/cleanup.

Forensics independently re-read at
`/private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/opencode/native-reset-diag-current/native-reset-28159.log`:

1. Post-destroy fallback reset succeeds, descriptor 10, exactly 8 bytes.
2. `restore:tcsetattr:begin fd=9 active=true`; then success; slot release.
3. Capture is 7001 bytes, SHA-256
   `18fe8d9cc6ce79e4c6bee6dd89e93a233b1363998d2d83df40216de5306d94ae`;
   it contains enable at offset 272 and no `ESC[?2004l`.

That order is consistent with the native fork's input flush occurring inside
destroy before the post-destroy reset, and Rust attribute restoration following
the fallback. Neither source inspection nor this trace demonstrates a later
output flush. The repair therefore moves all kernel input/termios cleanup before
the fallback output, rather than removing the input flush.

## Candidate change

- Split `restore_terminal_input(handle)` from `release_terminal_input(handle)`.
  The first restores original attributes with `TCSANOW` and preserves the
  conditional macOS `IFlush` PENDIN cleanup; the second removes/drops the owned
  slot only after final output.
- `Renderer::release` retains the native order `destroyRenderer(handle, true)`
  (native shutdown, join, and input flush), then restores captured termios and
  runs the bounded reset as the last terminal output, then drops the slot and
  clears the renderer claim. Reset remains exactly `ESC[?2004l`; same-TTY
  `ttyname`/`fstat` identity checks, WRONLY|CLOEXEC|NONBLOCK|NOCTTY open, 50 ms
  deadline, partial writes, EINTR/EAGAIN behavior, and headless exclusion are
  unchanged. The two-argument native ABI is unchanged.
- `restore_terminal_modes` retains the slot instead of dropping it before
  destroy; this leaves a valid capability for post-join cleanup.
- `suspend` restores kernel input state before its fallback output and retains
  ownership for resume. It propagates restoration errors and still does not
  release the slot.
- Drop/close retain exactly-once handle/claim cleanup and best-effort error
  reporting. A second close sees `INVALID_HANDLE` and returns without repeating
  native cleanup.

## Verification

- Frozen fixture hashes unchanged:
  - `tests/e2e/native_bracketed_paste.py`:
    `6b3c91db2240103c2aa3c13cd2b12831b6a3235891a553f5cd1d0f7d5a134526`
  - `tests/e2e/native_provider_setup.py`:
    `32edfa5c0ac5eacef9cfa949e02fce0d3440fe1cd8f75580efb584bc0a7780dc`
- `rustfmt --edition 2021 --check crates/opentui-bridge/src/safe_renderer.rs`:
  PASS.
- `git diff --check`: PASS.
- No Cargo/rustc/test/build was run. At the sole serialization check,
  unrelated active build was PID 13257 (`cargo test --manifest-path
  .../C1-installed-default-entrypoint/Cargo.toml --test
  installed_default_entrypoint --no-run --offline --locked`), with rustc PID
  13697. The N1 release/PTy gate is pending; no gate result is claimed.

Parent/integrator must run the attested release-offline-locked build and the
unchanged frozen PTY fixture after the active Cargo job has completed. Candidate
status is not product acceptance.
