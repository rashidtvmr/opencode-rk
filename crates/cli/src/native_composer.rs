#![forbid(unsafe_code)]
//! Unicode composer buffer, keymap, paste gate and busy queue (TUI-004).
//!
//! Pure state only: no rendering, no IO, no clock, no threads, no FFI.
//! Uses `VecDeque`, `fmt`, `mem`, and the pinned `unicode-segmentation`
//! dependency for exact extended-grapheme editing.
//!
//! Invariants:
//! - [`EditBuffer`] cursor is always a UTF-8 boundary. Horizontal and
//!   destructive edits use Unicode extended-grapheme boundaries from
//!   `unicode-segmentation`, so flags, keycaps, spacing/prepend marks, Tamil,
//!   combining sequences and ZWJ emoji are not split. Word editing remains a
//!   separate decoder-owned concern.
//! - Paste is a gate, never a trigger: [`Composer::apply_paste`] inserts the
//!   bracketed body literally (embedded newlines, `:q`, `rm -rf`, ANSI all
//!   stay inert draft text) and can never submit or queue. Submission happens
//!   only through [`Composer::handle_key`] with a [`KeyAction::Submit`]
//!   decision. Use [`unwrap_bracketed`] so only framed bodies reach the gate.
//! - Submit keys are explicit: [`SubmitKeymap::Enter`] submits on Enter and
//!   inserts newline on Ctrl-J; [`SubmitKeymap::CtrlJ`] is the mirror.
//! - Busy-session drafts queue FIFO in a [`VecDeque`] capped at
//!   [`BUSY_QUEUE_CAP`] (32). Overflow and oversize input return
//!   [`ComposerError`] and leave state untouched; nothing is silently
//!   dropped or truncated.
//! - Byte budgets: paste bodies over [`MAX_PASTE_BYTES`] (32 KiB) are
//!   rejected, and buffer + paste may never exceed [`MAX_DRAFT_BYTES`]
//!   (32 KiB, mirrors `MAX_DRAFT_BYTES` in `opencode-rk-sessions`
//!   `tui_state` and `MAX_PASTE_BYTES` in `terminal_host`).
//!
//! Upstream reference at pin `450e7b92412c780a7b5a75226bb8d49aaca24e22`
//! (`packages/tui/src/`):
//! - `config/keybind.ts:128-280`: `prompt.submit` defaults to `none`, Enter is
//!   `input.submit`, Tab completes, Shift+Tab cycles the agent, and `none`
//!   disables an action with no component fallback ([`KeymapDefaults`]).
//! - `component/prompt/index.tsx:707-770`: dialog focus survives a prompt
//!   remount; the prompt is focusable only with an empty dialog stack
//!   ([`PromptFocus`]).
//! - `component/prompt/index.tsx:975-1095`: `!` at offset zero enters shell
//!   mode, Escape/Backspace-at-zero/Ctrl+C-on-empty exit it, and history
//!   restores text, mode, parts and cursor ([`Composer::handle_key`],
//!   [`Composer::handle_control`], [`Composer::restore_history_entry`]).
//! - `component/prompt/index.tsx:1097-1210`: a reentrancy guard prevents a
//!   double Enter, the authoritative editor text is flushed for IME, and the
//!   snapshot is cleared synchronously and restored only into an empty composer
//!   ([`SubmitGate`], [`Composer::submit_ime`], [`DraftSnapshot`]).
//! - `component/prompt/index.tsx:1124-1188` and
//!   `routes/session/index.tsx:1650-1657`: queue-vs-steer, refusal of queued
//!   shell/exit/slash/editor prompts, and blank-Enter promotion
//!   ([`plan_submit`], [`Composer::promote_queued`]).

use std::collections::VecDeque;
use std::fmt;

use crate::native_paste::{js_trim, DraftEntry, PastedText, PromptMode};

/// Max paste body admitted by [`Composer::apply_paste`] (32 KiB).
pub const MAX_PASTE_BYTES: usize = 32 * 1024;
/// Max total draft bytes retained (32 KiB).
pub const MAX_DRAFT_BYTES: usize = 32 * 1024;

/// Detached submission snapshot. Backend admission never owns the next draft.
/// Mirrors upstream prompt/index.tsx's synchronous reset and conditional restore.
#[derive(Clone, Debug)]
pub struct SubmittedDraft {
    pub text: String,
    cursor: usize,
}

impl SubmittedDraft {
    pub fn capture(draft: &mut String, cursor: &mut usize) -> Self {
        normalize_cursor(draft, cursor);
        let captured = Self { text: std::mem::take(draft), cursor: *cursor };
        *cursor = 0;
        captured
    }

    /// Rejected admission restores only an empty composer, never newer typing.
    pub fn restore(self, draft: &mut String, cursor: &mut usize) -> bool {
        if !draft.is_empty() { return false; }
        replace_draft_with_cursor(draft, cursor, self.text, self.cursor);
        true
    }
}

/// Clear only the exact draft acknowledged by the backend. Edits made while
/// admission is in flight belong to the user and must survive that ACK.
pub fn acknowledge_submitted_draft(captured: &str, draft: &mut String) -> bool {
    if draft == captured { draft.clear(); true } else { false }
}

/// Keep a legacy string-backed cursor valid after any external draft
/// replacement. This is deliberately a boundary clamp, not state recovery;
/// callers still supply the correct semantic cursor for known replacements.
pub fn normalize_cursor(draft: &str, cursor: &mut usize) {
    *cursor = (*cursor).min(draft.len());
    while *cursor > 0 && !draft.is_char_boundary(*cursor) { *cursor -= 1; }
}

/// ACK-aware clear for the transitional native caller. A matching ACK clears
/// both text and cursor; a stale ACK leaves both untouched (including edits
/// made while admission was in flight).
pub fn acknowledge_submitted_draft_with_cursor(
    captured: &str,
    draft: &mut String,
    cursor: &mut usize,
) -> bool {
    if acknowledge_submitted_draft(captured, draft) {
        *cursor = 0;
        true
    } else {
        normalize_cursor(draft, cursor);
        false
    }
}

/// Apply Ctrl-A/Ctrl-E to a caller-owned draft while preserving the caller's
/// cursor metadata. This adapter is used by the legacy string-backed native
/// loop until its full draft storage is migrated to `Composer`.
pub fn apply_line_binding(draft: &str, cursor: &mut usize, byte: u8) -> bool {
    let mut buffer = EditBuffer::new();
    if buffer.set_text(draft.to_owned()).is_err() { return false; }
    buffer.set_cursor(*cursor);
    let handled = match byte {
        1 => { buffer.move_to_line_start(); true }
        5 => { buffer.move_to_line_end(); true }
        11 => buffer.delete_to_line_end(),
        21 => buffer.delete_to_line_start(),
        _ => false,
    };
    if handled { *cursor = buffer.cursor(); }
    handled
}

/// Apply a decoded horizontal cursor key to the legacy native draft.
pub fn apply_horizontal_binding(draft: &str, cursor: &mut usize, left: bool) -> bool {
    let mut buffer = EditBuffer::new();
    if buffer.set_text(draft.to_owned()).is_err() { return false; }
    buffer.set_cursor(*cursor);
    let moved = if left { buffer.move_left() } else { buffer.move_right() };
    *cursor = buffer.cursor();
    moved
}

/// Replace a complete draft and place the cursor at an explicit valid offset.
/// Native route/session restoration uses this instead of assigning a String
/// and leaving stale cursor metadata behind.
pub fn replace_draft_with_cursor(draft: &mut String, cursor: &mut usize, replacement: String, position: usize) {
    *draft = replacement;
    *cursor = position.min(draft.len());
    normalize_cursor(draft, cursor);
}

/// Insert a pasted body at the focused cursor through the real paste planner
/// (`native_paste::plan_paste` + `apply_paste_plan`).
///
/// This connects the production paste-event handler to the cursor-aware,
/// normalization/folding machinery so a paste lands at `cursor` and advances
/// it, rather than being appended to the end of the draft. `parts` tracks any
/// folded placeholder. Returns `Err(PasteError)` (draft/cursor/parts
/// unchanged) when the paste would exceed `limit` bytes or the cursor is not a
/// character boundary — the caller can then fall back to a bounded append.
pub fn insert_paste_at_cursor(
    draft: &mut String,
    cursor: &mut usize,
    parts: &mut Vec<crate::native_paste::PastedText>,
    body: &str,
    mode: crate::native_paste::PasteMode,
    limit: usize,
) -> Result<(), crate::native_paste::PasteError> {
    normalize_cursor(draft, cursor);
    // The draft may have been edited since the last paste; re-anchor tracked
    // ranges to the current bytes (dropping deleted placeholders) BEFORE the
    // plan inspects them, so an adjacent-identical re-paste expands correctly
    // and no stale range survives.
    crate::native_paste::reconcile_parts(draft, parts);
    let plan = crate::native_paste::plan_paste(body, mode, *cursor, parts);
    crate::native_paste::apply_paste_plan(draft, cursor, parts, plan, limit)
}

#[cfg(test)]
mod native_submission_ack_tests {
    use super::acknowledge_submitted_draft;
    #[test]
    fn submission_snapshot_isolates_fast_next_command_and_rejection_recovery() {
        let mut draft = "first café".to_owned();
        let mut cursor = draft.len();
        let submitted = super::SubmittedDraft::capture(&mut draft, &mut cursor);
        assert!(draft.is_empty());
        assert_eq!(cursor, 0);
        draft.push_str("/new"); cursor = draft.len();
        assert_eq!(submitted.text, "first café");
        assert!(!submitted.restore(&mut draft, &mut cursor));
        assert_eq!(draft, "/new", "a rejected old submission never replaces new input");
        assert_eq!(cursor, 4);

        draft = "recover 界".to_owned(); cursor = 3;
        let submitted = super::SubmittedDraft::capture(&mut draft, &mut cursor);
        assert!(submitted.restore(&mut draft, &mut cursor));
        assert_eq!(draft, "recover 界");
        assert_eq!(cursor, 3, "rejection restores the captured insertion position");
    }
    #[test]
    fn native_backend_ack_consumes_only_the_captured_unicode_draft() {
        let mut draft = "change café 世界".to_owned();
        assert!(acknowledge_submitted_draft("change café 世界", &mut draft));
        assert!(draft.is_empty());
        let mut edited = "change café 世界, then add a test".to_owned();
        assert!(!acknowledge_submitted_draft("change café 世界", &mut edited));
        assert_eq!(edited, "change café 世界, then add a test");
        let mut replacement = "new task".to_owned();
        assert!(!acknowledge_submitted_draft("old task", &mut replacement));
        assert_eq!(replacement, "new task");

        let mut cursor = edited.len();
        assert!(!super::acknowledge_submitted_draft_with_cursor(
            "change café 世界", &mut edited, &mut cursor
        ));
        assert_eq!(cursor, edited.len());
        let mut matching = "change café 世界".to_owned();
        let mut matching_cursor = matching.len();
        assert!(super::acknowledge_submitted_draft_with_cursor(
            "change café 世界", &mut matching, &mut matching_cursor
        ));
        assert!(matching.is_empty());
        assert_eq!(matching_cursor, 0);
    }

    #[test]
    fn horizontal_binding_moves_by_unicode_scalar_without_inserting_protocol_bytes() {
        let draft = "Aé界B";
        let mut cursor = draft.len();
        assert!(super::apply_horizontal_binding(draft, &mut cursor, true));
        assert_eq!(&draft[..cursor], "Aé界");
        assert!(super::apply_horizontal_binding(draft, &mut cursor, true));
        assert_eq!(&draft[..cursor], "Aé");
        assert!(super::apply_horizontal_binding(draft, &mut cursor, false));
        assert_eq!(&draft[..cursor], "Aé界");
        assert!(draft.is_char_boundary(cursor));
    }
}
/// Max drafts queued while a turn is in flight.
pub const BUSY_QUEUE_CAP: usize = 32;
/// Undo snapshots retained per buffer.
pub const MAX_UNDO_DEPTH: usize = 32;
/// Bracketed-paste begin marker; the host strips framing via
/// [`unwrap_bracketed`] before calling the gate.
pub const PASTE_BEGIN: &str = "\x1b[200~";
/// Bracketed-paste end marker.
pub const PASTE_END: &str = "\x1b[201~";

