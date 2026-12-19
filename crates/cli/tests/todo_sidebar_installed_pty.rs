#![forbid(unsafe_code)]
//! Installed Todo sidebar disclosure journey.
//!
//! A real daemon and real native binary run under one disposable HOME/data dir.
//! The Python stdlib PTY adapter owns only the terminal transport and replays
//! cursor-addressed output into a cell grid. The test sends an actual SGR
//! mouse-down at the captured Todo heading, asserts the collapsed cells and
//! exact plugin KV namespace, then starts a second native process against the
//! same HOME/DB and proves the collapsed heading is restored before any input.

use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
const TODO_KEY: &str = "plugin.opencode.sidebar.todo.view";
const MCP_KEY: &str = "plugin.opencode.sidebar.mcp.view";

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_loopback_addr() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("127.0.0.1:{}", listener.local_addr().unwrap().port())
}

fn http(
    origin: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    bearer: Option<&str>,
) -> (u16, String) {
    let addr: SocketAddr = origin.trim_start_matches("http://").parse().unwrap();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let payload = body.unwrap_or("");
    let auth = bearer
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {origin}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .unwrap();
    let mut response = Vec::new();
    stream.take(1024 * 1024).read_to_end(&mut response).unwrap();
    let text = String::from_utf8_lossy(&response);
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = text.split_once("\r\n\r\n").unwrap().1.to_owned();
    (status, body)
}

fn write_models_fixture(home: &Path) -> PathBuf {
    let path = home.join("models.dev.api.json");
    fs::write(
        &path,
        r#"{"openai":{"id":"openai","name":"OpenAI","env":["OPENAI_API_KEY"],
            "models":{"gpt-5.6":{"id":"gpt-5.6","name":"GPT-5.6","tool_call":true,"attachment":false}}}}"#,
    )
    .unwrap();
    path
}

fn health_ready(origin: &str) -> bool {
    let Ok(addr) = origin.trim_start_matches("http://").parse::<SocketAddr>() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) else {
        return false;
    };
    if stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .is_err()
    {
        return false;
    }
    if write!(
        stream,
        "GET /health HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
    )
    .is_err()
    {
        return false;
    }
    let mut response = Vec::new();
    stream.take(2048).read_to_end(&mut response).is_ok()
        && response.starts_with(b"HTTP/1.1 200 ")
}

fn spawn_daemon(home: &Path, models: &Path) -> (ChildGuard, String) {
    let address = free_loopback_addr();
    let mut command = Command::new(env!("CARGO_BIN_EXE_opencode-rk"));
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", home)
        .env("OPENCODE_RK_HOME", home)
        .args([
            "web",
            "--no-open",
            "--listen",
            &address,
            "--models-file",
        ])
        .arg(models)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let guard = ChildGuard(command.spawn().expect("spawn disposable daemon"));
    let origin = format!("http://{address}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if health_ready(&origin) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "disposable daemon did not become ready at {origin}"
        );
        thread::sleep(Duration::from_millis(50));
    }
    (guard, origin)
}

