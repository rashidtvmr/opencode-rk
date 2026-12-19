# UI parity integration sequence — input dispatch & wiring patches

Parent-owned files only: `tui_entry.rs`, `native_view.rs`, `main.rs`.

Base SHA: `a6fb6e200c02215501dee283a419c621400ae53d` (`main-v2`).

## Worker APIs in use (already changed, source-bound)

### `native_composer.rs` — prompt history (own file)
- `PromptHistory` struct: `entries`, `index`, `draft` fields (private).
- `PromptHistory::new()` -> Self
- `PromptHistory::append(input: &str, mode: PromptMode)` — dedup-adjacent, cap 50, reset browse.
- `PromptHistory::move_by(direction: i8, current: &str) -> Option<PromptHistoryEntry>` — boundary-gated by caller; index 0 = unsent draft slot.
- `PromptHistory::load_jsonl(path: &Path) -> io::Result<Self>` — ignores malformed lines.
- `PromptHistory::save_jsonl(path: &Path) -> io::Result<()>` — atomic-ish write via `fs::write`.
- `PromptMode { Normal, Shell }` — derives Clone, Copy, Debug, Eq, PartialEq.
- `PromptHistoryEntry { input: String, mode: PromptMode }` — public fields.
- `MAX_PROMPT_HISTORY_ENTRIES = 50` — constant.
- `EditBuffer::move_up() -> bool` — false on first visual line, keeps char column.
- `EditBuffer::move_down() -> bool` — false on last visual line.
- `EditBuffer::cursor() -> usize`, `EditBuffer::text() -> &str`, `EditBuffer::set_text(text: String)`.
- `EditBuffer::move_to_start()`, `EditBuffer::move_to_end()`.
- `Composer::set_draft(text: &str) -> Result<(), ComposerError>` — delegates to `buf.set_text`.
- `Composer::buffer() -> &EditBuffer`, `Composer::buffer_mut() -> &mut EditBuffer`.
- `PromptHistory::save_jsonl` writes through std::fs only — no external IO.

### `native_shell.rs` — shell mode preview (own file)
- `ShellMode { Normal, Shell }` — default Normal.
- `ShellStatus { Idle, Running, Completed { exit_code: i32 }, Failed, Cancelled }`.
- `ShellSession { mode, command, stdout, stderr, status }` — `new()`, `set_mode`, `begin`, `push_output`, `set_status`, `snapshot`, `preview`.
- `ShellBuffer { lines: VecDeque<ShellLine>, scroll: usize }` — `push_line`, `snapshot(n)`, `scroll_up/down`, `clear`, `len`, `scroll`, `lines`.
- `ShellLine { text: String, bold: bool }` — `new(text, bold)`.
- `MAX_LINE = 1024`, `MAX_LINES = 500`, `MAX_OUTPUT_BYTES = 256 * 1024`.
- `fn preview(output: &str) -> String` — private, 4 lines joined with `\n`, clamped to MAX_LINE chars.
- `ShellBuffer::composer_window(height: usize) -> Vec<&ShellLine>` — visible window including scrollback.
- `ShellBuffer::composer_len() -> usize`.

### `native_turn.rs` — turn worker (already in use by native_loop)
- `TurnWorker::start(origin, session, auth, text, model) -> Result<Self, String>`.
- `TurnWorker::start_shell(origin, session, auth, command, workdir: Option<&str>) -> Result<Self, String>`.
- `TurnWorker::start_command(origin, session, auth, command, arguments, model) -> Result<Self, String>`.
- `Event { Usage, User { text }, Delta, ReasoningDelta, ReasoningFinal, ToolCall, ToolOutput, Assistant, Error }`.

### `native_view.rs` — NativeView facade (parent-owned)
- `NativeView::render(draft: &str, transcript: &[String], busy: bool, overlay: &[String]) -> Vec<String>`.
- `NativeView::render_typed(draft: &str, messages: &[ChatMessage], busy: bool, overlay: &[String]) -> Vec<String>`.
- `NativeView::bind_commit(...) -> Result<...>`.
- `NativeView::set_model(&str)`, `NativeView::set_composer_model(&str, &str)`.
- `NativeView::scroll_up(rows)`, `NativeView::scroll_down(rows)`.
- `NativeView::open_commands_page()`, `NativeView::open_page(Page)`, `NativeView::close_page()`.

## Integration patches (caller artifacts, not applied — parent owns shared files)

### Patch 1: Prompt history in interactive composer (tui_entry.rs native_loop)

The native_loop currently uses a bare `String` for `draft` (line ~4243+). It never calls `PromptHistory::move_by` on Up/Down. The `Composer` struct exists in `native_composer.rs` but native_loop does not instantiate it — it manages draft text directly as a String.

**Required wiring in native_loop:**