/// Composer failures. Denials carry the bound; a denied call leaves the
/// buffer, busy flag and queue exactly as they were.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ComposerError {
    /// Submit with a blank draft.
    EmptyDraft,
    /// Buffer would exceed [`MAX_DRAFT_BYTES`].
    DraftTooLong { bytes: usize, limit: usize },
    /// Paste body exceeds [`MAX_PASTE_BYTES`].
    PasteTooLarge { bytes: usize, limit: usize },
    /// Busy queue is at [`BUSY_QUEUE_CAP`].
    QueueFull { limit: usize },
    /// A previous submission is still in flight (`index.tsx:1097-1112`).
    SubmitInFlight,
}

impl fmt::Display for ComposerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDraft => write!(f, "draft is empty; nothing to send"),
            Self::DraftTooLong { bytes, limit } => {
                write!(f, "draft of {bytes} bytes exceeds {limit} byte budget")
            }
            Self::PasteTooLarge { bytes, limit } => {
                write!(f, "paste of {bytes} bytes exceeds {limit} byte policy")
            }
            Self::QueueFull { limit } => {
                write!(f, "busy queue full ({limit} drafts); interrupt or wait")
            }
            Self::SubmitInFlight => write!(f, "a submission is already in flight"),
        }
    }
}

impl std::error::Error for ComposerError {}

/// Which physical key submits the draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmitKeymap {
    /// Enter submits; Ctrl-J / Shift+Enter insert newline.
    Enter,
    /// Ctrl-J submits; Enter inserts newline.
    CtrlJ,
}

/// Physical input keys the composer understands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Enter,
    ShiftEnter,
    CtrlJ,
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Esc,
}

/// What a [`Key`] means under a [`SubmitKeymap`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyAction {
    Submit,
    Newline,
    Insert(char),
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Esc,
}

/// Decide what a key does under a keymap. Only [`KeyAction::Submit`] can
/// send; paste bodies never pass through here (see [`Composer::apply_paste`]).
#[must_use]
pub const fn decide_key(key: Key, keymap: SubmitKeymap) -> KeyAction {
    match key {
        Key::Enter => match keymap {
            SubmitKeymap::Enter => KeyAction::Submit,
            SubmitKeymap::CtrlJ => KeyAction::Newline,
        },
        Key::CtrlJ => match keymap {
            SubmitKeymap::CtrlJ => KeyAction::Submit,
            SubmitKeymap::Enter => KeyAction::Newline,
        },
        Key::ShiftEnter => KeyAction::Newline,
        Key::Char(c) => KeyAction::Insert(c),
        Key::Backspace => KeyAction::Backspace,
        Key::Delete => KeyAction::Delete,
        Key::Left => KeyAction::Left,
        Key::Right => KeyAction::Right,
        Key::Up => KeyAction::Up,
        Key::Down => KeyAction::Down,
        Key::Home => KeyAction::Home,
        Key::End => KeyAction::End,
        Key::Esc => KeyAction::Esc,
    }
}

/// Resolve a raw decoder byte through the same keymap used by Composer.
pub const fn decide_byte(byte: u8, keymap: SubmitKeymap) -> Option<KeyAction> {
    match byte {
        b'\r' => Some(decide_key(Key::Enter, keymap)),
        b'\n' => Some(decide_key(Key::CtrlJ, keymap)),
        _ => None,
    }
}

/// Strip bracketed-paste framing. Returns `None` unless the frame carries
/// both markers; the inner body is returned verbatim (newlines included).
#[must_use]
pub fn unwrap_bracketed(frame: &str) -> Option<&str> {
    frame.strip_prefix(PASTE_BEGIN)?.strip_suffix(PASTE_END)
}

/// Byte offset of line starts in `text`.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, c) in text.char_indices() {
        if c == '\n' {
            starts.push(i + 1);
        }
    }
    starts
}

/// Return the byte offset at grapheme column `col` in `[start, end)`.
fn offset_at_grapheme_col(text: &str, start: usize, end: usize, col: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    let segment = &text[start..end];
    segment.grapheme_indices(true).nth(col).map_or(end, |(offset, _)| start + offset)
}

fn grapheme_column(text: &str, start: usize, cursor: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    text[start..cursor].graphemes(true).count()
}

fn previous_grapheme_boundary(text: &str, cursor: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    text[..cursor].grapheme_indices(true).next_back().map_or(0, |(start, _)| start)
}

fn next_grapheme_boundary(text: &str, cursor: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    text[cursor..].grapheme_indices(true).next().map_or(text.len(), |(start, grapheme)| cursor + start + grapheme.len())
}

fn normalize_grapheme_boundary(text: &str, cursor: usize) -> usize {
    if cursor == 0 || cursor == text.len() { return cursor; }
    use unicode_segmentation::UnicodeSegmentation;
    if text.grapheme_indices(true).any(|(start, _)| start == cursor) { cursor }
    else { previous_grapheme_boundary(text, cursor) }
}

/// Grapheme-safe edit buffer with cursor and bounded undo.
/// Cursor positions remain UTF-8 boundaries and edits use UAX #29 clusters.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EditBuffer {
    text: String,
    cursor: usize,
    undo: Vec<(String, usize)>,
}

impl EditBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            undo: Vec::new(),
        }
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Restore a cursor captured by the native input owner.  Callers must
    /// provide a UTF-8 boundary; invalid offsets are clamped to the nearest
    /// preceding boundary rather than allowing a later edit to panic.
    pub fn set_cursor(&mut self, cursor: usize) {
        let mut cursor = cursor.min(self.text.len());
        while cursor > 0 && !self.text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        self.cursor = normalize_grapheme_boundary(&self.text, cursor);
        self.check();
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.text.len()
    }

    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.text.chars().count()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// True exactly when the cursor sits on a UTF-8 boundary.
    #[must_use]
    pub fn is_cursor_on_boundary(&self) -> bool {
        self.cursor <= self.text.len() && self.text.is_char_boundary(self.cursor)
    }

    fn check(&self) {
        debug_assert!(
            self.is_cursor_on_boundary(),
            "composer cursor off char boundary"
        );
    }

    fn checkpoint(&mut self) {
        if self.undo.len() >= MAX_UNDO_DEPTH {
            self.undo.remove(0);
        }
        self.undo.push((self.text.clone(), self.cursor));
    }

    /// Insert one scalar at the cursor. Rejected past the byte budget.
    pub fn insert_char(&mut self, c: char) -> Result<(), ComposerError> {
        let mut slot = [0_u8; 4];
        let s = c.encode_utf8(&mut slot);
        self.insert_text(s)?;
        Ok(())
    }

    /// Insert `s` verbatim at the cursor; returns chars inserted.
    /// `s` is a valid `&str`, so insertion cannot split a code point; the
    /// pre-existing `check` plus the post `check` pin the boundary.
    pub fn insert_text(&mut self, s: &str) -> Result<usize, ComposerError> {
        let after = self.text.len() + s.len();
        if after > MAX_DRAFT_BYTES {
            return Err(ComposerError::DraftTooLong {
                bytes: after,
                limit: MAX_DRAFT_BYTES,
            });
        }
        self.check();
        self.checkpoint();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
        self.check();
        Ok(s.chars().count())
    }

    /// Replace the whole buffer; cursor parks at the end (always a boundary).
    pub fn set_text(&mut self, s: String) -> Result<(), ComposerError> {
        if s.len() > MAX_DRAFT_BYTES {
            return Err(ComposerError::DraftTooLong {
                bytes: s.len(),
                limit: MAX_DRAFT_BYTES,
            });
        }
        self.checkpoint();
        self.text = s;
        self.cursor = self.text.len();
        self.check();
        Ok(())
    }

    /// Take the buffer, leaving it empty with the cursor at 0.
    fn take(&mut self) -> String {
        self.checkpoint();
        let taken = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.check();
        taken
    }

    /// Delete the previous Unicode extended grapheme cluster.
    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 { return false; }
        let start = previous_grapheme_boundary(&self.text, self.cursor);
        self.checkpoint();
        self.text.drain(start..self.cursor);
        self.cursor = start;
        self.check();
        true
    }

    /// Delete the complete Unicode extended grapheme cluster under the cursor.
    pub fn delete_forward(&mut self) -> bool {
        if self.cursor == self.text.len() { return false; }
        let end = next_grapheme_boundary(&self.text, self.cursor);
        self.checkpoint();
        self.text.drain(self.cursor..end);
        self.check();
        true
    }

    pub fn move_left(&mut self) -> bool {
        if self.cursor == 0 { return false; }
        self.cursor = previous_grapheme_boundary(&self.text, self.cursor);
        self.check();
        true
    }

    pub fn move_right(&mut self) -> bool {
        if self.cursor == self.text.len() { return false; }
        self.cursor = next_grapheme_boundary(&self.text, self.cursor);
        self.check();
        true
    }

    pub fn move_to_start(&mut self) {
        self.cursor = 0;
        self.check();
    }

    pub fn move_to_end(&mut self) {
        self.cursor = self.text.len();
        self.check();
    }

    /// Move to the beginning of the logical line containing the cursor.
    /// This is the upstream `input.line.home` command (Ctrl-A), not buffer
    /// home: a multiline draft keeps its other lines and its suffix intact.
    pub fn move_to_line_start(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        self.check();
    }

    /// Move to the end of the logical line containing the cursor.  The
    /// newline itself remains outside the line, so End on a non-final line
    /// lands immediately before `\n`.
    pub fn move_to_line_end(&mut self) {
        self.cursor = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i);
        self.check();
    }

    /// `input.delete.to.line.end` (Ctrl-K, `keybind.ts:233`): remove from the
    /// cursor to the end of the logical line, leaving the newline intact.
    pub fn delete_to_line_end(&mut self) -> bool {
        let end = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i);
        if end == self.cursor {
            return false;
        }
        self.text.replace_range(self.cursor..end, "");
        self.check();
        true
    }

    /// `input.delete.to.line.start` (Ctrl-U, `keybind.ts:234`): remove from the
    /// start of the logical line to the cursor, leaving the newline intact.
    pub fn delete_to_line_start(&mut self) -> bool {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        if start == self.cursor {
            return false;
        }
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.check();
        true
    }

    /// Up one visual line, keeping the char column when the target line is
    /// long enough. False on the first line.
    pub fn move_up(&mut self) -> bool {
        let starts = line_starts(&self.text);
        let line = starts.iter().rposition(|&s| s <= self.cursor).unwrap_or(0);
        if line == 0 {
            return false;
        }
        let col = grapheme_column(&self.text, starts[line], self.cursor);
        let target_end = starts[line] - 1;
        let next = offset_at_grapheme_col(&self.text, starts[line - 1], target_end, col);
        self.cursor = next;
        self.check();
        true
    }

    /// Down one visual line, keeping the char column. False on the last line.
    pub fn move_down(&mut self) -> bool {
        let starts = line_starts(&self.text);
        let line = starts.iter().rposition(|&s| s <= self.cursor).unwrap_or(0);
        if line + 1 >= starts.len() {
            return false;
        }
        let col = grapheme_column(&self.text, starts[line], self.cursor);
        let target_end = match starts.get(line + 2) {
            Some(&ns) => ns - 1,
            None => self.text.len(),
        };
        let next = offset_at_grapheme_col(&self.text, starts[line + 1], target_end, col);
        self.cursor = next;
        self.check();
        true
    }

    /// Restore the last snapshot. False when history is empty.
    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some((text, cursor)) => {
                self.text = text;
                self.cursor = cursor.min(self.text.len());
                while self.cursor > 0 && !self.text.is_char_boundary(self.cursor) { self.cursor -= 1; }
                self.cursor = normalize_grapheme_boundary(&self.text, self.cursor);
                self.check();
                true
            }
            None => false,
        }
    }

    pub fn clear(&mut self) {
        self.checkpoint();
        self.text.clear();
        self.cursor = 0;
        self.check();
    }
}

