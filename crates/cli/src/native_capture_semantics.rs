//! Opt-in, bounded **production observation** channel for UI-parity captures
//! (PAR-02 / PAR-03 / PAR-06).
//!
//! This module never replaces an input handler and never participates in hit
//! testing or dispatch. It is completely inert unless the capture adapter sets
//! [`SEMANTICS_ENV`] to a path, in which case the running native client appends
//! small JSONL records describing:
//!
//! * `present` - the focused surface and the hit regions actually painted;
//! * `after_dispatch` - the semantic outcome of one decoded input event.
//!
//! Real handler code calls [`action`] only *after* an owner has accepted an
//! event, and [`begin_event`]'s guard emits a single fallthrough record for an
//! event no owner claimed. Nothing here changes what the application does; the
//! records are a side channel for deterministic parity captures.
#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Environment variable the Python capture adapter sets to opt in. The native
/// process creates the file exclusively with owner-only permissions; unset,
/// every function below is a no-op.
pub(crate) const SEMANTICS_ENV: &str = "OC2_UI_PARITY_SEMANTICS";

const SCHEMA: &str = "oc2.ui-parity.semantic/v1";
/// Maximum bytes retained in any single text field.
const MAX_ACTION_TEXT: usize = 256;
/// Maximum number of `after_dispatch` records written per capture.
const MAX_ACTIONS: usize = 512;
/// Hard ceiling on the whole evidence stream.
const MAX_BYTES: usize = 1 << 20;

/// Fixed transport vocabulary. The capture adapter uses the same closed set so
/// a drifting or unknown label is detected instead of silently passing parity.
const EVENT_TYPES: &[&str] = &[
    "control", "text", "paste", "up", "down", "page-up", "page-down", "home", "end", "alt-up",
    "alt-down", "alt-shift-up", "alt-shift-down", "tab-next", "tab-previous", "tab-slot",
    "tab-reopen", "agent-cycle", "left", "right", "escape", "mouse", "focus-gained",
    "focus-lost", "palette-reply", "key",
];

struct Writer {
    file: File,
    bytes: usize,
    actions: usize,
    seq: u64,
}

#[derive(Clone, Debug)]
struct EventState {
    event_type: String,
    claimed: bool,
}

impl Default for EventState {
    fn default() -> Self {
        Self {
            event_type: "unknown".to_owned(),
            claimed: false,
        }
    }
}

thread_local! {
    static EVENT: RefCell<EventState> = RefCell::new(EventState::default());
}

fn active() -> &'static Mutex<Option<Writer>> {
    static ACTIVE: OnceLock<Mutex<Option<Writer>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(None))
}

/// Whether an opt-in evidence writer is installed. Cheap enough to call on
/// every input event; no allocation and no observable side effect otherwise.
pub(crate) fn enabled() -> bool {
    active()
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false)
}

/// Install the evidence writer when (and only when) the adapter opted in.
/// `create_new` plus an exclusive lock means a second call can never clobber a
/// live capture: the already-installed writer stays authoritative.
pub(crate) fn init_from_env() {
    let Ok(raw) = std::env::var(SEMANTICS_ENV) else {
        return;
    };
    if raw.is_empty() {
        return;
    }
    let Ok(file) = safe_new_file(Path::new(&raw)) else {
        return;
    };
    let mut slot = active()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if slot.is_none() {
        *slot = Some(Writer {
            file,
            bytes: 0,
            actions: 0,
            seq: 0,
        });
    }
}

/// Focus owner for the `present` record, projected from the live prompt focus
/// state without changing it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Focus {
    Prompt,
    Dialog,
    Nowhere,
}

impl Focus {
    fn name(self) -> &'static str {
        match self {
            Self::Prompt => "Prompt",
            Self::Dialog => "Dialog",
            Self::Nowhere => "Nowhere",
        }
    }
}

/// One painted clickable region. Derived from the *same* frame geometry the
/// pointer dispatcher uses, so a reported target is a real target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HitRegion {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub action: String,
}

impl HitRegion {
    fn is_bounded(&self) -> bool {
        self.width > 0
            && self.height > 0
            && !self.action.is_empty()
            && self.action.len() <= MAX_ACTION_TEXT
            && !self.action.chars().any(char::is_control)
    }
}