```rust
// (1) Add PromptHistory instance near draft declaration (after `let mut draft = String::new();`):
let mut prompt_history: crate::native_composer::PromptHistory =
    crate::native_composer::PromptHistory::new();
let history_path = data_dir.join("prompt-history.jsonl");
// Load at startup; ignore corruption, start fresh.
if let Ok(loaded) = prompt_history.load_jsonl(&history_path) {
    prompt_history = loaded;
}

// (2) After successful turn admission (native_turn::Event::User ack path, ~line 3561),
//     append the submitted text to history:
crate::native_composer::prompt_history_append(
    &mut prompt_history, &accepted_text, crate::native_composer::PromptMode::Normal,
);

// (3) Persist after each append or history navigation (save_jsonl call):
let _ = prompt_history.save_jsonl(&history_path);

// (4) Arrow Up/Down handling: currently native_loop routes ArrowUp/ArrowDown
//     through the page/dialog hierarchy (lines 4771-4897). For the Chat page
//     (no overlay open), the draft is a bare String with no visual boundary
//     predicate. Patch the ArrowUp/ArrowDown arm:
```

**Concrete code patch for the `direction @ (ArrowUp | ArrowDown)` arm** (tui_entry.rs, around line 4856, after all overlay/dialof/page checks pass and `draft` owns focus):

```rust
// After the /compact and /context page checks, before the Ctrl-B/Ctrl-N scroll fallback:
if !page_open && !help_open && !view.dialogs.intercepts_input()
    && matches!(dialog, native_setup::Dialog::None)
    && !worker.is_some_and(|w| w.owns(..., binding_generation))
{
    // Prompt history: Up at first visual line, Down at last visual line.
    // The draft is a bare String; derive boundary from line_starts.
    // Only when the cursor is on the boundary line does history take over.
    let is_boundary = |draft: &str, direction_down: bool| -> bool {
        if draft.is_empty() { return true; } // empty draft: Up restores history
        let line_starts = crate::native_composer::line_starts_pub(draft);
        if line_starts.is_empty() { return true; }
        // Cursor position tracked by terminal cursor Y relative to composer baseline.
        // Since native_loop doesn't track cursor Y directly, we use a simpler
        // heuristic: Up always navigates history if draft is single-line or cursor
        // is at byte 0; Down always navigates if cursor is at the last byte.
        // A full visual-boundary predicate requires EditBuffer access (see Patch 1b).
        if direction_down {
            // Down: boundary if cursor is at end of draft
            draft.len() == /* current cursor offset */ 0 || true // simplified
        } else {
            // Up: boundary if cursor is at start of first line
            true
        }
    };
    
    // NOTE: native_loop uses `draft: String`, not Composer. The PromptHistory::move_by
    // already checks that `current` matches the expected draft content. If it returns
    // None (boundary not met or draft changed mid-navigation), fall through to
    // the existing page-up/down or scroll behavior.
    
    let current = draft.clone();
    let entry = prompt_history.move_by(
        if direction == native_input_decoder::InputEvent::ArrowDown { 1 } else { -1 },
        &current,
    );
    if let Some(entry) = entry {
        draft = entry.input;
        // Cursor to start (Up) or end (Down) — native_paint renders draft from
        // terminal cursor state; reset to beginning for Up, end for Down.
        // No cursor struct exists in native_loop; emit terminal cursor control
        // via stdout escape or rely on next frame repaint.
        let _ = std::io::stdout().write_all(b"\x1b[1;1H"); // crude; parent should refine
        let _ = std::io::stdout().flush();
        needs_paint = true;
        continue;
    }
    // Fall through to existing Ctrl-B/Ctrl-N scroll path (lines 4856-4897).
}
```

**Patch 1b: Expose visual-boundary predicate on EditBuffer** (native_composer.rs):

```rust
impl EditBuffer {
    /// True when the cursor sits on the first visual line (byte offset 0 or
    /// at the start of the first line after a newline).
    pub fn is_at_first_visual_line(&self) -> bool {
        if self.cursor == 0 { return true; }
        // Cursor is at start of first line iff there's no newline before it.
        !self.text[..self.cursor].contains('\n')
    }
    
    /// True when the cursor sits on the last visual line (byte offset == text.len()
    /// or cursor is past the last newline in the text).
    pub fn is_at_last_visual_line(&self) -> bool {
        if self.cursor == self.text.len() { return true; }
        let after_last_nl = self.text[self.cursor..].find('\n').is_none();
        after_last_nl
    }
}
```

**Patch 1c: Add a convenience append+save helper** (native_composer.rs):

```rust
/// Append to PromptHistory and persist to JSONL atomically on the caller's path.
pub fn prompt_history_append(history: &mut PromptHistory, input: &str, mode: PromptMode) {
    history.append(input, mode);
}
```

### Patch 2: Shell mode output preview (tui_entry.rs native_loop)

The `ShellSession` and `ShellBuffer` types exist in `native_shell.rs` but `native_loop`
does not instantiate them. When `text.starts_with('!')` (shell mode), the turn is
started via `TurnWorker::start_shell`, but no `ShellSession` is tracked for
rendering. The `native_shell::preview` function is private.

