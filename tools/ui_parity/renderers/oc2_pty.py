#!/usr/bin/env python3
"""Renderer adapter: launch the real OC2 native TUI in an isolated PTY.

Reads an `oc2.ui-parity.request/v1` JSON document on stdin, replays the
fixture's events, captures the resulting styled cell grid from the emitted
ANSI stream, and writes an `oc2.ui-parity.screen/v1` document on stdout.

Isolation: HOME, XDG_* and OPENCODE_RK_HOME point at a disposable temp tree, so
the user's database, preferences and daemon are never touched.
"""

from __future__ import annotations

import argparse
import fcntl
import hashlib
import json
import os
import platform
import pty
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from vt_screen import Screen  # noqa: E402


def repo_root() -> Path:
    return Path(__file__).resolve().parents[3]


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def resolve_binary(raw: str) -> Path:
    path = Path(raw).expanduser()
    if not path.is_absolute():
        path = (Path.cwd() / path).resolve()
    return path


def isolated_env(request, root: Path):
    env = dict(os.environ)
    for key in (
        "OPENCODE_RK_HOME",
        "OPENCODE_CONFIG_DIR",
        "OPENCODE_CLI_CONFIG_CONTENT",
        "OPENCODE_CONFIG",
        "OPENCODE_CONFIG_CONTENT",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        # PAR-03: never inherit an ambient capture channel or sidecar path.
        # Without this an opted-out fixture would pass the environment through
        # to the child, which would happily write an arbitrary ambient path.
        "OPENCODE_RK_CAPTURE_SEMANTICS",
        "OPENCODE_RK_CAPTURE_SEMANTICS_ROOT",
        "OPENCODE_RK_CAPTURE_SEMANTICS_PATH",
    ):
        env.pop(key, None)
    home = root / "home"
    config = root / "config"
    data = root / "data"
    work = root / "work"
    tmp = root / "tmp"
    for path in (home, config, data, work, tmp):
        path.mkdir(parents=True, exist_ok=True)
    env.update(
        {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(config),
            "XDG_DATA_HOME": str(root / "xdg-data"),
            "XDG_STATE_HOME": str(root / "xdg-state"),
            "OPENCODE_RK_HOME": str(data),
            "PWD": str(work),
            "TMPDIR": str(tmp),
            "TMP": str(tmp),
            "TEMP": str(tmp),
            "TERM": "xterm-256color",
            "COLORTERM": "truecolor",
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
            "TZ": "UTC",
        }
    )
    fixture_env = request.get("environment") or {}
    inline = fixture_env.get("inline_cli_config")
    if inline:
        env["OPENCODE_CLI_CONFIG_CONTENT"] = inline
    for key, value in (fixture_env.get("env") or {}).items():
        if isinstance(key, str) and isinstance(value, str):
            env[key] = value
    # PAR-03: opt the real production app into the bounded focus/action/hit
    # observation channel. Both the root and the sidecar live inside this
    # disposable tree; the Rust component canonicalizes them and refuses any
    # path that escapes the root or crosses a symlink. Setting these after the
    # fixture env guarantees a fixture cannot point the sidecar elsewhere.
    if capture_semantics_enabled(request):
        sem_root, sem_path = semantics_paths(root)
        sem_root.mkdir(parents=True, exist_ok=True)
        env["OPENCODE_RK_CAPTURE_SEMANTICS"] = "1"
        env["OPENCODE_RK_CAPTURE_SEMANTICS_ROOT"] = str(sem_root)
        env["OPENCODE_RK_CAPTURE_SEMANTICS_PATH"] = str(sem_path)
    native_lib = (
        repo_root()
        / "crates"
        / "opentui-bridge"
        / "native"
        / "lib"
        / f"{rust_target_arch()}-apple-darwin"
    )
    if native_lib.is_dir():
        existing = env.get("DYLD_LIBRARY_PATH", "")
        env["DYLD_LIBRARY_PATH"] = str(native_lib) + (":" + existing if existing else "")
    linux_lib = (
        repo_root()
        / "crates"
        / "opentui-bridge"
        / "native"
        / "lib"
        / f"{rust_target_arch()}-unknown-linux-gnu"
    )
    if linux_lib.is_dir():
        existing = env.get("LD_LIBRARY_PATH", "")
        env["LD_LIBRARY_PATH"] = str(linux_lib) + (":" + existing if existing else "")
    return env, work


def rust_target_arch() -> str:
    machine = platform.machine().lower()
    if machine in ("arm64", "aarch64"):
        return "aarch64"
    return machine