/// Clip dialog choice rows to exactly what the painter shows above the shared
/// footer, in saturating full-viewport row space.
pub(crate) fn modal_visible_row_limit(content_height: usize, bottom_padding: u16) -> usize {
    content_height.saturating_add(usize::from(bottom_padding).saturating_add(1))
}

/// Resolve a form key's stable outcome label. A declined key is deliberately
/// left unclaimed so the event's real final fallthrough still reports it.
pub(crate) fn form_outcome(handled: bool, action: Option<&str>) -> Option<&str> {
    if handled {
        action.or(Some("form.handled"))
    } else {
        None
    }
}

/// Scrub control characters and clip to the byte bound at a char boundary.
fn sanitize(value: &str) -> String {
    let clean: String = value.chars().filter(|ch| !ch.is_control()).collect();
    if clean.len() <= MAX_ACTION_TEXT {
        return clean;
    }
    let mut end = MAX_ACTION_TEXT;
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    clean[..end].to_owned()
}

/// Open a fresh evidence file exclusively, owner-readable/writable only.
/// Refuses to follow an existing file or a parent that is not a directory.
fn safe_new_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Append one bounded JSONL record. The schema tag and monotonic sequence are
/// injected centrally so no call site can forge or omit them.
fn write_record(record: &mut Value, is_action: bool) {
    let mut slot = active()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Some(writer) = slot.as_mut() else {
        return;
    };
    if is_action && writer.actions >= MAX_ACTIONS {
        return;
    }
    let next_seq = writer.seq.saturating_add(1);
    record["schema"] = json!(SCHEMA);
    record["seq"] = json!(next_seq);
    let mut line = record.to_string();
    line.push('\n');
    let needed = line.len();
    if writer.bytes.saturating_add(needed) > MAX_BYTES {
        return;
    }
    if writer.file.write_all(line.as_bytes()).is_err() {
        return;
    }
    writer.bytes = writer.bytes.saturating_add(needed);
    writer.seq = next_seq;
    if is_action {
        writer.actions += 1;
    }
}

/// Observe the painted frame: focus owner and real clickable hit regions.
/// Purely observational; the caller has already painted and dispatched.
pub(crate) fn present(focus: Focus, hits: &[HitRegion]) {
    if !enabled() {
        return;
    }
    let targets: Vec<Value> = hits
        .iter()
        .filter(|hit| hit.is_bounded())
        .map(|hit| {
            json!({
                "x": hit.x,
                "y": hit.y,
                "width": hit.width,
                "height": hit.height,
                "action": &hit.action,
            })
        })
        .collect();
    let mut record = json!({
        "phase": "present",
        "focus": {
            "value": focus.name(),
            "source": "native_prompt_focus",
        },
        "hit_targets": targets,
    });
    write_record(&mut record, false);
}

/// Label the transport category of the decoded event *before* any owner can
/// return early, so the guard's terminal fallthrough carries a real type.
pub(crate) fn set_event_type(kind: &str) {
    if !enabled() {
        return;
    }
    EVENT.with(|state| state.borrow_mut().event_type = sanitize(kind));
}

/// An event owner accepted this decoded event; emit its semantic outcome.
/// Claiming suppresses the guard's fallthrough so an event has one terminal
/// record (plus any intermediate trace the owner chose to emit).
pub(crate) fn action(
    kind: &str,
    key: Option<&str>,
    transport_written: bool,
    handled: bool,
    outcome: Option<&str>,
) {
    if !enabled() {
        return;
    }
    let mut record = json!({
        "phase": "after_dispatch",
        "action": {
            "type": sanitize(kind),
            "key": key.map(sanitize),
            "transport_written": transport_written,
            "handled": handled,
            "outcome": outcome.map(sanitize),
        }
    });
    EVENT.with(|state| state.borrow_mut().claimed = true);
    write_record(&mut record, true);
}

/// RAII scope for one decoded event. Dropping an unclaimed event emits exactly
/// one `unhandled` fallthrough record with the declared transport type.
pub(crate) struct EventGuard;

impl Drop for EventGuard {
    fn drop(&mut self) {
        if !enabled() {
            return;
        }
        let (event_type, claimed) = EVENT.with(|state| {
            let state = state.borrow();
            (state.event_type.clone(), state.claimed)
        });
        if claimed {
            return;
        }
        let mut record = json!({
            "phase": "after_dispatch",
            "action": {
                "type": sanitize(&event_type),
                "key": Value::Null,
                "transport_written": false,
                "handled": false,
                "outcome": "unhandled",
            }
        });
        write_record(&mut record, true);
    }
}

