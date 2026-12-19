#!/usr/bin/env python3
"""Installed CP26/CP27 dock-producer proof through the candidate native PTY.

The trusted controller supplies the staged candidate pair and any build
attestation. This fixture never builds or restages a candidate. It creates only
task-owned disposable state, drives the real authenticated daemon/native client,
and exports separate result/raw/final-cell evidence for every required journey.
"""

import argparse
import codecs
import fcntl
import hashlib
import http.client
import json
import os
import pathlib
import pty
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import time
import urllib.error
import urllib.request

COLS, ROWS = 140, 40
MAX_PTY = 2 * 1024 * 1024
MAX_API = 1024 * 1024
FRAME_TIMEOUT = 12.0
TOTAL_TIMEOUT = 240.0
JOURNEYS = (
    "real-winsize-no-stdin-injection",
    "exact-argv-and-grandchild-cleanup",
    "foreground-known-unknown-semantics",
    "terminal-scroll-key-config",
    "shell-output-404-lifecycle",
    "delete-auth-tombstone-settlement",
    "terminal-restoration",
    "owned-cleanup",
)
UUID_RE = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$", re.I)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(65536), b""):
            digest.update(block)
    return digest.hexdigest()


def bounded_json(path, limit=MAX_API):
    with open(path, "rb") as stream:
        raw = stream.read(limit + 1)
    if len(raw) > limit:
        raise AssertionError("JSON evidence exceeds bound: %s" % path)
    return json.loads(raw)


def attestation(build_json, binary, library, source_sha):
    if not build_json:
        return source_sha
    manifest = bounded_json(build_json)
    source_object = manifest.get("source") if isinstance(manifest.get("source"), dict) else {}
    candidate_object = manifest.get("candidate") if isinstance(manifest.get("candidate"), dict) else {}
    manifest_source = (manifest.get("source_sha") or manifest.get("candidate_sha") or manifest.get("revision")
                       or source_object.get("sha") or candidate_object.get("sha"))
    selected = source_sha or manifest_source
    if selected and manifest_source and str(selected).lower() != str(manifest_source).lower():
        raise AssertionError("candidate SHA disagrees with trusted build manifest")
    artifacts = manifest.get("artifacts") if isinstance(manifest.get("artifacts"), dict) else {}
    checks = {
        "binary_sha256": sha256(binary),
        "native_library_sha256": sha256(library),
        "staged_binary_sha256": sha256(binary),
        "staged_native_library_sha256": sha256(library),
    }
    for key, actual in checks.items():
        expected = (manifest.get(key) or artifacts.get(key)
                    or manifest.get(key.replace("_sha256", "_sha"))
                    or artifacts.get(key.replace("_sha256", "_sha")))
        if expected and str(expected).lower() != actual:
            raise AssertionError("trusted manifest %s mismatch" % key)
    return selected


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def process_running(pid):
    if not isinstance(pid, int) or pid <= 1:
        return False
    result = subprocess.run(["/bin/ps", "-p", str(pid), "-o", "stat="], stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, timeout=2, check=False)
    state = result.stdout.decode("utf-8", "replace").strip()
    return bool(state) and not state.startswith("Z")


