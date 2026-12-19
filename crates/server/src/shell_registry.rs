use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use opencode_rk_contracts::{
    MAX_SAFE_TERMINAL_NUMBER, ShellOutputPage, TerminalId, TerminalInfo, TerminalOutput,
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command, Stdio},
    sync::{Notify, mpsc},
    time::timeout,
};

const MAX_SHELL_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_LIMIT: usize = 1024 * 1024;
const MAX_SHELL_TOMBSTONES: usize = 4096;
const MAX_TERMINALS: usize = 64;
const MAX_TERMINAL_TOMBSTONES: usize = 4096;
const MAX_TERMINAL_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_TERMINAL_INPUT_BYTES: usize = 4 * 1024;
const MAX_TERMINAL_ARGV: usize = 64;
const MAX_TERMINAL_ARG_BYTES: usize = 4096;
const MAX_TERMINAL_ENV: usize = 64;
const TERMINAL_DELETE_WAIT: Duration = Duration::from_secs(2);
const TERMINAL_REAP_GRACE: Duration = Duration::from_millis(250);
const TERMINAL_DRAIN_GRACE: Duration = Duration::from_millis(500);
/// Maximum cadence of the optional foreground-label producer. Observation is
/// best-effort: timeout, malformed/oversized `ps` output, or an ambiguous tty
/// leaves the value as `None` (documented unknown), never a guessed process.
const TERMINAL_FOREGROUND_INTERVAL: Duration = Duration::from_secs(1);
const TERMINAL_FOREGROUND_TIMEOUT: Duration = Duration::from_millis(200);
const MAX_TERMINAL_FOREGROUND_BYTES: usize = 1024 * 1024;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

type CancelFn = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Clone, Default)]
pub struct ShellRegistry(Arc<Mutex<ShellState>>);

#[derive(Default)]
struct ShellState {
    records: BTreeMap<String, ShellEntry>,
    tombstones: BTreeMap<String, ShellTombstone>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellRecord {
    pub id: String,
    #[serde(rename = "sessionID")]
    pub session_id: String,
    pub command: String,
    pub cwd: String,
    pub status: String,
    pub output: String,
    pub size: u64,
    pub cursor: u64,
    pub exit_code: Option<i32>,
}

struct ShellEntry {
    record: ShellRecord,
    cancel: Option<CancelFn>,
}

#[derive(Clone)]
struct ShellTombstone {
    session_id: String,
    settled: bool,
    done: Arc<Notify>,
}

#[derive(Debug)]
pub enum ShellError {
    NotFound,
    Capacity,
}

/// Result of the synchronous tombstone transition. The caller invokes the
/// cancellation closure and then waits for the producer's Drop settlement.
pub struct ShellRemoval {
    pub cancel: Option<CancelFn>,
    pub done: Arc<Notify>,
    pub settled: bool,
}

impl ShellRegistry {
    pub fn start(&self, id: String, session_id: String, command: String, cwd: String) {
        let record = ShellRecord {
            id: id.clone(),
            session_id,
            command,
            cwd,
            status: "running".into(),
            output: String::new(),
            size: 0,
            cursor: 0,
            exit_code: None,
        };
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .insert(
                id,
                ShellEntry {
                    record,
                    cancel: None,
                },
            );
    }

    /// Attach the real producer cancellation capability before publishing the
    /// shell id. A deletion cannot race between `start` and this attachment
    /// because the route holds its lifecycle admission until attachment ends.
    pub fn attach_cancel(&self, id: &str, cancel: CancelFn) -> bool {
        let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match state.records.get_mut(id) {
            Some(entry) => {
                entry.cancel = Some(cancel);
                true
            }
            None => false,
        }
    }

    /// Append a live stdout/stderr chunk while the command still runs.
    pub fn append(&self, id: &str, chunk: &str) {
        let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = state.records.get_mut(id) else {
            return;
        };
        let shell = &mut entry.record;
        shell.output.push_str(chunk);
        if shell.output.len() > MAX_SHELL_OUTPUT_BYTES {
            shell.output = tail(&shell.output, MAX_SHELL_OUTPUT_BYTES);
        }
        shell.size = shell.output.len() as u64;
        shell.cursor = shell.size;
    }

    pub fn complete(&self, id: &str, output: &str, success: bool) {
        let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = state.records.get_mut(id) else {
            return;
        };
        let shell = &mut entry.record;
        let output = tail(output, MAX_SHELL_OUTPUT_BYTES);
        shell.size = output.len() as u64;
        shell.cursor = shell.size;
        shell.output = output;
        shell.status = "completed".into();
        shell.exit_code = Some(i32::from(!success));
    }

    /// Called by the producer's drop guard. A tombstone settles exactly once;
    /// late output/completion after this point has no record to mutate.
    pub fn settle_delete(&self, id: &str) {
        let done = {
            let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(entry) = state.records.get_mut(id) {
                entry.cancel = None;
                return;
            }
            let Some(tombstone) = state.tombstones.get_mut(id) else {
                return;
            };
            tombstone.settled = true;
            tombstone.done.clone()
        };
        done.notify_one();
    }

    pub fn list(&self) -> Vec<ShellRecord> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .values()
            .map(|entry| entry.record.clone())
            .collect()
    }

