#![forbid(unsafe_code)]
//! Opt-in, bounded semantic observations for the UI-parity capture channel.
//!
//! The ordinary native input path does not depend on this module.  When
//! `OPENCODE_RK_UI_SEMANTICS=1` is present, the live loop records a compact
//! observation after each decoded input event.  Observations deliberately carry
//! facts (focus, bounded byte counts, cursor positions and selection/edit
//! state), never the text that produced those facts.  The journal adapter turns
//! these records into the optional `semantic_actions` member of a parity
//! capture.

use std::collections::VecDeque;

use serde_json::{json, Value};

use super::native_input_decoder::InputEvent;

/// Environment switch for the semantic channel.  It is intentionally opt-in:
/// normal terminal input and the normal capture protocol do not allocate or
/// emit semantic observations.
pub(crate) const SEMANTIC_ENV: &str = "OPENCODE_RK_UI_SEMANTICS";
const DEFAULT_CAPACITY: usize = 128;
const MAX_TEXT_BYTES: usize = 32 * 1024;

/// A bounded FIFO used by the observation channel and by its tests.  Eviction
/// is an explicit data-loss event: every successful eviction `pop_front`
/// increments `dropped`, including repeated pressure after the queue has
/// reached its cap. Consumer drains use the separate public `pop_front` path
/// and do not count as loss.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoundedChannel<T> {
    queue: VecDeque<T>,
    capacity: usize,
    dropped: u64,
}

impl<T> BoundedChannel<T> {
    #[must_use]
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            capacity: capacity.max(1),
            dropped: 0,
        }
    }

    pub(crate) fn push(&mut self, value: T) {
        if self.queue.len() >= self.capacity {
            // This is the only `pop_front` which represents loss from the
            // observation channel.  Keep the accounting next to the
            // eviction, rather than in the consumer-facing `pop_front`, so
            // draining a retained record is never reported as a dropped
            // observation.  In particular, do not use a `len == capacity`
            // transition here: every subsequent push under pressure evicts
            // another record and must advance the cumulative count too.
            let _ = self.evict_front();
        }
        self.queue.push_back(value);
    }

    /// Evict the oldest retained value and account for that loss.
    ///
    /// Keeping this operation separate from [`Self::pop_front`] is
    /// intentional: the latter is the consumer/drain operation and must not
    /// make a successfully delivered observation look dropped.  Every
    /// successful eviction, including repeated evictions while the queue is
    /// under sustained pressure, advances the cumulative counter.
    fn evict_front(&mut self) -> Option<T> {
        let value = self.queue.pop_front();
        if value.is_some() {
            self.dropped = self.dropped.saturating_add(1);
        }
        value
    }

    pub(crate) fn pop_front(&mut self) -> Option<T> {
        self.queue.pop_front()
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.queue.len()
    }

    #[must_use]
    pub(crate) fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

/// A redacted prompt editor fact.  `cursor` is a UTF-8 byte offset and
/// `cursor_chars` is included because the form model naturally exposes a
/// scalar cursor.  Both are bounded and neither field contains text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PromptFingerprint {
    pub bytes: usize,
    pub cursor: usize,
    pub cursor_chars: usize,
}

/// Redacted form facts.  `input_bytes`/`editor_bytes` are lengths only;
/// `selected`, `tab`, `editing`, and `error_bytes` describe the observable
/// form state without retaining user-entered values or validation messages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FormFingerprint {
    pub selected: usize,
    pub tab: usize,
    pub editing: bool,
    pub cursor: usize,
    pub cursor_chars: usize,
    pub input_bytes: usize,
    pub editor_bytes: usize,
    pub error_bytes: usize,
    /// Redacted answer facts for the focused field.  A multi-select toggle can
    /// change the real form without changing its highlighted row or editor;
    /// counts/byte totals make that mutation observable without retaining a
    /// choice value.
    pub selected_value_count: usize,
    pub selected_value_bytes: usize,
}

/// Portable state facts compared by semantic action classification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SemanticFingerprint {
    pub focus_target: String,
    pub dialog_kind: Option<String>,
    pub dialog_prompt: Option<PromptFingerprint>,
    pub form: Option<FormFingerprint>,
    pub composer_bytes: usize,
    pub composer_cursor: usize,
}

impl SemanticFingerprint {
    /// Return a JSON object containing both the structured facts and the flat
    /// names used by capture consumers.  The flat names are intentionally
    /// redundant: they make a capture useful to small, schema-tolerant tools
    /// without making those tools understand the Rust structs.
    #[must_use]
    pub(crate) fn to_json(&self) -> Value {
        let prompt = self.dialog_prompt.as_ref().map(|prompt| {
            json!({
                "bytes": prompt.bytes,
                "cursor": prompt.cursor,
                "cursor_chars": prompt.cursor_chars,
            })
        });
        let form = self.form.as_ref().map(|form| {
            json!({
                "selected": form.selected,
                "tab": form.tab,
                "editing": form.editing,
                "cursor": form.cursor,
                "cursor_chars": form.cursor_chars,
                "input_bytes": form.input_bytes,
                "editor_bytes": form.editor_bytes,
                "error_bytes": form.error_bytes,
                "selected_value_count": form.selected_value_count,
                "selected_value_bytes": form.selected_value_bytes,
            })
        });
        json!({
            "focus_target": self.focus_target,
            "actual_focus_target": self.focus_target,
            "dialog_kind": self.dialog_kind,
            "dialog_prompt": prompt,
            "dialog_prompt_bytes": self.dialog_prompt.as_ref().map(|value| value.bytes),
            "dialog_prompt_cursor": self.dialog_prompt.as_ref().map(|value| value.cursor),
            "dialog_prompt_cursor_chars": self.dialog_prompt.as_ref().map(|value| value.cursor_chars),
            "form": form,
            "form_selected": self.form.as_ref().map(|value| value.selected),
            "form_tab": self.form.as_ref().map(|value| value.tab),
            "form_editing": self.form.as_ref().map(|value| value.editing),
            "form_cursor": self.form.as_ref().map(|value| value.cursor),
            "form_cursor_chars": self.form.as_ref().map(|value| value.cursor_chars),
            "form_input_bytes": self.form.as_ref().map(|value| value.input_bytes),
            "form_editor_bytes": self.form.as_ref().map(|value| value.editor_bytes),
            "form_error_bytes": self.form.as_ref().map(|value| value.error_bytes),
            "form_selected_value_count": self.form.as_ref().map(|value| value.selected_value_count),
            "form_selected_value_bytes": self.form.as_ref().map(|value| value.selected_value_bytes),
            "composer_bytes": self.composer_bytes,
            "composer_cursor": self.composer_cursor,
        })
    }
}