class Screen:
    """Bounded ANSI cell observer that exposes only complete synchronized frames."""

    def __init__(self):
        self.cells = [[" "] * COLS for _ in range(ROWS)]
        self.bg = [[None] * COLS for _ in range(ROWS)]
        self.row = self.col = 0
        self.background = None
        self.saved = (0, 0)
        self.pending = bytearray()
        self.frame_protocol = bytearray()
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.frame_counter = 0

    def text(self):
        return "\n".join("".join(row).rstrip() for row in self.cells)

    def find(self, needle):
        for row, values in enumerate(self.cells):
            text = "".join(values)
            column = text.find(needle)
            if column >= 0:
                return row, column
        return None

    def contains(self, needle):
        return self.find(needle) is not None

    def _clear(self, row, start, end):
        for column in range(max(0, start), min(COLS, end)):
            self.cells[row][column] = " "
            self.bg[row][column] = self.background

    def _put(self, char):
        if char == "\r":
            self.col = 0
        elif char == "\n":
            self.row = min(ROWS - 1, self.row + 1)
            self.col = 0
        elif char == "\b":
            self.col = max(0, self.col - 1)
        elif ord(char) >= 0x20:
            if self.col >= COLS:
                self.col = 0
                self.row = min(ROWS - 1, self.row + 1)
            self.cells[self.row][self.col] = char
            self.bg[self.row][self.col] = self.background
            self.col += 1

    def _csi(self, raw):
        final, body = chr(raw[-1]), raw[:-1]
        if body[:1] in (b"?", b">", b"!"):
            return
        try:
            values = [int(part) if part else 0 for part in body.decode("ascii").split(";")] if body else [0]
        except ValueError:
            return
        n = values[0] or 1
        if final in "Hf":
            self.row = max(0, min(ROWS - 1, (values[0] or 1) - 1))
            self.col = max(0, min(COLS - 1, (values[1] if len(values) > 1 else 1) - 1))
        elif final == "G":
            self.col = max(0, min(COLS - 1, n - 1))
        elif final == "A":
            self.row = max(0, self.row - n)
        elif final == "B":
            self.row = min(ROWS - 1, self.row + n)
        elif final == "C":
            self.col = min(COLS - 1, self.col + n)
        elif final == "D":
            self.col = max(0, self.col - n)
        elif final == "J":
            mode = values[0]
            if mode == 2:
                for row in range(ROWS):
                    self._clear(row, 0, COLS)
            elif mode == 1:
                for row in range(self.row):
                    self._clear(row, 0, COLS)
                self._clear(self.row, 0, self.col + 1)
            else:
                self._clear(self.row, self.col, COLS)
                for row in range(self.row + 1, ROWS):
                    self._clear(row, 0, COLS)
        elif final == "K":
            mode = values[0]
            if mode == 2:
                self._clear(self.row, 0, COLS)
            elif mode == 1:
                self._clear(self.row, 0, self.col + 1)
            else:
                self._clear(self.row, self.col, COLS)
        elif final == "s":
            self.saved = (self.row, self.col)
        elif final == "u":
            self.row, self.col = self.saved
        elif final == "m":
            index = 0
            while index < len(values):
                code = values[index]
                if code == 0:
                    self.background = None
                elif code == 49:
                    self.background = None
                elif code == 48 and index + 2 < len(values) and values[index + 1] == 5:
                    self.background = ("index", values[index + 2])
                    index += 2
                elif code == 48 and index + 4 < len(values) and values[index + 1] == 2:
                    self.background = ("rgb", values[index + 2], values[index + 3], values[index + 4])
                    index += 4
                index += 1

    def _feed_cells(self, data):
        self.pending.extend(data)
        if len(self.pending) > MAX_PTY:
            raise AssertionError("ANSI pending buffer exceeded bound")
        raw = bytes(self.pending)
        self.pending.clear()
        index, plain = 0, bytearray()
        while index < len(raw):
            if raw[index] != 0x1B:
                plain.append(raw[index])
                index += 1
                continue
            if plain:
                for char in self.decoder.decode(bytes(plain)):
                    self._put(char)
                plain.clear()
            if index + 1 >= len(raw):
                self.pending.extend(raw[index:])
                break
            if raw[index + 1] == ord("["):
                match = re.match(rb"\x1b\[([0-?]*[ -/]*[@-~])", raw[index:])
                if not match:
                    self.pending.extend(raw[index:])
                    break
                self._csi(match.group(1))
                index += len(match.group(0))
                continue
            if raw[index + 1] in (ord("]"), ord("P"), ord("^"), ord("_")):
                bel = raw.find(b"\x07", index + 2)
                st = raw.find(b"\x1b\\", index + 2)
                ends = [(end, size) for end, size in ((bel, 1), (st, 2)) if end >= 0]
                if not ends:
                    self.pending.extend(raw[index:])
                    break
                end, size = min(ends)
                index = end + size
                continue
            index += 2
        if plain:
            for char in self.decoder.decode(bytes(plain)):
                self._put(char)

    def feed(self, data):
        self.frame_protocol.extend(data)
        if len(self.frame_protocol) > MAX_PTY:
            raise AssertionError("synchronized frame exceeded PTY bound")
        opening, closing = b"\x1b[?2026h", b"\x1b[?2026l"
        while True:
            begin = self.frame_protocol.find(opening)
            if begin < 0:
                self.frame_protocol[:] = self.frame_protocol[-(len(opening) - 1):]
                break
            end = self.frame_protocol.find(closing, begin + len(opening))
            if end < 0:
                del self.frame_protocol[:begin]
                break
            self._feed_cells(bytes(self.frame_protocol[begin + len(opening):end]))
            self.frame_counter += 1
            del self.frame_protocol[:end + len(closing)]

    def evidence(self):
        return {
            "columns": COLS,
            "rows": ROWS,
            "frame_counter": self.frame_counter,
            "cells": ["".join(row) for row in self.cells],
            "backgrounds": [list(row) for row in self.bg],
        }


def sgr_mouse(x, y, button=0, press=True):
    return b"\x1b[<%d;%d;%d%s" % (button, x + 1, y + 1, b"M" if press else b"m")