    /// Session-scoped listing. The owner predicate lives at the registry, not
    /// in a UI filter, so footer and dock consumers receive the same boundary.
    pub fn list_for(&self, session_id: &str) -> Vec<ShellRecord> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .values()
            .filter(|entry| entry.record.session_id == session_id)
            .map(|entry| entry.record.clone())
            .collect()
    }

    pub fn get(&self, id: &str) -> Result<ShellRecord, ShellError> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .get(id)
            .map(|entry| entry.record.clone())
            .ok_or(ShellError::NotFound)
    }

    pub fn output(
        &self,
        id: &str,
        session_id: &str,
        cursor: u64,
        limit: usize,
    ) -> Result<ShellOutputPage, ShellError> {
        let state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = state.records.get(id).ok_or(ShellError::NotFound)?;
        if entry.record.session_id != session_id {
            return Err(ShellError::NotFound);
        }
        let shell = &entry.record;
        let start = usize::try_from(cursor)
            .unwrap_or(usize::MAX)
            .min(shell.output.len());
        let start = char_boundary_at_or_after(&shell.output, start);
        let end = char_boundary_at_or_before(
            &shell.output,
            start.saturating_add(limit.min(MAX_OUTPUT_LIMIT))
                .min(shell.output.len()),
        );
        let text = shell.output[start..end].to_owned();
        Ok(ShellOutputPage {
            shell_id: id.to_owned(),
            session_id: shell.session_id.clone(),
            output: text,
            cursor: end as u64,
            size: shell.size,
        })
    }

    /// Atomically replace a live record with an owner-bound tombstone. A
    /// cross-session caller receives the same `NotFound` as a missing id and
    /// cannot cancel, inspect, or settle the real owner's process.
    pub fn remove(&self, id: &str, caller_session: &str) -> Result<ShellRemoval, ShellError> {
        let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tombstone) = state.tombstones.get(id) {
            if tombstone.session_id != caller_session {
                return Err(ShellError::NotFound);
            }
            return Ok(ShellRemoval {
                cancel: None,
                done: tombstone.done.clone(),
                settled: tombstone.settled,
            });
        }
        let entry = state.records.remove(id).ok_or(ShellError::NotFound)?;
        if entry.record.session_id != caller_session {
            state.records.insert(id.to_owned(), entry);
            return Err(ShellError::NotFound);
        }
        if state.tombstones.len() >= MAX_SHELL_TOMBSTONES
            && !state.tombstones.contains_key(id)
        {
            state.records.insert(id.to_owned(), entry);
            return Err(ShellError::Capacity);
        }
        let settled = entry.cancel.is_none();
        let done = Arc::new(Notify::new());
        state.tombstones.insert(
            id.to_owned(),
            ShellTombstone {
                session_id: caller_session.to_owned(),
                settled,
                done: done.clone(),
            },
        );
        if settled {
            done.notify_one();
        }
        Ok(ShellRemoval {
            cancel: entry.cancel,
            done,
            settled,
        })
    }

    /// Bounded wait for producer settlement. Timeout leaves the tombstone
    /// pending; a retry observes the same tombstone and continues waiting.
    pub async fn wait_settled(
        &self,
        id: &str,
        caller_session: &str,
        wait: Duration,
    ) -> Result<bool, ShellError> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let done = {
                let state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let tombstone = state.tombstones.get(id).ok_or(ShellError::NotFound)?;
                if tombstone.session_id != caller_session {
                    return Err(ShellError::NotFound);
                }
                if tombstone.settled {
                    return Ok(true);
                }
                tombstone.done.clone()
            };
            let notified = done.notified();
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            let _ = timeout(remaining.min(Duration::from_millis(50)), notified).await;
        }
    }
}

fn tail(text: &str, limit: usize) -> String {
    let mut start = text.len().saturating_sub(limit);
    start = char_boundary_at_or_after(text, start);
    text[start..].to_owned()
}