def semantics_paths(root: Path) -> tuple[Path, Path]:
    """The capture root and sidecar the app is allowed to write.

    Both live inside the disposable harness tree. The Rust component confines
    the sidecar to this root, so even a hostile fixture cannot redirect it.
    """
    sem_root = root / "semantics"
    return sem_root, sem_root / "capture.json"


def capture_semantics_enabled(request) -> bool:
    """Whether this fixture opts into the production observation channel.

    A fixture or driver sets ``capture_semantics: true`` at the request or
    fixture level; an explicit env override in ``environment.env`` also opts
    in. The default is False so existing fixtures keep their historical
    capture envelope (no golden is invalidated by this channel).
    """
    fixture = request.get("fixture") or {}
    if request.get("capture_semantics") is True or fixture.get("capture_semantics") is True:
        return True
    env = (request.get("environment") or {}).get("env") or {}
    return str(env.get("OPENCODE_RK_CAPTURE_SEMANTICS", "")).lower() in (
        "1", "true", "yes", "on",
    )


def read_capture_semantics(root: Path) -> dict:
    """Read the bounded sidecar the app wrote from the real render process.

    Only a sidecar carrying the top-level production source tag and an explicit
    per-channel ``observed`` map is accepted. A stale or foreign file, or one
    that reports a channel it did not observe, can never be mistaken for a real
    production observation.
    """
    _, path = semantics_paths(root)
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError, ValueError):
        return {}
    if not isinstance(data, dict) or data.get("source") != "production_observation":
        return {}
    raw_observed = data.get("observed")
    if not isinstance(raw_observed, dict):
        return {}
    observed = {key: raw_observed.get(key) is True for key in ("focus", "actions", "hit_targets")}
    data["observed"] = observed
    return data


KEY_SEQUENCES = {
    "enter": "\r",
    "return": "\r",
    "tab": "\t",
    "esc": "\x1b",
    "escape": "\x1b",
    "backspace": "\x7f",
    "space": " ",
    "up": "\x1b[A",
    "down": "\x1b[B",
    "right": "\x1b[C",
    "left": "\x1b[D",
    "home": "\x1b[H",
    "end": "\x1b[F",
    "pageup": "\x1b[5~",
    "pagedown": "\x1b[6~",
    "delete": "\x1b[3~",
}


def key_sequence(name: str) -> str:
    lowered = name.lower()
    if lowered in KEY_SEQUENCES:
        return KEY_SEQUENCES[lowered]
    if lowered.startswith("ctrl-") and len(lowered) == 6 and "a" <= lowered[5] <= "z":
        return chr(ord(lowered[5]) - ord("a") + 1)
    if len(name) == 1:
        return name
    raise ValueError(f"unsupported key: {name!r}")


def mouse_sequence(event) -> str:
    """SGR 1006 pointer event understood by the native input decoder.

    The rail hit-region channel is reached only from real mouse handling, so
    an opted-in fixture can now drive it with a ``mouse`` event instead of the
    key-only vocabulary that previously made ``hit_targets`` always empty.
    """
    x = int(event.get("x", event.get("col", 0)))
    y = int(event.get("y", event.get("row", 0)))
    button = str(event.get("button", "left")).lower()
    code = {"left": 0, "middle": 1, "right": 2}.get(button, 0)
    action = str(event.get("action", event.get("state", "press"))).lower()
    end = "m" if action in ("release", "up", "released") else "M"
    return "\x1b[<{};{};{}{}".format(code, x + 1, y + 1, end)


def read_until_quiet(master, screen: Screen, proc, min_total: float, quiet: float, max_total: float):
    deadline = time.monotonic() + max_total
    first = None
    last = None
    chunks = []
    while time.monotonic() < deadline:
        ready, _, _ = select.select([master], [], [], 0.05)
        now = time.monotonic()
        if ready:
            try:
                data = os.read(master, 1 << 16)
            except OSError:
                data = b""
            if data:
                screen.feed(data)
                chunks.append(data)
                first = first or now
                last = now
        if proc.poll() is not None and (last is None or now - last > 0.25):
            break
        if first and now - first >= min_total and now - last >= quiet:
            break
    return b"".join(chunks)