fn read_bearer(home: &Path) -> String {
    let path = home.join("runtime/backend.json");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(bytes) = fs::read(&path) {
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let token = value["auth_token"].as_str().unwrap().to_owned();
            assert_eq!(token.len(), 64);
            assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
            return token;
        }
        assert!(
            Instant::now() < deadline,
            "daemon descriptor missing: {}",
            path.display()
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn create_session(origin: &str, bearer: &str, home: &Path) -> String {
    let body = serde_json::json!({
        "title": "Todo sidebar installed PTY",
        "directory": home.to_string_lossy(),
    })
    .to_string();
    let (status, response) = http(
        origin,
        "POST",
        "/api/sessions",
        Some(&body),
        Some(bearer),
    );
    assert!((200..300).contains(&status), "create session: {status} {response}");
    serde_json::from_str::<serde_json::Value>(&response).unwrap()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn seed_todos(origin: &str, bearer: &str, session: &str) {
    let body = serde_json::json!({"todos": [
        {
            "id": "unicode",
            "content": "工作 🦀 e\u{301} alpha beta gamma delta epsilon zeta eta theta iota kappa",
            "status": "pending",
            "priority": "high"
        },
        {"id":"second","content":"Second task","status":"in_progress","priority":"medium"},
        {"id":"third","content":"Third task","status":"pending","priority":"low"}
    ]})
    .to_string();
    let (status, response) = http(
        origin,
        "PUT",
        &format!("/api/sessions/{session}/todo"),
        Some(&body),
        Some(bearer),
    );
    assert_eq!(status, 200, "seed durable todos: {status} {response}");
}

const PTY_DRIVER: &str = r#"
import codecs, fcntl, json, os, pty, select, signal, struct, subprocess, sys, termios, time, unicodedata

binary, home, origin, session, snapshot_path, mode = sys.argv[1:]
cols, rows = 160, 40
capture_limit = 4 * 1024 * 1024
cells = [[' '] * cols for _ in range(rows)]
x = y = 0
saved = (0, 0)
state = 'ground'
sequence = ''
decoder = codecs.getincrementaldecoder('utf-8')('replace')
captured = bytearray()

def clamp(value, low, high):
    return max(low, min(high, value))

def clear_row(row, start=0, end=None):
    if 0 <= row < rows:
        for column in range(max(0, start), cols if end is None else min(cols, end)):
            cells[row][column] = ' '

def clear_screen():
    global cells
    cells = [[' '] * cols for _ in range(rows)]

def csi(final):
    global x, y, saved
    private = sequence.startswith('?')
    raw = sequence[1:] if private else sequence
    parts = raw.split(';') if raw else []
    values = []
    for part in parts:
        try:
            values.append(int(part) if part else 0)
        except ValueError:
            values.append(0)
    count = values[0] if values and values[0] else 1
    if final in ('H', 'f'):
        y = clamp((values[0] if values and values[0] else 1) - 1, 0, rows - 1)
        x = clamp((values[1] if len(values) > 1 and values[1] else 1) - 1, 0, cols - 1)
    elif final == 'A': y = clamp(y - count, 0, rows - 1)
    elif final == 'B': y = clamp(y + count, 0, rows - 1)
    elif final == 'C': x = clamp(x + count, 0, cols - 1)
    elif final == 'D': x = clamp(x - count, 0, cols - 1)
    elif final == 'G': x = clamp(count - 1, 0, cols - 1)
    elif final == 'd': y = clamp(count - 1, 0, rows - 1)
    elif final == 'J':
        if values and values[0] == 2: clear_screen()
        elif values and values[0] == 0:
            clear_row(y, x)
            for row in range(y + 1, rows): clear_row(row)
        elif values and values[0] == 1:
            clear_row(y, 0, x + 1)
            for row in range(y): clear_row(row)
    elif final == 'K':
        if values and values[0] == 2: clear_row(y)
        elif values and values[0] == 1: clear_row(y, 0, x + 1)
        else: clear_row(y, x)
    elif final == 's': saved = (x, y)
    elif final == 'u': x, y = saved
    elif private and final == 'h' and values and values[0] == 1049:
        clear_screen(); x = y = 0; saved = (0, 0)

def feed_text(text):
    global x, y, saved, state, sequence
    for ch in text:
        if state == 'ground':
            if ch == '\x1b': state = 'escape'
            elif ch == '\r': x = 0
            elif ch == '\n': y = clamp(y + 1, 0, rows - 1)
            elif ch == '\b': x = clamp(x - 1, 0, cols - 1)
            elif ch == '\x07': pass
            elif ord(ch) >= 32 and ch != '\x7f':
                width = 0 if unicodedata.combining(ch) else (2 if unicodedata.east_asian_width(ch) in ('W', 'F') else 1)
                if width == 0:
                    if x > 0 and cells[y][x - 1] != ' ':
                        cells[y][x - 1] += ch
                    continue
                if x >= cols:
                    x = 0; y = clamp(y + 1, 0, rows - 1)
                cells[y][x] = ch
                if width == 2 and x + 1 < cols: cells[y][x + 1] = ''
                x += width
        elif state == 'escape':
            if ch == '[': state = 'csi'; sequence = ''
            elif ch == ']': state = 'osc'
            elif ch in ('P', '_', '^', 'X'): state = 'string'
            elif ch in ('(', ')', '*', '+', '-', '.', '/'): state = 'charset'
            elif ch == '7': saved = (x, y); state = 'ground'
            elif ch == '8': x, y = saved; state = 'ground'
            else: state = 'ground'
        elif state == 'charset': state = 'ground'
        elif state == 'csi':
            if '@' <= ch <= '~':
                csi(ch); state = 'ground'; sequence = ''
            else:
                sequence += ch
                if len(sequence) > 64: state = 'ground'
        elif state == 'osc':
            if ch == '\x07': state = 'ground'
            elif ch == '\x1b': state = 'osc_escape'
        elif state == 'osc_escape':
            state = 'ground' if ch == '\\' else 'osc'
        elif state == 'string':
            if ch == '\x1b': state = 'string_escape'
        elif state in ('osc_escape', 'string_escape'):
            state = 'ground' if ch == '\\' else ('osc' if state == 'osc_escape' else 'string')

def screen_rows():
    return [''.join(row).rstrip() for row in cells]

def find_heading(needle):
    # Match base scalars in the cell grid, not a joined string: wide
    # continuations and combining clusters must not shift the mouse coordinate.
    for row in range(rows):
        for column in range(cols - len(needle) + 1):
            matched = True
            for offset, ch in enumerate(needle):
                cell = cells[row][column + offset]
                if not cell or cell[0] != ch:
                    matched = False
                    break
            if matched:
                return column, row
    return None

def read_state():
    path = os.path.join(home, 'state', 'kv.json')
    try:
        with open(path, encoding='utf-8') as handle: return json.load(handle)
    except FileNotFoundError:
        return {}

master = slave = None
child = None
failure = None
status = None
snapshot = None
try:
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
    env = {
        'PATH': '/usr/bin:/bin:/usr/sbin:/sbin',
        'HOME': home,
        'OPENCODE_RK_HOME': home,
        'TERM': 'xterm-256color',
        'NO_COLOR': '1',
    }
    def controlling_tty():
        fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
    child = subprocess.Popen(
        [binary, '--data-dir', home, 'tui', '--origin', origin, '--session', session],
        stdin=slave, stdout=slave, stderr=slave, env=env, close_fds=True,
        start_new_session=True, preexec_fn=controlling_tty,
    )
    os.close(slave); slave = None
    flags = fcntl.fcntl(master, fcntl.F_GETFL)
    fcntl.fcntl(master, fcntl.F_SETFL, flags | os.O_NONBLOCK)

    def pump(deadline):
        global failure
        while time.monotonic() < deadline:
            ready, _, _ = select.select([master], [], [], 0.02)
            if master not in ready: continue
            try: block = os.read(master, 65536)
            except BlockingIOError: continue
            except OSError: block = b''
            if not block: return False
            captured.extend(block)
            if len(captured) > capture_limit:
                failure = 'PTY capture exceeded 4 MiB'; return False
            feed_text(decoder.decode(block))
        return True

    def wait_for(predicate, label, timeout=15):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if predicate(): return
            if child.poll() is not None:
                failure = '%s: native process exited %s' % (label, child.returncode); return
            if not pump(min(end, time.monotonic() + 0.05)):
                if failure is None: failure = '%s: PTY closed' % label
                return
        failure = '%s: timed out; rows=%r' % (label, screen_rows())

    before = read_state()
    if mode == 'collapse':
        wait_for(lambda: find_heading('▼ Todo') is not None and any('Second task' in row for row in screen_rows()), 'expanded Todo heading')
        if failure is None:
            heading = find_heading('▼ Todo')
            if heading is None: failure = 'expanded heading disappeared before mouse-down'
            else:
                column, row = heading
                # Real unmodified SGR left-button PRESS, not a synthesized view action.
                os.write(master, ('\x1b[<0;%d;%dM' % (column + 1, row + 1)).encode())
                wait_for(lambda: find_heading('▶ Todo (3 remaining)') is not None, 'collapsed Todo cells')
                if failure is None and any('Second task' in row or 'Third task' in row for row in screen_rows()):
                    failure = 'collapsed grid still paints Todo task cells'
                heading = find_heading('▶ Todo (3 remaining)')
                snapshot = {'mode': mode, 'rows': screen_rows(), 'heading': heading, 'before': before, 'after': read_state()}
    elif mode == 'restore':
        wait_for(lambda: find_heading('▶ Todo (3 remaining)') is not None, 'restored collapsed Todo heading')
        if failure is None and any('Second task' in row or 'Third task' in row for row in screen_rows()):
            failure = 'restored grid expanded Todo without input'
        snapshot = {'mode': mode, 'rows': screen_rows(), 'heading': find_heading('▶ Todo (3 remaining)'), 'before': before, 'after': read_state()}
    else:
        failure = 'unknown PTY mode: %s' % mode

    if failure is None:
        os.write(master, b':q\r')
        end = time.monotonic() + 10
        while time.monotonic() < end:
            pump(min(end, time.monotonic() + 0.05))
            waited, st = os.waitpid(child.pid, os.WNOHANG)
            if waited:
                status = st; break
        if status is None: failure = 'native process did not exit after :q'
    if snapshot is not None:
        with open(snapshot_path, 'w', encoding='utf-8') as handle:
            json.dump(snapshot, handle, ensure_ascii=False)
    if failure is None:
        code = os.waitstatus_to_exitcode(status)
        if code != 0: failure = 'native process exit %d' % code
except BaseException as error:
    failure = 'PTY infrastructure: %r' % (error,)
finally:
    if child is not None and child.poll() is None:
        try: child.kill()
        except ProcessLookupError: pass
        try: child.wait(timeout=2)
        except subprocess.TimeoutExpired: pass
    if slave is not None: os.close(slave)
    if master is not None: os.close(master)

if failure is not None:
    tail = bytes(captured[-4096:]).decode('utf-8', 'replace')
    sys.stderr.write(failure + '\nCAPTURE_TAIL\n' + tail + '\n')
    sys.exit(1)
print(json.dumps({'ok': True, 'bytes': len(captured), 'snapshot': snapshot_path}))
"#;

fn run_boot(home: &Path, origin: &str, session: &str, mode: &str, snapshot: &Path) {
    let mut command = Command::new("/usr/bin/python3");
    command
        .arg("-c")
        .arg(PTY_DRIVER)
        .arg(env!("CARGO_BIN_EXE_opencode-rk"))
        .arg(home)
        .arg(origin)
        .arg(session)
        .arg(snapshot)
        .arg(mode)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = command.output().expect("run Todo PTY supervisor");
    assert!(
        output.status.success(),
        "PTY boot {mode} failed: {}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
}

fn snapshot(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn todo_sidebar_installed_pty_mouse_down_persists_and_restart_restores_collapsed_cells() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "opencode-rk-todo-sidebar-pty-{}-{id}",
        std::process::id()
    ));
    fs::create_dir_all(&root).unwrap();
    let home = root.join("home");
    let state_dir = home.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&state_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(
        state_dir.join("kv.json"),
        format!(r#"{{"keep":7,"sidebar":"auto","{MCP_KEY}":{{"open":true}}}}"#),
    )
    .unwrap();
    let models = write_models_fixture(&home);
    let (_daemon, origin) = spawn_daemon(&home, &models);
    let bearer = read_bearer(&home);
    let session = create_session(&origin, &bearer, &home);
    seed_todos(&origin, &bearer, &session);
    assert!(
        home.join("state.db").is_file(),
        "the journey must use a real disposable HOME database"
    );

    let collapsed_path = root.join("collapsed-cells.json");
    run_boot(&home, &origin, &session, "collapse", &collapsed_path);
    let collapsed = snapshot(&collapsed_path);
    assert_eq!(collapsed["mode"], "collapse");
    assert_eq!(collapsed["heading"][0], 120, "heading starts after the two-cell sidebar inset");
    assert!(collapsed["heading"][1].as_u64().unwrap() > 0, "horizontal tab Y shift is painted");
    assert!(collapsed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row.as_str().unwrap().contains("▶ Todo (3 remaining)")));
    assert!(!collapsed["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row.as_str().unwrap().contains("Second task")));
    assert!(collapsed["before"].get(TODO_KEY).is_none(), "startup must not persist a default");
    assert_eq!(collapsed["before"]["keep"], 7);
    assert_eq!(collapsed["before"][MCP_KEY]["open"], true);
    assert_eq!(collapsed["after"][TODO_KEY]["open"], false);
    assert_eq!(collapsed["after"][MCP_KEY]["open"], true);
    assert_eq!(collapsed["after"]["keep"], 7);
    assert_eq!(collapsed["after"]["sidebar"], "auto");

    let persisted: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join("state/kv.json")).unwrap()).unwrap();
    assert_eq!(persisted[TODO_KEY]["open"], false);
    assert_eq!(persisted[MCP_KEY]["open"], true);
    assert_eq!(persisted["keep"], 7);

    let restored_path = root.join("restored-cells.json");
    run_boot(&home, &origin, &session, "restore", &restored_path);
    let restored = snapshot(&restored_path);
    assert_eq!(restored["mode"], "restore");
    assert_eq!(restored["heading"][0], 120);
    assert!(restored["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row.as_str().unwrap().contains("▶ Todo (3 remaining)")));
    assert!(!restored["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row.as_str().unwrap().contains("Second task")));
    assert_eq!(restored["before"][TODO_KEY]["open"], false);
    assert_eq!(restored["after"][TODO_KEY]["open"], false);

    drop(_daemon);
    let _ = fs::remove_dir_all(&root);
}