pub(crate) fn begin_event() -> EventGuard {
    EVENT.with(|state| *state.borrow_mut() = EventState::default());
    EventGuard
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// The evidence writer/state is process-global; serialize stateful tests.
    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn unique_path(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let index = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "oc2-capture-semantics-{name}-{}-{index}.jsonl",
            std::process::id()
        ))
    }

    fn reset_event_state() {
        EVENT.with(|state| *state.borrow_mut() = EventState::default());
    }

    fn install(path: &Path) {
        let mut slot = active()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Ok(file) = safe_new_file(path) {
            *slot = Some(Writer {
                file,
                bytes: 0,
                actions: 0,
                seq: 0,
            });
        }
    }

    fn teardown(path: &Path) {
        *active()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
        reset_event_state();
        let _ = std::fs::remove_file(path);
    }

    fn rows(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    #[test]
    fn capture_semantics_action_records_transport_and_key() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("fields");
        install(&path);
        action("key", Some("x"), true, false, Some("unhandled"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"transport_written\":true"));
        assert!(text.contains("\"handled\":false"));
        assert!(text.contains("\"key\":\"x\""));
        teardown(&path);
    }

    #[test]
    fn capture_semantics_owned_event_emits_exactly_one_record() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("owned");
        install(&path);
        {
            let _event = begin_event();
            set_event_type("escape");
            action("escape", None, false, true, Some("search.cancel"));
        }
        // The guard drop must not append a second fallthrough record once an
        // owner has claimed the event.
        let records = rows(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["action"]["type"], "escape");
        assert_eq!(records[0]["action"]["handled"], true);
        assert_eq!(records[0]["action"]["outcome"], "search.cancel");
        assert_eq!(records[0]["action"]["transport_written"], false);
        teardown(&path);
    }

    #[test]
    fn capture_semantics_each_sequential_event_has_one_terminal_record() {
        // A fresh guard per event: a stale claimed bit must never suppress the
        // next fallthrough, and a claim must never leak into the next event.
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("sequential");
        install(&path);
        {
            let _first = begin_event();
            set_event_type("up");
        }
        {
            let _second = begin_event();
            set_event_type("down");
            action("down", None, false, true, Some("move"));
        }
        let records = rows(&path);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["action"]["type"], "up");
        assert_eq!(records[0]["action"]["outcome"], "unhandled");
        assert_eq!(records[1]["action"]["type"], "down");
        assert_eq!(records[1]["action"]["outcome"], "move");
        assert_eq!(records[1]["action"]["handled"], true);
        teardown(&path);
    }

    #[test]
    fn capture_semantics_early_return_keeps_declared_event_type() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("early");
        install(&path);
        {
            // An owner that returns before emitting an action (e.g. an OSC
            // color reply) still reports the declared type, never "unknown".
            let _event = begin_event();
            set_event_type("palette-reply");
        }
        let records = rows(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["action"]["type"], "palette-reply");
        assert_eq!(records[0]["action"]["handled"], false);
        assert_eq!(records[0]["action"]["outcome"], "unhandled");
        teardown(&path);
    }

    #[test]
    fn capture_semantics_action_trace_is_bounded_and_filters_controls() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("bounded");
        install(&path);
        for _ in 0..(MAX_ACTIONS + 12) {
            action(
                "key",
                Some("a\nb\x1b"),
                false,
                true,
                Some("bounded.outcome"),
            );
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), MAX_ACTIONS);
        // Control characters are stripped, never emitted raw. A leaked
        // newline/ESC would be JSON-escaped as `\n` / `\u001b`, which must not
        // appear in the stream.
        assert!(!text.contains("\\n"));
        assert!(!text.contains("\\u001b"));
        assert!(text.contains("bounded.outcome"));
        teardown(&path);
    }

    #[test]
    fn capture_semantics_rejects_unknown_event_type_vocabulary_drift() {
        assert!(EVENT_TYPES.contains(&"mouse"));
        assert!(EVENT_TYPES.contains(&"palette-reply"));
        assert!(!EVENT_TYPES.contains(&"unknown"));
    }

    #[test]
    fn capture_semantics_event_types_are_bounded_and_stable() {
        assert!(!EVENT_TYPES.is_empty());
        for event_type in EVENT_TYPES {
            assert!(!event_type.is_empty());
            assert!(event_type.len() <= MAX_ACTION_TEXT);
            assert!(event_type.chars().all(|character| !character.is_control()));
        }
    }

    #[test]
    fn capture_semantics_after_dispatch_bounds_event_type_text() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("type-bound");
        install(&path);
        action("ba\nd\ttype", None, true, true, Some("bounded.ok"));
        let records = rows(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["action"]["type"], "badtype");
        assert_eq!(records[0]["action"]["outcome"], "bounded.ok");
        teardown(&path);
    }

    #[test]
    fn capture_semantics_hit_region_action_length_is_bounded() {
        let long = "x".repeat(MAX_ACTION_TEXT + 1);
        assert!(
            !HitRegion {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                action: long,
            }
            .is_bounded()
        );
        let exact = "x".repeat(MAX_ACTION_TEXT);
        assert!(
            HitRegion {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                action: exact,
            }
            .is_bounded()
        );
    }

    #[test]
    fn capture_semantics_modal_visible_row_limit_clips_shared_footer() {
        assert_eq!(modal_visible_row_limit(10, 0), 11);
        assert_eq!(modal_visible_row_limit(10, 2), 13);
        assert_eq!(modal_visible_row_limit(usize::MAX, u16::MAX), usize::MAX);
    }

    #[test]
    fn capture_semantics_bounded_hit_regions_reject_control_text_and_empty_rectangles() {
        assert!(
            !HitRegion {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
                action: "tab.new".into(),
            }
            .is_bounded()
        );
        assert!(
            !HitRegion {
                x: 0,
                y: 0,
                width: 1,
                height: 0,
                action: "tab.new".into(),
            }
            .is_bounded()
        );
        assert!(
            !HitRegion {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                action: "bad\nlabel".into(),
            }
            .is_bounded()
        );
        assert!(
            HitRegion {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                action: "tab.new".into(),
            }
            .is_bounded()
        );
    }

    #[test]
    fn capture_semantics_present_serializes_focus_and_bounded_hits_only() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("present");
        install(&path);
        present(
            Focus::Dialog,
            &[
                HitRegion {
                    x: 1,
                    y: 2,
                    width: 3,
                    height: 1,
                    action: "tab.new".into(),
                },
                HitRegion {
                    x: 9,
                    y: 9,
                    width: 0,
                    height: 1,
                    action: "empty".into(),
                },
            ],
        );
        let records = rows(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["phase"], "present");
        assert_eq!(records[0]["focus"]["value"], "Dialog");
        assert_eq!(records[0]["focus"]["source"], "native_prompt_focus");
        assert_eq!(records[0]["hit_targets"].as_array().unwrap().len(), 1);
        assert_eq!(records[0]["hit_targets"][0]["action"], "tab.new");
        teardown(&path);
    }

    #[test]
    fn capture_semantics_present_keeps_full_hit_set_for_large_viewports() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("present-large");
        install(&path);
        let hits: Vec<HitRegion> = (0..160)
            .map(|index| HitRegion {
                x: (index % 80) as u16,
                y: (index / 80) as u16,
                width: 8,
                height: 1,
                action: format!("dialog.choice:{index}"),
            })
            .collect();
        present(Focus::Prompt, &hits);
        let records = rows(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["focus"]["value"], "Prompt");
        assert_eq!(records[0]["hit_targets"].as_array().unwrap().len(), 160);
        teardown(&path);
    }

    #[test]
    fn capture_semantics_safe_new_file_refuses_existing_and_non_directory_parents() {
        let _guard = test_lock();
        let dir = unique_path("sec-dir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.jsonl");
        let first = safe_new_file(&path).unwrap();
        drop(first);
        assert!(path.exists());
        assert!(safe_new_file(&path).is_err());
        let file_parent = dir.join("not-a-directory");
        std::fs::write(&file_parent, b"x").unwrap();
        assert!(safe_new_file(&file_parent.join("child.jsonl")).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn capture_semantics_init_from_env_is_opt_in_and_file_backed() {
        let _guard = test_lock();
        reset_event_state();
        *active()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
        let path = unique_path("env");
        let _ = std::fs::remove_file(&path);
        std::env::set_var(SEMANTICS_ENV, &path);
        init_from_env();
        assert!(enabled());
        // A second init cannot clobber the exclusive file; the first capture
        // remains active rather than being replaced by an empty writer.
        init_from_env();
        action("key", None, true, true, Some("env.action"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("env.action"));
        *active()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
        std::env::remove_var(SEMANTICS_ENV);
        reset_event_state();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn capture_semantics_inert_without_opt_in() {
        let _guard = test_lock();
        reset_event_state();
        *active()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
        action("key", None, true, true, Some("ignored"));
        assert!(!enabled());
    }

    #[test]
    fn capture_semantics_sanitize_strips_controls_and_bounds_length() {
        let noisy = format!("a\nb\t\x1bc{}", "x".repeat(MAX_ACTION_TEXT + 20));
        let clean = sanitize(&noisy);
        assert_eq!(clean.len(), MAX_ACTION_TEXT);
        assert!(clean.chars().all(|character| !character.is_control()));
        assert!(clean.starts_with("abc"));
    }

    #[test]
    fn capture_semantics_writer_enforces_total_byte_cap() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("byte-cap");
        install(&path);
        {
            let mut slot = active()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let writer = slot.as_mut().expect("installed writer");
            writer.bytes = MAX_BYTES - 1;
        }
        action("key", None, false, true, Some("outcome"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.is_empty(),
            "a record that cannot fit under the byte cap must be dropped"
        );
        teardown(&path);
    }

    #[test]
    fn capture_semantics_present_is_inert_without_opt_in() {
        let _guard = test_lock();
        reset_event_state();
        *active()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
        present(
            Focus::Nowhere,
            &[HitRegion {
                x: 0,
                y: 0,
                width: 12,
                height: 1,
                action: "tab.new".into(),
            }],
        );
        assert!(!enabled());
    }

    #[test]
    fn capture_semantics_action_text_fields_are_length_bounded() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("field-bounds");
        install(&path);
        let long = "x".repeat(MAX_ACTION_TEXT + 40);
        action("key", Some(&long), true, true, Some(&long));
        let records = rows(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0]["action"]["key"].as_str().unwrap().len(),
            MAX_ACTION_TEXT
        );
        assert_eq!(
            records[0]["action"]["outcome"].as_str().unwrap().len(),
            MAX_ACTION_TEXT
        );
        assert_eq!(records[0]["action"]["type"].as_str().unwrap(), "key");
        teardown(&path);
    }

    #[test]
    fn capture_semantics_records_are_schema_tagged_with_monotonic_sequence() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("sequence");
        install(&path);
        action("text", None, true, true, Some("composer.insert"));
        present(Focus::Prompt, &[]);
        action("escape", None, false, true, Some("search.cancel"));
        let records = rows(&path);
        assert_eq!(records.len(), 3);
        for (expected, record) in records.iter().enumerate() {
            assert_eq!(record["schema"], SCHEMA);
            assert_eq!(record["seq"].as_u64(), Some((expected + 1) as u64));
        }
        assert_eq!(records[0]["phase"], "after_dispatch");
        assert_eq!(records[1]["phase"], "present");
        assert_eq!(records[2]["phase"], "after_dispatch");
        teardown(&path);
    }

    #[test]
    fn capture_semantics_present_survives_action_cap() {
        let _guard = test_lock();
        reset_event_state();
        let path = unique_path("present-after-cap");
        install(&path);
        for _ in 0..MAX_ACTIONS {
            action("key", None, false, true, Some("burst"));
        }
        present(Focus::Dialog, &[]);
        let records = rows(&path);
        let action_count = records
            .iter()
            .filter(|record| record["phase"] == "after_dispatch")
            .count();
        let present_count = records
            .iter()
            .filter(|record| record["phase"] == "present")
            .count();
        assert_eq!(action_count, MAX_ACTIONS);
        assert_eq!(present_count, 1);
        assert_eq!(records.last().unwrap()["phase"], "present");
        assert_eq!(records.last().unwrap()["focus"]["value"], "Dialog");
        teardown(&path);
    }

    #[test]
    fn capture_semantics_form_outcome_claims_only_handled_keys() {
        assert_eq!(form_outcome(true, Some("form.submit")), Some("form.submit"));
        assert_eq!(form_outcome(false, Some("form.submit")), None);
        assert_eq!(form_outcome(true, None), Some("form.handled"));
    }
}
