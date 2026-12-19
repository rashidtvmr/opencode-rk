//! Opt-in, bounded production observation channel for the three PAR semantic
//! channels a plain PTY cannot see: **focus**, **actions** and **hit regions**
//! (PAR-02 / PAR-03 / PAR-06, pinned upstream
//! `450e7b92412c780a7b5a75226bb8d49aaca24e22`).
//!
//! The channel is deliberately *instrumentation only*: production handlers
//! keep their exact behavior and call one of [`observe_focus`],
//! [`observe_action`] or [`observe_hit_region`] alongside their existing work.
//! It is inert unless [`OBSERVATION_ENV`] is set to a truthy value, and even
//! then it is bounded by [`DEFAULT_CAPACITY`] and [`MAX_LABEL_BYTES`] so a
//! misbehaving fixture can never make it grow without limit.
//!
//! The captured observations are serialized to the same portable members the
//! parity screen envelope uses (`focus`, `actions`, `hit_targets`) and written
//! to a sidecar. The sidecar path is **confined** to an explicit capture root
//! ([`OBSERVATION_ROOT_ENV`]) that the harness owns: an ambient path is ignored
//! unless it resolves beneath that root without crossing a symlink. This keeps
//! the "isolated" capture harness from writing arbitrary files and makes the
//! safety property a property of the production component, not of the caller.
//!
//! Provenance is recorded per channel: a channel is reported as
//! [`OBSERVATION_SOURCE`] only when an observation for it actually exists, so a
//! capture can never claim production provenance for a placeholder value.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

/// Opt-in flag. Truthy values: `1`, `true`, `yes`, `on` (case-insensitive).
pub const OBSERVATION_ENV: &str = "OPENCODE_RK_CAPTURE_SEMANTICS";
/// Directory the harness owns and that bounds every sidecar write. Required
/// whenever [`OBSERVATION_PATH_ENV`] is supplied; otherwise the path is ignored.
pub const OBSERVATION_ROOT_ENV: &str = "OPENCODE_RK_CAPTURE_SEMANTICS_ROOT";
/// Optional path for the observation JSON sidecar, resolved relative to the
/// capture root (or absolute but still confined beneath it).
pub const OBSERVATION_PATH_ENV: &str = "OPENCODE_RK_CAPTURE_SEMANTICS_PATH";
/// Value reported as the `source` of a channel that was really observed.
pub const OBSERVATION_SOURCE: &str = "production_observation";
/// Value reported for `focus` when no focus target was observed. Deliberately
/// distinct from [`OBSERVATION_SOURCE`] so an unobserved channel is never
/// misattributed to production.
pub const NO_FOCUS_SOURCE: &str = "no_focus_observation";
/// Maximum number of retained observations. The oldest are evicted first.
pub const DEFAULT_CAPACITY: usize = 256;
/// Maximum number of bytes retained for any label/target/action string.
pub const MAX_LABEL_BYTES: usize = 64;

/// One semantic observation emitted by a production handler.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SemanticEvent {
    Focus { target: String },
    Action { name: String },
    HitRegion { x: u16, y: u16, action: String },
}

impl SemanticEvent {
    /// Clamp the string payload so a long `&str` cannot make the bounded
    /// channel retain unbounded data. Clamping respects UTF-8 char boundaries.
    #[must_use]
    pub fn clamped(self) -> Self {
        match self {
            Self::Focus { target } => Self::Focus {
                target: clamp_label(&target),
            },
            Self::Action { name } => Self::Action {
                name: clamp_label(&name),
            },
            Self::HitRegion { x, y, action } => Self::HitRegion {
                x,
                y,
                action: clamp_label(&action),
            },
        }
    }
}

/// A hit region projected out of the observation stream (matches
/// `native_capture::HitTarget` but owned by this module).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservedHit {
    pub x: u16,
    pub y: u16,
    pub action: String,
}

fn clamp_label(value: &str) -> String {
    if value.len() <= MAX_LABEL_BYTES {
        return value.to_owned();
    }
    let mut end = MAX_LABEL_BYTES;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

/// Bounded ring of observations. Pushing into a full ring evicts the oldest
/// entry so retained memory is always `<= capacity * MAX_LABEL_BYTES`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservationBuffer {
    capacity: usize,
    events: VecDeque<SemanticEvent>,
}

impl Default for ObservationBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