fn char_boundary_at_or_after(text: &str, mut index: usize) -> usize {
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn char_boundary_at_or_before(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// One authenticated interactive-terminal creation request after validation.
#[derive(Clone, Debug)]
pub struct TerminalSpec {
    pub session_id: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub title: Option<String>,
    pub env: BTreeMap<String, String>,
}

impl TerminalSpec {
    fn validate(&self) -> Result<(), TerminalError> {
        if self.session_id.is_empty()
            || self.argv.is_empty()
            || self.argv.len() > MAX_TERMINAL_ARGV
            || self.argv.first().is_some_and(|program| program.is_empty())
            || self
                .argv
                .iter()
                .any(|arg| arg.len() > MAX_TERMINAL_ARG_BYTES || arg.contains('\0'))
            || self.cols == 0
            || self.cols > 512
            || self.rows == 0
            || self.rows > 256
            || self.env.len() > MAX_TERMINAL_ENV
            || self.env.iter().any(|(key, value)| {
                key.is_empty()
                    || key.len() > 128
                    || key.contains(['=', '\0'])
                    || value.len() > MAX_TERMINAL_ARG_BYTES
                    || value.contains('\0')
            })
            || self
                .title
                .as_ref()
                .is_some_and(|title| title.len() > 256 || title.chars().any(char::is_control))
        {
            return Err(TerminalError::InvalidInput);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalError {
    InvalidInput,
    NotFound,
    Closed,
    Capacity,
    Lifecycle(&'static str),
    Spawn(String),
    Io(String),
}

impl fmt::Display for TerminalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput => f.write_str("invalid terminal input"),
            Self::NotFound => f.write_str("terminal not found"),
            Self::Closed => f.write_str("terminal is closed"),
            Self::Capacity => f.write_str("terminal capacity reached"),
            Self::Lifecycle(reason) => write!(f, "terminal lifecycle rejected: {reason}"),
            Self::Spawn(detail) | Self::Io(detail) => f.write_str(detail),
        }
    }
}

impl std::error::Error for TerminalError {}

#[derive(Clone, Default)]
pub struct TerminalRegistry {
    inner: Arc<Mutex<TerminalState>>,
}

struct TerminalState {
    next_id: u64,
    allocator_path: Option<PathBuf>,
    allocator_error: Option<String>,
    delete_wait: Duration,
    max_terminals: usize,
    records: BTreeMap<u64, TerminalRecord>,
    tombstones: BTreeMap<u64, TerminalTombstone>,
    lifecycle: crate::workspace_sessions::SessionLifecycle,
    lifecycle_permits: BTreeMap<String, crate::workspace_sessions::DeletePermit>,
    lifecycle_pending: BTreeMap<String, usize>,
}

impl Drop for TerminalRegistry {
    fn drop(&mut self) {
        // Runtime/task teardown cannot await the async producer cleanup. Kill
        // only the process groups still owned by live records; ordinary delete
        // removes the record before its worker performs graceful drain/reap.
        let pids: Vec<u32> = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .values()
            .filter(|record| {
                record
                    .status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_str()
                    == "running"
            })
            .map(|record| record.pid)
            .collect();
        for pid in pids {
            let _ = rustix::process::kill_process_group(
                rustix::process::Pid::from_raw(pid as i32),
                rustix::process::Signal::KILL,
            );
        }
    }
}

impl Default for TerminalState {
    fn default() -> Self {
        let next = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64 / 1000)
            .unwrap_or(1)
            .clamp(1, MAX_SAFE_TERMINAL_NUMBER);
        Self {
            next_id: next,
            allocator_path: None,
            allocator_error: None,
            delete_wait: TERMINAL_DELETE_WAIT,
            max_terminals: MAX_TERMINALS,
            records: BTreeMap::new(),
            tombstones: BTreeMap::new(),
            lifecycle: crate::workspace_sessions::SessionLifecycle::default(),
            lifecycle_permits: BTreeMap::new(),
            lifecycle_pending: BTreeMap::new(),
        }
    }
}

struct TerminalRecord {
    info: TerminalInfo,
    epoch: u64,
    pid: u32,
    input: mpsc::Sender<Vec<u8>>,
    cancel: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    done: Arc<Notify>,
    status: Arc<Mutex<String>>,
    exit_code: Arc<Mutex<Option<i32>>>,
    foreground_process: Arc<Mutex<Option<String>>>,
    output: Arc<Mutex<TerminalOutputBuffer>>,
}

#[derive(Clone)]
struct TerminalTombstone {
    session_id: String,
    settled: bool,
    lifecycle_settled: bool,
    done: Arc<Notify>,
}

#[derive(Default)]
struct TerminalOutputBuffer {
    retained: VecDeque<u8>,
    start: u64,
    total: u64,
}

impl TerminalOutputBuffer {
    fn append(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        self.retained.extend(bytes.iter().copied());
        while self.retained.len() > MAX_TERMINAL_OUTPUT_BYTES {
            let remove = self.retained.len() - MAX_TERMINAL_OUTPUT_BYTES;
            for _ in 0..remove {
                if self.retained.pop_front().is_some() {
                    self.start = self.start.saturating_add(1);
                }
            }
        }
    }

    fn page(&self, cursor: u64, limit: usize) -> (String, u64, bool) {
        let truncated = cursor < self.start;
        let start = cursor.max(self.start).min(self.total);
        let offset = usize::try_from(start.saturating_sub(self.start)).unwrap_or(usize::MAX);
        let take = limit.min(self.retained.len().saturating_sub(offset));
        let bytes: Vec<u8> = self.retained.iter().skip(offset).take(take).copied().collect();
        let next = start.saturating_add(bytes.len() as u64);
        (String::from_utf8_lossy(&bytes).into_owned(), next, truncated)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AllocatorFile {
    next: u64,
}

impl TerminalRegistry {
    /// Durable allocator used by the daemon. The next number is persisted
    /// before an id is returned, so a crash/restart cannot reuse an allocation.
    pub fn with_allocator_path(path: PathBuf) -> Self {
        let mut state = TerminalState::default();
        state.allocator_path = Some(path.clone());
        match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<AllocatorFile>(&text) {
                Ok(file) if file.next > 0 && file.next <= MAX_SAFE_TERMINAL_NUMBER + 1 => {
                    state.next_id = file.next;
                }
                _ => {
                    state.allocator_error = Some("terminal allocator state is invalid".into());
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                state.allocator_error = Some("terminal allocator state is unreadable".into());
            }
        }
        Self {
            inner: Arc::new(Mutex::new(state)),
        }
    }

    /// Test/embedding constructor with a bounded deletion wait. Production uses
    /// the fixed two-second wait; zero is useful to prove tombstone retry
    /// settlement without relying on timing a process's signal handling.
    #[must_use]
    pub fn with_delete_wait(wait: Duration) -> Self {
        let mut registry = Self::default();
        registry.inner.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).delete_wait =
            wait.min(TERMINAL_DELETE_WAIT);
        registry
    }

    /// Embedding constructor with a stricter live-terminal quota. The value is
    /// clamped to the production ceiling and never widens it.
    #[must_use]
    pub fn with_capacity(max_terminals: usize) -> Self {
        let mut registry = Self::default();
        registry.inner.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner).max_terminals =
            max_terminals.clamp(1, MAX_TERMINALS);
        registry
    }

    /// Production daemon path; tests may use an explicit allocator path.
    #[must_use]
    pub fn from_env() -> Self {
        std::env::var_os("OPENCODE_RK_HOME")
            .map(PathBuf::from)
            .map(|root| Self::with_allocator_path(root.join("runtime/terminal-ids.json")))
            .unwrap_or_else(Self::default)
    }

    fn allocate(&self) -> Result<u64, TerminalError> {
        let mut state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(error) = &state.allocator_error {
            return Err(TerminalError::Io(error.clone()));
        }
        if state.records.len() >= state.max_terminals {
            return Err(TerminalError::Capacity);
        }
        let number = state.next_id;
        if number == 0 || number > MAX_SAFE_TERMINAL_NUMBER {
            return Err(TerminalError::Capacity);
        }
        // `MAX_SAFE_TERMINAL_NUMBER + 1` is the durable exhausted sentinel.
        // Saturating at the maximum would allocate the same id forever.
        let next = number
            .checked_add(1)
            .ok_or(TerminalError::Capacity)?;
        if let Some(path) = &state.allocator_path {
            persist_allocator(path, next)?;
        }
        state.next_id = next;
        Ok(number)
    }

    pub async fn create(&self, spec: TerminalSpec) -> Result<TerminalInfo, TerminalError> {
        spec.validate()?;
        let permit = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .lifecycle
            .begin_create(&spec.session_id)
            .map_err(|error| TerminalError::Lifecycle(error_kind(error)))?;
        let number = self.allocate()?;
        let spawned = spawn_terminal(number, spec.clone(), self.clone()).await?;
        let info = {
            let mut state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Err(error) = state.lifecycle.commit_create(&permit) {
                spawned.cancel.store(true, Ordering::Release);
                spawned.cancel_notify.notify_one();
                drop(state);
                let _ = timeout(TERMINAL_DELETE_WAIT, spawned.done.notified()).await;
                return Err(TerminalError::Lifecycle(error_kind(error)));
            }
            let info = spawned.info.clone();
            let record = spawned.into_record(permit.epoch());
            state.records.insert(number, record);
            info
        };
        Ok(info)
    }

    pub fn list_for(&self, session_id: &str) -> Vec<TerminalInfo> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .values()
            .filter(|record| record.info.session_id == session_id)
            .map(TerminalRecord::snapshot)
            .collect()
    }

    pub fn get(&self, session_id: &str, id: &TerminalId) -> Result<TerminalInfo, TerminalError> {
        let state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let record = state.records.get(&id.number()).ok_or(TerminalError::NotFound)?;
        if record.info.session_id != session_id {
            return Err(TerminalError::NotFound);
        }
        Ok(record.snapshot())
    }

    pub fn output(
        &self,
        session_id: &str,
        id: &TerminalId,
        cursor: u64,
        limit: usize,
    ) -> Result<TerminalOutput, TerminalError> {
        let state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let record = state.records.get(&id.number()).ok_or(TerminalError::NotFound)?;
        if record.info.session_id != session_id {
            return Err(TerminalError::NotFound);
        }
        let (output, cursor, truncated) = record
            .output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .page(cursor, limit);
        Ok(TerminalOutput {
            terminal_id: id.clone(),
            session_id: session_id.to_owned(),
            output,
            cursor,
            size: record
                .output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .total,
            truncated,
        })
    }

    pub async fn write_input(
        &self,
        session_id: &str,
        id: &TerminalId,
        data: Vec<u8>,
    ) -> Result<(), TerminalError> {
        if data.len() > MAX_TERMINAL_INPUT_BYTES {
            return Err(TerminalError::InvalidInput);
        }
        let sender = {
            let state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let record = state.records.get(&id.number()).ok_or(TerminalError::NotFound)?;
            if record.info.session_id != session_id {
                return Err(TerminalError::NotFound);
            }
            if record.cancel.load(Ordering::Acquire) {
                return Err(TerminalError::Closed);
            }
            record.input.clone()
        };
        sender
            .try_send(data)
            .map_err(|_| TerminalError::Closed)
    }

    /// Resize the real slave device, never by injecting terminal setup bytes.
    pub async fn resize(
        &self,
        session_id: &str,
        id: &TerminalId,
        cols: u16,
        rows: u16,
    ) -> Result<(), TerminalError> {
        if cols == 0 || cols > 512 || rows == 0 || rows > 256 {
            return Err(TerminalError::InvalidInput);
        }
        let pid = {
            let state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let record = state.records.get(&id.number()).ok_or(TerminalError::NotFound)?;
            if record.info.session_id != session_id {
                return Err(TerminalError::NotFound);
            }
            if record.cancel.load(Ordering::Acquire) {
                return Err(TerminalError::Closed);
            }
            record.pid
        };
        tokio::task::spawn_blocking(move || apply_winsize(pid, cols, rows))
            .await
            .map_err(|error| TerminalError::Io(error.to_string()))??;
        let mut state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let record = state.records.get_mut(&id.number()).ok_or(TerminalError::NotFound)?;
        if record.info.session_id != session_id {
            return Err(TerminalError::NotFound);
        }
        record.info.cols = cols;
        record.info.rows = rows;
        Ok(())
    }

    pub async fn delete(
        &self,
        session_id: &str,
        id: &TerminalId,
    ) -> Result<bool, TerminalError> {
        let (done, was_settled, delete_wait) = {
            let mut state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let delete_wait = state.delete_wait;
            if let Some(tombstone) = state.tombstones.get(&id.number()) {
                if tombstone.session_id != session_id {
                    return Err(TerminalError::NotFound);
                }
                (tombstone.done.clone(), tombstone.settled)
            } else {
                let record = state.records.remove(&id.number()).ok_or(TerminalError::NotFound)?;
                if record.info.session_id != session_id {
                    state.records.insert(id.number(), record);
                    return Err(TerminalError::NotFound);
                }
                if state.tombstones.len() >= MAX_TERMINAL_TOMBSTONES {
                    state.records.insert(id.number(), record);
                    return Err(TerminalError::Capacity);
                }
                let permit = match state.lifecycle.begin_remove(session_id) {
                    Ok(permit) => permit,
                    Err(error) => {
                        state.records.insert(id.number(), record);
                        return Err(TerminalError::Lifecycle(error_kind(error)));
                    }
                };
                let done = record.done.clone();
                let already_done = !matches!(
                    record
                        .status
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .as_str(),
                    "running"
                );
                state.tombstones.insert(
                    id.number(),
                    TerminalTombstone {
                        session_id: session_id.to_owned(),
                        settled: already_done,
                        lifecycle_settled: false,
                        done: done.clone(),
                    },
                );
                record.cancel.store(true, Ordering::Release);
                record.cancel_notify.notify_one();
                // Every terminal tombstone in this session shares one delete
                // epoch. The lifecycle closes only after the last worker has
                // drained/reaped; retries never increment the pending count.
                state
                    .lifecycle_permits
                    .entry(session_id.to_owned())
                    .or_insert(permit);
                *state
                    .lifecycle_pending
                    .entry(session_id.to_owned())
                    .or_insert(0) += 1;
                (done, already_done, delete_wait)
            }
        };
        if was_settled {
            self.settle_lifecycle(id, session_id);
            return Ok(true);
        }
        let settled = timeout(delete_wait, done.notified()).await.is_ok()
            || self.tombstone_settled(id, session_id);
        if settled {
            self.settle_lifecycle(id, session_id);
        }
        Ok(settled)
    }

    fn tombstone_settled(&self, id: &TerminalId, session_id: &str) -> bool {
        let state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        state
            .tombstones
            .get(&id.number())
            .is_some_and(|tombstone| tombstone.session_id == session_id && tombstone.settled)
    }

    fn settle_lifecycle(&self, id: &TerminalId, session_id: &str) {
        let mut state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(tombstone) = state.tombstones.get_mut(&id.number()) else {
            return;
        };
        if tombstone.session_id != session_id {
            return;
        }
        tombstone.settled = true;
        let first_settlement = !tombstone.lifecycle_settled;
        tombstone.lifecycle_settled = true;
        let done = tombstone.done.clone();
        if !first_settlement {
            return;
        }
        let pending = state
            .lifecycle_pending
            .get_mut(session_id)
            .map(|count| count.saturating_sub(1))
            .unwrap_or(0);
        if pending > 0 {
            state.lifecycle_pending.insert(session_id.to_owned(), pending);
        } else {
            state.lifecycle_pending.remove(session_id);
            if let Some(permit) = state.lifecycle_permits.remove(session_id) {
                let _ = state.lifecycle.settle_remove(&permit);
            }
        }
        done.notify_one();
    }

    /// Final worker drain/reap notification. This settles an already-created
    /// tombstone even when the HTTP delete waiter timed out, so a later retry is
    /// idempotent and no lifecycle permit is stranded.
    fn terminal_worker_settled(&self, number: u64, session_id: &str) {
        let present = {
            let mut state = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(tombstone) = state.tombstones.get_mut(&number) else {
                return;
            };
            if tombstone.session_id != session_id {
                return;
            }
            tombstone.settled = true;
            true
        };
        if present {
            self.settle_lifecycle(
                &TerminalId::new(number).expect("allocated terminal id"),
                session_id,
            );
        }
    }

    pub async fn shutdown(&self) {
        let ids: Vec<(String, TerminalId)> = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .records
            .values()
            .map(|record| (record.info.session_id.clone(), record.info.id.clone()))
            .collect();
        for (session_id, id) in ids {
            let _ = self.delete(&session_id, &id).await;
        }
    }
}

fn error_kind(error: crate::workspace_sessions::LifecycleError) -> &'static str {
    match error {
        crate::workspace_sessions::LifecycleError::Deleted => "deleted",
        crate::workspace_sessions::LifecycleError::DeleteInProgress => "delete in progress",
        crate::workspace_sessions::LifecycleError::EpochChanged => "epoch changed",
        crate::workspace_sessions::LifecycleError::Capacity => "capacity",
    }
}