class App:
    def __init__(self, binary, library, source_sha, evidence_root):
        self.binary = os.path.abspath(binary)
        self.library = os.path.abspath(library)
        self.source_sha = source_sha
        self.evidence_root = pathlib.Path(evidence_root)
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="c26-", dir=os.environ.get("TMPDIR")))
        evidence = pathlib.Path(evidence_root).resolve()
        if evidence == self.root or self.root in evidence.parents:
            raise AssertionError("evidence output must be outside the disposable fixture root")
        os.chmod(self.root, 0o700)
        self.home = self.root / "home"
        self.data = self.root / "data"
        self.project = self.root / "project"
        self.config = self.root / "config"
        for path in (self.home, self.data, self.project, self.config, self.data / "runtime",
                     self.data / "catalog", self.data / "opencode"):
            path.mkdir(parents=True, exist_ok=True, mode=0o700)
        if len(os.fsencode(self.data / "runtime" / "opencode-rk.sock")) >= 104:
            raise AssertionError("disposable daemon socket path exceeds sockaddr_un bound")
        self.config.joinpath("cli.json").write_text(json.dumps({
            "keybinds": {
                "composer.terminal.up": "x",
                "composer.terminal.down": "j",
                "composer.shell.kill": "ctrl+d",
            },
            "theme": {"name": "opencode", "mode": "dark"},
        }) + "\n", encoding="utf-8")
        self.catalog = self.data / "catalog" / "models.dev.api.json"
        self.catalog.write_text(json.dumps({"openai": {"name": "fixture", "models": {
            "gpt-5.6": {"name": "readiness fixture", "limit": {"context": 200000}},
            "gpt-5.6-mini": {"name": "descriptor fixture", "limit": {"context": 200000}},
        }}}) + "\n", encoding="utf-8")
        auth = self.data / "opencode" / "auth.json"
        auth.write_text(json.dumps({"openai": {"type": "api", "key": "fixture-cp26-key"}}) + "\n",
                        encoding="utf-8")
        os.chmod(auth, 0o600)
        self.port = free_port()
        self.origin = "http://127.0.0.1:%d" % self.port
        self.env = {
            "HOME": str(self.home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "TERM": "xterm-256color", "TMPDIR": str(self.root),
            "XDG_CONFIG_HOME": str(self.config), "XDG_DATA_HOME": str(self.data),
            "XDG_STATE_HOME": str(self.home / "state"), "XDG_CACHE_HOME": str(self.home / "cache"),
            "XDG_RUNTIME_DIR": str(self.data / "runtime"), "OPENCODE_RK_HOME": str(self.data),
            "OPENCODE_CONFIG_DIR": str(self.config), "OPENCODE_PROJECT_DIR": str(self.project),
            "OPENCODE_RK_DAEMON_ADDR": "127.0.0.1:%d" % self.port,
            "OPENCODE_CLI_CONFIG_CONTENT": json.dumps({
                "theme": {"mode": "light"},
                "keybinds": {"composer.shell.select": "return"},
            }),
            "DYLD_LIBRARY_PATH": str(pathlib.Path(self.library).parent),
            "LD_LIBRARY_PATH": str(pathlib.Path(self.library).parent),
        }
        self.master = self.slave = self.child = None
        self.saved_termios = None
        self.captured = bytearray()
        self.screen = Screen()
        self.descriptor = None
        self.session = None
        self.shell_stream = None
        self.forced_kill = False
        self.stopped = False
        self.started = time.monotonic()

    def start(self):
        self.master, self.slave = pty.openpty()
        self.saved_termios = termios.tcgetattr(self.master)
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        self.child = subprocess.Popen(
            [self.binary, "--native", "--data-dir", str(self.data)], cwd=self.project, env=self.env,
            stdin=self.slave, stdout=self.slave, stderr=self.slave, start_new_session=True, close_fds=True,
        )
        os.close(self.slave)
        self.slave = None
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            self.pump(0.1)
            descriptor_path = self.data / "runtime" / "backend.json"
            if descriptor_path.exists():
                try:
                    value = bounded_json(descriptor_path)
                except (OSError, ValueError):
                    time.sleep(0.03)
                    continue
                pid = value.get("pid")
                token = value.get("auth_token")
                if (value.get("http_origin") == self.origin and isinstance(pid, int) and pid > 1
                        and isinstance(token, str) and re.fullmatch(r"[0-9a-fA-F]{64}", token)
                        and process_running(pid)):
                    self.descriptor = value
                    break
            if self.child.poll() is not None:
                raise AssertionError("native candidate exited before descriptor publication")
        if self.descriptor is None:
            raise AssertionError("authenticated daemon descriptor was not published")
        self.wait_frame(lambda screen: screen.contains("Ask anything"), timeout=20)
        sessions = self.api("GET", "/api/sessions")["sessions"]
        if not sessions:
            raise AssertionError("native startup did not create an empty session")
        self.session = sessions[0]["id"]
        if not UUID_RE.fullmatch(self.session):
            raise AssertionError("native session id is not canonical")

    def pump(self, duration):
        if time.monotonic() - self.started > TOTAL_TIMEOUT:
            raise AssertionError("installed CP26/CP27 journey exceeded total bound")
        deadline = time.monotonic() + duration
        while time.monotonic() < deadline and len(self.captured) < MAX_PTY:
            ready, _, _ = select.select([self.master], [], [], min(0.05, max(0, deadline - time.monotonic())))
            if not ready:
                continue
            try:
                chunk = os.read(self.master, min(65536, MAX_PTY - len(self.captured)))
            except OSError:
                return
            if not chunk:
                return
            self.captured.extend(chunk)
            self.screen.feed(chunk)
        if len(self.captured) >= MAX_PTY:
            raise AssertionError("PTY capture exceeded bound")

    def send(self, data):
        os.write(self.master, data)
        self.pump(0.08)

    def wait_frame(self, predicate, timeout=FRAME_TIMEOUT, start_frame=None):
        if start_frame is None:
            start_frame = self.screen.frame_counter
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.child.poll() is not None:
                raise AssertionError("native candidate exited while awaiting frame")
            if self.screen.frame_counter > start_frame and predicate(self.screen):
                return
            self.pump(0.1)
        raise AssertionError("no satisfying fresh native frame\n%s" % self.screen.text())

    def fresh_frame(self):
        start = self.screen.frame_counter
        self.send(sgr_mouse(0, 0, button=35, press=True))
        self.wait_frame(lambda _: True, start_frame=start)

    def click_text(self, needle):
        found = self.screen.find(needle)
        if found is None:
            raise AssertionError("click target not painted: %s" % needle)
        row, column = found
        self.send(sgr_mouse(column, row, 0, True))
        self.send(sgr_mouse(column, row, 0, False))

    def api(self, method, path, body=None, token=True):
        raw = None if body is None else json.dumps(body, separators=(",", ":")).encode()
        headers = {"Content-Type": "application/json"}
        if token:
            headers["Authorization"] = "Bearer " + self.descriptor["auth_token"]
        request = urllib.request.Request(self.origin + path, data=raw, method=method, headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=5) as response:
                data = response.read(MAX_API + 1)
                status = response.status
        except urllib.error.HTTPError as error:
            data = error.read(MAX_API + 1)
            status = error.code
        if len(data) > MAX_API:
            raise AssertionError("API response exceeded bound")
        return {"status": status, "body": json.loads(data) if data else None}

    def api_ok(self, method, path, body=None, statuses=(200,)):
        response = self.api(method, path, body)
        if response["status"] not in statuses:
            raise AssertionError("API %s %s returned %s: %r" % (method, path, response["status"], response["body"]))
        return response["body"]

    def create_terminal(self, argv, title=None, env=None, cols=80, rows=24):
        body = {"command": argv, "cwd": str(self.project), "cols": cols, "rows": rows}
        if title is not None:
            body["title"] = title
        if env:
            body["env"] = env
        value = self.api_ok("POST", "/api/session/%s/terminal" % self.session, body)
        if value.get("sessionID") != self.session or value.get("command") != argv:
            raise AssertionError("terminal create lost owner or exact argv")
        return value

    def terminal_output_until(self, terminal, needle, timeout=6):
        terminal_id = terminal["id"]
        cursor = 0
        output = ""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            page = self.api_ok("GET", "/api/session/%s/terminal/%s/output?cursor=%d&limit=4096" %
                               (self.session, terminal_id, cursor))
            output += page.get("output", "")
            cursor = page.get("cursor", 0)
            if needle in output:
                return output
            time.sleep(0.03)
        raise AssertionError("terminal output missing %r: %r" % (needle, output))

    def terminal_input(self, terminal, data):
        self.api_ok("POST", "/api/session/%s/terminal/%s/input" % (self.session, terminal["id"]),
                    {"data": data.decode("utf-8")}, statuses=(204,))

    def terminal_resize(self, terminal, cols, rows):
        self.api_ok("POST", "/api/session/%s/terminal/%s/resize" % (self.session, terminal["id"]),
                    {"cols": cols, "rows": rows}, statuses=(204,))

    def delete_terminal(self, terminal, token=True):
        return self.api("DELETE", "/api/session/%s/terminal/%s" % (self.session, terminal["id"]), token=token)

    def start_shell(self, command):
        if self.shell_stream is not None:
            raise AssertionError("only one owned shell stream may be active")
        address = self.origin.split("://", 1)[1]
        connection = http.client.HTTPConnection(address, timeout=5)
        body = json.dumps({"command": command, "workdir": str(self.project)})
        connection.request("POST", "/api/sessions/%s/shell/stream" % self.session, body=body,
                           headers={"Authorization": "Bearer " + self.descriptor["auth_token"],
                                    "Content-Type": "application/json"})
        response = connection.getresponse()
        if response.status != 200:
            raise AssertionError("shell stream returned %s" % response.status)
        first = response.readline(MAX_API)
        if not first:
            raise AssertionError("shell stream returned no initial event")
        self.shell_stream = (connection, response)
        deadline = time.monotonic() + 5
        permission = None
        while time.monotonic() < deadline:
            listing = self.api_ok("GET", "/api/session/%s/permission" % self.session)
            rows = listing.get("data", [])
            if rows:
                permission = rows[0]
                break
            time.sleep(0.03)
        if permission is None:
            raise AssertionError("native shell did not request its required tool permission")
        self.api_ok("POST", "/api/session/%s/permission/%s/reply" % (self.session, permission["id"]),
                    {"decision": "once"}, statuses=(204,))
        return permission["id"]

    def close_shell(self):
        if self.shell_stream is not None:
            connection, _ = self.shell_stream
            self.shell_stream = None
            connection.close()

    def stop(self, normal=True):
        if self.stopped:
            return
        self.stopped = True
        errors = []
        if self.child is not None and self.child.poll() is None:
            if normal:
                try:
                    self.send(b":q\r")
                    self.wait_exit(12)
                except BaseException as error:
                    errors.append("normal native exit failed: %s" % error)
            if self.child.poll() is None:
                self.forced_kill = True
                try:
                    os.killpg(self.child.pid, signal.SIGTERM)
                    self.child.wait(timeout=2)
                except (ProcessLookupError, subprocess.TimeoutExpired):
                    try:
                        os.killpg(self.child.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    self.child.wait(timeout=3)
        if self.child is not None and self.child.returncode not in (None, 0) and normal:
            errors.append("native candidate exited %s" % self.child.returncode)
        if self.saved_termios is not None and self.master is not None:
            try:
                if termios.tcgetattr(self.master) != self.saved_termios:
                    errors.append("terminal attributes were not restored")
            except OSError as error:
                errors.append("terminal restoration probe failed: %s" % error)
        if self.descriptor is not None:
            pid = self.descriptor.get("pid")
            deadline = time.monotonic() + 5
            while process_running(pid) and time.monotonic() < deadline:
                time.sleep(0.05)
            if process_running(pid):
                errors.append("owned daemon remained after native exit")
        self.close_shell()
        for fd in (self.slave, self.master):
            if fd is not None:
                try:
                    os.close(fd)
                except OSError:
                    pass
        self.slave = self.master = None
        if errors:
            raise AssertionError("; ".join(errors))

    def wait_exit(self, timeout):
        deadline = time.monotonic() + timeout
        while self.child.poll() is None and time.monotonic() < deadline:
            self.pump(0.05)
        if self.child.poll() is None:
            raise subprocess.TimeoutExpired(self.child.args, timeout)
        self.pump(0.1)

    def cleanup(self, success):
        try:
            self.stop(normal=success)
        except BaseException:
            if not success:
                return
            raise
        if success and not os.environ.get("CP26_KEEP_FIXTURE"):
            shutil.rmtree(self.root, ignore_errors=False)


class Evidence:
    def __init__(self, root):
        self.root = pathlib.Path(root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.records = {}

    def record(self, name, app, assertions, raw_start):
        directory = self.root / "journeys" / name
        directory.mkdir(parents=True, exist_ok=True)
        raw = bytes(app.captured[raw_start:])
        if not raw:
            # API-only journeys still export a real, nonempty post-action PTY
            # observation rather than an empty self-attestation.
            app.fresh_frame()
            raw = bytes(app.captured[raw_start:])
        result = {
            "journey": name,
            "status": "PASS",
            "source_sha": app.source_sha,
            "binary": app.binary,
            "binary_sha256": sha256(app.binary),
            "native_library": app.library,
            "native_library_sha256": sha256(app.library),
            "fixture_sha256": sha256(pathlib.Path(__file__)),
            "assertions": assertions,
            "raw_bytes": len(raw),
            "final_frame": app.screen.frame_counter,
            "candidate_pid": app.child.pid if app.child is not None else None,
            "daemon_pid": app.descriptor.get("pid") if app.descriptor is not None else None,
            "fixture_root": str(app.root),
        }
        (directory / "result.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        (directory / "raw.pty").write_bytes(raw)
        (directory / "raw.ansi").write_bytes(raw)
        (directory / "final-cells.json").write_text(json.dumps(app.screen.evidence(), indent=2) + "\n",
                                                      encoding="utf-8")
        (directory / "final-cells.txt").write_text(app.screen.text() + "\n", encoding="utf-8")
        (self.root / (name + ".result.json")).write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        (self.root / (name + ".raw.pty")).write_bytes(raw)
        (self.root / (name + ".final-cells.json")).write_text(json.dumps(app.screen.evidence(), indent=2) + "\n",
                                                               encoding="utf-8")
        self.records[name] = result

    def finish(self, app, success, reason=None):
        overall = {
            "status": "PASS" if success else "FAIL",
            "source_sha": app.source_sha,
            "binary_sha256": sha256(app.binary),
            "native_library_sha256": sha256(app.library),
            "fixture_sha256": sha256(pathlib.Path(__file__)),
            "journeys": self.records,
            "fixture_root": str(app.root),
            "candidate_pid": app.child.pid if app.child is not None else None,
            "daemon_pid": app.descriptor.get("pid") if app.descriptor is not None else None,
            "forced_kill": app.forced_kill,
            "reason": reason,
        }
        (self.root / "result.json").write_text(json.dumps(overall, indent=2) + "\n", encoding="utf-8")
        (self.root / "cp26-cp27-result.json").write_text(json.dumps(overall, indent=2) + "\n", encoding="utf-8")
        if app.captured:
            (self.root / "raw.pty").write_bytes(bytes(app.captured))
            (self.root / "raw.ansi").write_bytes(bytes(app.captured))
        (self.root / "final-cells.json").write_text(json.dumps(app.screen.evidence(), indent=2) + "\n",
                                                      encoding="utf-8")
        (self.root / "final-cells.txt").write_text(app.screen.text() + "\n", encoding="utf-8")


def run_journeys(app, evidence):
    assertions = []

    # 1. Real winsize and no synthesized stdin/setup bytes.
    start = len(app.captured)
    cat = app.create_terminal(["/bin/cat"])
    time.sleep(0.4)
    initial = app.api_ok("GET", "/api/session/%s/terminal/%s/output?cursor=0&limit=4096" %
                         (app.session, cat["id"]))
    assertions.append({"name": "quiet-pty-has-no-setup-bytes", "pass": initial["output"] == ""})
    if initial["output"]:
        raise AssertionError("PTY setup bytes were injected: %r" % initial["output"])
    app.terminal_input(cat, b"probe\n")
    output = app.terminal_output_until(cat, "probe")
    assertions.append({"name": "only-explicit-input-reaches-slave", "pass": "probe" in output})
    sized = app.create_terminal(["/bin/sh", "-c", "stty size; while IFS= read -r line; do [ \"$line\" = size ] && stty size; done"], cols=91, rows=37)
    output = app.terminal_output_until(sized, "37 91")
    app.terminal_resize(sized, 101, 41)
    app.terminal_input(sized, b"size\n")
    output = app.terminal_output_until(sized, "41 101")
    assertions.append({"name": "kernel-winsize-initial-and-resize", "pass": "37 91" in output and "41 101" in output})
    app.delete_terminal(cat)
    app.delete_terminal(sized)
    app.fresh_frame()
    evidence.record("real-winsize-no-stdin-injection", app, assertions, start)

    # 2. Exact argv and owned grandchild cleanup.
    start = len(app.captured)
    pid_file = app.root / "grandchild.pid"
    script = ("printf 'argv0=%s\\n' \"$0\"; printf 'argv1=%s\\n' \"$1\"; "
              "sleep 30 & printf '%s\\n' \"$!\" > \"$GRANDCHILD_PID_FILE\"; wait")
    argv = ["/bin/sh", "-c", script, "exact arg with spaces", "--flag"]
    terminal = app.create_terminal(argv, env={"GRANDCHILD_PID_FILE": str(pid_file)})
    output = app.terminal_output_until(terminal, "argv1=--flag")
    assertions.append({"name": "exact-argv-preserved", "pass":
                       "argv0=exact arg with spaces" in output and "argv1=--flag" in output})
    if not all(part in output for part in ("argv0=exact arg with spaces", "argv1=--flag")):
        raise AssertionError("exact argv was not preserved")
    deadline = time.monotonic() + 3
    while not pid_file.exists() and time.monotonic() < deadline:
        time.sleep(0.03)
    grandchild = int(pid_file.read_text().strip())
    assertions.append({"name": "grandchild-started", "pass": process_running(grandchild)})
    if not process_running(grandchild):
        raise AssertionError("grandchild fixture did not start")
    response = app.delete_terminal(terminal)
    assertions.append({"name": "delete-settled", "pass": response["status"] == 204})
    if response["status"] != 204 or process_running(grandchild):
        raise AssertionError("terminal deletion did not reap its owned grandchild")
    app.fresh_frame()
    evidence.record("exact-argv-and-grandchild-cleanup", app, assertions, start)

    # 3. Known foreground observation versus explicit unknown after exit.
    start = len(app.captured)
    foreground = app.create_terminal(["/bin/sleep", "30"], title="known")
    deadline = time.monotonic() + 6
    known = None
    while time.monotonic() < deadline:
        known = app.api_ok("GET", "/api/session/%s/terminal/%s" % (app.session, foreground["id"]))
        if known.get("foregroundProcess"):
            break
        time.sleep(0.05)
    assertions.append({"name": "known-foreground-process", "pass": bool(known.get("foregroundProcess"))})
    if not known.get("foregroundProcess"):
        raise AssertionError("foreground process remained unknown")
    app.delete_terminal(foreground)
    exited = app.create_terminal(["/bin/true"], title="unknown")
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        observed = app.api_ok("GET", "/api/session/%s/terminal/%s" % (app.session, exited["id"]))
        if observed.get("status") == "exited":
            break
        time.sleep(0.03)
    assertions.append({"name": "unknown-foreground-is-null", "pass":
                       observed.get("status") == "exited" and observed.get("foregroundProcess") is None})
    if observed.get("status") != "exited" or observed.get("foregroundProcess") is not None:
        raise AssertionError("exited terminal did not preserve unknown foreground semantics")
    app.delete_terminal(exited)
    app.fresh_frame()
    evidence.record("foreground-known-unknown-semantics", app, assertions, start)

    # 4. DELETE auth and idempotent tombstone settlement.
    start = len(app.captured)
    guarded = app.create_terminal(["/bin/sleep", "30"])
    missing = app.delete_terminal(guarded, token=False)
    # Replace the valid token with a wrong one without using ambient credentials.
    request = urllib.request.Request(app.origin + "/api/session/%s/terminal/%s" % (app.session, guarded["id"]),
                                     method="DELETE", headers={"Authorization": "Bearer 00"})
    try:
        urllib.request.urlopen(request, timeout=5)
        wrong_status = 0
    except urllib.error.HTTPError as error:
        wrong_status = error.code
    current = app.api_ok("GET", "/api/session/%s/terminal/%s" % (app.session, guarded["id"]))
    assertions.append({"name": "bearer-denial-no-mutation", "pass":
                       missing["status"] == 401 and wrong_status == 403 and current.get("status") == "running"})
    if missing["status"] != 401 or wrong_status != 403 or current.get("status") != "running":
        raise AssertionError("bearer denial mutated terminal state")
    first = app.delete_terminal(guarded)
    retry = app.delete_terminal(guarded)
    listing = app.api_ok("GET", "/api/session/%s/terminal" % app.session)
    assertions.append({"name": "delete-tombstone-idempotent", "pass":
                       first["status"] == 204 and retry["status"] == 204 and
                       all(row["id"] != guarded["id"] for row in listing["terminals"])})
    if first["status"] != 204 or retry["status"] != 204:
        raise AssertionError("terminal tombstone retry was not idempotent")
    replacement = app.create_terminal(["/bin/sleep", "30"])
    app.delete_terminal(replacement)
    app.fresh_frame()
    evidence.record("delete-auth-tombstone-settlement", app, assertions, start)

    # Create exited titled terminals so the dock's title fallback and five-row
    # window are deterministic (foreground is explicitly unknown after exit).
    terminals = []
    for index in range(7):
        item = app.create_terminal(["/bin/true"], title="term-%d" % index)
        terminals.append(item)
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        rows = app.api_ok("GET", "/api/session/%s/terminal" % app.session)["terminals"]
        if all(any(row["id"] == item["id"] and row["status"] == "exited" for row in rows) for item in terminals):
            break
        time.sleep(0.03)

    app.start_shell("printf shell-output; sleep 30")
    app.wait_frame(lambda screen: screen.contains("1 shell"), timeout=8)

    # 5. Terminal five-row scroll/New reachability, configured x/j chords and
    # client-local namespaced selection persistence.
    start = len(app.captured)
    app.click_text("1 shell")
    app.wait_frame(lambda screen: screen.contains("Subagents") and screen.contains("Terminals"), timeout=8)
    app.send(b"\x1b[C")
    app.send(b"\x1b[C")
    app.wait_frame(lambda screen: screen.contains("term-0"), timeout=8)
    for _ in range(8):
        app.send(b"j")
        app.pump(0.04)
    app.wait_frame(lambda screen: screen.contains("+ New terminal"), timeout=8)
    assertions.append({"name": "new-terminal-reachable-in-five-row-window", "pass": True})
    for _ in range(7):
        app.send(b"x")
        app.pump(0.04)
    app.wait_frame(lambda screen: screen.contains("term-0") and not screen.contains("+ New terminal"), timeout=8)
    assertions.append({"name": "configured-x-up-and-j-down", "pass": True})
    app.send(b"\r")
    app.wait_frame(lambda screen: not screen.contains("Subagents  Shell  Terminals"), timeout=8)
    state_path = app.data / "state" / "kv.json"
    state = bounded_json(state_path)
    selected = state.get("plugin.opencode.terminal.selection", {}).get("sessions", {}).get(app.session)
    mode = os.stat(state_path).st_mode & 0o777
    assertions.append({"name": "client-local-selection-namespace", "pass": selected == terminals[0]["id"]})
    assertions.append({"name": "selection-state-0600", "pass": mode == 0o600})
    if selected != terminals[0]["id"] or mode != 0o600:
        raise AssertionError("terminal selection namespace/permissions were not preserved")
    app.fresh_frame()
    evidence.record("terminal-scroll-key-config", app, assertions, start)

    # 6. Shell output live path: owner-checked open/poll, then DELETE produces
    # the same close/toast as a 404 from every status/page path.
    start = len(app.captured)
    app.click_text("1 shell")
    app.wait_frame(lambda screen: screen.contains("Subagents") and screen.contains("Shell"), timeout=8)
    app.send(b"\x1b[C")
    app.wait_frame(lambda screen: screen.contains("printf shell-output"), timeout=8)
    app.send(b"\r")
    app.wait_frame(lambda screen: screen.contains("shell-output"), timeout=10)
    shell_rows = app.api_ok("GET", "/api/shell?sessionID=%s" % app.session)["shells"]
    shell = next(row for row in shell_rows if row["status"] == "running")
    response = app.api("DELETE", "/api/shell/%s" % shell["id"], {"sessionID": app.session})
    assertions.append({"name": "shell-delete-owner-capability", "pass": response["status"] == 204})
    if response["status"] != 204:
        raise AssertionError("owner-capable shell delete failed: %r" % response)
    app.wait_frame(lambda screen: screen.contains("Shell output unavailable"), timeout=10)
    assertions.append({"name": "shell-output-404-closes-and-toasts", "pass": True})
    app.close_shell()
    app.fresh_frame()
    evidence.record("shell-output-404-lifecycle", app, assertions, start)

    # 7/8. Normal candidate exit must restore the caller's terminal and reap the
    # validated daemon plus every task-owned grandchild.
    start = len(app.captured)
    app.stop(normal=True)
    assertions = [
        {"name": "native-exit-zero", "pass": app.child.returncode == 0},
        {"name": "termios-restored", "pass": True},
        {"name": "no-forced-kill", "pass": not app.forced_kill},
        {"name": "owned-daemon-reaped", "pass": not process_running(app.descriptor["pid"])},
        {"name": "owned-grandchild-reaped", "pass": not process_running(grandchild)},
    ]
    if not all(item["pass"] for item in assertions):
        raise AssertionError("terminal restoration/owned cleanup failed: %r" % assertions)
    evidence.record("terminal-restoration", app, assertions, start)
    cleanup_assertions = [
        {"name": "candidate-process-reaped", "pass": app.child.poll() is not None},
        {"name": "daemon-process-reaped", "pass": not process_running(app.descriptor["pid"])},
        {"name": "grandchild-process-reaped", "pass": not process_running(grandchild)},
        {"name": "no-forced-kill", "pass": not app.forced_kill},
    ]
    evidence.record("owned-cleanup", app, cleanup_assertions, 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--native-library", required=True)
    parser.add_argument("--build-json")
    parser.add_argument("--candidate-sha")
    parser.add_argument("--output", required=True)
    args = parser.parse_args()
    binary = pathlib.Path(args.binary).resolve()
    library = pathlib.Path(args.native_library).resolve()
    if not binary.is_file() or not library.is_file():
        parser.error("candidate binary and native library must be existing files")
    source_sha = attestation(args.build_json, binary, library, args.candidate_sha)
    output = pathlib.Path(args.output).resolve()
    output.mkdir(parents=True, exist_ok=True)
    evidence = Evidence(output)
    app = App(binary, library, source_sha, output)
    success = False
    reason = None
    try:
        app.start()
        run_journeys(app, evidence)
        if set(evidence.records) != set(JOURNEYS):
            raise AssertionError("missing journey evidence: %s" % sorted(set(JOURNEYS) - set(evidence.records)))
        success = True
    except BaseException as error:
        reason = str(error)[:4000]
    finally:
        try:
            app.cleanup(success)
        except BaseException as error:
            success = False
            reason = ((reason + "; ") if reason else "") + "cleanup: " + str(error)[:4000]
        evidence.finish(app, success, reason)
    if not success:
        print("cp26/cp27 installed PTY: FAIL: %s" % (reason or "unknown failure"), file=sys.stderr)
        raise SystemExit(1)
    print("cp26/cp27 installed PTY: PASS")


if __name__ == "__main__":
    main()