def redact_workdir(screen: Screen, token: str) -> None:
    """Replace the environment-specific cwd path shown in the footer.

    The path is a test-fixture artifact, not product UI.  Redacting the whole
    visible path (including a truncation ellipsis and the machine-specific temp
    prefix) keeps the rest of the footer/layout comparable on any machine.
    """
    for row in screen.grid:
        plain = []
        columns = []
        for col, cell in enumerate(row):
            if cell["cont"]:
                continue
            plain.append(cell["ch"])
            columns.append(col)
        text = "".join(plain)
        index = text.find(token)
        if index < 0:
            continue
        start = index
        while start > 0 and text[start - 1] != " ":
            start -= 1
        end = min(index + len(token), len(columns))
        if start >= len(columns):
            continue
        start_col = columns[start]
        end_col = columns[end - 1] + 1
        style = row[start_col]
        fg, bg, attrs = style["fg"], style["bg"], style["attrs"]
        for col in range(start_col, end_col):
            row[col] = {
                "ch": " ",
                "fg": fg,
                "bg": bg,
                "attrs": attrs,
                "cont": False,
            }
        for offset, ch in enumerate("<WORKDIR>"):
            if start_col + offset < end_col:
                row[start_col + offset]["ch"] = ch


def infer_theme_mode(screen: Screen) -> str:
    counts = {}
    for row in screen.grid:
        for cell in row:
            counts[cell["bg"]] = counts.get(cell["bg"], 0) + 1
    background = max(counts, key=counts.get) if counts else "#000000"
    try:
        value = background.lstrip("#")
        red, green, blue = (int(value[index : index + 2], 16) for index in (0, 2, 4))
        luminance = (0.2126 * red + 0.7152 * green + 0.0722 * blue) / 255.0
    except ValueError:
        luminance = 0.0
    return "light" if luminance > 0.5 else "dark"


def replay_events(master, screen, proc, events, quiet: float):
    trace = []
    for index, event in enumerate(events or []):
        kind = event.get("type") or "key"
        applied = True
        entry = {"seq": index, "type": kind}
        try:
            if kind == "wait":
                time.sleep(float(event.get("ms", 100)) / 1000.0)
            elif kind == "text":
                text = event.get("text", "")
                entry["text"] = text
                os.write(master, text.encode("utf-8"))
            elif kind == "key":
                key = event.get("key") or event.get("name") or ""
                entry["key"] = key
                sequence = event.get("sequence") or key_sequence(key)
                os.write(master, sequence.encode("utf-8"))
            elif kind == "mouse":
                sequence = event.get("sequence") or mouse_sequence(event)
                entry["button"] = event.get("button", "left")
                entry["x"] = event.get("x", event.get("col", 0))
                entry["y"] = event.get("y", event.get("row", 0))
                entry["action"] = event.get("action", "press")
                entry["sequence"] = repr(sequence)
                os.write(master, sequence.encode("utf-8"))
            else:
                applied = False
                entry["reason"] = "unsupported_event_type"
            if kind in ("key", "text", "mouse"):
                read_until_quiet(master, screen, proc, 0.05, quiet, 5.0)
        except Exception as error:  # noqa: BLE001 - surface in the trace
            applied = False
            entry["error"] = str(error)
        entry["applied"] = applied
        entry["cursor_after"] = {
            "row": screen.row,
            "col": screen.col,
            "visible": screen.visible,
        }
        trace.append(entry)
    return trace


def safe_fixture_id(fixture_id: str) -> str:
    cleaned = "".join(ch if ch.isalnum() or ch in "-_." else "_" for ch in fixture_id)
    return cleaned[:96] or "fixture"


def stable_root(fixture_id: str):
    base = Path(tempfile.gettempdir()) / "oc2-ui-parity-slots" / safe_fixture_id(fixture_id)
    base.mkdir(parents=True, exist_ok=True)
    return base