/// Input facts retained until the following loop turn, when the post-dispatch
/// fingerprint can be sampled.  Text is represented only by its byte count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SemanticInput {
    pub kind: &'static str,
    pub key: Option<String>,
    pub text_bytes: Option<usize>,
    pub x: Option<u16>,
    pub y: Option<u16>,
}

impl SemanticInput {
    #[must_use]
    pub(crate) fn from_event(event: &InputEvent) -> Self {
        match event {
            InputEvent::Byte(byte) => Self {
                kind: if *byte < 0x20 || *byte == 0x7f { "control" } else { "text" },
                key: Some(format!("byte:{byte}")),
                text_bytes: (*byte >= 0x20 && *byte != 0x7f).then_some(1),
                x: None,
                y: None,
            },
            InputEvent::Paste(text) => Self {
                kind: "paste",
                key: None,
                text_bytes: Some(text.len().min(MAX_TEXT_BYTES)),
                x: None,
                y: None,
            },
            InputEvent::Mouse { x, y, kind, modifiers } => Self {
                kind: "mouse",
                key: Some(format!("mouse:{kind}:{modifiers}")),
                text_bytes: None,
                x: Some(*x),
                y: Some(*y),
            },
            InputEvent::ArrowUp => Self::named("up"),
            InputEvent::ArrowDown => Self::named("down"),
            InputEvent::ArrowLeft => Self::named("left"),
            InputEvent::ArrowRight => Self::named("right"),
            InputEvent::PageUp => Self::named("page-up"),
            InputEvent::PageDown => Self::named("page-down"),
            InputEvent::Home => Self::named("home"),
            InputEvent::End => Self::named("end"),
            InputEvent::AltArrowUp => Self::named("alt-up"),
            InputEvent::AltArrowDown => Self::named("alt-down"),
            InputEvent::AltShiftArrowUp => Self::named("alt-shift-up"),
            InputEvent::AltShiftArrowDown => Self::named("alt-shift-down"),
            InputEvent::TabNext => Self::named("tab-next"),
            InputEvent::TabPrevious => Self::named("tab-previous"),
            InputEvent::AgentCycle => Self::named("agent-cycle"),
            InputEvent::TabSlot(index) => Self::named_owned(format!("tab-slot:{index}")),
            InputEvent::TabReopen => Self::named("tab-reopen"),
            InputEvent::ShiftEnter => Self::named("shift-enter"),
            InputEvent::CtrlJ => Self::named("ctrl-j"),
            InputEvent::AltEnter => Self::named("alt-enter"),
            InputEvent::Escape => Self::named("escape"),
            InputEvent::FocusGained => Self::named("focus-gained"),
            InputEvent::FocusLost => Self::named("focus-lost"),
            InputEvent::OscColorReply { index, .. } => Self::named_owned(format!("palette-reply:{index}")),
        }
    }

    fn named(name: &'static str) -> Self {
        Self { kind: name, key: Some(name.to_owned()), text_bytes: None, x: None, y: None }
    }

    fn named_owned(name: String) -> Self {
        // Owned names are used only for the bounded diagnostic key.  The
        // classification kind remains the stable family name.
        Self { kind: "key", key: Some(name), text_bytes: None, x: None, y: None }
    }

    #[must_use]
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "kind": self.kind,
            "key": self.key,
            "text_bytes": self.text_bytes,
            "text_redacted": self.text_bytes.is_some(),
            "x": self.x,
            "y": self.y,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SemanticRecord {
    sequence: u64,
    input: SemanticInput,
    classification: String,
    fingerprint: SemanticFingerprint,
    dropped: u64,
}

impl SemanticRecord {
    #[must_use]
    fn to_json(&self) -> Value {
        let classification = self.classification.as_str();
        json!({
            "seq": self.sequence,
            "sequence": self.sequence,
            "kind": self.input.kind,
            "key": self.input.key,
            "action": classification,
            "classification": classification,
            "applied": classification != "input.unobserved",
            "text_bytes": self.input.text_bytes,
            "text_redacted": self.input.text_bytes.is_some(),
            "input": self.input.to_json(),
            "fingerprint": self.fingerprint.to_json(),
            "focus_target": self.fingerprint.focus_target,
            "dropped": self.dropped,
        })
    }
}

/// Process-local semantic observer. It does nothing unless explicitly
/// enabled, and its retained records are bounded independently of the debug
/// journal's file cap.
#[derive(Debug)]
pub(crate) struct SemanticObserver {
    enabled: bool,
    records: BoundedChannel<SemanticRecord>,
    sequence: u64,
    previous: Option<SemanticFingerprint>,
}

impl SemanticObserver {
    #[must_use]
    pub(crate) fn from_environment() -> Self {
        let enabled = std::env::var(SEMANTIC_ENV)
            .ok()
            .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes"));
        Self::new(enabled, DEFAULT_CAPACITY)
    }

    #[must_use]
    pub(crate) fn new(enabled: bool, capacity: usize) -> Self {
        Self { enabled, records: BoundedChannel::new(capacity), sequence: 0, previous: None }
    }

    #[must_use]
    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn observe(&mut self, input: SemanticInput, fingerprint: SemanticFingerprint) {
        if !self.enabled { return; }
        self.sequence = self.sequence.saturating_add(1);
        let classification = classify(self.previous.as_ref(), &input, &fingerprint);
        self.previous = Some(fingerprint.clone());
        self.records.push(SemanticRecord {
            sequence: self.sequence,
            input,
            classification,
            fingerprint,
            // The cumulative loss count is assigned after push, because the
            // current action may itself evict the oldest retained record.
            dropped: self.records.dropped(),
        });
        let dropped = self.records.dropped();
        if let Some(record) = self.records.queue.back_mut() {
            record.dropped = dropped;
        }
    }