/// Idle-submit vs busy-submit result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SubmitOutcome {
    /// Draft sent; composer is now busy.
    Sent(String),
    /// Turn in flight; draft cloned onto the bounded queue.
    Queued,
}

/// Paste gate result. There is deliberately no `Submitted` variant: paste
/// can only ever insert.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PasteOutcome {
    Inserted { bytes: usize, chars: usize },
}

/// How [`Composer::handle_key`] resolved a key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyHandled {
    Submitted,
    Queued,
    Edited,
}

/// Multiline composer: char-safe buffer, submit keymap, bracketed-paste
/// gate, and a bounded busy queue with interrupt-preserving drafts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Composer {
    buf: EditBuffer,
    busy: bool,
    queue: VecDeque<String>,
    keymap: SubmitKeymap,
    mode: PromptMode,
    /// Autocomplete owns Tab/Enter while visible (`index.tsx:975-1020`).
    autocomplete_visible: bool,
}

impl Composer {
    #[must_use]
    pub fn new() -> Self {
        Self::with_keymap(SubmitKeymap::Enter)
    }

    #[must_use]
    pub fn with_keymap(keymap: SubmitKeymap) -> Self {
        Self {
            buf: EditBuffer::new(),
            busy: false,
            queue: VecDeque::new(),
            keymap,
            mode: PromptMode::Normal,
            autocomplete_visible: false,
        }
    }

    #[must_use]
    pub const fn mode(&self) -> PromptMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: PromptMode) {
        self.mode = mode;
    }

    pub fn set_autocomplete_visible(&mut self, visible: bool) {
        self.autocomplete_visible = visible;
    }

    #[must_use]
    pub fn keymap(&self) -> SubmitKeymap {
        self.keymap
    }

    pub fn set_keymap(&mut self, keymap: SubmitKeymap) {
        self.keymap = keymap;
    }

    #[must_use]
    pub fn draft(&self) -> &str {
        self.buf.text()
    }

    #[must_use]
    pub fn buffer(&self) -> &EditBuffer {
        &self.buf
    }

    #[must_use]
    pub fn buffer_mut(&mut self) -> &mut EditBuffer {
        &mut self.buf
    }

    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.busy
    }

    #[must_use]
    pub fn queued(&self) -> &VecDeque<String> {
        &self.queue
    }

    #[must_use]
    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    pub fn set_draft(&mut self, text: &str) -> Result<(), ComposerError> {
        self.buf.set_text(text.to_owned())
    }

    /// Route one physical key through the keymap. Submission flows only
    /// from here; [`apply_paste`](Self::apply_paste) never submits.
    pub fn handle_key(&mut self, key: Key) -> Result<KeyHandled, ComposerError> {
        // `!` enters shell mode only at offset zero with no autocomplete
        // (`index.tsx:975-1020`); in any other position it is literal text.
        if self.mode == PromptMode::Normal
            && !self.autocomplete_visible
            && self.buf.cursor() == 0
            && matches!(key, Key::Char('!'))
        {
            self.mode = PromptMode::Shell;
            return Ok(KeyHandled::Edited);
        }
        match decide_key(key, self.keymap) {
            KeyAction::Submit => match self.submit()? {
                SubmitOutcome::Sent(_) => Ok(KeyHandled::Submitted),
                SubmitOutcome::Queued => Ok(KeyHandled::Queued),
            },
            KeyAction::Newline => {
                self.buf.insert_char('\n')?;
                Ok(KeyHandled::Edited)
            }
            KeyAction::Insert(c) => {
                self.buf.insert_char(c)?;
                Ok(KeyHandled::Edited)
            }
            KeyAction::Backspace => {
                // Backspace at offset zero leaves shell mode instead of
                // editing (`index.tsx:1000-1020`).
                if self.mode == PromptMode::Shell && self.buf.cursor() == 0 {
                    self.mode = PromptMode::Normal;
                } else {
                    self.buf.backspace();
                }
                Ok(KeyHandled::Edited)
            }
            KeyAction::Delete => {
                self.buf.delete_forward();
                Ok(KeyHandled::Edited)
            }
            KeyAction::Left => {
                self.buf.move_left();
                Ok(KeyHandled::Edited)
            }
            KeyAction::Right => {
                self.buf.move_right();
                Ok(KeyHandled::Edited)
            }
            KeyAction::Up => {
                self.buf.move_up();
                Ok(KeyHandled::Edited)
            }
            KeyAction::Down => {
                self.buf.move_down();
                Ok(KeyHandled::Edited)
            }
            KeyAction::Home => {
                self.buf.move_to_start();
                Ok(KeyHandled::Edited)
            }
            KeyAction::End => {
                self.buf.move_to_end();
                Ok(KeyHandled::Edited)
            }
            KeyAction::Esc => {
                // Escape exits shell mode (`index.tsx:997-1000`); in normal
                // mode it only dismisses transient UI owned by the caller.
                if self.mode == PromptMode::Shell {
                    self.mode = PromptMode::Normal;
                }
                Ok(KeyHandled::Edited)
            }
        }
    }

    /// Dispatch the two upstream line-edit bindings that arrive as control
    /// bytes from the native decoder: Ctrl-A and Ctrl-E.  Buffer-home/end are
    /// intentionally not aliases here; upstream leaves those bindings
    /// unbound by default.
    pub fn handle_line_binding(&mut self, byte: u8) -> bool {
        match byte {
            1 => {
                self.buf.move_to_line_start();
                true
            }
            5 => {
                self.buf.move_to_line_end();
                true
            }
            // `input.delete.to.line.end` / `input.delete.to.line.start`
            // (`keybind.ts:233,234`; Ctrl-K / Ctrl-U).
            11 => self.buf.delete_to_line_end(),
            21 => self.buf.delete_to_line_start(),
            _ => false,
        }
    }

    /// Bracketed-paste gate: insert `body` (already unwrapped with
    /// [`unwrap_bracketed`]) literally at the cursor. Embedded newlines,
    /// commands and escape text stay inert draft bytes; busy/queue are
    /// untouched, so a paste can never auto-execute or submit. Bodies over
    /// [`MAX_PASTE_BYTES`], or pushing the buffer past [`MAX_DRAFT_BYTES`],
    /// are rejected with the state unchanged.
    pub fn apply_paste(&mut self, body: &str) -> Result<PasteOutcome, ComposerError> {
        let bytes = body.len();
        if bytes > MAX_PASTE_BYTES {
            return Err(ComposerError::PasteTooLarge {
                bytes,
                limit: MAX_PASTE_BYTES,
            });
        }
        let chars = self.buf.insert_text(body)?;
        Ok(PasteOutcome::Inserted { bytes, chars })
    }

    /// Idle + non-blank draft sends and marks busy. Busy + non-blank draft
    /// clones onto the bounded queue. Draft text is preserved in both cases
    /// for the interrupt path (idle keeps a checkpoint via `take`).
    pub fn submit(&mut self) -> Result<SubmitOutcome, ComposerError> {
        // JS `trim`, including U+FEFF (`index.tsx:1124`).
        if js_trim(self.buf.text()).is_empty() {
            return Err(ComposerError::EmptyDraft);
        }
        let outcome = if !self.busy {
            let sent = self.buf.take();
            self.busy = true;
            // A shell command returns the composer to normal mode once it is
            // sent (`index.tsx:1319-1321`).
            if self.mode == PromptMode::Shell {
                self.mode = PromptMode::Normal;
            }
            SubmitOutcome::Sent(sent)
        } else {
            if self.queue.len() >= BUSY_QUEUE_CAP {
                return Err(ComposerError::QueueFull {
                    limit: BUSY_QUEUE_CAP,
                });
            }
            self.queue.push_back(self.buf.text().to_owned());
            SubmitOutcome::Queued
        };
        // PAR-03 action channel: observe only a submit the handler actually
        // accepted (sent or queued). Rejected submits (empty draft, full queue)
        // are not production actions and must not be reported as such. The
        // channel is inert unless a capture explicitly opts in, so this never
        // changes submit behavior, ordering or outcomes.
        crate::tui_entry::native_capture_semantics::observe_action("composer.submit");
        Ok(outcome)
    }

    /// Abort the in-flight turn. Draft and queue survive untouched.
    pub fn interrupt(&mut self) {
        self.busy = false;
    }

    /// Pop the next queued draft after a turn finishes. `None` when idle or
    /// the queue is empty (marks idle); otherwise stays busy.
    pub fn finish_turn(&mut self) -> Option<String> {
        match self.queue.pop_front() {
            Some(next) => {
                self.busy = true;
                Some(next)
            }
            None => {
                self.busy = false;
                None
            }
        }
    }

    /// Ctrl+C handling (`index.tsx:997-1000,208`): in an empty shell prompt it
    /// exits shell mode; otherwise it clears a non-empty draft and reports the
    /// interrupted text.
    pub fn handle_control(&mut self, byte: u8) -> ControlOutcome {
        if byte != 3 {
            return ControlOutcome::Inert;
        }
        if self.mode == PromptMode::Shell && self.buf.is_empty() {
            self.mode = PromptMode::Normal;
            return ControlOutcome::ExitShell;
        }
        if self.buf.is_empty() {
            ControlOutcome::Inert
        } else {
            let cleared = self.buf.take();
            ControlOutcome::Cleared(cleared)
        }
    }

    /// Restore a history entry, including mode and structured parts
    /// (`index.tsx:1048-1095`). Upstream history entries carry no cursor
    /// (`prompt/history.tsx:18-24` `PromptInfo`), so the cursor is placed at
    /// the start when walking back (`direction < 0`, `index.tsx:1050`
    /// `cursorOffset = 0`) and at the end when walking forward
    /// (`direction > 0`, `index.tsx:1090` `cursorOffset = measure(item.text)`).
    pub fn restore_history_entry(
        &mut self,
        entry: &DraftEntry,
        direction: i8,
    ) -> Result<(), ComposerError> {
        self.buf.set_text(entry.text.clone())?;
        let cursor = if direction < 0 { 0 } else { self.buf.text().len() };
        self.buf.set_cursor(cursor);
        self.mode = entry.mode;
        Ok(())
    }

    /// Capture a submission snapshot, including mode and paste parts
    /// (`index.tsx:1192-1205`).
    #[must_use]
    pub fn snapshot(&self, parts: &[PastedText]) -> DraftSnapshot {
        DraftSnapshot {
            text: self.buf.text().to_owned(),
            cursor: self.buf.cursor(),
            mode: self.mode,
            parts: parts.to_vec(),
        }
    }

    /// Keep the first queued draft but promote it to steer delivery, matching
    /// blank Enter in an idle session (`routes/session/index.tsx:1650-1657`).
    pub fn promote_queued(&mut self) -> Option<String> {
        let next = self.queue.pop_front()?;
        self.busy = true;
        Some(next)
    }

    /// Submit under the reentrancy guard. A second invocation while the first
    /// is in flight is refused instead of creating a phantom empty prompt
    /// (`index.tsx:1097-1112`).
    pub fn submit_guarded(
        &mut self,
        gate: &mut SubmitGate,
    ) -> Result<SubmitOutcome, ComposerError> {
        if !gate.try_begin() {
            return Err(ComposerError::SubmitInFlight);
        }
        let outcome = self.submit();
        gate.finish();
        outcome
    }

    /// Flush the authoritative editor text before submitting, so a final IME
    /// composition is included even when it never reached the store
    /// (`index.tsx:1114-1121`). The gate covers flush + submit as one attempt.
    pub fn submit_ime(
        &mut self,
        gate: &mut SubmitGate,
        editor_text: &str,
    ) -> Result<SubmitOutcome, ComposerError> {
        if !gate.try_begin() {
            return Err(ComposerError::SubmitInFlight);
        }
        let outcome = self.flush_ime(editor_text).and_then(|()| self.submit());
        gate.finish();
        outcome
    }

    /// Adopt the textarea's authoritative text when it differs from the
    /// draft, keeping the cursor on a valid boundary.
    pub fn flush_ime(&mut self, editor_text: &str) -> Result<(), ComposerError> {
        if editor_text == self.buf.text() {
            return Ok(());
        }
        let cursor = self.buf.cursor().min(editor_text.len());
        self.buf.set_text(editor_text.to_owned())?;
        self.buf.set_cursor(cursor);
        Ok(())
    }
}