impl ObservationBuffer {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            events: VecDeque::new(),
        }
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.events.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Record one observation, clamping its label and evicting the oldest
    /// entry if the ring is full.
    pub fn push(&mut self, event: SemanticEvent) {
        if self.events.len() == self.capacity {
            self.events.pop_front();
        }
        self.events.push_back(event.clamped());
    }

    #[must_use]
    pub fn events(&self) -> impl Iterator<Item = &SemanticEvent> {
        self.events.iter()
    }

    /// Most recently observed focus target, if any.
    #[must_use]
    pub fn focus(&self) -> Option<&str> {
        self.events.iter().rev().find_map(|event| match event {
            SemanticEvent::Focus { target } => Some(target.as_str()),
            _ => None,
        })
    }

    /// Names of the observed actions in emission order.
    #[must_use]
    pub fn action_names(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|event| match event {
                SemanticEvent::Action { name } => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Observed hit regions in emission order.
    #[must_use]
    pub fn hit_targets(&self) -> Vec<ObservedHit> {
        self.events
            .iter()
            .filter_map(|event| match event {
                SemanticEvent::HitRegion { x, y, action } => Some(ObservedHit {
                    x: *x,
                    y: *y,
                    action: action.clone(),
                }),
                _ => None,
            })
            .collect()
    }
}

/// Parse the opt-in flag from an environment value. Only explicit truthy
/// tokens enable the channel; an unset or unknown value leaves it inert.
#[must_use]
pub fn env_flag_enabled(value: Option<&str>) -> bool {
    let normalized = value.map(|raw| raw.trim().to_ascii_lowercase());
    matches!(
        normalized.as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Resolve a sidecar path so it is confined to `root`, which must already
/// exist. Both the root and the parent of the resolved path are canonicalized,
/// so `..` traversal and symlinked parent components that escape the root are
/// rejected. The final component may not itself be a symlink. Returns `None`
/// for any missing, empty, escaping or unresolvable path.
#[must_use]
pub fn confined_sidecar_path(root: &str, path: &str) -> Option<PathBuf> {
    if root.is_empty() || path.is_empty() {
        return None;
    }
    let canonical_root = std::fs::canonicalize(Path::new(root)).ok()?;
    if !canonical_root.is_dir() {
        return None;
    }
    let requested = Path::new(path);
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        canonical_root.join(requested)
    };
    let parent = candidate.parent()?;
    let canonical_parent = std::fs::canonicalize(parent).ok()?;
    if !canonical_parent.starts_with(&canonical_root) {
        return None;
    }
    let file_name = candidate.file_name()?;
    let confined = canonical_parent.join(file_name);
    if let Ok(metadata) = std::fs::symlink_metadata(&confined) {
        if metadata.file_type().is_symlink() {
            return None;
        }
    }
    Some(confined)
}

/// Serialize observations into the three portable parity screen members.
///
/// `focus.value` is `null` and `focus.source` is [`NO_FOCUS_SOURCE`] until a
/// focus target is actually observed. Every emitted action/hit carries
/// [`OBSERVATION_SOURCE`]. The `observed` flags let the adapter keep its own
/// placeholder for any channel the production app did not observe, instead of
/// silently substituting one and claiming production provenance. The top-level
/// `source` identifies the sidecar itself as a production channel product.
#[must_use]
pub fn screen_channels(buffer: &ObservationBuffer) -> serde_json::Value {
    let has_focus = buffer.focus().is_some();
    let focus = match buffer.focus() {
        Some(target) => serde_json::json!({"value": target, "source": OBSERVATION_SOURCE}),
        None => serde_json::json!({"value": null, "source": NO_FOCUS_SOURCE}),
    };
    let action_names = buffer.action_names();
    let has_actions = !action_names.is_empty();
    let actions: Vec<serde_json::Value> = action_names
        .into_iter()
        .enumerate()
        .map(|(seq, name)| serde_json::json!({"seq": seq, "name": name, "source": OBSERVATION_SOURCE}))
        .collect();
    let hits = buffer.hit_targets();
    let has_hits = !hits.is_empty();
    let hit_targets: Vec<serde_json::Value> = hits
        .into_iter()
        .map(|hit| {
            serde_json::json!({
                "x": hit.x,
                "y": hit.y,
                "action": hit.action,
                "source": OBSERVATION_SOURCE,
            })
        })
        .collect();
    serde_json::json!({
        "focus": focus,
        "actions": actions,
        "hit_targets": hit_targets,
        "observed": {
            "focus": has_focus,
            "actions": has_actions,
            "hit_targets": has_hits,
            "any": has_focus || has_actions || has_hits,
        },
        "source": OBSERVATION_SOURCE,
    })
}

/// Write the portable observation JSON to `path`. The caller must supply a
/// path returned by [`confined_sidecar_path`]; I/O errors are surfaced here but
/// ignored by the production observation entry points so a bad path can never
/// change UI behavior.
pub fn write_observations(path: &Path, buffer: &ObservationBuffer) -> std::io::Result<()> {
    let body = serde_json::to_string_pretty(&screen_channels(buffer))
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    std::fs::write(path, body)
}

#[derive(Debug)]
struct ChannelState {
    enabled: bool,
    buffer: ObservationBuffer,
    path: Option<PathBuf>,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            enabled: false,
            buffer: ObservationBuffer::default(),
            path: None,
        }
    }
}

