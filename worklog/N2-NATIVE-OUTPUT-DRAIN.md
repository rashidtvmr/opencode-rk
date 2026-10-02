# N2 Darwin native terminal output-drain candidate

**Status: candidate; independent release/PTy verification pending. No canonical landing.**

## Package and ownership

- Gate: N2 / G5 native bracketed-paste reset delivery.
- Base: `ee8dc3a7a029f3f1b17d838579bbdefecd18b4ed` (N1).
- Candidate branch: `candidate/N2-native-output-drain`.
- Allowed changed paths: `crates/opentui-bridge/src/safe_renderer.rs` and this worklog only.
- Frozen fixtures are not modified. No instrumentation/private diagnostic path or ABI change is included.

## Evidence and proposed repair

N1's trace demonstrates the reset function successfully writes exactly eight bytes to the verified PTY, and the observer still has no `ESC[?2004l` in its 7001-byte capture. Source inspection found the N1 output descriptor is opened write-only, close-on-exec, nonblocking, no-controlling-terminal; same-device/rdev identity and TTY checks precede writes. The function uses the existing 50ms deadline and retries short writes, `EINTR`, and `EAGAIN`, but returns immediately after the final successful write, allowing OwnedFd drop/slot release/process exit before queued terminal output is delivered.

The repair uses Darwin's `TIOCOUTQ`, verified from this system SDK at `/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk/usr/include/sys/ttycom.h:124` (`_IOR('t', 115, int)`). Rustix 1.1.4 provides safe ownership of the ioctl operand through `Getter` and `ioctl`; rustix's `termios::tcdrain` is available but intentionally avoided because its POSIX API has no deadline and can block shutdown indefinitely. After all eight bytes have been written, `reset_bracketed_paste` polls `TIOCOUTQ` against the original 50ms deadline, sleeping at most 1ms per iteration. `EINTR` retries; other ioctl errors, negative queue sizes, or deadline expiry return `TerminalFailed`. Existing caller behavior logs cleanup errors and remains fail-open, proceeds to close the output FD/release the terminal slot, and does not hang.

Non-Darwin Unix builds keep their previous behavior; only macOS invokes this Darwin queue ioctl. Existing identity checks, `CLOEXEC|NONBLOCK|NOCTTY`, exact reset bytes, partial writes, `EINTR/EAGAIN`, headless exclusion, two-argument native ABI, termios/input cleanup and exactly-once ownership are unchanged. A narrow macOS-only unit test covers zero, nonzero and invalid reported queue values without simulating terminal behavior.

## Frozen artifact evidence

- `tests/e2e/native_bracketed_paste.py`: `6b3c91db2240103c2aa3c13cd2b12831b6a3235891a553f5cd1d0f7d5a134526`
- `tests/e2e/native_provider_setup.py`: `32edfa5c0ac5eacef9cfa949e02fce0d3440fe1cd8f75580efb584bc0a7780dc`
- N1 attested build had native library SHA-256 `798f30dd7f4fbe36d52c8834652ed7bcd7f20dfd2a1203d09cc24880eeb13a91`; the candidate exact-source artifact must be rebuilt and attested before running the same frozen fixture.
- macOS SDK source check: `sys/ttycom.h:124` defines `TIOCOUTQ` as `_IOR('t', 115, int)`; rustix 1.1.4 source exposes `rustix::ioctl::{opcode, Getter, ioctl}` and `rustix::termios::tcdrain`. The latter is blocking/unbounded and is deliberately not used.

## Verification record

- Serialization check before build: no Cargo/Rust process was active. The only later active job was this candidate's release build (background shell id `sh_0fbf241f6001YRy8DeJtrVe3n7`).
- `rustfmt --edition 2021 --check crates/opentui-bridge/src/safe_renderer.rs`: PASS.
- `git diff --check`: PASS.
- Fixture hashes checked unchanged and match above.
- Release build and frozen installed PTY gate: pending; capture PID/reset offset and semantic test results must be appended before preverification. Do not infer GREEN from compilation or prior diagnostic traces. Candidate remains unaccepted until an independent controller reruns on an exact integrated SHA.

### Exact candidate run (RED)

- Candidate source: `1b97404dc401849148918d5abb5bba776428b01c`.
- Build: `CARGO_BUILD_JOBS=2 /usr/bin/arch -arm64 cargo build --release --offline --locked --features native -p opencode-rk-cli --bin oc2` — PASS, optimized release build completed.
- Attested artifact manifest: `/private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/N2-output-drain-verify/build.json`; executable SHA-256 `17b3ae9e810cbfb785d6fa4359fa8399a1ab6ed2abf1f9a0d55f10a81a043901`; Darwin library SHA-256 `798f30dd7f4fbe36d52c8834652ed7bcd7f20dfd2a1203d09cc24880eeb13a91`; Cargo.lock SHA-256 `63ef5299dd93286950af00388796375b06aefc5a4a3eedfa38361954fefb6f03`.
- Frozen fixture/helper hashes were checked before execution and match above. An initial attempt failed before process launch because the long evidence `TMPDIR` made the fixture's Unix socket path exceed 100 bytes; reran unchanged fixture with `TMPDIR=/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/pp`.
- Frozen fixture then failed semantically, exit 1: `native exit did not restore bracketed-paste (no ESC[?2004l)`. Artifact: `/private/var/folders/b0/dj81nc_j2yq2bkmg0yd2sgyc0000gn/T/N2-output-drain-verify/fixture/native-paste-failure.json`. Result records `bracketed_paste_enabled=true`, `bracketed_paste_restored=false`, termios restored, child reaped, daemon gone, CLI exit 0, both intended user/assistant turns persisted, negatives clean, and `captured_bytes=7001`. This fixture artifact does not report child PID or raw PTY capture/offset; no PID/offset claim is made.
- `cargo test --offline --locked -p opencode-rk-opentui-bridge --features native --lib -- --test-threads=1` did not execute tests: test binary aborts in dyld because it cannot load `@rpath/libopentui.dylib`; the diagnostic lists only default search paths despite the library directory environment setting. This is an environment/loader blocker, not a test pass.
- The frozen fixture reports reset absence but does not emit the subprocess PID or raw PTY capture bytes/offset. Therefore the candidate PID, capture hash, and reset offset are unavailable; do not infer them from N1's separate diagnostic run.
- Disposition: stop on this RED per N2 instructions; no third speculative implementation. Candidate is not PREVERIFIED. The successful release build and unchanged-artifact failed gate are evidence only.