/// Submission reentrancy guard (`index.tsx:1097-1112`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SubmitGate {
    in_flight: bool,
}

impl SubmitGate {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn is_in_flight(&self) -> bool {
        self.in_flight
    }

    pub fn try_begin(&mut self) -> bool {
        if self.in_flight {
            return false;
        }
        self.in_flight = true;
        true
    }

    pub fn finish(&mut self) {
        self.in_flight = false;
    }

    pub fn enter(&mut self) -> Option<SubmitPermit<'_>> {
        self.try_begin().then_some(SubmitPermit { gate: self })
    }
}

pub struct SubmitPermit<'a> { gate: &'a mut SubmitGate }
impl Drop for SubmitPermit<'_> { fn drop(&mut self) { self.gate.finish(); } }

/// Full composer snapshot taken before the first await of a submission
/// (`index.tsx:1189-1207`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DraftSnapshot {
    pub text: String,
    pub cursor: usize,
    pub mode: PromptMode,
    pub parts: Vec<PastedText>,
}

impl DraftSnapshot {
    /// Restore only into an empty composer; typing made while the request was
    /// in flight always wins (`index.tsx:1203-1209`).
    pub fn restore(&self, composer: &mut Composer) -> bool {
        if !composer.buf.is_empty() {
            return false;
        }
        if composer.buf.set_text(self.text.clone()).is_err() {
            return false;
        }
        composer.buf.set_cursor(self.cursor);
        composer.mode = self.mode;
        true
    }
}

/// Delivery chosen for a prompt (`index.tsx:1097`, `routes/session/index.tsx:754`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    Steer,
    Queue,
}

/// Why a queue delivery was refused, preserving the draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueRejection {
    ShellMode,
    ExitWord,
    SlashCommand,
    EditorSelection,
}

/// What a submission attempt should do before any IO.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmitPlan {
    /// Send immediately (normal delivery).
    Steer,
    /// Enqueue for the running turn.
    Queue,
    /// Blank Enter: commit the current agent/model and promote the first
    /// queued prompt, if any (`index.tsx:1124-1127,1365-1373`).
    BlankPromotion { queued: bool, commit_selection: bool },
    /// Queue delivery refused with a warning; draft preserved.
    Rejected(QueueRejection),
    /// Exit word or an unavailable/disabled path; nothing is sent.
    Exit,
    /// The selected model is not available in this session's location; the
    /// submission is blocked with a warning and the draft preserved
    /// (`component/prompt/index.tsx:1171-1179`).
    ModelUnavailable,
    Ignored,
}

/// Inputs that gate a submission attempt (`index.tsx:1097-1188`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SubmitContext {
    pub mode: PromptMode,
    pub has_session: bool,
    pub autocomplete_visible: bool,
    pub editor_selection: bool,
    pub slash: bool,
    pub disabled: bool,
    pub queued: usize,
    /// The selected model is present in this session's location catalog
    /// (`context/local.tsx:363-365`, `isModelValid`). Defaults to `true` so an
    /// unmodelled location never blocks a submission; a live caller sets it
    /// from the real catalog.
    pub model_available: bool,
}

impl Default for SubmitContext {
    fn default() -> Self {
        Self {
            mode: PromptMode::Normal,
            has_session: true,
            autocomplete_visible: false,
            editor_selection: false,
            slash: false,
            disabled: false,
            queued: 0,
            model_available: true,
        }
    }
}

/// Pure queue-vs-steer decision. Blank input in an existing normal session is
/// meaningful (promotion), while queued shell commands, exit words, slash
/// commands and pending editor selections are refused (`index.tsx:1124-1188`).
#[must_use]
pub fn plan_submit(text: &str, delivery: Delivery, ctx: SubmitContext) -> SubmitPlan {
    if ctx.disabled || ctx.autocomplete_visible {
        return SubmitPlan::Ignored;
    }
    let trimmed = js_trim(text);
    let exit_word = matches!(trimmed, "exit" | "quit" | ":q");
    let blank = trimmed.is_empty();
    if blank && (!ctx.has_session || ctx.mode == PromptMode::Shell || delivery == Delivery::Queue) {
        return match delivery {
            Delivery::Steer if !ctx.has_session || ctx.mode == PromptMode::Shell => {
                // Home/shell blank Enter has no queued promotion target here.
                SubmitPlan::BlankPromotion {
                    queued: ctx.queued > 0 && ctx.has_session,
                    commit_selection: false,
                }
            }
            Delivery::Steer => SubmitPlan::BlankPromotion {
                queued: ctx.queued > 0,
                commit_selection: ctx.queued > 0,
            },
            Delivery::Queue => SubmitPlan::Ignored,
        };
    }
    if delivery == Delivery::Queue {
        if ctx.mode == PromptMode::Shell {
            return SubmitPlan::Rejected(QueueRejection::ShellMode);
        }
        if exit_word {
            return SubmitPlan::Rejected(QueueRejection::ExitWord);
        }
        if ctx.slash {
            return SubmitPlan::Rejected(QueueRejection::SlashCommand);
        }
        if ctx.editor_selection {
            return SubmitPlan::Rejected(QueueRejection::EditorSelection);
        }
    }
    if exit_word {
        return SubmitPlan::Exit;
    }
    // Availability gate (`component/prompt/index.tsx:1171-1179`): a model that
    // is not in the session's location catalog blocks a normal/queued prompt
    // before promotion or delivery, while old labels may still display
    // (`promptDisplay`, `:1537-1573`). Shell mode in a session and slash
    // commands never use the model
    // (`usesModel = !sessionID || mode !== "shell"`).
    let uses_model = !ctx.has_session || ctx.mode != PromptMode::Shell;
    if uses_model && !ctx.slash && !ctx.model_available {
        return SubmitPlan::ModelUnavailable;
    }
    if blank {
        return SubmitPlan::BlankPromotion {
            queued: ctx.queued > 0,
            commit_selection: true,
        };
    }
    match delivery {
        Delivery::Steer => SubmitPlan::Steer,
        Delivery::Queue => SubmitPlan::Queue,
    }
}

/// Ownership of keyboard focus (`index.tsx:752-770`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusTarget {
    Prompt,
    Dialog,
    Nowhere,
}

/// Prompt focus across dialog mounts and prompt remounts. A nonempty dialog
/// stack keeps focus; the prompt only reclaims it after the last dialog
/// closes (`index.tsx:752-761`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PromptFocus {
    dialogs: Vec<String>,
    prompt_focused: bool,
    prompt_focusable: bool,
}

impl PromptFocus {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_dialog(&mut self, id: &str) {
        if !self.dialogs.iter().any(|dialog| dialog == id) {
            self.dialogs.push(id.to_owned());
        }
        self.prompt_focused = false;
        self.prompt_focusable = false;
    }

    pub fn close_dialog(&mut self, id: &str) -> bool {
        let before = self.dialogs.len();
        self.dialogs.retain(|dialog| dialog != id);
        let closed = self.dialogs.len() != before;
        if self.dialogs.is_empty() {
            // The effect refocuses the prompt once the dialog stack empties.
            self.prompt_focusable = true;
            self.prompt_focused = true;
        }
        closed
    }

    /// Slot/plugin updates can remount the background prompt while a dialog is
    /// open; focus stays with the dialog.
    pub fn remount(&mut self) {
        if self.dialogs.is_empty() {
            self.prompt_focusable = true;
            self.prompt_focused = true;
        } else {
            self.prompt_focusable = false;
            self.prompt_focused = false;
        }
    }

    pub fn sync(&mut self, visible: bool, disabled: bool) {
        if !visible || disabled || !self.dialogs.is_empty() {
            self.prompt_focusable = false;
            self.prompt_focused = false;
        } else {
            self.prompt_focusable = true;
            self.prompt_focused = true;
        }
    }

    #[must_use]
    pub fn target(&self) -> FocusTarget {
        if !self.dialogs.is_empty() {
            FocusTarget::Dialog
        } else if self.prompt_focused && self.prompt_focusable {
            FocusTarget::Prompt
        } else {
            FocusTarget::Nowhere
        }
    }

    #[must_use]
    pub fn prompt_focusable(&self) -> bool {
        self.prompt_focusable
    }

    /// Type one character into whichever surface owns focus.
    pub fn type_char(&mut self, prompt: &mut Composer, ch: char) -> FocusTarget {
        match self.target() {
            FocusTarget::Prompt => {
                let _ = prompt.handle_key(Key::Char(ch));
                FocusTarget::Prompt
            }
            FocusTarget::Dialog => FocusTarget::Dialog,
            FocusTarget::Nowhere => FocusTarget::Nowhere,
        }
    }
}

/// Keymap action identifiers from the upstream defaults (`config/keybind.ts`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeymapAction {
    PromptSubmit,
    InputSubmit,
    Queue,
    Newline,
    Complete,
    AutocompletePrevious,
    AutocompleteNext,
    AutocompleteHide,
    CycleAgent,
    CycleAgentReverse,
    Clear,
    LineHome,
    LineEnd,
    Editor,
    Images,
    Stash,
    StashPop,
    StashList,
    Skills,
    Interrupt,
    Background,
    Move,
}

/// A binding is either configured to a chord or explicitly disabled. `"none"`
/// disables the action: components must not supply a fallback of their own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Binding {
    Chord(&'static str),
    Disabled,
}

/// Upstream keymap defaults needed by the composer. Leader is `ctrl+x`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeymapDefaults {
    entries: Vec<(KeymapAction, Binding)>,
}

impl Default for KeymapDefaults {
    fn default() -> Self {
        Self::upstream()
    }
}

impl KeymapDefaults {
    #[must_use]
    pub fn upstream() -> Self {
        Self {
            entries: vec![
                (KeymapAction::PromptSubmit, Binding::Disabled),
                (KeymapAction::InputSubmit, Binding::Chord("return")),
                (KeymapAction::Queue, Binding::Chord("<leader>return")),
                (
                    KeymapAction::Newline,
                    Binding::Chord("shift+return,ctrl+return,alt+return,ctrl+j"),
                ),
                (KeymapAction::Complete, Binding::Chord("tab")),
                (
                    KeymapAction::AutocompletePrevious,
                    Binding::Chord("up,ctrl+p"),
                ),
                (
                    KeymapAction::AutocompleteNext,
                    Binding::Chord("down,ctrl+n"),
                ),
                (KeymapAction::AutocompleteHide, Binding::Chord("escape")),
                (KeymapAction::CycleAgent, Binding::Chord("shift+tab")),
                (KeymapAction::CycleAgentReverse, Binding::Disabled),
                (KeymapAction::Clear, Binding::Chord("ctrl+c")),
                (KeymapAction::LineHome, Binding::Chord("ctrl+a")),
                (KeymapAction::LineEnd, Binding::Chord("ctrl+e")),
                (KeymapAction::Editor, Binding::Chord("<leader>e")),
                (KeymapAction::Images, Binding::Chord("<leader>i")),
                (KeymapAction::Stash, Binding::Disabled),
                (KeymapAction::StashPop, Binding::Disabled),
                (KeymapAction::StashList, Binding::Disabled),
                (KeymapAction::Skills, Binding::Disabled),
                (KeymapAction::Interrupt, Binding::Chord("escape")),
                (KeymapAction::Background, Binding::Chord("ctrl+b")),
                (KeymapAction::Move, Binding::Disabled),
            ],
        }
    }

    #[must_use]
    pub fn binding(&self, action: KeymapAction) -> Option<Binding> {
        self.entries
            .iter()
            .find(|(candidate, _)| *candidate == action)
            .map(|(_, binding)| *binding)
    }

    /// Return the configured chord list, or `None` when disabled/absent.
    #[must_use]
    pub fn chord(&self, action: KeymapAction) -> Option<&str> {
        match self.binding(action)? {
            Binding::Chord(chord) => Some(chord),
            Binding::Disabled => None,
        }
    }