static CHANNEL: OnceLock<Mutex<ChannelState>> = OnceLock::new();

fn channel() -> &'static Mutex<ChannelState> {
    CHANNEL.get_or_init(|| Mutex::new(ChannelState::default()))
}

fn lock() -> std::sync::MutexGuard<'static, ChannelState> {
    channel()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Configure the process-wide channel. `path` is accepted only when `root` is
/// supplied and the path resolves beneath it (see [`confined_sidecar_path`]);
/// an unaccepted path leaves the channel in-memory but never writes a sidecar.
/// Returns `true` when no path was requested or it was accepted, `false` when
/// a requested path was rejected by confinement.
pub fn configure(enabled: bool, root: Option<&str>, path: Option<&str>) -> bool {
    let mut state = lock();
    state.enabled = enabled;
    // A disabled channel must never carry stale observations into a later
    // flush: reconfiguring to off drops everything retained so far. This keeps
    // the "inert unless opted in" property true even when a process hosts more
    // than one capture.
    if !enabled {
        state.buffer = ObservationBuffer::default();
    }
    match (root, path) {
        (Some(root), Some(path)) => match confined_sidecar_path(root, path) {
            Some(confined) => {
                state.path = Some(confined);
                true
            }
            None => {
                state.path = None;
                false
            }
        },
        // A requested path with no capture root is always rejected: an ambient
        // path must never redirect the sidecar.
        (None, Some(_)) => {
            state.path = None;
            false
        }
        // In-memory-only configuration (no sidecar requested) is valid.
        (_, None) => {
            state.path = None;
            true
        }
    }
}

/// Reset to a disabled, empty channel. Primarily a test/replay helper.
pub fn reset() {
    *lock() = ChannelState::default();
}

/// Enable the channel from the process environment. An `OPENCODE_RK_CAPTURE_SEMANTICS_PATH`
/// without a matching `OPENCODE_RK_CAPTURE_SEMANTICS_ROOT` is ignored, so an
/// ambient path can never redirect a sidecar outside the harness-owned tree.
/// Returns the confinement decision from [`configure`].
pub fn init_from_env() -> bool {
    let enabled = env_flag_enabled(std::env::var(OBSERVATION_ENV).ok().as_deref());
    let root = std::env::var(OBSERVATION_ROOT_ENV).ok();
    let path = std::env::var(OBSERVATION_PATH_ENV).ok();
    configure(enabled, root.as_deref(), path.as_deref())
}

/// Record one event. No-op while disabled; write-through to the confined
/// sidecar path (when configured) so a capture stays current even if the
/// process is terminated by a signal before the guard drops.
pub fn observe(event: SemanticEvent) {
    let mut state = lock();
    if !state.enabled {
        return;
    }
    state.buffer.push(event);
    if let Some(path) = state.path.clone() {
        let _ = write_observations(&path, &state.buffer);
    }
}

#[must_use]
pub fn is_enabled() -> bool {
    lock().enabled
}

pub fn observe_focus(target: &str) {
    observe(SemanticEvent::Focus {
        target: target.to_owned(),
    });
}

pub fn observe_action(name: &str) {
    observe(SemanticEvent::Action {
        name: name.to_owned(),
    });
}

pub fn observe_hit_region(x: u16, y: u16, action: &str) {
    observe(SemanticEvent::HitRegion {
        x,
        y,
        action: action.to_owned(),
    });
}

/// Snapshot of everything observed so far.
#[must_use]
pub fn snapshot() -> ObservationBuffer {
    lock().buffer.clone()
}

/// Final sidecar flush. Errors are ignored: observation must never affect the
/// product.
pub fn flush() {
    let state = lock();
    // Observation is opt-in end to end: a channel that was never enabled must
    // not create or overwrite a sidecar, even if a confined path was supplied.
    if !state.enabled {
        return;
    }
    if let Some(path) = state.path.as_deref() {
        let _ = write_observations(path, &state.buffer);
    }
}

/// RAII guard that opts the channel in from the environment on construction
/// and flushes the sidecar on scope exit, covering every return path of the
/// TUI entry point.
#[must_use = "the capture semantics guard must be kept alive for the TUI run"]
pub struct CaptureSemanticsGuard;