def capture(request, binary: Path, min_total: float, quiet: float, max_total: float):
    cols = int(request["viewport"]["cols"])
    rows = int(request["viewport"]["rows"])
    base = stable_root(request["fixture"]["id"])
    lock_handle = (base / "run.lock").open("w")
    fcntl.flock(lock_handle, fcntl.LOCK_EX)
    root = base / "run"
    shutil.rmtree(root, ignore_errors=True)
    root.mkdir(parents=True, exist_ok=True)
    master = None
    proc = None
    try:
        env, work = isolated_env(request, root)
        screen = Screen(cols, rows)
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        proc = subprocess.Popen(
            [str(binary), "--native"],
            stdin=slave,
            stdout=slave,
            stderr=slave,
            cwd=str(work),
            env=env,
            start_new_session=True,
            close_fds=True,
        )
        os.close(slave)
        chunks = read_until_quiet(master, screen, proc, min_total, quiet, max_total)
        if not chunks:
            raise RuntimeError("OC2 native TUI produced no output")
        actions = replay_events(master, screen, proc, request["fixture"].get("events"), quiet)
        if request["fixture"].get("events"):
            read_until_quiet(master, screen, proc, 0.05, quiet, 5.0)
        workdir_token = f"oc2-ui-parity-slots/{safe_fixture_id(request['fixture']['id'])}/run/work"
        redact_workdir(screen, workdir_token)
        snapshot = screen.snapshot()
        version = ""
        try:
            # Keep the observation sidecar owned solely by the render process.
            version_env = dict(env)
            version_env.pop("OPENCODE_RK_CAPTURE_SEMANTICS", None)
            version_env.pop("OPENCODE_RK_CAPTURE_SEMANTICS_ROOT", None)
            version_env.pop("OPENCODE_RK_CAPTURE_SEMANTICS_PATH", None)
            version_result = subprocess.run(
                [str(binary), "--version"],
                capture_output=True,
                text=True,
                timeout=15,
                env=version_env,
                cwd=str(work),
            )
            version = (version_result.stdout or "").strip().splitlines()[0] if version_result.stdout else ""
        except Exception:
            version = ""
        theme = dict(request.get("theme") or {})
        theme["mode"] = infer_theme_mode(screen)
        theme["source"] = "inferred_from_background"
        # PAR-03: when the fixture opts in, replace ONLY the channels the
        # production app actually observed with values from its bounded
        # sidecar. Every other channel keeps its historical placeholder, so no
        # terminal-derived value is ever misattributed to production.
        semantics = read_capture_semantics(root) if capture_semantics_enabled(request) else {}
        observed = semantics.get("observed") or {}
        focus_observed = observed.get("focus") is True
        actions_observed = observed.get("actions") is True
        hits_observed = observed.get("hit_targets") is True
        focus = semantics.get("focus") if focus_observed else None
        if not isinstance(focus, dict):
            focus = {"value": None, "source": "terminal_has_no_focus_channel"}
        hit_targets = semantics.get("hit_targets") if hits_observed else []
        if not isinstance(hit_targets, list):
            hit_targets = []
        semantic_actions = semantics.get("actions") if actions_observed else []
        if not isinstance(semantic_actions, list):
            semantic_actions = []
        any_observed = focus_observed or actions_observed or hits_observed
        all_observed = focus_observed and actions_observed and hits_observed
        snapshot.update(
            {
                "schema": "oc2.ui-parity.screen/v1",
                "fixture_id": request["fixture"]["id"],
                "theme": theme,
                "focus": focus,
                "focus_source": focus.get("source", "terminal_has_no_focus_channel"),
                # PAR-04: the PTY channel exposes no pointer/mouse events, so a
                # non-opted capture still reports an empty hit-target list and
                # keeps the transport aligned with Frame.hit_targets.
                "hit_targets": hit_targets,
                "hit_targets_source": (
                    "production_observation"
                    if hits_observed
                    else "unavailable_no_production_hit_target_channel"
                ),
                # `actions` is the input-application trace in this protocol;
                # keep it adapter-derived. Observed production actions travel
                # separately so a placeholder trace is never claimed as real.
                "actions": actions,
                "actions_source": "adapter_input_replay",
                "semantic_actions": semantic_actions,
                "semantic_actions_source": (
                    "production_observation" if actions_observed else "not_observed"
                ),
                "capture_semantics": {
                    "enabled": capture_semantics_enabled(request),
                    "observed": {
                        "focus": focus_observed,
                        "actions": actions_observed,
                        "hit_targets": hits_observed,
                    },
                    "source": (
                        "production_observation"
                        if all_observed
                        else "mixed" if any_observed else "adapter_placeholder"
                    ),
                },
                "environment": {
                    "adapter": "oc2-pty",
                    "product": {
                        "name": "opencode-rk",
                        "version": version,
                        "sha256": sha256_file(binary),
                        "executable": binary.name,
                    },
                    "terminal": {
                        "term": env.get("TERM"),
                        "colorterm": env.get("COLORTERM"),
                        "cols": cols,
                        "rows": rows,
                        "platform": sys.platform,
                        "machine": platform.machine(),
                    },
                    "captured_with": [str(binary), "--native"],
                    "normalized": ["workdir_path"],
                },
            }
        )
        return snapshot
    finally:
        if proc is not None and proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGINT)
            except ProcessLookupError:
                pass
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.wait(timeout=3)
        if master is not None:
            try:
                os.close(master)
            except OSError:
                pass
        shutil.rmtree(root, ignore_errors=True)
        fcntl.flock(lock_handle, fcntl.LOCK_UN)
        lock_handle.close()