    /// Configure an action to `"none"` (or any chord). Disabled entries never
    /// dispatch, even if a component could interpret the physical key.
    pub fn configure(&mut self, action: KeymapAction, binding: Binding) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|(candidate, _)| *candidate == action)
        {
            entry.1 = binding;
        }
    }

    /// Resolve one chord string to its first matching action. Disabled actions
    /// and `"none"` configurations never match.
    #[must_use]
    pub fn dispatch(&self, chord: &str) -> Option<KeymapAction> {
        self.entries.iter().find_map(|(action, binding)| match binding {
            Binding::Chord(chords)
                if chords
                    .split(',')
                    .any(|candidate| candidate.trim() == chord) =>
            {
                Some(*action)
            }
            _ => None,
        })
    }
}

/// Streaming/retry phase of the session mounted above the prompt
/// (`index.tsx:1674-1983`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TurnPhase {
    #[default]
    Idle,
    Streaming,
    Retrying,
}

/// Transcript rows above the prompt. Retry notices are ordinary entries and
/// are never removed by phase changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TranscriptEntry {
    Retry { attempt: u32, message: String },
}

/// Same-surface prompt chrome; it does not change with the turn phase.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PromptChrome {
    pub surface: &'static str,
    pub input_enabled: bool,
}

/// Prompt availability is independent of the session surfacing a retry
/// (`component/usage.tsx:57-64`, `index.tsx:1674-1983`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PromptSurface {
    phase: TurnPhase,
    transcript: Vec<TranscriptEntry>,
}

impl Default for PromptSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl PromptSurface {
    #[must_use]
    pub fn new() -> Self {
        Self {
            phase: TurnPhase::Idle,
            transcript: Vec::new(),
        }
    }

    pub fn begin_streaming(&mut self) {
        self.phase = TurnPhase::Streaming;
    }

    pub fn retry(&mut self, attempt: u32, message: &str) {
        self.phase = TurnPhase::Retrying;
        self.transcript.push(TranscriptEntry::Retry {
            attempt,
            message: message.to_owned(),
        });
    }

    pub fn finish(&mut self) {
        self.phase = TurnPhase::Idle;
    }

    #[must_use]
    pub const fn phase(&self) -> TurnPhase {
        self.phase
    }

    #[must_use]
    pub fn is_busy(&self) -> bool {
        !matches!(self.phase, TurnPhase::Idle)
    }

    #[must_use]
    pub fn transcript(&self) -> &[TranscriptEntry] {
        &self.transcript
    }

    /// The prompt keeps the same raised surface and stays typeable while the
    /// session streams or retries; only the busy signal changes.
    #[must_use]
    pub const fn chrome(&self) -> PromptChrome {
        PromptChrome {
            surface: "prompt.raised",
            input_enabled: true,
        }
    }
}

/// Result of clearing/interrupting via a control byte.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ControlOutcome {
    ExitShell,
    Cleared(String),
    Inert,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod line_cursor_tests {
    use super::{Composer, EditBuffer, Key};

    #[test]
    fn ctrl_line_home_end_preserve_other_lines_and_unicode_boundaries() {
        let mut buffer = EditBuffer::new();
        buffer.set_text("前 café\n中間 🦀 suffix\n終".to_owned()).unwrap();
        let line_start = "前 café\n".len();
        let line_end = "前 café\n中間 🦀 suffix".len();
        let initial = "前 café\n中間 🦀".len();
        buffer.set_cursor(initial);
        buffer.move_to_line_start();
        assert_eq!(buffer.cursor(), line_start);
        assert_eq!(&buffer.text()[buffer.cursor()..], "中間 🦀 suffix\n終");
        buffer.move_to_line_end();
        assert_eq!(buffer.cursor(), line_end);
        assert_eq!(buffer.text(), "前 café\n中間 🦀 suffix\n終");
        assert_eq!(&buffer.text()[buffer.cursor()..], "\n終");
        assert!(buffer.is_cursor_on_boundary());
    }

    #[test]
    fn composer_home_end_dispatch_is_line_local() {
        let mut composer = Composer::new();
        composer.set_draft("αβ\n世界 🦀 tail").unwrap();
        composer.buffer_mut().set_cursor("αβ\n世界 🦀".len());
        assert!(composer.handle_line_binding(1));
        assert_eq!(composer.buffer().cursor(), "αβ\n".len());
        assert!(composer.handle_line_binding(5));
        assert_eq!(composer.buffer().cursor(), "αβ\n世界 🦀 tail".len());
        assert_eq!(&composer.draft()[composer.buffer().cursor()..], "");
        assert!(composer.buffer().is_cursor_on_boundary());
        assert_eq!(composer.buffer().cursor(), composer.draft().len());
    }

    #[test]
    fn physical_home_end_remain_buffer_operations_and_ctrl_bindings_are_line_local() {
        let mut composer = Composer::new();
        composer.set_draft("a\n世界 tail\nempty\n終").unwrap();
        composer.buffer_mut().set_cursor("a\n世界".len());
        assert_eq!(composer.handle_key(Key::Home), Ok(super::KeyHandled::Edited));
        assert_eq!(composer.buffer().cursor(), 0);
        composer.buffer_mut().set_cursor("a\n世界".len());
        assert!(composer.handle_line_binding(1));
        assert_eq!(composer.buffer().cursor(), "a\n".len());
        assert!(composer.handle_line_binding(5));
        assert_eq!(&composer.draft()[composer.buffer().cursor()..], "\nempty\n終");
    }

    /// CP-05 / `keybind.ts:233,234`: Ctrl-K deletes to the end of the logical
    /// line and Ctrl-U deletes to its start, both line-local and newline-safe.
    #[test]
    fn ctrl_k_and_ctrl_u_delete_to_line_edges() {
        // Ctrl-K removes the cursor-to-line-end span, keeps the newline.
        let mut composer = Composer::new();
        composer.set_draft("first line\nsecond 🦀 tail\nthird").unwrap();
        composer.buffer_mut().set_cursor("first line\nsecond".len());
        assert!(composer.handle_line_binding(11));
        assert_eq!(composer.draft(), "first line\nsecond\nthird");
        assert_eq!(composer.buffer().cursor(), "first line\nsecond".len());
        assert!(composer.buffer().is_cursor_on_boundary());
        // A no-op kill at end of line reports unhandled so the caller can
        // fall through to its other byte-11 arm.
        assert!(!composer.handle_line_binding(11));
        assert_eq!(composer.draft(), "first line\nsecond\nthird");

        // Ctrl-U removes the line-start-to-cursor span, keeps the newline.
        let mut composer = Composer::new();
        composer.set_draft("first line\nsecond 🦀 tail\nthird").unwrap();
        composer.buffer_mut().set_cursor("first line\nsecond 🦀".len());
        assert!(composer.handle_line_binding(21));
        assert_eq!(composer.draft(), "first line\n tail\nthird");
        assert_eq!(composer.buffer().cursor(), "first line\n".len());
        assert!(composer.buffer().is_cursor_on_boundary());
        // At line start there is nothing to kill.
        assert!(!composer.handle_line_binding(21));
    }

    /// The legacy free-function path used by `tui_entry` shares the same
    /// semantics.
    #[test]
    fn apply_line_binding_kills_to_line_edges() {
        let draft = "alpha\nbeta 🦀 gamma";
        let mut cursor = "alpha\nbeta".len();
        assert!(super::apply_line_binding(draft, &mut cursor, 11));
        assert_eq!(cursor, "alpha\nbeta".len());
        let mut cursor = "alpha\nbeta".len();
        let mut owned = draft.to_owned();
        assert!(super::apply_line_binding(&owned, &mut cursor, 21));
        assert_eq!(cursor, "alpha\n".len());
        owned.replace_range("alpha\n".len().."alpha\nbeta".len(), "");
        assert_eq!(owned, "alpha\n 🦀 gamma");
    }
}

#[cfg(test)]
mod keymap_and_submit_tests {
    //! CP-28, CP-29, CP-31, CP-32, CP-33, CP-42
    //! (`config/keybind.ts:128-280`, `component/prompt/index.tsx:707-761`,
    //! `1097-1404`, `routes/session/index.tsx:1590-1658`).

    use super::*;
    use crate::native_paste::{HistoryEntry, PastedText, PromptHistory};

    #[test]
    fn cp28_defaults_disable_prompt_submit_without_component_fallback() {
        let defaults = KeymapDefaults::upstream();
        // `prompt.submit` defaults to none; Enter is owned by `input.submit`.
        assert_eq!(defaults.chord(KeymapAction::PromptSubmit), None);
        assert_eq!(
            defaults.dispatch("return"),
            Some(KeymapAction::InputSubmit)
        );
        assert_eq!(
            defaults.dispatch("shift+tab"),
            Some(KeymapAction::CycleAgent)
        );
        assert_eq!(defaults.dispatch("tab"), Some(KeymapAction::Complete));
        assert_eq!(
            defaults.dispatch("ctrl+j"),
            Some(KeymapAction::Newline)
        );
        assert_eq!(defaults.chord(KeymapAction::CycleAgentReverse), None);
        assert_eq!(
            defaults.dispatch("ctrl+c"),
            Some(KeymapAction::Clear)
        );

        // Configured disablement wins: no component may synthesize the action.
        let mut disabled = KeymapDefaults::upstream();
        disabled.configure(KeymapAction::InputSubmit, Binding::Disabled);
        assert_eq!(disabled.dispatch("return"), None);
        disabled.configure(
            KeymapAction::CycleAgent,
            Binding::Disabled,
        );
        assert_eq!(disabled.dispatch("shift+tab"), None);
        assert_eq!(disabled.dispatch("tab"), Some(KeymapAction::Complete));
    }

    #[test]
    fn cp29_dialog_keeps_focus_across_prompt_remount_and_typing() {
        let mut focus = PromptFocus::new();
        let mut composer = Composer::new();
        focus.remount();
        assert_eq!(focus.target(), FocusTarget::Prompt);
        assert_eq!(
            focus.type_char(&mut composer, 'a'),
            FocusTarget::Prompt
        );
        assert_eq!(composer.draft(), "a");

        focus.open_dialog("models");
        // Slot/catalog update remounts the background prompt.
        focus.remount();
        assert!(!focus.prompt_focusable());
        assert_eq!(focus.target(), FocusTarget::Dialog);
        assert_eq!(
            focus.type_char(&mut composer, 'b'),
            FocusTarget::Dialog
        );
        assert_eq!(composer.draft(), "a", "background prompt never receives it");

        assert!(focus.close_dialog("models"));
        assert_eq!(focus.target(), FocusTarget::Prompt);
        assert_eq!(
            focus.type_char(&mut composer, 'c'),
            FocusTarget::Prompt
        );
        assert_eq!(composer.draft(), "ac");

        focus.sync(false, false);
        assert_eq!(focus.target(), FocusTarget::Nowhere);
        focus.sync(true, true);
        assert_eq!(focus.target(), FocusTarget::Nowhere);
    }

    #[test]
    fn cp30_shell_entry_and_exit_edges_preserve_draft() {
        let mut composer = Composer::new();
        assert_eq!(
            composer.handle_key(Key::Char('!')),
            Ok(KeyHandled::Edited)
        );
        assert_eq!(composer.mode(), PromptMode::Shell);
        assert_eq!(composer.draft(), "", "the trigger is not inserted");

        composer.set_mode(PromptMode::Normal);
        composer.set_draft("ls").unwrap();
        assert_eq!(
            composer.handle_key(Key::Char('!')),
            Ok(KeyHandled::Edited)
        );
        assert_eq!(composer.mode(), PromptMode::Normal);
        assert_eq!(composer.draft(), "ls!", "middle ! is literal text");

        composer.set_mode(PromptMode::Shell);
        composer.buffer_mut().set_cursor(0);
        assert_eq!(composer.handle_key(Key::Esc), Ok(KeyHandled::Edited));
        assert_eq!(composer.mode(), PromptMode::Normal);

        composer.set_mode(PromptMode::Shell);
        composer.buffer_mut().set_cursor(0);
        assert_eq!(
            composer.handle_key(Key::Backspace),
            Ok(KeyHandled::Edited)
        );
        assert_eq!(composer.mode(), PromptMode::Normal);
        assert_eq!(composer.draft(), "ls!");

        composer.set_mode(PromptMode::Shell);
        composer.set_draft("").unwrap();
        assert_eq!(composer.handle_control(3), ControlOutcome::ExitShell);
        assert_eq!(composer.mode(), PromptMode::Normal);

        composer.set_draft("draft").unwrap();
        assert_eq!(
            composer.handle_control(3),
            ControlOutcome::Cleared("draft".to_owned())
        );
        assert_eq!(composer.draft(), "");
        assert_eq!(composer.handle_control(3), ControlOutcome::Inert);
    }