struct SpawnedTerminal {
    info: TerminalInfo,
    pid: u32,
    input: mpsc::Sender<Vec<u8>>,
    cancel: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    done: Arc<Notify>,
    status: Arc<Mutex<String>>,
    exit_code: Arc<Mutex<Option<i32>>>,
    foreground_process: Arc<Mutex<Option<String>>>,
    output: Arc<Mutex<TerminalOutputBuffer>>,
}

impl SpawnedTerminal {
    fn into_record(self, epoch: u64) -> TerminalRecord {
        TerminalRecord {
            info: self.info,
            epoch,
            pid: self.pid,
            input: self.input,
            cancel: self.cancel,
            cancel_notify: self.cancel_notify,
            done: self.done,
            status: self.status,
            exit_code: self.exit_code,
            foreground_process: self.foreground_process,
            output: self.output,
        }
    }
}

impl TerminalRecord {
    fn snapshot(&self) -> TerminalInfo {
        let mut info = self.info.clone();
        info.status = self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        info.exit_code = *self
            .exit_code
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        info.foreground_process = self
            .foreground_process
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        info
    }
}

async fn spawn_terminal(
    number: u64,
    spec: TerminalSpec,
    registry: TerminalRegistry,
) -> Result<SpawnedTerminal, TerminalError> {
    let id = TerminalId::new(number).map_err(|_| TerminalError::Capacity)?;
    // macOS/Linux `script` owns the real PTY. The tiny POSIX-shell prelude only
    // performs an ioctl (`stty`) on its controlling terminal and then `exec`s
    // the caller's exact argv. No byte is ever written to the child's stdin.
    let mut command = Command::new("/usr/bin/script");
    command
        .arg("-q")
        .arg("/dev/null")
        .arg("/bin/sh")
        .arg("-c")
        .arg("stty rows \"$1\" cols \"$2\" >/dev/null 2>&1 || exit 126; shift 2; exec \"$@\"")
        .arg("oc2-terminal")
        .arg(spec.rows.to_string())
        .arg(spec.cols.to_string())
        .arg(&spec.argv[0])
        .args(&spec.argv[1..])
        .current_dir(&spec.cwd)
        .env_clear()
        .env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        .env("HOME", std::env::var_os("HOME").unwrap_or_else(|| "/".into()))
        .env("SHELL", std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()))
        .env("TERM", "xterm-256color")
        .env("LANG", std::env::var_os("LANG").unwrap_or_else(|| "C.UTF-8".into()))
        .env("LC_ALL", std::env::var_os("LC_ALL").unwrap_or_else(|| "C.UTF-8".into()))
        .env("COLUMNS", spec.cols.to_string())
        .env("LINES", spec.rows.to_string())
        .envs(&spec.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| TerminalError::Spawn(format!("unable to launch terminal: {error}")))?;
    let pid = child.id().ok_or(TerminalError::Spawn("terminal pid unavailable".into()))?;
    let mut stdin = child.stdin.take().ok_or(TerminalError::Spawn("terminal stdin unavailable".into()))?;
    let mut stdout = child.stdout.take().ok_or(TerminalError::Spawn("terminal stdout unavailable".into()))?;
    let mut stderr = child.stderr.take().ok_or(TerminalError::Spawn("terminal stderr unavailable".into()))?;
    let (input_tx, mut input_rx) = mpsc::channel::<Vec<u8>>(64);
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_notify = Arc::new(Notify::new());
    let done = Arc::new(Notify::new());
    let status = Arc::new(Mutex::new("running".to_owned()));
    let exit_code = Arc::new(Mutex::new(None));
    let foreground_process = Arc::new(Mutex::new(None));
    let output = Arc::new(Mutex::new(TerminalOutputBuffer::default()));
    let worker_session_id = spec.session_id.clone();
    let info = TerminalInfo {
        id,
        session_id: spec.session_id,
        title: spec.title,
        // The bounded producer fills this only from an observed foreground
        // tty process. `None` is the explicit unknown state, never "no process".
        foreground_process: None,
        command: spec.argv,
        cwd: spec.cwd.to_string_lossy().into_owned(),
        cols: spec.cols,
        rows: spec.rows,
        status: "running".into(),
        exit_code: None,
    };
    let worker_cancel = Arc::clone(&cancel);
    let worker_cancel_notify = Arc::clone(&cancel_notify);
    let worker_done = Arc::clone(&done);
    let worker_status = Arc::clone(&status);
    let worker_exit = Arc::clone(&exit_code);
    let worker_foreground = Arc::clone(&foreground_process);
    let worker_output = Arc::clone(&output);
    tokio::spawn(async move {
        let mut out_open = true;
        let mut err_open = true;
        let mut input_open = true;
        let mut out_buffer = [0_u8; 8192];
        let mut err_buffer = [0_u8; 8192];
        let mut exit = None;
        loop {
            tokio::select! {
                _ = worker_cancel_notify.notified() => {
                    worker_cancel.store(true, Ordering::Release);
                    break;
                }
                input = input_rx.recv(), if input_open => {
                    match input {
                        Some(bytes) => {
                            if stdin.write_all(&bytes).await.is_err() {
                                input_open = false;
                            }
                        }
                        None => input_open = false,
                    }
                }
                chunk = stdout.read(&mut out_buffer), if out_open => {
                    match chunk {
                        Ok(0) | Err(_) => out_open = false,
                        Ok(length) => worker_output.lock().unwrap_or_else(std::sync::PoisonError::into_inner).append(&out_buffer[..length]),
                    }
                }
                chunk = stderr.read(&mut err_buffer), if err_open => {
                    match chunk {
                        Ok(0) | Err(_) => err_open = false,
                        Ok(length) => worker_output.lock().unwrap_or_else(std::sync::PoisonError::into_inner).append(&err_buffer[..length]),
                    }
                }
                _ = tokio::time::sleep(TERMINAL_FOREGROUND_INTERVAL) => {
                    let observed = observe_foreground_process(pid).await;
                    *worker_foreground
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = observed;
                }
            }
            if !out_open && !err_open {
                break;
            }
        }
        if worker_cancel.load(Ordering::Acquire) {
            terminate_terminal(&mut child, pid).await;
            drain_terminal_output(&mut stdout, &mut stderr, &worker_output).await;
            exit = child.wait().await.ok().and_then(|status| status.code());
        } else {
            exit = match timeout(Duration::from_secs(2), child.wait()).await {
                Ok(Ok(status)) => status.code(),
                _ => {
                    terminate_terminal(&mut child, pid).await;
                    child.wait().await.ok().and_then(|status| status.code())
                }
            };
        }
        // A command may leave background descendants behind after its direct
        // exit. Reap the owned process group before publishing final output.
        let _ = rustix::process::kill_process_group(
            rustix::process::Pid::from_raw(pid as i32),
            rustix::process::Signal::KILL,
        );
        *worker_exit.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = exit;
        *worker_status.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            if worker_cancel.load(Ordering::Acquire) { "killed".into() } else { "exited".into() };
        *worker_foreground
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        registry.terminal_worker_settled(number, worker_session_id);
        worker_done.notify_one();
    });
    Ok(SpawnedTerminal {
        info,
        pid,
        input: input_tx,
        cancel,
        cancel_notify,
        done,
        status,
        exit_code,
        foreground_process,
        output,
    })
}