impl CaptureSemanticsGuard {
    #[must_use]
    pub fn from_env() -> Self {
        init_from_env();
        Self
    }
}

impl Drop for CaptureSemanticsGuard {
    fn drop(&mut self) {
        flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Global-channel tests mutate process-wide state and the environment;
    /// serialize them because the controller runs the suite with more than one
    /// test thread.
    static GLOBAL_LOCK: Mutex<()> = Mutex::new(());

    fn global_guard() -> std::sync::MutexGuard<'static, ()> {
        GLOBAL_LOCK.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn scratch_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("oc2-capture-semantics-{label}-{}", std::process::id()))
    }

    #[test]
    fn capture_semantics_flag_parsing_is_opt_in() {
        assert!(!env_flag_enabled(None));
        assert!(!env_flag_enabled(Some("")));
        assert!(!env_flag_enabled(Some("0")));
        assert!(!env_flag_enabled(Some("off")));
        assert!(!env_flag_enabled(Some("disabled")));
        assert!(env_flag_enabled(Some("1")));
        assert!(env_flag_enabled(Some("TRUE")));
        assert!(env_flag_enabled(Some(" yes ")));
        assert!(env_flag_enabled(Some("On")));
    }

    #[test]
    fn capture_semantics_buffer_is_bounded_and_evicts_oldest() {
        let mut buffer = ObservationBuffer::new(3);
        assert_eq!(buffer.capacity(), 3);
        for index in 0..5 {
            buffer.push(SemanticEvent::Action {
                name: format!("a{index}"),
            });
        }
        assert_eq!(buffer.len(), 3);
        assert_eq!(buffer.action_names(), vec!["a2", "a3", "a4"]);
        // Zero capacity is normalized to one, never an unbounded buffer.
        assert_eq!(ObservationBuffer::new(0).capacity(), 1);
    }

    #[test]
    fn capture_semantics_burst_stays_bounded_in_events_and_bytes() {
        // A sustained burst of over-long labels must be capped in BOTH the
        // number of retained events and the bytes each event may hold. This is
        // the core "bounded" guarantee: a misbehaving fixture can never make
        // the channel grow without limit. Uses only a local buffer, so it is
        // safe to run concurrently with the process-global channel tests.
        let capacity = 16;
        let mut buffer = ObservationBuffer::new(capacity);
        let long = "é".repeat(MAX_LABEL_BYTES); // 128 bytes before clamping
        for index in 0..(capacity * 4) {
            buffer.push(SemanticEvent::Action {
                name: format!("{long}-{index}"),
            });
        }
        assert_eq!(buffer.len(), capacity);
        let names = buffer.action_names();
        assert_eq!(names.len(), capacity);
        assert!(names.iter().all(|name| name.len() <= MAX_LABEL_BYTES));
        let retained: usize = names.iter().map(|name| name.len()).sum();
        assert!(retained <= capacity * MAX_LABEL_BYTES);
    }

    #[test]
    fn capture_semantics_labels_are_clamped_at_char_boundaries() {
        let long = "x".repeat(MAX_LABEL_BYTES + 64);
        let mut buffer = ObservationBuffer::default();
        buffer.push(SemanticEvent::Action {
            name: long.clone(),
        });
        let names = buffer.action_names();
        assert_eq!(names[0].len(), MAX_LABEL_BYTES);

        // A multi-byte glyph straddling the limit must not be cut mid-codepoint.
        let mut unicode = "é".repeat(MAX_LABEL_BYTES / 2 + 4);
        unicode.push('🦀');
        buffer.push(SemanticEvent::Focus {
            target: unicode.clone(),
        });
        let focus = buffer.focus().expect("focus observation retained");
        assert!(focus.is_char_boundary(focus.len()));
        assert!(focus.len() <= MAX_LABEL_BYTES);
    }

    #[test]
    fn capture_semantics_focus_tracks_the_latest_target() {
        let mut buffer = ObservationBuffer::default();
        buffer.push(SemanticEvent::Focus {
            target: "composer".to_owned(),
        });
        buffer.push(SemanticEvent::Action {
            name: "composer.submit".to_owned(),
        });
        buffer.push(SemanticEvent::Focus {
            target: "palette".to_owned(),
        });
        assert_eq!(buffer.focus(), Some("palette"));
        assert_eq!(buffer.action_names(), vec!["composer.submit"]);
    }

    #[test]
    fn capture_semantics_screen_channels_serialize_all_three_members() {
        let mut buffer = ObservationBuffer::default();
        buffer.push(SemanticEvent::Focus {
            target: "composer".to_owned(),
        });
        buffer.push(SemanticEvent::Action {
            name: "composer.submit".to_owned(),
        });
        buffer.push(SemanticEvent::HitRegion {
            x: 7,
            y: 3,
            action: "tab.select".to_owned(),
        });
        let value = screen_channels(&buffer);
        assert_eq!(value["focus"]["value"], "composer");
        assert_eq!(value["focus"]["source"], OBSERVATION_SOURCE);
        assert_eq!(value["actions"][0]["seq"], 0);
        assert_eq!(value["actions"][0]["name"], "composer.submit");
        assert_eq!(value["actions"][0]["source"], OBSERVATION_SOURCE);
        assert_eq!(value["hit_targets"][0]["x"], 7);
        assert_eq!(value["hit_targets"][0]["y"], 3);
        assert_eq!(value["hit_targets"][0]["action"], "tab.select");
        assert_eq!(value["hit_targets"][0]["source"], OBSERVATION_SOURCE);
        assert_eq!(value["source"], OBSERVATION_SOURCE);
        assert_eq!(value["observed"]["focus"], true);
        assert_eq!(value["observed"]["actions"], true);
        assert_eq!(value["observed"]["hit_targets"], true);
        assert_eq!(value["observed"]["any"], true);
    }

    #[test]
    fn capture_semantics_empty_channels_never_claim_a_focus_observation() {
        let value = screen_channels(&ObservationBuffer::default());
        assert!(value["focus"]["value"].is_null());
        // An unobserved focus must NOT be attributed to production.
        assert_eq!(value["focus"]["source"], NO_FOCUS_SOURCE);
        assert_ne!(value["focus"]["source"], OBSERVATION_SOURCE);
        assert_eq!(value["actions"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["hit_targets"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["observed"]["focus"], false);
        assert_eq!(value["observed"]["actions"], false);
        assert_eq!(value["observed"]["hit_targets"], false);
        assert_eq!(value["observed"]["any"], false);
        // The sidecar itself is still a genuine product of the channel.
        assert_eq!(value["source"], OBSERVATION_SOURCE);
    }

    #[test]
    fn capture_semantics_partial_observation_never_claims_unobserved_channels() {
        // Only a hit region was observed: focus stays null/unattributed and
        // actions stay empty, so the adapter can keep its own placeholders.
        let mut hits_only = ObservationBuffer::default();
        hits_only.push(SemanticEvent::HitRegion {
            x: 1,
            y: 2,
            action: "tab.new".to_owned(),
        });
        let value = screen_channels(&hits_only);
        assert!(value["focus"]["value"].is_null());
        assert_eq!(value["focus"]["source"], NO_FOCUS_SOURCE);
        assert_eq!(value["actions"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["hit_targets"].as_array().map(Vec::len), Some(1));
        assert_eq!(value["observed"]["focus"], false);
        assert_eq!(value["observed"]["actions"], false);
        assert_eq!(value["observed"]["hit_targets"], true);

        // Only a focus was observed: no action/hit is fabricated.
        let mut focus_only = ObservationBuffer::default();
        focus_only.push(SemanticEvent::Focus {
            target: "palette".to_owned(),
        });
        let value = screen_channels(&focus_only);
        assert_eq!(value["focus"]["source"], OBSERVATION_SOURCE);
        assert_eq!(value["actions"].as_array().map(Vec::len), Some(0));
        assert_eq!(value["hit_targets"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn capture_semantics_confined_path_accepts_child_and_rejects_escape() {
        let root = scratch_dir("confine");
        let root_str = root.to_string_lossy().into_owned();
        std::fs::create_dir_all(&root).expect("scratch root");
        // A relative child is accepted and resolved under the root.
        let accepted = confined_sidecar_path(&root_str, "semantics.json").expect("child accepted");
        assert!(accepted.starts_with(std::fs::canonicalize(&root).expect("canonical root")));
        assert_eq!(accepted.file_name().and_then(|n| n.to_str()), Some("semantics.json"));
        // An absolute sibling with a matching textual prefix is still outside.
        let outside = root.with_file_name(format!(
            "{}-outside",
            root.file_name().and_then(|n| n.to_str()).unwrap_or("root")
        ));
        std::fs::create_dir_all(&outside).expect("outside dir");
        let outside_file = outside.join("escape.json");
        assert!(confined_sidecar_path(&root_str, &outside_file.to_string_lossy()).is_none());
        // Parent traversal is resolved and rejected.
        assert!(confined_sidecar_path(&root_str, "../outside/escape.json").is_none());
        // A missing root and empty inputs never yield a writable path.
        assert!(confined_sidecar_path(&root_str, "").is_none());
        assert!(confined_sidecar_path("", "semantics.json").is_none());
        assert!(confined_sidecar_path(
            &root.join("missing").to_string_lossy(),
            "semantics.json"
        )
        .is_none());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn capture_semantics_confined_path_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;

        let root = scratch_dir("symlink");
        let outside = scratch_dir("symlink-outside");
        std::fs::create_dir_all(&root).expect("scratch root");
        std::fs::create_dir_all(&outside).expect("outside dir");
        let link = root.join("link");
        let _ = std::fs::remove_file(&link);
        symlink(&outside, &link).expect("create symlink");
        // A symlinked parent that resolves outside the root is rejected.
        assert!(confined_sidecar_path(
            &root.to_string_lossy(),
            "link/semantics.json"
        )
        .is_none());
        // A symlink as the final component is also rejected.
        let file_link = root.join("file-link");
        let _ = std::fs::remove_file(&file_link);
        symlink(outside.join("target.json"), &file_link).expect("create file symlink");
        assert!(confined_sidecar_path(&root.to_string_lossy(), "file-link").is_none());
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_file(&file_link);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn capture_semantics_ambient_path_without_root_is_ignored() {
        let _guard = global_guard();
        let root = scratch_dir("ambient");
        std::fs::create_dir_all(&root).expect("scratch root");
        let stray = root.join("stray.json");
        let _ = std::fs::remove_file(&stray);
        reset();
        std::env::set_var(OBSERVATION_ENV, "1");
        std::env::set_var(OBSERVATION_PATH_ENV, &stray.to_string_lossy().into_owned());
        std::env::remove_var(OBSERVATION_ROOT_ENV);
        // No root: confinement rejects the ambient path and no sidecar is set.
        assert!(!init_from_env());
        assert!(is_enabled());
        observe_action("composer.submit");
        flush();
        assert!(!stray.exists(), "ambient path must not be written");
        std::env::remove_var(OBSERVATION_ENV);
        std::env::remove_var(OBSERVATION_PATH_ENV);
        reset();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_semantics_disabled_channel_drops_observations() {
        let _guard = global_guard();
        reset();
        assert!(!is_enabled());
        observe_focus("composer");
        observe_action("composer.submit");
        observe_hit_region(1, 2, "tab.new");
        assert!(snapshot().is_empty());
        reset();
    }

    #[test]
    fn capture_semantics_enabled_channel_records_all_channels() {
        let _guard = global_guard();
        reset();
        assert!(configure(true, None, None));
        observe_focus("composer");
        observe_action("composer.submit");
        observe_hit_region(3, 4, "tab.select");
        // Other unit tests exercise the instrumented handlers on another
        // thread, so assert that our observations are present rather than that
        // the buffer contains nothing else.
        let snapshot = snapshot();
        assert!(is_enabled());
        assert!(snapshot.focus().is_some());
        assert!(snapshot.action_names().contains(&"composer.submit"));
        assert!(snapshot.hit_targets().contains(&ObservedHit {
            x: 3,
            y: 4,
            action: "tab.select".to_owned(),
        }));
        reset();
    }

    #[test]
    fn capture_semantics_guard_flushes_confined_sidecar_for_the_real_adapter() {
        let _guard = global_guard();
        let root = scratch_dir("guard");
        std::fs::create_dir_all(&root).expect("scratch root");
        let sidecar = root.join("capture-semantics.json");
        let _ = std::fs::remove_file(&sidecar);
        reset();
        // The real adapter opts in purely through the environment; the guard
        // reads it on construction and flushes the confined sidecar on drop.
        std::env::set_var(OBSERVATION_ENV, "1");
        std::env::set_var(OBSERVATION_ROOT_ENV, &root.to_string_lossy().into_owned());
        std::env::set_var(OBSERVATION_PATH_ENV, &sidecar.to_string_lossy().into_owned());
        {
            let guard = CaptureSemanticsGuard::from_env();
            assert!(is_enabled());
            observe_focus("palette");
            observe_action("palette.open");
            // Write-through must already have produced the sidecar before Drop.
            let body = std::fs::read_to_string(&sidecar).expect("sidecar written through");
            let value: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");
            assert_eq!(value["source"], OBSERVATION_SOURCE);
            assert_eq!(value["focus"]["source"], OBSERVATION_SOURCE);
            drop(guard);
        }
        std::env::remove_var(OBSERVATION_ENV);
        std::env::remove_var(OBSERVATION_ROOT_ENV);
        std::env::remove_var(OBSERVATION_PATH_ENV);
        let body = std::fs::read_to_string(&sidecar).expect("guard flushed sidecar");
        let value: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");
        let names: Vec<&str> = value["actions"]
            .as_array()
            .expect("actions array")
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert!(names.contains(&"palette.open"), "actions: {names:?}");
        reset();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_semantics_sidecar_round_trip_proves_all_channels_reach_the_adapter() {
        let _guard = global_guard();
        let root = scratch_dir("roundtrip");
        std::fs::create_dir_all(&root).expect("scratch root");
        let sidecar = root.join("capture-semantics.json");
        let _ = std::fs::remove_file(&sidecar);
        reset();
        assert!(configure(
            true,
            Some(&*root.to_string_lossy()),
            Some(&*sidecar.to_string_lossy())
        ));
        // Simulate the three real handlers emitting into the channel.
        observe_focus("composer");
        observe_action("composer.submit");
        observe_hit_region(12, 4, "tab.select");
        flush();

        // The adapter reads the sidecar and accepts only a production-tagged
        // document, then consumes each channel only when marked observed.
        let data: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&sidecar).expect("sidecar"))
                .expect("valid sidecar JSON");
        assert_eq!(data["source"], OBSERVATION_SOURCE);
        let observed = &data["observed"];
        assert_eq!(observed["any"], true);
        assert_eq!(observed["focus"], true);
        assert_eq!(observed["actions"], true);
        assert_eq!(observed["hit_targets"], true);
        if observed["focus"] == true {
            assert_eq!(data["focus"]["value"], "composer");
            assert_eq!(data["focus"]["source"], OBSERVATION_SOURCE);
        }
        if observed["actions"] == true {
            assert_eq!(data["actions"][0]["name"], "composer.submit");
        }
        if observed["hit_targets"] == true {
            assert_eq!(data["hit_targets"][0]["action"], "tab.select");
        }
        reset();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn capture_semantics_real_handlers_emit_observations() {
        let _guard = global_guard();
        reset();
        assert!(configure(true, None, None));

        // Focus: the real modal focus handoff observes the shell focus target.
        let mut view = crate::native_view_dialogs::DialogView::new();
        view.set_focus_target(crate::native_modal_layer::ModalFocus::new(7));
        let snap = snapshot();
        assert_eq!(snap.focus(), Some("modal:7"));

        // Actions: a real composer submit observes the action name.
        let mut composer = crate::native_composer::Composer::new();
        composer.set_draft("hello").expect("draft set");
        assert!(composer.submit().is_ok());
        assert!(snapshot().action_names().contains(&"composer.submit"));

        // Hit regions: a real rail hit observes the painted cell and its action.
        let sessions = (0..1)
            .map(|index| crate::native_tab_rail::RailInput {
                session: crate::native_navigation::SessionRef(format!("tab-{index}")),
                title: "Session".to_owned(),
                detail: "project".to_owned(),
                flags: crate::native_tabs::TabFlags {
                    active: true,
                    busy: false,
                    needs_attention: false,
                },
                marquee_offset: 0,
                unread: false,
                spinner_frame: None,
            })
            .collect::<Vec<_>>();
        let frame = crate::native_tab_rail::RailFrame::render(&sessions, 42, 20, 0, None);
        let (target, expected_action) = frame
            .rows
            .iter()
            .find_map(|row| match &row.kind {
                crate::native_tab_rail::RailRowKind::New => Some((&row.rect, "tab.new")),
                crate::native_tab_rail::RailRowKind::Session(_) => Some((&row.rect, "tab.select")),
                _ => None,
            })
            .expect("a hitable rail row is painted");
        let hit = frame.hit(target.x, target.y);
        assert!(hit.is_some());
        assert!(snapshot().hit_targets().iter().any(|observed| {
            observed.x == target.x
                && observed.y == target.y
                && observed.action == expected_action
        }));
        reset();
    }

    #[test]
    fn capture_semantics_submit_only_records_successful_outcomes() {
        let _guard = global_guard();
        reset();
        assert!(configure(true, None, None));
        let mut composer = crate::native_composer::Composer::new();

        // An empty draft is rejected: no action is recorded.
        assert!(composer.submit().is_err());
        assert!(snapshot().action_names().is_empty());

        // An idle non-blank draft is a real send.
        composer.set_draft("first").expect("draft set");
        assert!(composer.submit().is_ok());
        assert_eq!(snapshot().action_names(), vec!["composer.submit"]);

        // Fill the busy queue to its cap with real queued submits.
        for _ in 0..crate::native_composer::BUSY_QUEUE_CAP {
            composer.set_draft("queued").expect("draft set");
            assert!(composer.submit().is_ok());
        }
        let successful = snapshot().action_names().len();
        assert_eq!(successful, 1 + crate::native_composer::BUSY_QUEUE_CAP);

        // A rejected (queue-full) submit must not be recorded as an action.
        composer.set_draft("overflow").expect("draft set");
        assert!(composer.submit().is_err());
        assert_eq!(snapshot().action_names().len(), successful);
        reset();
    }

    #[test]
    fn capture_semantics_observation_preserves_submit_outcome_variants() {
        let _guard = global_guard();
        reset();
        assert!(configure(true, None, None));
        let mut composer = crate::native_composer::Composer::new();

        // Observation is bolted on alongside the handler, so every outcome
        // branch still returns exactly what it did without the channel.
        assert!(matches!(
            composer.submit(),
            Err(crate::native_composer::ComposerError::EmptyDraft)
        ));
        composer.set_draft("first").expect("draft set");
        assert!(matches!(
            composer.submit(),
            Ok(crate::native_composer::SubmitOutcome::Sent(_))
        ));
        composer.set_draft("queued").expect("draft set");
        assert!(matches!(
            composer.submit(),
            Ok(crate::native_composer::SubmitOutcome::Queued)
        ));

        // The `Queued` submit above already occupies one of the bounded
        // queue's slots, so only the remaining slots can be filled without
        // overflowing. The overflow submit below is the rejected one.
        for _ in 0..crate::native_composer::BUSY_QUEUE_CAP - 1 {
            composer.set_draft("more").expect("draft set");
            assert!(composer.submit().is_ok());
        }
        composer.set_draft("overflow").expect("draft set");
        assert!(matches!(
            composer.submit(),
            Err(crate::native_composer::ComposerError::QueueFull {
                limit: crate::native_composer::BUSY_QUEUE_CAP
            })
        ));

        // The observation set still matches only the accepted submits: one
        // Sent plus BUSY_QUEUE_CAP Queued; the rejected overflow is excluded.
        assert_eq!(
            snapshot().action_names().len(),
            1 + crate::native_composer::BUSY_QUEUE_CAP
        );
        reset();
    }

    #[test]
    fn capture_semantics_observation_never_changes_behavior_when_disabled() {
        let _guard = global_guard();
        reset();
        // A large burst while disabled stays completely inert: no allocation
        // growth in the channel and no panic on repeated calls.
        for index in 0..2_000 {
            observe_action(&format!("a{index}"));
        }
        assert!(snapshot().is_empty());
        reset();
    }

    #[test]
    fn capture_semantics_disabling_clears_retained_observations() {
        let _guard = global_guard();
        reset();
        assert!(configure(true, None, None));
        observe_action("composer.submit");
        observe_focus("composer");
        assert_eq!(snapshot().action_names(), vec!["composer.submit"]);

        // Reconfiguring to off must drop everything retained so a later flush
        // cannot emit stale production provenance, and new events are inert.
        assert!(configure(false, None, None));
        assert!(!is_enabled());
        assert!(snapshot().is_empty());
        observe_focus("palette");
        assert!(snapshot().is_empty());
        reset();
    }

    #[test]
    fn capture_semantics_disabled_channel_never_flushes_a_sidecar() {
        let _guard = global_guard();
        let root = scratch_dir("disabled-flush");
        std::fs::create_dir_all(&root).expect("scratch root");
        let sidecar = root.join("capture.json");
        let _ = std::fs::remove_file(&sidecar);
        let root_str = root.to_string_lossy().into_owned();
        let sidecar_str = sidecar.to_string_lossy().into_owned();

        // A confined path is configured, but the flag is off. The channel must
        // be inert end to end: no observation, no sidecar from flush(), and no
        // sidecar on guard drop either.
        reset();
        assert!(configure(false, Some(&root_str), Some(&sidecar_str)));
        assert!(!is_enabled());
        observe_action("composer.submit");
        observe_focus("palette");
        flush();
        assert!(
            !sidecar.exists(),
            "a disabled channel must never create a sidecar"
        );
        {
            // The real adapter path: env flag off, but a confined path present.
            std::env::set_var(OBSERVATION_ROOT_ENV, &root_str);
            std::env::set_var(OBSERVATION_PATH_ENV, &sidecar_str);
            std::env::remove_var(OBSERVATION_ENV);
            let guard = CaptureSemanticsGuard::from_env();
            assert!(!is_enabled());
            drop(guard);
        }
        std::env::remove_var(OBSERVATION_ROOT_ENV);
        std::env::remove_var(OBSERVATION_PATH_ENV);
        assert!(
            !sidecar.exists(),
            "guard drop on a disabled channel must not create a sidecar"
        );
        reset();
        let _ = std::fs::remove_dir_all(&root);
    }
}