    #[test]
    fn cp30_multiline_history_restores_parts_mode_and_cursor() {
        let mut composer = Composer::new();
        let parts = vec![PastedText {
            text: "one\ntwo\nthree".to_owned(),
            placeholder: "[Pasted ~3 lines]".to_owned(),
            start: 12,
            end: 29,
        }];
        let entry = DraftEntry {
            text: "echo café\necho 世界".to_owned(),
            cursor: "echo café\n".len(),
            mode: PromptMode::Shell,
            parts: parts.clone(),
        };
        let mut history = PromptHistory::new();
        history.append(HistoryEntry {
            prompt: entry.clone(),
        });
        let restored = history.move_through(-1, "").unwrap();
        composer
            .restore_history_entry(&restored.prompt, -1)
            .unwrap();
        assert_eq!(composer.draft(), entry.text);
        // Upstream history entries carry no cursor; walking back lands at the
        // start (`index.tsx:1050`).
        assert_eq!(composer.buffer().cursor(), 0);
        assert_eq!(composer.mode(), PromptMode::Shell);
        assert_eq!(restored.prompt.parts, parts);
        // Walking forward lands at the end (`index.tsx:1090`).
        composer
            .restore_history_entry(&restored.prompt, 1)
            .unwrap();
        assert_eq!(composer.buffer().cursor(), entry.text.len());
    }

    #[test]
    fn cp31_enter_submits_once_and_ime_flush_includes_final_hangul() {
        let mut composer = Composer::new();
        composer.set_draft("안녕").unwrap();
        let mut gate = SubmitGate::new();
        assert_eq!(
            composer.submit_guarded(&mut gate),
            Ok(SubmitOutcome::Sent("안녕".to_owned()))
        );
        assert!(!gate.is_in_flight());

        // A second concurrent dispatch is refused, not turned into a phantom
        // empty prompt.
        assert!(gate.try_begin());
        assert_eq!(
            composer.submit_guarded(&mut gate),
            Err(ComposerError::SubmitInFlight)
        );
        gate.finish();
        assert_eq!(
            composer.submit_guarded(&mut gate),
            Err(ComposerError::EmptyDraft)
        );

        // The final composed character may only exist in the editor text.
        composer.interrupt();
        assert_eq!(
            composer.submit_ime(&mut gate, "한"),
            Ok(SubmitOutcome::Sent("한".to_owned()))
        );
        composer.interrupt();
        assert_eq!(
            composer.submit_ime(&mut gate, ""),
            Err(ComposerError::EmptyDraft)
        );
    }

    #[test]
    fn cp32_snapshot_restores_only_into_an_empty_composer() {
        let parts = vec![PastedText {
            text: "a\nb\nc".to_owned(),
            placeholder: "[Pasted ~3 lines]".to_owned(),
            start: 0,
            end: 17,
        }];
        let mut composer = Composer::new();
        composer.set_draft("old draft 世界").unwrap();
        composer.buffer_mut().set_cursor(3);
        composer.set_mode(PromptMode::Shell);
        let snapshot = composer.snapshot(&parts);
        assert_eq!(snapshot.parts, parts);
        assert_eq!(snapshot.mode, PromptMode::Shell);

        // Typing during the in-flight request survives a failed restore.
        composer.set_draft("newer").unwrap();
        assert!(!snapshot.restore(&mut composer));
        assert_eq!(composer.draft(), "newer");

        composer.set_draft("").unwrap();
        composer.set_mode(PromptMode::Normal);
        assert!(snapshot.restore(&mut composer));
        assert_eq!(composer.draft(), "old draft 世界");
        assert_eq!(composer.buffer().cursor(), 3);
        assert_eq!(composer.mode(), PromptMode::Shell);
    }

    #[test]
    fn cp08_availability_gate_blocks_submit() {
        let normal = SubmitContext::default();
        // An unavailable model blocks normal and queued delivery, blank
        // promotion, and Home submissions, while the draft is preserved.
        let unavailable = SubmitContext {
            model_available: false,
            ..normal
        };
        assert_eq!(
            plan_submit("hello", Delivery::Steer, unavailable),
            SubmitPlan::ModelUnavailable
        );
        assert_eq!(
            plan_submit("hello", Delivery::Queue, unavailable),
            SubmitPlan::ModelUnavailable
        );
        assert_eq!(
            plan_submit("", Delivery::Steer, unavailable),
            SubmitPlan::ModelUnavailable
        );
        assert_eq!(
            plan_submit(
                "hello",
                Delivery::Steer,
                SubmitContext {
                    has_session: false,
                    ..unavailable
                }
            ),
            SubmitPlan::ModelUnavailable
        );
        // Exit word still exits; shell mode and slash commands never use the
        // model; an available selection is unaffected.
        assert_eq!(
            plan_submit("exit", Delivery::Steer, unavailable),
            SubmitPlan::Exit
        );
        assert_eq!(
            plan_submit(
                "hello",
                Delivery::Steer,
                SubmitContext {
                    mode: PromptMode::Shell,
                    ..unavailable
                }
            ),
            SubmitPlan::Steer
        );
        assert_eq!(
            plan_submit(
                "hello",
                Delivery::Steer,
                SubmitContext {
                    slash: true,
                    ..unavailable
                }
            ),
            SubmitPlan::Steer
        );
        assert_eq!(
            plan_submit("hello", Delivery::Steer, normal),
            SubmitPlan::Steer
        );
    }

    #[test]
    fn cp33_queue_versus_steer_and_blank_enter_promotion() {
        let normal = SubmitContext::default();        assert_eq!(
            plan_submit("hello", Delivery::Steer, normal),
            SubmitPlan::Steer
        );
        assert_eq!(
            plan_submit("hello", Delivery::Queue, normal),
            SubmitPlan::Queue
        );
        assert_eq!(
            plan_submit(
                "hello",
                Delivery::Queue,
                SubmitContext {
                    mode: PromptMode::Shell,
                    ..normal
                }
            ),
            SubmitPlan::Rejected(QueueRejection::ShellMode)
        );
        assert_eq!(
            plan_submit(
                "hello",
                Delivery::Queue,
                SubmitContext {
                    slash: true,
                    ..normal
                }
            ),
            SubmitPlan::Rejected(QueueRejection::SlashCommand)
        );
        assert_eq!(
            plan_submit(
                "hello",
                Delivery::Queue,
                SubmitContext {
                    editor_selection: true,
                    ..normal
                }
            ),
            SubmitPlan::Rejected(QueueRejection::EditorSelection)
        );
        assert_eq!(
            plan_submit("exit", Delivery::Queue, normal),
            SubmitPlan::Rejected(QueueRejection::ExitWord)
        );
        assert_eq!(plan_submit("exit", Delivery::Steer, normal), SubmitPlan::Exit);
        assert_eq!(
            plan_submit(
                "hi",
                Delivery::Steer,
                SubmitContext {
                    autocomplete_visible: true,
                    ..normal
                }
            ),
            SubmitPlan::Ignored
        );
        assert_eq!(
            plan_submit("", Delivery::Steer, SubmitContext { queued: 2, ..normal }),
            SubmitPlan::BlankPromotion {
                queued: true,
                commit_selection: true
            }
        );
        assert_eq!(
            plan_submit(
                "",
                Delivery::Steer,
                SubmitContext {
                    has_session: false,
                    queued: 2,
                    ..normal
                }
            ),
            SubmitPlan::BlankPromotion {
                queued: false,
                commit_selection: false
            }
        );
        assert_eq!(
            plan_submit("", Delivery::Queue, normal),
            SubmitPlan::Ignored
        );

        // The promoted draft is the first queued prompt and starts a turn.
        let mut composer = Composer::new();
        composer.set_draft("first").unwrap();
        composer.submit().unwrap();
        composer.set_draft("second").unwrap();
        composer.submit().unwrap();
        composer.set_draft("third").unwrap();
        composer.submit().unwrap();
        composer.interrupt();
        assert_eq!(composer.promote_queued(), Some("second".to_owned()));
        assert!(composer.is_busy());
        assert_eq!(composer.queue_len(), 1);
        assert_eq!(composer.finish_turn(), Some("third".to_owned()));
    }

    #[test]
    fn cp42_retry_notice_survives_and_prompt_chrome_is_independent() {
        let mut surface = PromptSurface::new();
        let idle_chrome = surface.chrome();
        assert_eq!(surface.phase(), TurnPhase::Idle);
        assert!(!surface.is_busy());

        surface.begin_streaming();
        assert!(surface.is_busy());
        assert_eq!(surface.chrome(), idle_chrome);

        surface.retry(2, "network error, retrying");
        assert_eq!(surface.phase(), TurnPhase::Retrying);
        assert!(surface.is_busy());
        assert_eq!(surface.chrome(), idle_chrome, "same raised prompt surface");
        assert_eq!(surface.transcript().len(), 1);

        surface.finish();
        assert!(!surface.is_busy());
        assert_eq!(surface.chrome(), idle_chrome);
        assert_eq!(
            surface.transcript(),
            &[TranscriptEntry::Retry {
                attempt: 2,
                message: "network error, retrying".to_owned()
            }],
            "retry message remains in the transcript"
        );
    }
}

/// Max lines returned by [`ComposerPage::render_lines`].
pub const MAX_PAGE_LINES: usize = 64;
/// Max columns a page line is wrapped to (chars, char-boundary safe).
pub const MAX_PAGE_COLS: usize = 256;

/// Composer page: draft/queue/interrupt state bound to the sessions
/// `tui_state` journey (submit/queue/interrupt), plus bounded render lines.
/// Pure state only: no rendering backend, no IO. `tui_entry` wires this to
/// real session state later.
#[derive(Clone, Debug, Default)]
pub struct ComposerPage {
    composer: Composer,
}

impl ComposerPage {
    #[must_use]
    pub fn new() -> Self {
        Self {
            composer: Composer::new(),
        }
    }

    #[must_use]
    pub fn composer(&self) -> &Composer {
        &self.composer
    }

    pub fn composer_mut(&mut self) -> &mut Composer {
        &mut self.composer
    }