/// Best-effort, bounded foreground observation. The owned `script` process's
/// direct child identifies the slave tty; the tty's foreground process group
/// then identifies the label. Any uncertainty leaves `None` (unknown).
async fn bounded_ps(arguments: &[&str]) -> Option<Vec<u8>> {
    let mut command = Command::new("/bin/ps");
    command
        .args(arguments.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let read = async {
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 8192];
        while bytes.len() <= MAX_TERMINAL_FOREGROUND_BYTES {
            let length = stdout.read(&mut buffer).await.ok()?;
            if length == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..length]);
        }
        (bytes.len() <= MAX_TERMINAL_FOREGROUND_BYTES).then_some(bytes)
    };
    let bytes = timeout(TERMINAL_FOREGROUND_TIMEOUT, read).await.ok()??;
    if !timeout(TERMINAL_FOREGROUND_TIMEOUT, child.wait())
        .await
        .ok()?
        .ok()?
        .success()
    {
        return None;
    }
    Some(bytes)
}

async fn observe_foreground_process(owner_pid: u32) -> Option<String> {
    if let Some(bytes) = bounded_ps(&["-axo", "pid=,ppid=,pgid=,tpgid=,tty=,comm="]).await {
        if let Some(label) = parse_foreground_process(&bytes, owner_pid) {
            return Some(label);
        }
    }
    // Some Unix `ps` implementations do not expose `tpgid`. The direct child
    // is still an observed process (never a guess); use it only as a fallback.
    let bytes = bounded_ps(&["-axo", "pid=,ppid=,tty=,comm="]).await?;
    parse_direct_child_process(&bytes, owner_pid)
}