def self_test() -> int:
    """Exercise the capture-semantics adapter path without a live PTY.

    Proves that ambient capture variables are stripped, that opting in confines
    the sidecar to a harness-owned root, that the reader rejects a foreign
    sidecar and reports per-channel provenance, and that mouse events are
    encoded for the native decoder. Returns 0 on success, 1 on any failure.
    """
    import tempfile

    ambient = {
        "OPENCODE_RK_CAPTURE_SEMANTICS": "1",
        "OPENCODE_RK_CAPTURE_SEMANTICS_ROOT": "/ambient/root",
        "OPENCODE_RK_CAPTURE_SEMANTICS_PATH": "/ambient/escape.json",
    }
    try:
        for key, value in ambient.items():
            os.environ[key] = value
        with tempfile.TemporaryDirectory(prefix="oc2-capture-semantics-selftest-") as tmp:
            root = Path(tmp)
            request = {
                "schema": "oc2.ui-parity.request/v1",
                "fixture": {"id": "capture-semantics-selftest"},
                "fixture_class": "baseline",
                "viewport": {"cols": 80, "rows": 24},
            }
            # Opted out: ambient capture variables must not leak to the child.
            env, _ = isolated_env(request, root)
            for key in ambient:
                assert key not in env, f"ambient {key} leaked into isolated env"
            # Opted in: the root and sidecar are confined to the disposable tree.
            opted = dict(request)
            opted["capture_semantics"] = True
            env2, _ = isolated_env(opted, root)
            sem_root, sem_path = semantics_paths(root)
            assert env2["OPENCODE_RK_CAPTURE_SEMANTICS"] == "1"
            assert env2["OPENCODE_RK_CAPTURE_SEMANTICS_ROOT"] == str(sem_root)
            assert env2["OPENCODE_RK_CAPTURE_SEMANTICS_PATH"] == str(sem_path)
            assert sem_root.resolve().is_relative_to(root.resolve())
            assert sem_path.resolve().is_relative_to(root.resolve())
            # Foreign sidecar is rejected; a tagged sidecar reports per-channel
            # provenance instead of claiming an unobserved channel.
            assert read_capture_semantics(root) == {}
            sem_root.mkdir(parents=True, exist_ok=True)
            sem_path.write_text(
                json.dumps({
                    "source": "production_observation",
                    "observed": {"focus": True, "actions": False, "hit_targets": True},
                    "focus": {"value": "composer", "source": "production_observation"},
                    "hit_targets": [{"x": 1, "y": 2, "action": "tab.new"}],
                }),
                encoding="utf-8",
            )
            data = read_capture_semantics(root)
            assert data["observed"] == {"focus": True, "actions": False, "hit_targets": True}
            sem_path.write_text(json.dumps({"source": "foreign"}), encoding="utf-8")
            assert read_capture_semantics(root) == {}
        assert mouse_sequence({"type": "mouse", "x": 2, "y": 3, "button": "left"}) == "\x1b[<0;3;4M"
        assert mouse_sequence({"type": "mouse", "x": 2, "y": 3, "action": "release"}) == "\x1b[<0;3;4m"
    except (AssertionError, OSError, ValueError) as error:
        print(f"capture semantics self-test: FAIL: {error}", file=sys.stderr)
        return 1
    finally:
        for key in ambient:
            os.environ.pop(key, None)
    print("capture semantics self-test: ok")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--self-test", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--bin", default=None)
    parser.add_argument("--min-ms", type=float, default=900)
    parser.add_argument("--quiet-ms", type=float, default=450)
    parser.add_argument("--max-ms", type=float, default=25000)
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.bin:
        parser.error("--bin is required unless --self-test is given")
    request = json.load(sys.stdin)
    binary = resolve_binary(args.bin)
    if not binary.exists():
        print(f"error: OC2 binary not found: {binary}", file=sys.stderr)
        return 2
    try:
        screen = capture(
            request,
            binary,
            args.min_ms / 1000.0,
            args.quiet_ms / 1000.0,
            args.max_ms / 1000.0,
        )
    except Exception as error:  # noqa: BLE001
        print(f"error: {error}", file=sys.stderr)
        return 1
    json.dump(screen, sys.stdout, ensure_ascii=False, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