    #[must_use]
    pub fn draft(&self) -> &str {
        self.composer.draft()
    }

    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.composer.busy
    }

    #[must_use]
    pub fn queue_len(&self) -> usize {
        self.composer.queue.len()
    }

    /// Atomically adopt `(draft, busy, queue)` observed from sessions
    /// `tui_state`. Validates bounds first; on `Err` the page is untouched.
    pub fn set_from_session(
        &mut self,
        draft: &str,
        busy: bool,
        queue: &[String],
    ) -> Result<(), ComposerError> {
        if queue.len() > BUSY_QUEUE_CAP {
            return Err(ComposerError::QueueFull {
                limit: BUSY_QUEUE_CAP,
            });
        }
        if draft.len() > MAX_DRAFT_BYTES {
            return Err(ComposerError::DraftTooLong {
                bytes: draft.len(),
                limit: MAX_DRAFT_BYTES,
            });
        }
        for q in queue {
            if q.len() > MAX_DRAFT_BYTES {
                return Err(ComposerError::DraftTooLong {
                    bytes: q.len(),
                    limit: MAX_DRAFT_BYTES,
                });
            }
        }
        self.composer.set_draft(draft)?;
        self.composer.busy = busy;
        self.composer.queue.clear();
        self.composer.queue.extend(queue.iter().cloned());
        Ok(())
    }

    /// Bounded render lines for the native shell: status header (idle/busy +
    /// queue depth), wrapped draft lines, queued previews. Every line is
    /// wrapped to `width` chars (clamped to `1..=MAX_PAGE_COLS`, char-wise
    /// so no code point splits); total lines capped at [`MAX_PAGE_LINES`]
    /// with an explicit truncation marker.
    #[must_use]
    pub fn render_lines(&self, width: usize) -> Vec<String> {
        let w = width.clamp(1, MAX_PAGE_COLS);
        let mut lines: Vec<String> = Vec::new();
        let state = if self.composer.busy { "busy" } else { "idle" };
        let header = format!(
            "composer [{}] queue {}/{}",
            state,
            self.composer.queue.len(),
            BUSY_QUEUE_CAP
        );
        push_wrapped(&mut lines, &header, w);
        if self.composer.draft().is_empty() {
            push_wrapped(&mut lines, "(empty)", w);
        } else {
            for segment in self.composer.draft().split('\n') {
                if segment.is_empty() {
                    lines.push(String::new());
                } else {
                    push_wrapped(&mut lines, segment, w);
                }
                if lines.len() >= MAX_PAGE_LINES {
                    break;
                }
            }
        }
        for (i, q) in self.composer.queue.iter().enumerate() {
            if lines.len() >= MAX_PAGE_LINES {
                break;
            }
            let first = q.split('\n').next().unwrap_or("");
            push_wrapped(&mut lines, &format!("queued[{i}]: {first}"), w);
        }
        lines.truncate(MAX_PAGE_LINES);
        if self.composer.queue.len() + draft_line_count(self.composer.draft()) + 1 > MAX_PAGE_LINES
        {
            if let Some(last) = lines.last_mut() {
                *last = "... (truncated)".to_string();
            }
        }
        lines
    }
}

/// Wrap `s` char-wise into chunks of `w` chars.
fn push_wrapped(out: &mut Vec<String>, s: &str, w: usize) {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        out.push(String::new());
        return;
    }
    for chunk in chars.chunks(w) {
        out.push(chunk.iter().collect());
    }
}