fn parse_direct_child_process(bytes: &[u8], owner_pid: u32) -> Option<String> {
    if bytes.len() > MAX_TERMINAL_FOREGROUND_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    for line in text.lines().take(4096) {
        let mut fields = line.splitn(4, |character: char| character.is_whitespace());
        let (Some(pid), Some(parent), Some(tty), Some(label)) = (
            fields.next().and_then(|value| value.trim().parse::<u32>().ok()),
            fields.next().and_then(|value| value.trim().parse::<u32>().ok()),
            fields.next().map(str::trim),
            fields.next().map(str::trim),
        ) else {
            continue;
        };
        if parent == owner_pid
            && pid > 0
            && (tty.starts_with("pts/") || tty.starts_with("ttys") || tty.starts_with("tty"))
            && !label.is_empty()
            && label.len() <= 256
            && !label.chars().any(char::is_control)
        {
            return Some(label.to_owned());
        }
    }
    None
}

fn parse_foreground_process(bytes: &[u8], owner_pid: u32) -> Option<String> {
    if bytes.len() > MAX_TERMINAL_FOREGROUND_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut owned_tty = None;
    let mut rows = Vec::new();
    for line in text.lines().take(4096) {
        let mut fields = line.splitn(6, |character: char| character.is_whitespace());
        let (Some(pid), Some(parent), Some(group), Some(foreground_group), Some(tty), Some(label)) = (
            fields.next().and_then(|value| value.trim().parse::<u32>().ok()),
            fields.next().and_then(|value| value.trim().parse::<u32>().ok()),
            fields.next().and_then(|value| value.trim().parse::<u32>().ok()),
            fields.next().and_then(|value| value.trim().parse::<u32>().ok()),
            fields.next().map(str::trim),
            fields.next().map(str::trim),
        ) else {
            continue;
        };
        if tty.is_empty()
            || label.is_empty()
            || label.len() > 256
            || label.chars().any(char::is_control)
        {
            continue;
        }
        if parent == owner_pid
            && (tty.starts_with("pts/") || tty.starts_with("ttys") || tty.starts_with("tty"))
        {
            owned_tty = Some(tty.to_owned());
        }
        rows.push((pid, group, foreground_group, tty.to_owned(), label.to_owned()));
    }
    let owned_tty = owned_tty?;
    let mut candidates: Vec<_> = rows
        .into_iter()
        .filter(|(_, group, foreground_group, tty, _)| {
            tty == &owned_tty && group == foreground_group && *foreground_group > 0
        })
        .collect();
    candidates.sort_by_key(|(pid, _, _, _, _)| *pid);
    candidates.pop().map(|(_, _, _, _, label)| label)
}