    /// Emit one journal event per observed input. The event contains no raw
    /// prompt/form text; the Python PTY adapter collects these events into the
    /// optional screen `semantic_actions` array.
    pub(crate) fn flush_to_journal(&mut self) {
        if !self.enabled { return; }
        while let Some(record) = self.records.pop_front() {
            crate::native_debug::event("ui.semantic", record.to_json());
        }
    }
}

fn classify(
    previous: Option<&SemanticFingerprint>,
    input: &SemanticInput,
    current: &SemanticFingerprint,
) -> String {
    if matches!(input.kind, "focus-gained" | "focus-lost") {
        return "focus.changed".to_owned();
    }
    if let Some(previous) = previous {
        let same_prompt_surface = previous.dialog_kind == current.dialog_kind
            && previous.dialog_prompt.is_some()
            && current.dialog_prompt.is_some();
        let same_form_surface = previous.dialog_kind == current.dialog_kind
            && previous.form.is_some()
            && current.form.is_some();
        // Opening or closing a dialog is a focus/lifecycle transition, not an
        // edit.  Compare editor facts only while the same dialog surface is
        // present on both sides; otherwise an Enter/Escape that closes a
        // prompt must not be misreported as a prompt mutation.
        if same_prompt_surface && previous.dialog_prompt != current.dialog_prompt {
            return "dialog.prompt.edit".to_owned();
        }
        // Tab can move a real form from its editor to a choice/review surface.
        // Preserve the post-dispatch focus fact for that transition rather
        // than treating the changed form model as a text edit.
        if previous.focus_target != current.focus_target {
            return "focus.changed".to_owned();
        }
        if same_form_surface
            && previous.form.as_ref().map(|form| (form.selected, form.tab))
                != current.form.as_ref().map(|form| (form.selected, form.tab))
        {
            return "form.select".to_owned();
        }
        if same_form_surface
            && previous.form.as_ref().map(|form| {
                (form.selected_value_count, form.selected_value_bytes)
            }) != current.form.as_ref().map(|form| {
                (form.selected_value_count, form.selected_value_bytes)
            })
            && previous.form.as_ref().is_some_and(|form| !form.editing)
            && current.form.as_ref().is_some_and(|form| !form.editing)
        {
            return "form.select".to_owned();
        }
        if same_form_surface && previous.form != current.form {
            return if current.form.as_ref().is_some_and(|form| form.error_bytes > previous.form.as_ref().map_or(0, |old| old.error_bytes)) {
                "form.validation".to_owned()
            } else {
                "form.edit".to_owned()
            };
        }
        // A modal can be opened by a background poll between two input
        // events.  The first key after that opening therefore compares a
        // composer fingerprint with a dialog fingerprint.  Prefer a real
        // post-dispatch edit/selection fact in that case; otherwise the
        // generic focus transition would hide the mutation as
        // `input.unobserved` (or report only focus.changed).
        if !same_prompt_surface && !same_form_surface {
            if let Some(action) = classify_current_dialog_mutation(input, current) {
                return action;
            }
        }
        if previous.focus_target != current.focus_target {
            return "focus.changed".to_owned();
        }
        if previous.composer_bytes != current.composer_bytes || previous.composer_cursor != current.composer_cursor {
            return "composer.edit".to_owned();
        }
    } else if let Some(action) = classify_current_dialog_input(input, current) {
        return action;
    } else if current.form.is_some() {
        // Preserve the initial form observation when there is no prior
        // fingerprint at all.  With a prior shell fingerprint, the same
        // non-mutating event must still be allowed to report focus.changed
        // above rather than being mislabeled as a form edit/selection.
        return "form.observe".to_owned();
    }
    "input.unobserved".to_owned()
}

/// Classify a mutation from the post-dispatch facts alone.  This is used for
/// the first event after a dialog/form appears, before there is a same-surface
/// `previous` fingerprint to diff against.
fn classify_current_dialog_input(
    input: &SemanticInput,
    current: &SemanticFingerprint,
) -> Option<String> {
    if current.dialog_prompt.is_some() && prompt_edit_input(input) {
        return Some("dialog.prompt.edit".to_owned());
    }
    let form = current.form.as_ref()?;
    // Validation is a form mutation too, but Enter on the review tab is not a
    // selection change.  Check the redacted error fact before the generic
    // non-editor key family so the first validation attempt after a form is
    // opened is classified accurately as well.
    if form.error_bytes > 0 && form_submit_input(input) {
        return Some("form.validation".to_owned());
    }
    if form_selection_input(input, current) {
        return Some("form.select".to_owned());
    }
    if current.focus_target == "dialog.form.editor" && form_edit_input(input) {
        return Some("form.edit".to_owned());
    }
    None
}

/// Same-surface mutation classification used when a previous fingerprint is
/// available but does not belong to the currently visible dialog.  It never
/// emits the generic `form.observe` lifecycle label, which keeps focus changes
/// classified by the actual focus target below.
fn classify_current_dialog_mutation(
    input: &SemanticInput,
    current: &SemanticFingerprint,
) -> Option<String> {
    if current.dialog_prompt.is_some() && prompt_edit_input(input) {
        return Some("dialog.prompt.edit".to_owned());
    }
    if current.form.is_some() {
        if current.form.as_ref().is_some_and(|form| form.error_bytes > 0)
            && form_submit_input(input)
        {
            return Some("form.validation".to_owned());
        }
        if form_selection_input(input, current) {
            return Some("form.select".to_owned());
        }
        if current.focus_target == "dialog.form.editor" && form_edit_input(input) {
            return Some("form.edit".to_owned());
        }
    }
    None
}

fn form_submit_input(input: &SemanticInput) -> bool {
    matches!(
        input.key.as_deref(),
        Some("byte:9") | Some("byte:10") | Some("byte:13")
    ) || matches!(input.key.as_deref(), Some("ctrl-j") | Some("tab-next") | Some("tab-previous"))
}

fn form_edit_input(input: &SemanticInput) -> bool {
    input.text_bytes.is_some()
        || matches!(input.kind, "left" | "right" | "home" | "end")
        || matches!(
            input.key.as_deref(),
            Some("backspace")
                | Some("delete")
                | Some("byte:3")
                | Some("byte:8")
                | Some("byte:127")
        )
}

/// A prompt can be edited by a printable/paste event, by deleting its
/// existing value, or by clearing a non-empty rejection reason with Ctrl-C.
/// The latter two have no text payload, so relying only on `text_bytes` loses
/// the first real edit when the observer has not yet sampled the dialog's
/// opening frame.
fn prompt_edit_input(input: &SemanticInput) -> bool {
    input.text_bytes.is_some()
        || matches!(
            input.key.as_deref(),
            Some("backspace")
                | Some("delete")
                | Some("byte:3")
                | Some("byte:8")
                | Some("byte:127")
        )
}

fn input_byte(input: &SemanticInput) -> Option<u8> {
    input
        .key
        .as_deref()
        .and_then(|key| key.strip_prefix("byte:"))
        .and_then(|byte| byte.parse().ok())
}

/// Whether the already-rendered form says that the event changed a choice or
/// answer selection rather than editing its text field.  This is deliberately
/// based on the real focus target and bounded key facts, not on the form
/// option's value.  Option labels/answers remain redacted even when two
/// same-length values are toggled.
fn form_selection_input(input: &SemanticInput, current: &SemanticFingerprint) -> bool {
    if current.form.is_none() {
        return false;
    }
    if current.focus_target != "dialog.form" {
        return false;
    }
    if matches!(
        input.kind,
        "up" | "down" | "left" | "right" | "page-up" | "page-down" | "mouse"
    ) {
        return true;
    }
    if matches!(input.key.as_deref(), Some("space") | Some("tab-next") | Some("tab-previous")) {
        return true;
    }
    match input_byte(input) {
        // Digits choose a visible option; tab/return/space drive the
        // non-editor form keymap.  A textual field never reaches this branch
        // because its post-dispatch focus target is dialog.form.editor.
        Some(b'0'..=b'9') | Some(9 | 10 | 13 | 32) => true,
        _ => false,
    }
}

/// Derive a redacted fingerprint from the real live view. This function is
/// intentionally kept at the integration boundary so tests and the live loop
/// use the same dialog/form model and the same focus owner.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fingerprint(
    view: &crate::native_view::NativeView,
    draft: &str,
    draft_cursor: usize,
    prompt_focus: &crate::native_composer::PromptFocus,
    page_open: bool,
    help_open: bool,
    setup_open: bool,
) -> SemanticFingerprint {
    let dialog_kind = view.dialogs.open_kind().map(|kind| format!("{kind:?}").to_ascii_lowercase());
    let dialog_prompt = view.dialogs.prompt_value().map(|value| {
        // PromptState currently appends at the end. Read the real editor
        // cursor and then derive its scalar position within the same bounded
        // observation budget; do not retain the prompt text in the envelope.
        let requested_cursor = view.dialogs.prompt_cursor().unwrap_or(value.len());
        let (cursor, cursor_chars) = bounded_cursor_bytes(value, requested_cursor);
        PromptFingerprint {
            bytes: bounded_bytes(value),
            cursor,
            cursor_chars,
        }
    });
    let form = view.dialogs.form().map(|form| {
        // FormPrompt stores its cursor in Unicode scalar positions while the
        // semantic envelope deliberately reports both scalar and UTF-8-byte
        // positions. Ask the model for bounded facts rather than cloning its
        // display string: an opt-in metadata probe must not allocate an
        // unbounded editor value merely to report lengths.
        let (input_bytes, editor_bytes, cursor, cursor_chars) = form.editor_facts(MAX_TEXT_BYTES);
        let (selected_value_count, selected_value_bytes) = form
            .answer_field()
            .and_then(|field| form.answer(&field.key))
            .map_or((0, 0), redacted_selected_value_facts);
        FormFingerprint {
            // These are indexes into caller-provided form state.  Keep the
            // semantic envelope bounded even if a malformed/hostile form
            // contains more rows than the text observation budget.
            selected: form.selected().min(MAX_TEXT_BYTES),
            tab: form.tab().min(MAX_TEXT_BYTES),
            editing: form.editing(),
            cursor: cursor.min(MAX_TEXT_BYTES),
            cursor_chars: cursor_chars.min(MAX_TEXT_BYTES),
            input_bytes: input_bytes.min(MAX_TEXT_BYTES),
            editor_bytes,
            error_bytes: form.error().len().min(MAX_TEXT_BYTES),
            selected_value_count,
            selected_value_bytes,
        }
    });
    let focus_target = if let Some(kind) = dialog_kind.as_deref() {
        if kind == "form" && view.dialogs.form().is_some_and(|form| form.editor_focused()) {
            "dialog.form.editor".to_owned()
        } else if kind == "prompt" {
            "dialog.prompt.editor".to_owned()
        } else {
            format!("dialog.{kind}")
        }
    } else if setup_open {
        "dialog.setup".to_owned()
    } else if help_open {
        "overlay.help".to_owned()
    } else if page_open {
        "page".to_owned()
    } else if !view.rail_interactive() {
        "pane.right".to_owned()
    } else if matches!(prompt_focus.target(), crate::native_composer::FocusTarget::Prompt) {
        "composer".to_owned()
    } else {
        "none".to_owned()
    };
    SemanticFingerprint {
        focus_target,
        dialog_kind,
        dialog_prompt,
        form,
        composer_bytes: draft.len().min(MAX_TEXT_BYTES),
        composer_cursor: draft_cursor.min(draft.len()).min(MAX_TEXT_BYTES),
    }
}