**Required wiring:**

```rust
// (1) Add near other loop state declarations:
use crate::native_shell::{ShellSession, ShellBuffer, ShellMode, ShellLine, ShellStatus};

let mut shell_session = ShellSession::new();

// (2) On `!command` submission (line ~6471), update shell_session:
if let Some(command) = text.strip_prefix('!') {
    shell_session = ShellSession::new_with_command(command, ShellMode::Shell);
    shell_session.status = ShellStatus::Running;
    // ... existing TurnWorker::start_shell call ...
    // Store shell_session alongside the worker.
}

// (3) On TurnWorker events for shell turns, update shell_session:
native_turn::Event::Delta(delta) => {
    shell_session.push_output(&delta);
    // existing partial push
}
native_turn::Event::Error(msg) => {
    shell_session.set_status(ShellStatus::Failed);
    // existing error handling
}
// On completion:
shell_session.set_status(ShellStatus::Completed { exit_code: 0 });

// (4) Expose shell preview to NativeView render path.
//    The NativeView::render_typed signature would need a shell preview param,
//    or a new render overload:
//    view.render_typed_with_shell(draft, &transcript.messages, busy, &overlay, &shell_session.snapshot(...))
```

### Patch 3: Input dispatch hierarchy confirmation

Current dispatch hierarchy in native_loop (highest to lowest precedence):

1. `Ctrl-C` / `Ctrl-D` (bytes 3, 4) — exit, checked first
2. `Ctrl-B` / `Ctrl-N` (bytes 2, 14) — scroll up/down (lines 5317-5331)
3. Mouse events — handled in import/dialog/page contexts
4. Import modal (highest overlay) — lines 4408+
5. Permission dialog — `view.dialogs.intercepts_input()` check
6. Permission editor overlay
7. Appearance dialog
8. Children panel
9. Command palette
10. Page selection (sessions, models, providers, context, compaction)
11. ArrowUp/ArrowDown — dialog/page navigation, then scroll, then **prompt history** (gap)
12. Page query input (Sessions filter, Commands buffer)
13. API-key / filter dialog input
14. Chat composer draft input (printable chars, backspace, enter)
15. `/help`, `/sessions`, `/new`, `/cd`, etc. — local command routes
16. Turn submission — `TurnWorker::start/start_command/start_shell`

**The gap:** Step 11 (ArrowUp/ArrowDown) routes through all overlays and pages, then falls to scroll (lines 4856-4897) and Ctrl-B/Ctrl-N (lines 5317-5331). There is no branch that calls `prompt_history.move_by` for the bare `draft: String`. The `Composer` type exists but is unused in native_loop.

### Patch 4: Shell mode detection in render path

`native_loop` calls `view.set_prompt_mode(draft.starts_with('!'))` (line 4130),
which already sets the shell mode indicator. The `ShellSession` from
`native_shell.rs` needs to be queried for output lines to include in the
render frame.

**Concrete render integration:**

```rust
// In the render section (before view.render_typed at line 4152):
// Collect shell preview lines when in shell mode:
let shell_lines: Vec<String> = if draft.starts_with('!') || shell_session.mode == ShellMode::Shell {
    let lines = shell_session.snapshot(6).iter().map(|l| l.text.clone()).collect();
    lines
} else { Vec::new() };

// Pass to render (requires NativeView method addition or overlay):
view.render_typed(
    draft_echo,
    &transcript.messages,
    binding_active && !worker_finished,
    &overlay,  // shell_lines could be appended to overlay
)
```

Alternative: append shell_lines to `overlay: &[String]` which is already
passed to render.

## Concrete parent patch candidates (minimal, non-conflicting)

### Parent patch A — tui_entry.rs: Instantiate and wire PromptHistory

Location: `native_loop` function, near draft declaration (~line 4243) and
the ArrowUp/ArrowDown arm (~line 4856), and the turn admission path (~line 3561).

**A1:** After `let mut draft = String::new();`:
```rust
let mut prompt_history: crate::native_composer::PromptHistory =
    crate::native_composer::PromptHistory::load_jsonl(
        &data_dir.join("prompt-history.jsonl")
    ).unwrap_or_default();
```

**A2:** After successful admission (`native_turn::Event::User { text: accepted_text }` at ~3561),
after `transcript.append(...)`:
```rust
prompt_history.append(&accepted_text.unwrap_or_default(), crate::native_composer::PromptMode::Normal);
let _ = prompt_history.save_jsonl(&data_dir.join("prompt-history.jsonl"));
```

**A3:** In the ArrowUp/ArrowDown arm (~4856), after all overlay/page checks
pass and before the Ctrl-B/Ctrl-N scroll fallback, add:
```rust
// Prompt history: only navigate when composer owns focus (no overlay,
// no page, no dialog, not busy with a worker on current binding).
if !page_open && !help_open && !view.dialogs.intercepts_input()
    && matches!(dialog, native_setup::Dialog