async fn drain_terminal_output(
    stdout: &mut tokio::process::ChildStdout,
    stderr: &mut tokio::process::ChildStderr,
    output: &Arc<Mutex<TerminalOutputBuffer>>,
) {
    async fn drain<R: AsyncReadExt + Unpin>(
        reader: &mut R,
        output: &Arc<Mutex<TerminalOutputBuffer>>,
    ) {
        let mut buffer = [0_u8; 8192];
        while let Ok(length) = reader.read(&mut buffer).await {
            if length == 0 {
                break;
            }
            output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .append(&buffer[..length]);
        }
    }
    let _ = timeout(
        TERMINAL_DRAIN_GRACE,
        tokio::join!(drain(stdout, output), drain(stderr, output)),
    )
    .await;
}

async fn terminate_terminal(child: &mut Child, pid: u32) {
    let group = rustix::process::Pid::from_raw(pid as i32);
    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::TERM);
    let _ = child.start_kill();
    if timeout(TERMINAL_REAP_GRACE, child.wait()).await.is_err() {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        let _ = child.wait().await;
    }
}

fn apply_winsize(pid: u32, cols: u16, rows: u16) -> Result<(), TerminalError> {
    let listing = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,tty="])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| TerminalError::Io(format!("unable to observe terminal tty: {error}")))?;
    if listing.stdout.len() > 1024 * 1024 {
        return Err(TerminalError::Io("terminal tty observation exceeds bounds".into()));
    }
    let text = String::from_utf8_lossy(&listing.stdout);
    let tty = text.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let child = fields.next()?.parse::<u32>().ok()?;
        let parent = fields.next()?.parse::<u32>().ok()?;
        let tty = fields.next()?;
        (parent == pid && (tty.starts_with("pts/") || tty.starts_with("ttys") || tty.starts_with("tty"))).then_some(tty.to_owned())
    }).ok_or(TerminalError::Io("terminal slave tty is not observable".into()))?;
    let device = format!("/dev/{tty}");
    #[cfg(target_os = "macos")]
    let flag = "-f";
    #[cfg(not(target_os = "macos"))]
    let flag = "-F";
    let status = Command::new("/bin/stty")
        .arg(flag)
        .arg(device)
        .arg("rows")
        .arg(rows.to_string())
        .arg("cols")
        .arg(cols.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| TerminalError::Io(format!("unable to resize terminal: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(TerminalError::Io("terminal resize ioctl failed".into()))
    }
}

fn persist_allocator(path: &Path, next: u64) -> Result<(), TerminalError> {
    let parent = path.parent().ok_or(TerminalError::Io("allocator parent unavailable".into()))?;
    fs::create_dir_all(parent)
        .map_err(|error| TerminalError::Io(format!("unable to create allocator directory: {error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, OpenOptionsExt};
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
            .map_err(|error| TerminalError::Io(format!("unable to protect allocator directory: {error}")))?;
    }
    let bytes = serde_json::to_vec(&AllocatorFile { next })
        .map_err(|error| TerminalError::Io(format!("unable to encode allocator: {error}")))?;
    for _ in 0..16 {
        let temporary = parent.join(format!(
            ".terminal-ids.{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(TerminalError::Io(format!("unable to create allocator temp: {error}"))),
        };
        let result = (|| {
            file.write_all(&bytes).map_err(|error| TerminalError::Io(error.to_string()))?;
            file.sync_all().map_err(|error| TerminalError::Io(error.to_string()))?;
            drop(file);
            fs::rename(&temporary, path).map_err(|error| TerminalError::Io(error.to_string()))?;
            File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(|error| TerminalError::Io(error.to_string()))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        return result;
    }
    Err(TerminalError::Io("allocator temp namespace exhausted".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool006_output_uses_cursor_and_bounded_limit() {
        let registry = ShellRegistry::default();
        registry.start("sh-1".into(), "ses-1".into(), "printf hi".into(), "/work".into());
        registry.complete("sh-1", "αβγδε", true);
        let chunk = registry.output("sh-1", "ses-1", 0, 4).unwrap();
        assert_eq!(chunk.output, "αβ");
        assert_eq!(chunk.cursor, 4);
        assert_eq!(chunk.size, "αβγδε".len() as u64);
        assert_eq!(chunk.session_id, "ses-1");
        assert!(matches!(registry.output("missing", "ses-1", 0, 1), Err(ShellError::NotFound)));
        assert!(matches!(registry.output("sh-1", "other", 0, 1), Err(ShellError::NotFound)));
    }

    #[test]
    fn tool006_running_shell_output_is_live() {
        let registry = ShellRegistry::default();
        registry.start("sh-live".into(), "ses-1".into(), "long job".into(), "/work".into());
        let first = registry.get("sh-live").unwrap();
        assert_eq!(first.status, "running");
        assert!(first.output.is_empty());
        registry.append("sh-live", "partial ");
        let mid = registry.output("sh-live", "ses-1", 0, 1024).unwrap();
        assert_eq!(mid.output, "partial ");
        assert_eq!(mid.cursor, mid.size);
        registry.append("sh-live", "more");
        let next = registry.output("sh-live", "ses-1", mid.cursor, 1024).unwrap();
        assert_eq!(next.output, "more");
        registry.complete("sh-live", "partial more done", true);
        let done = registry.get("sh-live").unwrap();
        assert_eq!(done.status, "completed");
        assert_eq!(done.exit_code, Some(0));
        assert_eq!(done.output, "partial more done");
    }

    #[test]
    fn shell_delete_tombstone_is_owner_bound_and_idempotent() {
        let registry = ShellRegistry::default();
        registry.start("sh-1".into(), "owner".into(), "sleep 30".into(), "/".into());
        registry.attach_cancel("sh-1", Arc::new(|| {}));
        assert!(matches!(registry.remove("sh-1", "other"), Err(ShellError::NotFound)));
        assert!(registry.get("sh-1").is_ok());
        let removed = registry.remove("sh-1", "owner").unwrap();
        assert!(!removed.settled);
        assert!(registry.get("sh-1").is_err());
        let retry = registry.remove("sh-1", "owner").unwrap();
        assert!(!retry.settled);
        assert!(matches!(registry.remove("sh-1", "other"), Err(ShellError::NotFound)));
        registry.settle_delete("sh-1");
        assert!(registry.remove("sh-1", "owner").unwrap().settled);
    }

    #[tokio::test]
    async fn shell_delete_timeout_tombstone_retry_settles_once() {
        let registry = ShellRegistry::default();
        registry.start("sh-timeout".into(), "owner".into(), "sleep 30".into(), "/".into());
        registry.attach_cancel("sh-timeout", Arc::new(|| {}));
        let first = registry.remove("sh-timeout", "owner").unwrap();
        assert!(!first.settled);
        assert!(!registry.wait_settled("sh-timeout", "owner", Duration::from_millis(1)).await.unwrap());
        let retry = registry.remove("sh-timeout", "owner").unwrap();
        assert!(!retry.settled);
        registry.settle_delete("sh-timeout");
        assert!(registry.wait_settled("sh-timeout", "owner", Duration::from_millis(10)).await.unwrap());
        assert!(registry.remove("sh-timeout", "owner").unwrap().settled);
    }

    #[test]
    fn persistent_terminal_allocator_survives_registry_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime/terminal-ids.json");
        let first = TerminalRegistry::with_allocator_path(path.clone());
        let number = first.allocate().unwrap();
        assert!(number > 0);
        let second = TerminalRegistry::with_allocator_path(path);
        assert_eq!(second.allocate().unwrap(), number + 1);
    }

    #[test]
    fn persistent_terminal_allocator_exhaustion_is_durable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runtime/terminal-ids.json");
        let first = TerminalRegistry::with_allocator_path(path.clone());
        {
            let mut state = first.inner.lock().unwrap();
            state.next_id = MAX_SAFE_TERMINAL_NUMBER;
        }
        assert_eq!(first.allocate().unwrap(), MAX_SAFE_TERMINAL_NUMBER);
        assert!(matches!(first.allocate(), Err(TerminalError::Capacity)));
        drop(first);
        let restarted = TerminalRegistry::with_allocator_path(path);
        assert!(matches!(restarted.allocate(), Err(TerminalError::Capacity)));
    }

    #[test]
    fn corrupt_persistent_terminal_allocator_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("terminal-ids.json");
        std::fs::write(&path, b"not-json").unwrap();
        let registry = TerminalRegistry::with_allocator_path(path);
        assert!(matches!(registry.allocate(), Err(TerminalError::Io(_))));
    }

    #[test]
    fn foreground_observation_is_bounded_and_unknown_on_ambiguity() {
        let listing = b"101 100 100 100 pts/1 /bin/sh\n102 101 100 100 pts/1 /bin/sleep\n103 1 103 103 ?? /other\n";
        assert_eq!(parse_foreground_process(listing, 100).as_deref(), Some("/bin/sleep"));
        assert_eq!(parse_direct_child_process(b"101 100 pts/1 /bin/sh\n", 100).as_deref(), Some("/bin/sh"));
        assert_eq!(parse_foreground_process(listing, 999), None);
        assert_eq!(parse_foreground_process(b"malformed\n", 100), None);
        assert_eq!(parse_foreground_process(&vec![b'x'; MAX_TERMINAL_FOREGROUND_BYTES + 1], 100), None);
    }
}