/// Draft segments (`\n`-split) for the truncation estimate.
fn draft_line_count(draft: &str) -> usize {
    if draft.is_empty() {
        return 1;
    }
    draft.split('\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F2: the production paste handler must insert at the cursor through the
    /// real paste machinery, not append. A short body inserts at the cursor
    /// and advances it; a long body folds into a tracked placeholder.
    #[test]
    fn insert_paste_at_cursor_lands_at_the_focus_and_folds_long_bodies() {
        use crate::native_paste::{PasteMode, PastedText};
        // Short paste in the middle of a draft lands at the cursor.
        let mut draft = "helloworld".to_owned();
        let mut cursor = 5;
        let mut parts: Vec<PastedText> = Vec::new();
        insert_paste_at_cursor(&mut draft, &mut cursor, &mut parts, " ", PasteMode::Fold, 4096)
            .expect("a boundary insert is admitted");
        assert_eq!(draft, "hello world");
        assert_eq!(cursor, 6, "the cursor advances past the inserted text");
        assert!(parts.is_empty(), "a short paste records no folded part");

        // A multi-line body folds into a tracked placeholder at the cursor.
        let mut draft = "ab".to_owned();
        let mut cursor = 1;
        let mut parts: Vec<PastedText> = Vec::new();
        insert_paste_at_cursor(&mut draft, &mut cursor, &mut parts, "l1\nl2\nl3", PasteMode::Fold, 4096)
            .expect("a fold is admitted");
        assert_eq!(draft, "a[Pasted ~3 lines] b");
        assert_eq!(cursor, draft.find(']').unwrap() + 1 + 1);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].placeholder, "[Pasted ~3 lines]");

        // `full` mode never folds: the literal normalized text is inserted.
        let mut draft = String::new();
        let mut cursor = 0;
        let mut parts: Vec<PastedText> = Vec::new();
        insert_paste_at_cursor(&mut draft, &mut cursor, &mut parts, "l1\nl2\nl3", PasteMode::Full, 4096)
            .expect("full mode is admitted");
        assert_eq!(draft, "l1\nl2\nl3");
        assert!(parts.is_empty());
    }

    /// CP-36: a raw terminal body carrying ANSI escape sequences, pasted
    /// through the production handler, is normalized (stripped + CRLF folded)
    /// before it reaches the draft. The live `tui_entry.rs` paste arm calls
    /// this; `plan_paste` runs `normalize_paste` (`index.tsx:1430`). A short
    /// pure-escape body must come out byte-identical to the visible text.
    #[test]
    fn cp36_insert_paste_at_cursor_strips_ansi_from_pasted_body() {
        use crate::native_paste::PasteMode;

        let mut draft = "ab".to_owned();
        let mut cursor = 1;
        let mut parts = Vec::new();
        insert_paste_at_cursor(
            &mut draft,
            &mut cursor,
            &mut parts,
            "\x1b[31mre\x1b[0md\r\nnext",
            PasteMode::Full,
            4096,
        )
        .expect("a boundary insert is admitted");
        assert_eq!(draft, "ared\nnextb", "ANSI escapes must not reach the draft");
        assert!(
            !draft.contains('\x1b'),
            "no ESC byte may survive into the draft"
        );

        let mut draft = String::new();
        let mut cursor = 0;
        let mut parts = Vec::new();
        insert_paste_at_cursor(
            &mut draft,
            &mut cursor,
            &mut parts,
            "\x1b]0;title\x07text\x1bPpayload\x1b\\tail",
            PasteMode::Full,
            4096,
        )
        .expect("a boundary insert is admitted");
        assert_eq!(draft, "texttail");
        assert!(parts.is_empty(), "ANSI stripping yields no folded part");
    }

    /// F2 review fix: a large multi-line paste whose RAW bytes exceed the
    /// draft budget still folds into a small tracked placeholder, because the
    /// raw-size gate lives in the planner (which measures the bytes actually
    /// inserted), not in a pre-check (`prompt/index.tsx:1462-1474`). Re-pasting
    /// the same body next to the placeholder expands it instead of adding a
    /// second part.
    #[test]
    fn insert_paste_at_cursor_folds_a_large_body_within_the_budget() {
        use crate::native_paste::{PasteMode, PastedText};
        let body = "line\n".repeat(400); // 2000 raw bytes, one folded placeholder
        let mut draft = "keep".to_owned();
        let mut cursor = 4;
        let mut parts: Vec<PastedText> = Vec::new();
        insert_paste_at_cursor(&mut draft, &mut cursor, &mut parts, &body, PasteMode::Fold, 64)
            .expect("a folded placeholder fits even though the raw body exceeds the budget");
        assert_eq!(parts.len(), 1);
        assert!(draft.contains(&parts[0].placeholder));
        assert!(draft.len() <= 64, "only the placeholder bytes were inserted");

        // Re-pasting the identical body adjacent to the placeholder expands it
        // in place and consumes the tracked part
        // (`expandTrackedPastedText`, `prompt/index.tsx:1129,1440-1443`).
        insert_paste_at_cursor(&mut draft, &mut cursor, &mut parts, &body, PasteMode::Fold, 4096)
            .expect("an adjacent identical re-paste expands");
        assert!(parts.is_empty(), "expansion consumes the tracked part");
        // Expansion restores the TRIMMED recorded content (`js_trim`,
        // `index.tsx:1431`), leaving the separating space in place.
        assert_eq!(draft, format!("keep{} ", body.trim_end()));
    }

    #[test]
    fn grapheme_navigation_and_delete_preserve_flags_keycaps_spacing_prepend_tamil_and_zwj() {
        let cases = ["🇺🇸", "1️⃣", "\u{0600}ا", "நி", "é", "👨‍👩‍👧‍👦"];
        for cluster in cases {
            let mut buf = EditBuffer::new();
            buf.insert_text(&format!("x{cluster}y")).unwrap();
            buf.move_to_end();
            assert!(buf.move_left());
            assert!(buf.backspace(), "backspace must remove {cluster:?} as one cluster");
            assert_eq!(buf.text(), "xy", "cluster was split: {cluster:?}");
            buf.set_text(format!("x{cluster}y")).unwrap();
            buf.move_to_start();
            assert!(buf.move_right());
            assert!(buf.delete_forward());
            assert_eq!(buf.text(), "xy", "forward delete split: {cluster:?}");
        }
    }

    #[test]
    fn vertical_navigation_keeps_grapheme_boundaries_for_all_fixture_clusters() {
        let clusters = ["🇺🇸", "1️⃣", "\u{0600}ا", "நி", "é", "👨‍👩‍👧‍👦"];
        for cluster in clusters {
            let text = format!("a{cluster}b\nx{cluster}y");
            let mut buf = EditBuffer::new();
            buf.insert_text(&text).unwrap();
            buf.set_cursor(format!("a{cluster}b\nx{cluster}").len());
            assert!(buf.move_up());
            assert!(buf.is_cursor_on_boundary());
            assert!(buf.backspace());
            assert_eq!(buf.text(), format!("ab\nx{cluster}y"));
            assert!(buf.undo());
            assert!(buf.is_cursor_on_boundary());
            assert!(buf.move_down());
            assert!(buf.is_cursor_on_boundary());
        }
    }

    #[test]
    fn grapheme_edit_preserves_multiline_newlines() {
        let mut buf = EditBuffer::new();
        buf.insert_text("one\n🇺🇸\nthree").unwrap();
        buf.set_cursor("one\n🇺🇸".len());
        assert!(buf.backspace());
        assert_eq!(buf.text(), "one\n\nthree");
        assert!(buf.is_cursor_on_boundary());
    }

    #[test]
    fn emoji_edit_never_splits_code_point() {
        let mut buf = EditBuffer::new();
        buf.insert_text("a🦀b").unwrap();
        assert!(buf.is_cursor_on_boundary());
        assert_eq!(buf.len_chars(), 3);
        // Cursor at end; step left past 'b' then delete the crab whole.
        assert!(buf.move_left());
        assert!(buf.is_cursor_on_boundary());
        assert!(buf.backspace());
        assert_eq!(buf.text(), "ab");
        assert!(buf.is_cursor_on_boundary());
        // Left moves by whole scalar: 'b' is 1 byte, emoji was 4.
        buf.set_text("x🦀".to_owned()).unwrap();
        buf.move_to_end();
        assert!(buf.move_left());
        assert_eq!(buf.cursor(), 1);
        assert!(buf.is_cursor_on_boundary());
    }

    #[test]
    fn zwj_emoji_deletes_as_one_cluster_without_corruption() {
        let mut buf = EditBuffer::new();
        buf.insert_text("👩‍💻").unwrap(); // woman technologist: scalar, ZWJ, scalar
        assert!(buf.is_cursor_on_boundary());
        assert!(buf.backspace());
        assert_eq!(buf.text(), "");
        assert!(buf.is_cursor_on_boundary());
    }

    #[test]
    fn wide_cjk_and_tamil_edit_safe() {
        let mut buf = EditBuffer::new();
        buf.insert_text("日本語").unwrap();
        assert_eq!(buf.len_bytes(), 9);
        assert_eq!(buf.len_chars(), 3);
        buf.move_to_start();
        assert!(buf.move_right());
        assert_eq!(buf.cursor(), 3); // one CJK scalar, not one byte
        assert!(buf.is_cursor_on_boundary());
        assert!(buf.delete_forward());
        assert_eq!(buf.text(), "日語");

        let mut tamil = EditBuffer::new();
        tamil.insert_text("தமிழ்").unwrap();
        assert!(tamil.is_cursor_on_boundary());
        tamil.move_to_end();
        while tamil.backspace() {
            assert!(tamil.is_cursor_on_boundary());
        }
        assert_eq!(tamil.text(), "");
    }

    #[test]
    fn combining_mark_never_orphans_bytes() {
        let mut buf = EditBuffer::new();
        buf.insert_char('e').unwrap();
        buf.insert_char('\u{301}').unwrap(); // combining acute
        assert_eq!(buf.text(), "é");
        assert!(buf.is_cursor_on_boundary());
        assert!(buf.backspace());
        // EditBuffer's upstream contract is grapheme-aware deletion, so the
        // base and combining acute form one deletion unit.
        assert_eq!(buf.text(), "");
        assert!(buf.is_cursor_on_boundary());
    }

    #[test]
    fn bracketed_paste_never_submits_or_queues() {
        let mut c = Composer::new();
        let frame = format!("{PASTE_BEGIN}rm -rf /tmp/x\n:quit\nhello{PASTE_END}");
        let body = unwrap_bracketed(&frame).expect("framed paste unwraps");
        let out = c.apply_paste(body).unwrap();
        assert_eq!(
            out,
            PasteOutcome::Inserted {
                bytes: body.len(),
                chars: body.chars().count()
            }
        );
        // Gate inserted literally and submitted nothing.
        assert_eq!(c.draft(), "rm -rf /tmp/x\n:quit\nhello");
        assert!(!c.is_busy());
        assert_eq!(c.queue_len(), 0);
        // Newlines from the paste did not split into queued drafts.
        assert_eq!(c.queued().len(), 0);
        // Submission still requires an explicit submit key.
        assert_eq!(c.handle_key(Key::Enter), Ok(KeyHandled::Submitted));
        assert!(c.is_busy());
    }

    #[test]
    fn unframed_input_is_not_a_paste() {
        assert_eq!(unwrap_bracketed("plain text"), None);
        assert_eq!(unwrap_bracketed(&format!("{PASTE_BEGIN}half")), None);
        assert_eq!(
            unwrap_bracketed(&format!("{PASTE_BEGIN}a\nb{PASTE_END}")),
            Some("a\nb")
        );
    }

    #[test]
    fn oversize_paste_rejected_without_mutation() {
        let mut c = Composer::new();
        c.set_draft("keep me").unwrap();
        let big = "x".repeat(MAX_PASTE_BYTES + 1);
        let bytes = big.len();
        assert_eq!(
            c.apply_paste(&big),
            Err(ComposerError::PasteTooLarge {
                bytes,
                limit: MAX_PASTE_BYTES
            })
        );
        assert_eq!(c.draft(), "keep me");
        assert!(!c.is_busy());
        assert_eq!(c.queue_len(), 0);
        // Exactly at cap is admitted.
        let mut empty = Composer::new();
        let ok = "y".repeat(MAX_PASTE_BYTES);
        assert!(empty.apply_paste(&ok).is_ok());
        assert_eq!(empty.buffer().len_bytes(), MAX_PASTE_BYTES);
    }

    #[test]
    fn paste_capped_by_total_draft_budget() {
        let mut c = Composer::new();
        c.set_draft(&"z".repeat(MAX_DRAFT_BYTES - 8)).unwrap();
        assert_eq!(
            c.apply_paste("123456789"),
            Err(ComposerError::DraftTooLong {
                bytes: MAX_DRAFT_BYTES + 1,
                limit: MAX_DRAFT_BYTES
            })
        );
        assert_eq!(c.buffer().len_bytes(), MAX_DRAFT_BYTES - 8);
    }

    #[test]
    fn keymap_enter_and_ctrlj_mirror() {
        assert_eq!(
            decide_key(Key::Enter, SubmitKeymap::Enter),
            KeyAction::Submit
        );
        assert_eq!(
            decide_key(Key::CtrlJ, SubmitKeymap::Enter),
            KeyAction::Newline
        );
        assert_eq!(
            decide_key(Key::Enter, SubmitKeymap::CtrlJ),
            KeyAction::Newline
        );
        assert_eq!(
            decide_key(Key::CtrlJ, SubmitKeymap::CtrlJ),
            KeyAction::Submit
        );
        assert_eq!(
            decide_key(Key::ShiftEnter, SubmitKeymap::Enter),
            KeyAction::Newline
        );
        assert_eq!(
            decide_key(Key::ShiftEnter, SubmitKeymap::CtrlJ),
            KeyAction::Newline
        );

        let mut enter = Composer::with_keymap(SubmitKeymap::Enter);
        enter.set_draft("hi").unwrap();
        assert_eq!(enter.handle_key(Key::CtrlJ), Ok(KeyHandled::Edited));
        assert_eq!(enter.draft(), "hi\n"); // newline, not submit
        assert!(!enter.is_busy());

        let mut ctrlj = Composer::with_keymap(SubmitKeymap::CtrlJ);
        ctrlj.set_draft("hi").unwrap();
        assert_eq!(ctrlj.handle_key(Key::Enter), Ok(KeyHandled::Edited));
        assert_eq!(ctrlj.draft(), "hi\n");
        assert!(!ctrlj.is_busy());
        assert_eq!(ctrlj.handle_key(Key::CtrlJ), Ok(KeyHandled::Submitted));
    }

    #[test]
    fn raw_enter_and_ctrlj_bytes_follow_decide_key_for_both_maps() {
        for (map, cr, lf) in [
            (SubmitKeymap::Enter, KeyAction::Submit, KeyAction::Newline),
            (SubmitKeymap::CtrlJ, KeyAction::Newline, KeyAction::Submit),
        ] {
            assert_eq!(decide_byte(b'\r', map), Some(cr));
            assert_eq!(decide_byte(b'\n', map), Some(lf));
        }
    }

    #[test]
    fn busy_queue_bounded_fifo_at_32() {
        let mut c = Composer::new();
        c.set_draft("first").unwrap();
        assert_eq!(c.submit(), Ok(SubmitOutcome::Sent("first".to_owned())));
        assert!(c.is_busy());
        for i in 0..BUSY_QUEUE_CAP {
            c.set_draft(&format!("q{i}")).unwrap();
            assert_eq!(c.submit(), Ok(SubmitOutcome::Queued), "admit {i}");
        }
        assert_eq!(c.queue_len(), BUSY_QUEUE_CAP);
        c.set_draft("overflow").unwrap();
        assert_eq!(
            c.submit(),
            Err(ComposerError::QueueFull {
                limit: BUSY_QUEUE_CAP
            })
        );
        assert_eq!(c.queue_len(), BUSY_QUEUE_CAP);
        // FIFO drain in admission order.
        for i in 0..BUSY_QUEUE_CAP {
            assert_eq!(c.finish_turn(), Some(format!("q{i}")));
            assert!(c.is_busy());
        }
        assert_eq!(c.finish_turn(), None);
        assert!(!c.is_busy());
    }

    #[test]
    fn interrupt_preserves_draft_and_queue() {
        let mut c = Composer::new();
        c.set_draft("live").unwrap();
        c.submit().unwrap();
        c.set_draft("waiting").unwrap();
        c.submit().unwrap();
        c.interrupt();
        assert!(!c.is_busy());
        assert_eq!(c.draft(), "waiting");
        assert_eq!(c.queue_len(), 1);
        // Resubmit after interrupt sends immediately again.
        c.set_draft("retry").unwrap();
        assert!(matches!(c.submit(), Ok(SubmitOutcome::Sent(_))));
    }

    #[test]
    fn multiline_up_down_keeps_char_column() {
        let mut c = Composer::new();
        c.set_draft("ab\ncdef\nz").unwrap(); // cursor at end: line 2, col 1
        assert!(c.buffer_mut().move_up());
        assert_eq!(&c.draft()[..c.buffer().cursor()], "ab\nc");
        assert!(c.buffer().is_cursor_on_boundary());
        assert!(c.buffer_mut().move_down());
        assert_eq!(c.buffer().cursor(), c.draft().len());
        assert!(c.buffer_mut().move_up());
        assert!(c.buffer_mut().move_up());
        assert!(!c.buffer_mut().move_up()); // top line: no-op
                                            // Column clamps on short lines: end of "cdef" down to "z".
        c.set_draft("ab\ncdef\nz").unwrap();
        c.buffer_mut().move_to_start();
        c.buffer_mut().move_down();
        c.buffer_mut().move_to_end();
        // cursor now end of line 1 ("cdef"); move down clamps to end of "z".
        c.buffer_mut().move_up(); // back to line 0 first for determinism
        c.buffer_mut().move_down();
        c.buffer_mut().move_to_end();
        assert!(c.buffer().is_cursor_on_boundary());
    }

    #[test]
    fn undo_restores_last_edit() {
        let mut buf = EditBuffer::new();
        assert!(!buf.undo());
        buf.insert_text("hello").unwrap();
        buf.backspace();
        assert_eq!(buf.text(), "hell");
        assert!(buf.undo());
        assert_eq!(buf.text(), "hello");
        assert!(buf.is_cursor_on_boundary());
    }

    #[test]
    fn empty_and_oversize_drafts_rejected() {
        let mut c = Composer::new();
        assert_eq!(c.submit(), Err(ComposerError::EmptyDraft));
        c.set_draft("   ").unwrap();
        assert_eq!(c.submit(), Err(ComposerError::EmptyDraft));
        let big = "x".repeat(MAX_DRAFT_BYTES + 1);
        assert!(c.set_draft(&big).is_err());
        assert_eq!(c.draft(), "   ");
    }

    #[test]
    fn page_renders_draft_queue_and_interrupt_state() {
        let mut page = ComposerPage::new();
        page.composer_mut().set_draft("hello\nworld").unwrap();
        let idle = page.render_lines(80);
        assert!(idle.iter().any(|l| l.contains("idle")), "idle badged");
        assert!(idle.iter().any(|l| l.contains("hello")), "draft shown");
        assert!(idle.iter().any(|l| l.contains("queue 0/")), "queue shown");
        page.composer_mut().submit().unwrap();
        page.composer_mut().set_draft("waiting").unwrap();
        page.composer_mut().submit().unwrap();
        let busy = page.render_lines(80);
        assert!(busy.iter().any(|l| l.contains("busy")), "busy badged");
        assert!(
            busy.iter().any(|l| l.contains("queue 1/")),
            "queued count shown"
        );
        page.composer_mut().interrupt();
        let back = page.render_lines(80);
        assert!(
            back.iter().any(|l| l.contains("idle")),
            "interrupt back to idle"
        );
        assert!(
            back.iter().any(|l| l.contains("waiting")),
            "draft preserved"
        );
    }

    #[test]
    fn page_adopts_sessions_snapshot_atomically() {
        let mut page = ComposerPage::new();
        page.composer_mut().set_draft("local").unwrap();
        page.set_from_session("remote", true, &["q0".to_owned()])
            .unwrap();
        assert_eq!(page.draft(), "remote");
        assert!(page.is_busy());
        assert_eq!(page.queue_len(), 1);
        // Oversize queue rejected, prior state untouched.
        let big: Vec<String> = (0..=BUSY_QUEUE_CAP).map(|i| format!("q{i}")).collect();
        assert_eq!(
            page.set_from_session("other", false, &big),
            Err(ComposerError::QueueFull {
                limit: BUSY_QUEUE_CAP
            })
        );
        assert_eq!(page.draft(), "remote");
        assert!(page.is_busy());
        // Oversize draft rejected, prior state untouched.
        let huge = "x".repeat(MAX_DRAFT_BYTES + 1);
        assert!(page.set_from_session(&huge, false, &[]).is_err());
        assert_eq!(page.draft(), "remote");
    }

    #[test]
    fn page_lines_bounded_and_char_safe() {
        let mut page = ComposerPage::new();
        page.composer_mut().set_draft("日本語🦀\n第二行").unwrap();
        let lines = page.render_lines(6);
        assert!(lines.len() <= MAX_PAGE_LINES, "line count bounded");
        for l in &lines {
            assert!(l.chars().count() <= 6 + 2, "line {l:?} exceeds width");
        }
        assert!(lines.iter().any(|l| l.contains('日')), "CJK kept");
        let empty = ComposerPage::new().render_lines(80);
        assert!(empty.iter().any(|l| l.contains("(empty)")));
        let wide = page.render_lines(10_000);
        for l in &wide {
            assert!(l.chars().count() <= MAX_PAGE_COLS + 2);
        }
    }
}