/// Return a bounded `(UTF-8 byte offset, Unicode scalar offset)` pair from the
/// editor's byte cursor. Cursor offsets stay on valid scalar boundaries even
/// when the byte budget cuts a larger value.
fn bounded_cursor_bytes(text: &str, requested_bytes: usize) -> (usize, usize) {
    let mut bytes = 0usize;
    let mut chars = 0usize;
    for character in text.chars() {
        let width = character.len_utf8();
        if bytes.saturating_add(width) > requested_bytes
            || bytes.saturating_add(width) > MAX_TEXT_BYTES
        {
            break;
        }
        bytes += width;
        chars += 1;
    }
    (bytes, chars)
}

fn bounded_bytes(text: &str) -> usize {
    // A byte count is not an offset into the string, so it may end in the
    // middle of a scalar when the budget cuts a wide UTF-8 value.  Counting
    // the bounded byte length directly preserves the useful fact that the
    // value exceeded the observation budget without retaining or exposing any
    // part of that value. Cursor offsets use `bounded_cursor_bytes` below and are
    // kept on valid UTF-8 boundaries separately.
    text.len().min(MAX_TEXT_BYTES)
}

/// Project an answer value into bounded facts without retaining the answer.
///
/// A form can contain a multi-select list whose values came from an external
/// request.  The semantic channel must not scan an unbounded list merely to
/// report two lengths, so both the number of counted entries and the total
/// byte sum stop at [`MAX_TEXT_BYTES`].  The cap is intentionally shared with
/// the other redacted text facts and is not a product limit on form answers.
fn redacted_selected_value_facts(
    value: &crate::native_view_dialogs::form_overlay::FormValue,
) -> (usize, usize) {
    match value {
        crate::native_view_dialogs::form_overlay::FormValue::Text(text) => {
            // The presence of a text answer is a selection fact even when its
            // value is currently empty (validation may reject it later).  Do
            // not use the byte count as the presence bit: an empty answer is
            // still different from no answer, while the value itself remains
            // fully redacted.
            (1, text.len().min(MAX_TEXT_BYTES))
        }
        crate::native_view_dialogs::form_overlay::FormValue::Number(_)
        | crate::native_view_dialogs::form_overlay::FormValue::Bool(_) => (1, 0),
        crate::native_view_dialogs::form_overlay::FormValue::List(items) => {
            let mut count = 0usize;
            let mut bytes = 0usize;
            for item in items.iter().take(MAX_TEXT_BYTES) {
                count += 1;
                bytes = bytes.saturating_add(item.len()).min(MAX_TEXT_BYTES);
            }
            (count, bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_channel_counts_every_front_eviction_under_pressure() {
        let mut channel = BoundedChannel::new(2);
        channel.push(1);
        channel.push(2);
        channel.push(3);
        assert_eq!(channel.dropped(), 1, "the first pressure push evicts one fact");
        channel.push(4);
        assert_eq!(channel.dropped(), 2, "the second pressure push evicts another fact");
        channel.push(5);
        assert_eq!(channel.capacity(), 2);
        assert_eq!(channel.len(), 2);
        assert_eq!(channel.dropped(), 3);
        // Consumer drains are not evictions and therefore do not increase the
        // loss counter after the queue has been pressured.
        assert_eq!(channel.pop_front(), Some(4));
        assert_eq!(channel.dropped(), 3);
        assert_eq!(channel.pop_front(), Some(5));
        assert_eq!(channel.dropped(), 3);
        assert!(channel.is_empty());
    }

    #[test]
    fn bounded_channel_clamps_zero_capacity_without_losing_the_newest_fact() {
        let mut channel = BoundedChannel::new(0);
        channel.push("first");
        channel.push("second");
        assert_eq!(channel.capacity(), 1);
        assert_eq!(channel.dropped(), 1);
        assert_eq!(channel.pop_front(), Some("second"));
    }

    #[test]
    fn bounded_channel_counts_evictions_after_a_consumer_drain_and_refill() {
        let mut channel = BoundedChannel::new(2);
        channel.push(1);
        channel.push(2);
        assert_eq!(channel.pop_front(), Some(1));
        assert_eq!(channel.dropped(), 0, "draining a retained item is not loss");

        // The first refill has room. The following push evicts exactly one
        // retained item, even though the queue was drained between pressure
        // episodes.
        channel.push(3);
        channel.push(4);
        assert_eq!(channel.dropped(), 1);
        assert_eq!(channel.pop_front(), Some(3));
        channel.push(5);
        channel.push(6);
        assert_eq!(channel.dropped(), 2);
        assert_eq!(channel.len(), 2);
        assert_eq!(channel.pop_front(), Some(5));
        assert_eq!(channel.pop_front(), Some(6));
        assert_eq!(channel.dropped(), 2);
    }

    #[test]
    fn focus_and_action_pressure_remain_bounded_and_accounted() {
        let mut observer = SemanticObserver::new(true, 3);
        let focus = SemanticFingerprint { focus_target: "dialog.form.editor".to_owned(), ..SemanticFingerprint::default() };
        for index in 0usize..10 {
            observer.observe(
                SemanticInput { kind: "text", key: Some(format!("byte:{index}")), text_bytes: Some(1), x: None, y: None },
                focus.clone(),
            );
            assert_eq!(
                observer.records.queue.back().map(|record| record.dropped),
                Some(index.saturating_sub(2) as u64),
                "each pressure action carries the cumulative evictions through its own record",
            );
        }
        assert_eq!(observer.records.len(), 3);
        assert_eq!(observer.records.dropped(), 7);
        assert_eq!(observer.records.queue.front().map(|record| record.sequence), Some(8));
        assert_eq!(
            observer.records.queue.back().map(|record| record.fingerprint.focus_target.as_str()),
            Some("dialog.form.editor"),
            "pressure must retain the actual focus target on the retained records",
        );
        assert_eq!(
            observer.records.queue.back().map(|record| record.dropped),
            Some(7),
            "the action which evicts the seventh record reports that eviction",
        );
        let action = observer.records.queue.back().expect("retained action").to_json();
        assert_eq!(action["action"], "input.unobserved");
        assert_eq!(action["focus_target"], "dialog.form.editor");
        assert_eq!(action["dropped"], 7);
    }

    #[test]
    fn focus_actions_remain_classified_while_pressure_evicts_old_records() {
        let mut observer = SemanticObserver::new(true, 2);
        let composer = SemanticFingerprint {
            focus_target: "composer".to_owned(),
            ..SemanticFingerprint::default()
        };
        let dialog = SemanticFingerprint {
            focus_target: "dialog.prompt.editor".to_owned(),
            dialog_kind: Some("prompt".to_owned()),
            dialog_prompt: Some(PromptFingerprint {
                bytes: 1,
                cursor: 1,
                cursor_chars: 1,
            }),
            ..SemanticFingerprint::default()
        };

        observer.observe(SemanticInput::named("initial"), composer.clone());
        for index in 0..8usize {
            let fingerprint = if index % 2 == 0 {
                dialog.clone()
            } else {
                composer.clone()
            };
            observer.observe(SemanticInput::named("focus-step"), fingerprint.clone());
            let record = observer.records.queue.back().expect("pressure keeps newest action");
            assert_eq!(record.classification, "focus.changed");
            assert_eq!(record.fingerprint.focus_target, fingerprint.focus_target);
            assert_eq!(record.dropped, index as u64);
        }
        assert_eq!(observer.records.len(), 2);
        assert_eq!(observer.records.dropped(), 7);
        assert_eq!(
            observer.records.queue.front().map(|record| record.fingerprint.focus_target.as_str()),
            Some("dialog.prompt.editor")
        );
        assert_eq!(
            observer.records.queue.back().map(|record| record.fingerprint.focus_target.as_str()),
            Some("composer")
        );
    }

    #[test]
    fn prompt_and_form_mutations_are_classified_without_retaining_text() {
        let prompt_before = SemanticFingerprint {
            focus_target: "dialog.prompt.editor".to_owned(),
            dialog_kind: Some("prompt".to_owned()),
            dialog_prompt: Some(PromptFingerprint { bytes: 3, cursor: 3, cursor_chars: 3 }),
            ..SemanticFingerprint::default()
        };
        let prompt_after = SemanticFingerprint {
            dialog_prompt: Some(PromptFingerprint { bytes: 4, cursor: 4, cursor_chars: 4 }),
            ..prompt_before.clone()
        };
        let input = SemanticInput { kind: "text", key: Some("byte:120".to_owned()), text_bytes: Some(1), x: None, y: None };
        assert_eq!(classify(Some(&prompt_before), &input, &prompt_after), "dialog.prompt.edit");

        let form_before = SemanticFingerprint {
            focus_target: "dialog.form.editor".to_owned(),
            dialog_kind: Some("form".to_owned()),
            form: Some(FormFingerprint { selected: 0, editing: true, cursor: 2, cursor_chars: 2, input_bytes: 2, editor_bytes: 2, ..FormFingerprint::default() }),
            ..SemanticFingerprint::default()
        };
        let form_after = SemanticFingerprint {
            form: Some(FormFingerprint { selected: 0, editing: true, cursor: 3, cursor_chars: 3, input_bytes: 3, editor_bytes: 3, ..FormFingerprint::default() }),
            ..form_before.clone()
        };
        let mut observer = SemanticObserver::new(true, 8);
        observer.observe(input, form_after.clone());
        assert_eq!(classify(Some(&form_before), &SemanticInput::named("text"), &form_after), "form.edit");
        let json = observer.records.queue.front().unwrap().to_json().to_string();
        assert!(!json.contains("raw"));
        assert!(!json.contains("secret"));
        assert!(json.contains("text_bytes"));
    }

    #[test]
    fn dialog_lifecycle_is_not_mistaken_for_an_editor_mutation() {
        let prompt = SemanticFingerprint {
            focus_target: "dialog.prompt.editor".to_owned(),
            dialog_kind: Some("prompt".to_owned()),
            dialog_prompt: Some(PromptFingerprint {
                bytes: 4,
                cursor: 4,
                cursor_chars: 4,
            }),
            ..SemanticFingerprint::default()
        };
        let closed = SemanticFingerprint::default();
        let input = SemanticInput::named("escape");
        assert_eq!(
            classify(Some(&prompt), &input, &closed),
            "focus.changed",
            "closing a prompt changes lifecycle/focus, not its text"
        );
    }

    #[test]
    fn real_prompt_edit_updates_bounded_prompt_fingerprint_and_focus() {
        let mut view = crate::native_view::NativeView::new(80, 24);
        view.dialogs
            .open_prompt("rename", "session", "Rename", "é", None)
            .expect("real prompt opens");
        let focus = crate::native_composer::PromptFocus::new();
        let before = fingerprint(&view, "", 0, &focus, false, false, false);
        assert_eq!(before.focus_target, "dialog.prompt.editor");
        assert_eq!(before.dialog_prompt.as_ref().map(|prompt| prompt.bytes), Some(2));
        assert_eq!(before.dialog_prompt.as_ref().map(|prompt| prompt.cursor), Some(2));
        assert_eq!(before.dialog_prompt.as_ref().map(|prompt| prompt.cursor_chars), Some(1));

        assert!(view.dialogs.prompt_push('界'));
        let after = fingerprint(&view, "", 0, &focus, false, false, false);
        let input = SemanticInput {
            kind: "text",
            key: Some("byte:utf8".to_owned()),
            text_bytes: Some('界'.len_utf8()),
            x: None,
            y: None,
        };
        assert_eq!(classify(Some(&before), &input, &after), "dialog.prompt.edit");
        assert_eq!(after.dialog_prompt.as_ref().map(|prompt| prompt.bytes), Some(5));
        assert_eq!(after.dialog_prompt.as_ref().map(|prompt| prompt.cursor), Some(5));
        assert_eq!(after.dialog_prompt.as_ref().map(|prompt| prompt.cursor_chars), Some(2));
        let serialized = after.to_json().to_string();
        assert!(!serialized.contains("é"), "prompt text must never enter the fingerprint");
        assert!(!serialized.contains("界"), "prompt text must never enter the fingerprint");
        assert!(serialized.contains("dialog_prompt_bytes"));
        assert!(serialized.contains("dialog_prompt_cursor"));

        // Exercise the observer itself with the real view snapshots.  A
        // direct classifier assertion alone would not prove that the live
        // record envelope carries the redacted editor facts.
        let mut observer = SemanticObserver::new(true, 4);
        observer.observe(SemanticInput::named("dialog-open"), before);
        observer.observe(
            input,
            after.clone(),
        );
        let record = observer.records.queue.back().expect("real edit record");
        assert_eq!(record.classification, "dialog.prompt.edit");
        assert_eq!(record.fingerprint.dialog_prompt.as_ref().map(|prompt| prompt.bytes), Some(5));
        assert_eq!(record.fingerprint.dialog_prompt.as_ref().map(|prompt| prompt.cursor), Some(5));

        // Backspace is another real prompt mutation. It must remain a
        // redacted edit rather than falling back to input.unobserved.
        let before_delete = after;
        assert!(view.dialogs.prompt_backspace());
        let after_delete = fingerprint(&view, "", 0, &focus, false, false, false);
        assert_eq!(after_delete.dialog_prompt.as_ref().map(|prompt| prompt.bytes), Some(2));
        assert_eq!(
            classify(
                Some(&before_delete),
                &SemanticInput::named("backspace"),
                &after_delete,
            ),
            "dialog.prompt.edit"
        );
    }

    #[test]
    fn real_prompt_clear_without_a_prior_snapshot_is_classified_as_edit() {
        let mut view = crate::native_view::NativeView::new(80, 24);
        view.dialogs
            .open_prompt("reject", "session", "Reason", "sensitive reason", None)
            .expect("real prompt opens");
        assert!(view.dialogs.prompt_clear());
        let after = fingerprint(
            &view,
            "",
            0,
            &crate::native_composer::PromptFocus::new(),
            false,
            false,
            false,
        );
        let input = SemanticInput {
            kind: "control",
            key: Some("byte:3".to_owned()),
            text_bytes: None,
            x: None,
            y: None,
        };
        assert_eq!(after.focus_target, "dialog.prompt.editor");
        assert_eq!(after.dialog_prompt.as_ref().map(|prompt| prompt.bytes), Some(0));
        assert_eq!(after.dialog_prompt.as_ref().map(|prompt| prompt.cursor), Some(0));
        assert_eq!(after.dialog_prompt.as_ref().map(|prompt| prompt.cursor_chars), Some(0));
        assert_eq!(
            classify(None, &input, &after),
            "dialog.prompt.edit",
            "Ctrl-C clears a real prompt even when opening was not observed",
        );
        let serialized = after.to_json().to_string();
        assert!(!serialized.contains("sensitive reason"));
        assert!(serialized.contains("dialog_prompt_bytes"));
    }

    #[test]
    fn first_real_dialog_mutations_are_classified_without_a_prior_snapshot() {
        // A prompt or form can be opened by a background poll between two
        // input events.  In that case the semantic observer has no pre-open
        // fingerprint, but the first real edit still has to be observable.
        let mut prompt_view = crate::native_view::NativeView::new(80, 24);
        prompt_view
            .dialogs
            .open_prompt("rename", "session", "Rename", "é", None)
            .expect("real prompt opens");
        assert!(prompt_view.dialogs.prompt_backspace());
        let prompt_after = fingerprint(
            &prompt_view,
            "",
            0,
            &crate::native_composer::PromptFocus::new(),
            false,
            false,
            false,
        );
        assert_eq!(prompt_after.focus_target, "dialog.prompt.editor");
        assert_eq!(prompt_after.dialog_prompt.as_ref().map(|prompt| prompt.bytes), Some(0));
        assert_eq!(
            classify(
                None,
                &SemanticInput {
                    kind: "control",
                    key: Some("byte:127".to_owned()),
                    text_bytes: None,
                    x: None,
                    y: None,
                },
                &prompt_after,
            ),
            "dialog.prompt.edit",
            "Backspace edits a real prompt even when opening was not observed",
        );

        use crate::native_view_dialogs::form_overlay::{
            FieldKind, FormField, FormKey, FormOption,
        };
        let mut text_view = crate::native_view::NativeView::new(80, 24);
        text_view
            .dialogs
            .open_form(
                "text-form",
                "session",
                "Text",
                None,
                vec![FormField::new("name", FieldKind::Text)],
            )
            .expect("real text form opens");
        assert!(text_view.dialogs.form_handle_key(FormKey::Char('x')));
        let text_after = fingerprint(
            &text_view,
            "",
            0,
            &crate::native_composer::PromptFocus::new(),
            false,
            false,
            false,
        );
        assert_eq!(text_after.focus_target, "dialog.form.editor");
        assert_eq!(text_after.form.as_ref().map(|form| form.editor_bytes), Some(1));
        assert_eq!(
            classify(
                None,
                &SemanticInput {
                    kind: "text",
                    key: Some("byte:120".to_owned()),
                    text_bytes: Some(1),
                    x: None,
                    y: None,
                },
                &text_after,
            ),
            "form.edit",
        );

        let mut select_view = crate::native_view::NativeView::new(80, 24);
        select_view
            .dialogs
            .open_form(
                "select-form",
                "session",
                "Select",
                None,
                vec![FormField::new("choice", FieldKind::Multi).with_options(vec![
                    FormOption::new("redacted-one", "One"),
                    FormOption::new("redacted-two", "Two"),
                ])],
            )
            .expect("real selection form opens");
        assert!(select_view.dialogs.form_handle_key(FormKey::Down));
        let select_after = fingerprint(
            &select_view,
            "",
            0,
            &crate::native_composer::PromptFocus::new(),
            false,
            false,
            false,
        );
        assert_eq!(select_after.focus_target, "dialog.form");
        assert_eq!(select_after.form.as_ref().map(|form| form.selected), Some(1));
        assert_eq!(
            classify(
                None,
                &SemanticInput::named("down"),
                &select_after,
            ),
            "form.select",
        );
        let serialized = format!("{}{}{}", prompt_after.to_json(), text_after.to_json(), select_after.to_json());
        assert!(!serialized.contains("redacted-one"));
        assert!(!serialized.contains("redacted-two"));
    }

    #[test]
    fn prompt_edit_actions_keep_classification_and_drop_counts_under_pressure() {
        let mut view = crate::native_view::NativeView::new(80, 24);
        view.dialogs
            .open_prompt("pressure", "session", "Prompt", "a", None)
            .expect("real prompt opens");
        let focus = crate::native_composer::PromptFocus::new();
        let mut observer = SemanticObserver::new(true, 2);
        let initial = fingerprint(&view, "", 0, &focus, false, false, false);
        observer.observe(SemanticInput::named("dialog-open"), initial);

        for index in 0..6usize {
            assert!(view.dialogs.prompt_push(char::from(b'b' + index as u8)));
            let current = fingerprint(&view, "", 0, &focus, false, false, false);
            observer.observe(
                SemanticInput {
                    kind: "text",
                    key: Some(format!("byte:{}", b'b' + index as u8)),
                    text_bytes: Some(1),
                    x: None,
                    y: None,
                },
                current,
            );
            let record = observer.records.queue.back().expect("newest edit retained");
            assert_eq!(record.classification, "dialog.prompt.edit");
            assert_eq!(record.fingerprint.focus_target, "dialog.prompt.editor");
            assert_eq!(record.dropped, index as u64);
        }
        assert_eq!(observer.records.len(), 2);
        assert_eq!(observer.records.dropped(), 5);
        assert_eq!(
            observer.records.queue.front().map(|record| record.sequence),
            Some(6)
        );
        assert_eq!(
            observer.records.queue.back().map(|record| record.dropped),
            Some(5)
        );
    }

    #[test]
    fn real_prompt_fingerprint_caps_large_utf8_values_at_boundaries() {
        let mut view = crate::native_view::NativeView::new(80, 24);
        let value = "界".repeat(MAX_TEXT_BYTES / 3 + 10);
        view.dialogs
            .open_prompt("large", "session", "Large", &value, None)
            .expect("large prompt opens");
        let snapshot = fingerprint(
            &view,
            "",
            0,
            &crate::native_composer::PromptFocus::new(),
            false,
            false,
            false,
        );
        let prompt = snapshot.dialog_prompt.expect("prompt facts");
        assert_eq!(prompt.bytes, MAX_TEXT_BYTES);
        // `界` is three bytes, so the cursor stops at the final complete
        // scalar before the 32 KiB observation budget.
        assert_eq!(prompt.cursor, (MAX_TEXT_BYTES / 3) * 3);
        assert_eq!(prompt.cursor_chars, MAX_TEXT_BYTES / 3);
        assert!(!snapshot.to_json().to_string().contains('界'));
    }

    #[test]
    fn real_form_edit_and_selection_facts_are_observed_without_values() {
        use crate::native_view_dialogs::form_overlay::{FieldKind, FormField, FormKey, FormOption};

        let mut view = crate::native_view::NativeView::new(80, 24);
        view.dialogs
            .open_form(
                "form",
                "session",
                "Choose",
                None,
                vec![
                    FormField::new("name", FieldKind::Text),
                    FormField::new("choice", FieldKind::Multi).with_options(vec![
                        FormOption::new("secret-one", "One"),
                        FormOption::new("secret-two", "Two"),
                    ]),
                ],
            )
            .expect("real form opens");
        let focus = crate::native_composer::PromptFocus::new();
        let before = fingerprint(&view, "", 0, &focus, false, false, false);
        assert_eq!(before.focus_target, "dialog.form.editor");
        assert_eq!(before.form.as_ref().map(|form| form.editing), Some(false));

        assert!(view.dialogs.form_handle_key(FormKey::Char('x')));
        let edited = fingerprint(&view, "", 0, &focus, false, false, false);
        assert_eq!(edited.form.as_ref().map(|form| form.input_bytes), Some(1));
        assert_eq!(edited.form.as_ref().map(|form| form.editor_bytes), Some(1));
        assert_eq!(edited.form.as_ref().map(|form| form.cursor), Some(1));
        assert_eq!(edited.form.as_ref().map(|form| form.cursor_chars), Some(1));
        assert_eq!(classify(
            Some(&before),
            &SemanticInput { kind: "text", key: Some("byte:120".to_owned()), text_bytes: Some(1), x: None, y: None },
            &edited,
        ), "form.edit");

        // Move to the option field through the real form key path, then move
        // its selection.  The selection fact is independent of the redacted
        // answer value and must classify as form.select.
        assert!(view.dialogs.form_handle_key(FormKey::Tab));
        let selected_before = fingerprint(&view, "", 0, &focus, false, false, false);
        assert!(view.dialogs.form_handle_key(FormKey::Down));
        let selected_after = fingerprint(&view, "", 0, &focus, false, false, false);
        assert_eq!(
            classify(
                Some(&selected_before),
                &SemanticInput { kind: "down", key: Some("down".to_owned()), text_bytes: None, x: None, y: None },
                &selected_after,
            ),
            "form.select",
        );
        assert_eq!(selected_before.form.as_ref().map(|form| form.selected_value_count), Some(0));
        assert!(view.dialogs.form_handle_key(FormKey::Space));
        let toggled = fingerprint(&view, "", 0, &focus, false, false, false);
        assert_eq!(toggled.form.as_ref().map(|form| form.selected_value_count), Some(1));
        assert_eq!(toggled.form.as_ref().map(|form| form.selected_value_bytes), Some(10));
        assert_eq!(
            classify(
                Some(&selected_after),
                &SemanticInput { kind: "control", key: Some("space".to_owned()), text_bytes: None, x: None, y: None },
                &toggled,
            ),
            "form.select",
        );
        let serialized = selected_after.to_json().to_string();
        assert!(!serialized.contains("secret"));
        assert!(serialized.contains("form_selected"));
        assert!(serialized.contains("form_editing"));
        assert!(toggled.to_json().to_string().contains("form_selected_value_count"));

        // The same real form snapshots must reach the observer path, not only
        // the pure classifier.  This catches regressions where a caller
        // accidentally supplies a model-only or stale fingerprint.
        let mut observer = SemanticObserver::new(true, 8);
        observer.observe(SemanticInput::named("form-open"), before);
        observer.observe(
            SemanticInput {
                kind: "text",
                key: Some("byte:120".to_owned()),
                text_bytes: Some(1),
                x: None,
                y: None,
            },
            edited,
        );
        // The live loop samples after every decoded event.  Keep the real Tab
        // transition in the observer stream so the focus change from the text
        // editor to the multi-select surface is not attributed to the later
        // Down action.  In particular, do not hide the actual focus target in
        // this test just to make the selection assertion pass.
        observer.observe(SemanticInput::named("tab-next"), selected_before.clone());
        observer.observe(
            SemanticInput::named("down"),
            selected_after,
        );
        observer.observe(SemanticInput::named("space"), toggled);
        assert_eq!(
            observer.records.queue.get(1).map(|record| record.classification.as_str()),
            Some("form.edit")
        );
        assert_eq!(
            observer.records.queue.get(3).map(|record| record.classification.as_str()),
            Some("form.select")
        );
        assert_eq!(
            observer.records.queue.get(4).map(|record| record.classification.as_str()),
            Some("form.select")
        );
    }

    #[test]
    fn real_form_cursor_facts_use_utf8_byte_and_scalar_offsets() {
        use crate::native_view_dialogs::form_overlay::{FieldKind, FormField, FormPrompt};

        let mut form = FormPrompt::new(
            "cursor-form",
            "Cursor",
            None,
            vec![FormField::new("name", FieldKind::Text)],
        );
        assert_eq!(form.paste("é界"), crate::native_view_dialogs::form_overlay::PasteOutcome::InsertedInEditor);
        assert_eq!(form.editor_facts(MAX_TEXT_BYTES), (5, 5, 5, 2));

        form.set_cursor(1);
        assert_eq!(form.editor_facts(MAX_TEXT_BYTES), (5, 5, 2, 1));
        let after = SemanticFingerprint {
            focus_target: "dialog.form.editor".to_owned(),
            dialog_kind: Some("form".to_owned()),
            form: Some(FormFingerprint {
                selected: 0,
                editing: false,
                cursor: 2,
                cursor_chars: 1,
                input_bytes: 5,
                editor_bytes: 5,
                ..FormFingerprint::default()
            }),
            ..SemanticFingerprint::default()
        };
        let before = SemanticFingerprint {
            form: Some(FormFingerprint {
                cursor: 5,
                cursor_chars: 2,
                ..after.form.as_ref().expect("form facts").clone()
            }),
            ..after.clone()
        };
        assert_eq!(
            classify(Some(&before), &SemanticInput::named("left"), &after),
            "form.edit",
            "a real Unicode cursor move is an editor mutation even when byte length is unchanged",
        );
        let serialized = after.to_json().to_string();
        assert!(!serialized.contains('é'));
        assert!(!serialized.contains('界'));
        assert!(serialized.contains("form_cursor"));
    }

    #[test]
    fn real_form_facts_cap_editor_bytes_and_never_emit_the_editor_value() {
        use crate::native_view_dialogs::form_overlay::{FieldKind, FormField};

        let mut view = crate::native_view::NativeView::new(80, 24);
        view.dialogs
            .open_form(
                "bounded-form",
                "session",
                "Bounded",
                None,
                vec![FormField::new("name", FieldKind::Text)],
            )
            .expect("real form opens");
        let text = "é".repeat(MAX_TEXT_BYTES / 2 + 8);
        assert!(view.dialogs.form_paste(&text), "real form accepts the editor paste");
        let snapshot = fingerprint(
            &view,
            "",
            0,
            &crate::native_composer::PromptFocus::new(),
            false,
            false,
            false,
        );
        let form = snapshot.form.expect("form facts");
        assert_eq!(form.input_bytes, MAX_TEXT_BYTES);
        assert_eq!(form.editor_bytes, MAX_TEXT_BYTES);
        assert_eq!(form.cursor, MAX_TEXT_BYTES);
        assert_eq!(form.cursor_chars, MAX_TEXT_BYTES / 2);
        let json = snapshot.to_json().to_string();
        assert!(!json.contains('é'), "bounded semantic JSON never retains editor text");
    }
}
