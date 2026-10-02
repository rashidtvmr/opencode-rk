# Wave1 fixture correction

Base: `b3164496414ff09de6e76add710c1c09a18dba02`

The installed CLI fixture had stale needles from the one-shot `OpenCode RK
TUI` path and `Ctrl+P` capitalization.  The pinned no-subcommand native route
renders `OpenCode RK (native)` and the lowercase `ctrl-p` hint; only those
needles were superseded, while frame, setup, auth, singleton, cleanup, and
alternate-screen assertions remain semantic.

The storage fixture now follows `DaemonPaths::for_data_dir(data_dir)` for
`runtime/state.db`.  It preserves the 20-second readiness deadline and
disposable environment, restores macOS `DYLD_LIBRARY_PATH` only when the
installed sibling `install/lib/libopentui.dylib` exists, and captures bounded
stdout/stderr logs with exit status and tails on readiness failure.  No user
environment or database is consulted.
