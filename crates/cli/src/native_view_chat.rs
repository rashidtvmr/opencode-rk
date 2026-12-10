#![forbid(unsafe_code)]
//! Native center chat view: workspace header + transcript scroll window +
//! composer prompt, rendered as bounded rows for the three-pane shell.
//!
//! Pure view state only: no IO, no Storage, no network, no signals, no
//! provider/model status. Every visible fact comes from a caller argument:
//! `workspace` (header), `transcript` (backend history rows supplied by
//! the integrator), `draft` (pure `Composer` text), `busy` (caller-
//! observed turn state). Nothing is fabricated: an idle caller bool
//! renders no turn marker at all rather than a fake "ready/connected"
//! badge.
//!
//! Reuses existing tested pieces instead of reimplementing them:
//! - [`native_transcript::strip_ansi`] sanitizes every row (CSI/SGR,
//!   OSC-8 hyperlinks, lone ESC/C1 and C0 controls except `\n`/`\t`
//!   never cross the render boundary); ordinary prose tabs are blanked here so
//!   a paste cannot shift columns, while fenced source tabs remain literal.
//! - [`native_transcript::render_lines`] word-wraps one history entry to
//!   `width` chars, char-boundary safe, hard-capped at its `MAX_WINDOW`
//!   rows (inherited ceiling: one entry contributes at most 200 rows).
//! - Display discipline mirrors `native_transcript::TranscriptPage` /
//!   `native_shell::ShellBuffer`: `scroll == 0` follows the tail; the
//!   visible window is derived from the live history on every render.
//!
//! Bounded work: render walks history from the tail and wraps only until
//! `scroll + height` rows are collected (each touched entry is sanitized
//! and cloned once, never the whole 5k-entry history), then returns only
//! the visible window — O(viewport + scroll), never O(total history) while
//! following the tail. Scroll is hard-capped at [`MAX_SCROLL_ROWS`]; one
//! entry contributes at most the `render_lines` 200-row cap.
//!
//! This file is a source proposal: it has not been compiled, formatted-
//! checked, built or executed here, and no test or E2E pass is claimed.
//! Independent review and the assembler's compiler verify it.
//!
//! Input decoding, paste framing (32 KiB gate), Ctrl-J/Shift-Enter
//! keymaps and cursor movement stay with the existing owners:
//! `native_input_decoder::TerminalInputDecoder` (raw bytes) and pure
//! `native_composer::Composer::handle_key` / `apply_paste` (edit state).
//! This module only displays the resulting `draft: &str`; it defines no
//! key protocol and performs no dispatch — the integration worker owns
//! raw key dispatch. Clearing the input after a backend turn is
//! accepted, preserving state on ambiguous failures, and never
//! auto-resending are integrator responsibilities, not view state.

use crate::native_assistant_facts::AssistantFacts;
use crate::native_prompt_pane::{
    PromptMetadataInput, PromptMode, PromptPane, PromptPaneInput, PromptPaneRowKind, PromptPaneStyle,
};
use crate::native_transcript::{TranscriptLine, render_lines, strip_ansi};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

/// TOOL-008: one model-catalogue row used to resolve a subagent row's
/// `provider/model` reference to its display name. Kept as a short alias so the
/// per-view catalogue and the render threading stay readable.
type ModelLabel = crate::tui_entry::native_turn::native_tool_rows::ModelLabel;

/// Max rows a single view will scroll up from the tail. Bounds both the
/// stored scroll state and the per-render wrap walk, so a hostile or
/// repeated `scroll_up` can never force an unbounded scan.
pub const MAX_SCROLL_ROWS: usize = 10_000;

/// Rendered-row resource cap: one pane render never materializes more
/// than this many rows. Extreme terminal heights and `usize::MAX`
/// callers are clamped to it before any Vec capacity, composer/header/
/// transcript work or viewport padding runs; `height` 0/1/2 keep their
/// documented priorities (nothing / composer / header + composer).
/// Mirrors the existing view row caps (e.g. the facade's
/// `MAX_BIND_FRESH_ROWS = 256`); general-review resource bound.
pub const MAX_VIEW_ROWS: usize = 256;

/// Untrusted draft bytes read for one render: a bounded UTF-8 prefix
/// (char-boundary adjust ≤ 3 bytes) is displayed only — the caller's
/// draft and the owned composer store (existing `MAX_NATIVE_DRAFT_BYTES`
/// = 32 KiB) are never mutated or truncated by rendering. Splitting
/// happens only AFTER this bound, so a newline-heavy hostile draft can
/// never allocate an unbounded row vector.
pub const MAX_DRAFT_BYTES: usize = 32 * 1024;

/// Per input row bytes read for one render (workspace header row, one
/// transcript row): a bounded UTF-8 prefix is taken BEFORE the existing
/// `strip_ansi` / `render_lines` work, so a hostile mega-row — including
/// at `width == 0`, where rows are never wrapped or cut by width —
/// cannot make sanitization allocate its input length. Honesty bound:
/// rows within the cap render exactly; content beyond it is explicitly
/// clipped for display, never silently forged or erased from state.
pub const MAX_INPUT_ROW_BYTES: usize = 32 * 1024;

/// Rendered height of one plain transcript entry at the supplied pane width.
/// Kept public for pagination anchor preservation; callers must use the same
/// bounded input and wrapping rules as the chat renderer.
pub fn transcript_entry_rows(width: usize, text: &str) -> usize {
    let clean = strip_ansi(clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES)).replace('\t', " ");
    render_lines(&[TranscriptLine { id: 0, text: clean }], width).len().max(1)
}

/// Bounded UTF-8 prefix: first `max` bytes, backed off to a char
/// boundary (≤ 3 bytes) so no scalar is ever split. Render display only;
/// returns a borrowed slice — the source is never mutated or copied
/// beyond this bound.
fn clip_utf8_prefix_bytes(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Bounded center chat view: rows scrolled up from the tail of the
/// transcript (`0` = following the tail). Pure state; the caller owns the
/// history vector and passes it to [`ChatView::render`] every frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatView {
    /// Rows above the tail; clamped to [`MAX_SCROLL_ROWS`].
    scroll: Cell<usize>,
    prompt_cursor: Option<usize>,
    markdown_mode: crate::markdown_runs::MarkdownMode,
    /// Full terminal width used by the composer inset rule. Upstream keys the
    /// inset on `dimensions().width < 44` (`prompt/index.tsx:1691-1692`), i.e.
    /// the terminal width and never the pane width. `None` (the default for
    /// direct unit APIs that have no terminal) falls back to the pane width;
    /// the live frame sets the real value via [`ChatView::set_terminal_width`].
    terminal_width: Option<u16>,
    /// Full terminal height for the textarea row cap, same lifecycle as
    /// `terminal_width`: the live frame sets it via
    /// [`ChatView::set_terminal_height`].
    terminal_height: Option<u16>,
    /// Row of the styled body where the transcript content starts, and how
    /// many transcript rows the last render exposed. The transcript
    /// scrollbar is painted against these live values, never recomputed.
    transcript_first: Cell<usize>,
    transcript_viewport: Cell<usize>,
    /// Backend message id owning each painted body row of the last styled
    /// render (`frame row -> ChatMessage.message_id`). This is the transcript
    /// mouse-up hit-test: the pointer row resolves to the captured id that
    /// keys the message menu (`routes/session/index.tsx:2396-2423`). `None`
    /// for frame rows that own no message (header, composer, padding) and for
    /// messages whose producer knew no backend id; never fabricated
    /// positionally.
    message_owners: RefCell<Vec<Option<String>>>,
    disclosure: RefCell<crate::native_message_rows::DisclosureState>,
    active_session_id: RefCell<String>,
    /// MSG-001/002: `(group id, kind)` owning each painted header row of the
    /// last styled render (`frame row -> group`). A transcript click on a
    /// group header toggles that group's disclosure for the active session
    /// (`routes/session/index.tsx:408-426,1471-1483`). `None` for every row
    /// that is not a group header.
    group_owners: RefCell<Vec<Option<(String, crate::native_message_rows::GroupKind)>>>,
    tool_owners: RefCell<Vec<Option<usize>>>,
    /// TOOL-002: `(message id, ToolState part index)` owning each painted
    /// NON-execute tool row of the last styled render (`frame row -> (message,
    /// part)`). A transcript click on such a row toggles that part's expanded
    /// disclosure body. `None` for execute rows (which open `DialogExecute`)
    /// and for every non-tool row; never fabricated positionally.
    non_execute_tool_owners: RefCell<Vec<Option<(String, usize)>>>,
    /// TOOL-002: per-(message, part) expanded disclosure state for non-execute
    /// tool rows. Bounded by [`ChatView::toggle_tool_expanded`]; renders read
    /// it. Only non-execute tool rows consult it.
    expanded_tools: RefCell<std::collections::BTreeSet<(String, usize)>>,
    /// TOOL-008: backend child-session id owning each painted body row of the
    /// last styled render (`frame row -> child sessionID`). A transcript click
    /// on a subtask row navigates into that child
    /// (`packages/tui/src/routes/session/index.tsx:3291-3324`, the `Subagent`
    /// `onMouseUp` -> `navigate({type:"session",sessionID:id})`). `None` for
    /// rows whose owning message carries no subtask child id.
    child_owners: RefCell<Vec<Option<String>>>,
    /// TOOL-002: tool-call ids whose permission decision is pending right
    /// now. Upstream joins the first pending request whose
    /// `source.type === "tool"` and `source.id` (oc2 wire `source.callID`,
    /// `crates/server/src/run_owner.rs:40-45`) against `part()?.id`
    /// (`packages/tui/src/routes/session/index.tsx:2793-2799`) and paints the
    /// whole row/header `theme.text.feedback.warning.base` (`:2837-2847`).
    /// Bounded: at most 8 ids of 1..=128 control-free chars, mirroring the
    /// `fetch_permission` id bound. The live loop updates it via
    /// [`ChatView::set_pending_permission_calls`]; renders only read it.
    pending_permission_calls: std::collections::BTreeSet<String>,
    /// Live spinner frame index for busy tool rows (TOOL-002): `Some(tick)`
    /// selects `spinner-frames` tick `tick % 10`; `None` is reduced motion.
    /// Set via [`ChatView::set_spin_frame`] before rendering; renders read it.
    spin_frame: std::cell::Cell<Option<u64>>,
    /// CP-02: resolved `promptBg = decrease(background.raised.base)`
    /// (`prompt/index.tsx:1676`). The live frame threads the real surface via
    /// [`ChatView::set_prompt_background`]; alpha `0` makes the lip substitute
    /// spaces (`index.tsx:1879,1890-1895`). `None` keeps the opaque default so
    /// direct unit APIs are unchanged.
    prompt_background: Option<[u8; 4]>,
    /// MSG-008: session `tps` setting (`config.data.session.tps`,
    /// `routes/session/index.tsx:2061`). `None` means "not configured", which
    /// keeps upstream's default of `true`; [`ChatView::set_tps_enabled`] records
    /// the resolved preference. Gates only the footer throughput span.
    tps_enabled: Option<bool>,
    /// DIFF-001: resolved `config.diffs.view` for inline patches.
    diff_view: crate::native_diff_view::DiffViewPreference,
    /// MSG-009: live transcript switch notices (agent switches). The live
    /// loop owns producer state and installs it via
    /// [`NativeView::set_live_notices`]; renders only read them. A location
    /// switch has no live producer (the oc2 server has no `session.moved`
    /// event; upstream appends `location-switched` session messages in
    /// `message-updater.ts:126-141`), so that variant stays a named residual.
    notices: Vec<TranscriptNotice>,
    /// MSG-009: live child-completion notices, derived from the retained
    /// `/children` rows. Upstream appends a one-shot synthetic session
    /// message (`message-updater.ts:158-170`); nothing equivalent exists on
    /// this server yet, so the notice re-derives from the listing each poll
    /// (named residual: no persisted one-shot notice, no click navigation).
    child_notices: Vec<ChildCompletionNotice>,
    /// PAR-19: live-transcript mount cursor — the projected-op index of the
    /// oldest mounted row (upstream `hiddenRows`,
    /// `routes/session/index.tsx:425-432`). `usize::MAX` means no window is
    /// mounted yet; the next render seeds it with
    /// [`crate::native_message_rows::rows_before`] over
    /// [`crate::native_message_rows::TRANSCRIPT_TAIL_ROWS`]. Appends leave
    /// the cursor fixed and extend the tail; a render whose scrolled window
    /// overruns the mounted span admits one
    /// [`crate::native_message_rows::TRANSCRIPT_BACKFILL_CHUNK`]-weighted
    /// page of older rows (`index.tsx:465-485`).
    transcript_mounting: Cell<usize>,
    /// Live transcript options resolved from `config.session.*`.
    transcript_verbosity: crate::native_message_rows::Verbosity,
    transcript_grouping: crate::native_message_rows::Grouping,
    transcript_thinking: crate::native_message_rows::ThinkingMode,
    /// TOOL-008: model catalogue used to resolve a subagent row's
    /// `provider/model` reference to its catalog display name
    /// (`subagentModelLabel(value, models)`, `packages/tui/src` at the selected
    /// OpenCode pin). Each view owns its catalogue (like
    /// `pending_permission_calls`) and seeds it from the immutable CLI catalog
    /// snapshot built with `Catalog::from_cache_or_bundled`, so the shipped app
    /// resolves known models with no extra wiring. [`ChatView::set_model_catalog`]
    /// replaces the seed with a caller-supplied catalogue — e.g. the live
    /// `/api/models` list via `ModelLabel::from_models_json(body)` — and an
    /// empty catalogue keeps the raw-reference fallback.
    model_catalog: Vec<ModelLabel>,
}

impl Default for ChatView {
    fn default() -> Self {
        Self {
            scroll: Cell::new(0),
            prompt_cursor: None,
            markdown_mode: Default::default(),
            terminal_width: None,
            terminal_height: None,
            transcript_first: Cell::new(0),
            transcript_viewport: Cell::new(0),
            message_owners: RefCell::new(Vec::new()),
            disclosure: RefCell::new(crate::native_message_rows::DisclosureState::new()),
            active_session_id: RefCell::new("live".into()),
            group_owners: RefCell::new(Vec::new()),
            tool_owners: RefCell::new(Vec::new()),
            non_execute_tool_owners: RefCell::new(Vec::new()),
            expanded_tools: RefCell::new(std::collections::BTreeSet::new()),
            child_owners: RefCell::new(Vec::new()),
            pending_permission_calls: std::collections::BTreeSet::new(),
            spin_frame: Cell::new(None),
            prompt_background: None,
            tps_enabled: None,
            diff_view: crate::native_diff_view::DiffViewPreference::Auto,
            notices: Vec::new(),
            child_notices: Vec::new(),
            transcript_mounting: Cell::new(usize::MAX),
            transcript_verbosity: crate::native_message_rows::Verbosity::Medium,
            transcript_grouping: crate::native_message_rows::Grouping::Auto,
            transcript_thinking: crate::native_message_rows::ThinkingMode::Hide,
            // TOOL-008: seed from the immutable CLI catalog snapshot so every
            // fresh view (and every reset through `ChatView::default`) resolves
            // known model names, with no extra wiring required.
            model_catalog: crate::tui_entry::native_turn::native_tool_rows::default_model_catalog()
                .to_vec(),
        }
    }
}

impl ChatView {
    pub fn set_active_session_id(&self, id: &str) { *self.active_session_id.borrow_mut() = id.to_owned(); }

    /// TOOL-008: set this view's model catalogue used to resolve subagent model
    /// references to their catalog display name. The catalogue is owned by this
    /// view and threaded into every tool-row render path, so parallel views
    /// never share mutable state. A fresh view is seeded from the immutable CLI
    /// catalog snapshot; this replaces it with a caller-supplied catalogue —
    /// e.g. the live `/api/models` list via `ModelLabel::from_models_json(body)`
    /// — and an empty catalogue keeps the raw `provider/model` fallback.
    pub fn set_model_catalog(&mut self, catalog: Vec<ModelLabel>) {
        self.model_catalog = catalog;
    }

    /// Resolve the live `session.verbosity`, `session.grouping`, and
    /// `session.thinking` settings. Defaults match the pinned TUI.
    pub fn set_transcript_options(
        &mut self,
        verbosity: crate::native_message_rows::Verbosity,
        grouping: crate::native_message_rows::Grouping,
        thinking: crate::native_message_rows::ThinkingMode,
    ) {
        self.transcript_verbosity = verbosity;
        self.transcript_grouping = grouping;
        self.transcript_thinking = thinking;
        self.transcript_mounting.set(usize::MAX);
    }

    fn grouped_kind(&self, kind: crate::native_message_rows::GroupKind) -> bool {
        crate::native_message_rows::grouped_kind(
            kind,
            self.transcript_thinking,
            self.transcript_grouping,
        )
    }

    fn pending_calls_for_message(
        &self,
        messages: &[ChatMessage],
        index: usize,
    ) -> std::collections::BTreeSet<String> {
        let Some(message) = messages.get(index) else {
            return std::collections::BTreeSet::new();
        };
        let message_id = message.message_id.as_deref();
        self.pending_permission_calls
            .iter()
            .filter(|call| {
                messages.iter().enumerate().rev().find_map(|(carrier_index, carrier)| {
                    let carries_call = carrier.parts.iter().any(|part| {
                        matches!(
                            part,
                            ChatPart::ToolCall { id, .. } | ChatPart::ToolState { id, .. } if id == *call
                        )
                    });
                    carries_call.then_some((carrier_index, carrier.message_id.as_deref()))
                }) == Some((index, message_id))
            })
            .cloned()
            .collect()
    }

    /// MSG-009: replace the painted live switch notices. The producer (live
    /// loop) owns the accumulation; renders read only.
    pub fn set_notices(&mut self, notices: Vec<TranscriptNotice>) {
        self.notices = notices;
    }

    /// MSG-009: replace the painted live child-completion notices.
    pub fn set_child_notices(&mut self, child_notices: Vec<ChildCompletionNotice>) {
        self.child_notices = child_notices;
    }

    pub fn toggle_group(&self, session_id: &str, group_id: &str, kind: crate::native_message_rows::GroupKind) -> bool {
        let mut state = self.disclosure.borrow_mut();
        let current = state.group_expanded(session_id, group_id, self.transcript_verbosity, kind);
        state.set_group_expanded(session_id, group_id, !current);
        !current
    }
    pub(crate) fn set_markdown_mode(&mut self, mode: crate::markdown_runs::MarkdownMode) {
        self.markdown_mode = mode;
    }

    /// Record the full terminal width for the composer inset rule
    /// (`prompt/index.tsx:1691-1692`). The live frame sets this before
    /// rendering; direct unit APIs leave it `None` and key on the pane width.
    pub(crate) fn set_terminal_width(&mut self, terminal_width: u16) {
        self.terminal_width = Some(terminal_width);
    }

    /// Record the full terminal height for the textarea row cap
    /// (`editor_max_rows`, `index.tsx:1674`). The live frame sets this before
    /// rendering; direct unit APIs fall back to the pane height.
    pub(crate) fn set_terminal_height(&mut self, terminal_height: u16) {
        self.terminal_height = Some(terminal_height);
    }

    /// CP-02: record the resolved `promptBg` surface
    /// (`prompt/index.tsx:1676`) for the lip row. `None` restores the opaque
    /// default; `Some` with alpha `0` is the transparent variant upstream
    /// paints as spaces (`index.tsx:1879,1890-1895`).
    pub(crate) fn set_prompt_background(&mut self, background: Option<[u8; 4]>) {
        self.prompt_background = background;
    }

    /// MSG-008: record the resolved session `tps` setting
    /// (`config.data.session.tps`, `routes/session/index.tsx:2061`).
    pub(crate) fn set_tps_enabled(&mut self, enabled: bool) {
        self.tps_enabled = Some(enabled);
    }

    /// Record the resolved inline diff layout preference.
    pub(crate) fn set_diff_view(&mut self, preference: crate::native_diff_view::DiffViewPreference) {
        self.diff_view = preference;
    }

    /// Whether the footer throughput span is enabled. Unset keeps upstream's
    /// default of `true` (`config/index.tsx:328`).
    #[must_use]
    fn tps_enabled(&self) -> bool {
        self.tps_enabled.unwrap_or(true)
    }

    /// TOOL-002 live join input (`routes/session/index.tsx:2793-2799`):
    /// bounded pending tool-call ids from the authenticated backend poll.
    /// Upstream also gates on `local.permission.mode === "autoaccept"`; oc2
    /// has no autoaccept mode yet, so the polled set passes through as-is.
    pub fn set_pending_permission_calls(&mut self, calls: &[String]) {
        self.pending_permission_calls = calls
            .iter()
            .take(8)
            .filter(|call| !call.is_empty() && call.len() <= 128)
            .cloned()
            .collect();
    }

    /// Publish the live spinner frame for busy tool rows (TOOL-002). The
    /// paint loop derives `Some(tick)` from the `FrameClock` (`now_ms / 80`,
    /// the upstream spinner `interval={80}`, `component/spinner.tsx:34`);
    /// `None` paints the reduced-motion fallback (`⋯`). Renders only read it.
    pub fn set_spin_frame(&mut self, frame: Option<u64>) {
        self.spin_frame.set(frame);
    }

    /// True when `id` is one of the bounded pending-permission tool-call ids.
    #[must_use]
    pub fn permission_pending_for(&self, id: &str) -> bool {
        self.pending_permission_calls.contains(id)
    }

    /// TOOL-002: toggle the expanded disclosure body for the non-execute tool
    /// part identified by `(message id, ToolState part index)`, returning the
    /// NEW expanded state. The set is capped so a hostile backend cannot grow
    /// it without limit.
    pub fn toggle_tool_expanded(&self, message_id: &str, tool_index: usize) -> bool {
        const MAX_EXPANDED_TOOLS: usize = 256;
        let key = tool_disclosure_key(message_id, tool_index);
        let mut set = self.expanded_tools.borrow_mut();
        if set.remove(&key) {
            false
        } else if set.len() < MAX_EXPANDED_TOOLS {
            set.insert(key);
            true
        } else {
            // Bound honored: never report an expansion the render cannot show.
            false
        }
    }

    /// TOOL-002: whether the `(message id, part)` tool disclosure is expanded.
    #[must_use]
    pub fn is_tool_expanded(&self, message_id: &str, tool_index: usize) -> bool {
        self.expanded_tools
            .borrow()
            .contains(&tool_disclosure_key(message_id, tool_index))
    }

    /// Effective terminal width for the composer inset: the recorded real
    /// terminal width, or `fallback` (the pane width) when the live frame has
    /// not supplied one.
    fn composer_terminal_width(&self, fallback: usize) -> u16 {
        self.terminal_width
            .unwrap_or_else(|| u16::try_from(fallback).unwrap_or(u16::MAX))
    }

    /// Effective terminal height for the textarea row cap (`editor_max_rows`,
    /// `index.tsx:1674`): the recorded real terminal height, or `fallback`
    /// (the pane height) for direct unit APIs.
    fn composer_terminal_height(&self, fallback: usize) -> u16 {
        self.terminal_height
            .unwrap_or_else(|| u16::try_from(fallback).unwrap_or(u16::MAX))
    }

    pub(crate) fn markdown_mode(&self) -> crate::markdown_runs::MarkdownMode {
        self.markdown_mode
    }
    pub(crate) fn set_prompt_cursor(&mut self, cursor: usize) { self.prompt_cursor = Some(cursor); }
    pub(crate) fn prompt_cursor(&self, draft: &str) -> usize {
        self.prompt_cursor.filter(|cursor| *cursor <= draft.len() && draft.is_char_boundary(*cursor))
            .unwrap_or(draft.len())
    }

    /// Compose the composer/prompt block through
    /// [`crate::native_prompt_pane::PromptPane`]. The chat renderer uses this
    /// for its own rows; callers that paint the composer (NativeView's
    /// `render_content`) use it to obtain the exact prompt rows and the
    /// insertion cursor cell instead of re-deriving prompt geometry.
    ///
    /// The view supplies its own insertion offset; every other fact comes
    /// from `input`. `input.height` is the chat body budget (header +
    /// transcript + composer), matching the render entry points.
    pub(crate) fn prompt_pane<'a>(&self, mut input: PromptPaneInput<'a>) -> PromptPane<'a> {
        input.cursor = self.prompt_cursor(input.draft);
        input.terminal_height = self.composer_terminal_height(input.height);
        PromptPane::compose(input)
    }

    /// The prompt block the chat renderer paints, with no transcript facts
    /// needed: same width/height/appearance arguments as
    /// [`ChatView::render_styled_with_spans_mode`].
    fn rendered_prompt_pane<'a>(
        &self,
        width: usize,
        height: usize,
        draft: &'a str,
        busy: bool,
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> PromptPane<'a> {
        let mut input = PromptPaneInput::composer(
            appearance,
            width,
            height,
            draft,
            self.composer_terminal_width(width),
            PromptMode::Normal,
            busy,
            PromptMetadataInput::default(),
        );
        // CP-02: the live frame threads the resolved prompt surface so the lip
        // row honours a transparent `promptBg` (`index.tsx:1879,1890-1895`).
        if let Some(background) = self.prompt_background {
            input.background = background;
        }
        self.prompt_pane(input)
    }

    /// The same block forced into the explicit-outline presentation.
    fn framed_prompt_pane<'a>(
        &self,
        width: usize,
        height: usize,
        draft: &'a str,
        busy: bool,
        frame: crate::native_box_style::EffectiveBox,
    ) -> PromptPane<'a> {
        self.prompt_pane(PromptPaneInput {
            width,
            height,
            draft,
            cursor: draft.len(),
            mode: PromptMode::Normal,
            terminal_width: self.composer_terminal_width(width),
            terminal_height: self.composer_terminal_height(height),
            busy,
            interrupt_armed: false,
            placeholder: None,
            metadata: PromptMetadataInput::default(),
            frame,
            allow_rail: false,
            background: self
                .prompt_background
                .unwrap_or([0x14, 0x14, 0x14, 0xff]),
        })
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Scroll up (away from the tail) by `lines`, capped at
    /// [`MAX_SCROLL_ROWS`]. The render path synchronizes this bounded value
    /// to the current history viewport, so an overscroll cannot leave the
    /// view stuck at a stale offset after a subsequent wheel-down.
    pub fn scroll_up(&mut self, lines: usize) {
        self.scroll.set(self.scroll.get().saturating_add(lines).min(MAX_SCROLL_ROWS));
    }

    /// Scroll down (toward the tail) by `lines`. Reaching `0` re-pins the
    /// view to the newest history.
    pub fn scroll_down(&mut self, lines: usize) {
        self.scroll.set(self.scroll.get().saturating_sub(lines));
    }

    /// Whether the bounded scroll offset is at the local ceiling.  The
    /// integrator uses this as the fetch trigger; it never changes the view
    /// itself and therefore keeps pagination separate from rendering.
    #[must_use]
    pub fn at_scroll_ceiling(&self) -> bool {
        self.scroll.get() >= MAX_SCROLL_ROWS
    }

    #[must_use]
    pub fn at_tail(&self) -> bool { self.scroll.get() == 0 }

    #[must_use]
    pub fn scroll_offset(&self) -> usize { self.scroll.get() }


    /// Re-pin to the tail: the next [`ChatView::render`] shows the newest
    /// transcript rows.
    pub fn follow_tail(&mut self) {
        self.scroll.set(0);
    }

    /// Set the tail-relative offset after a history projection has changed.
    /// Callers must derive this from the same rendered projection; this is not
    /// a second scrolling policy.
    pub(crate) fn set_scroll(&mut self, rows: usize) {
        self.scroll.set(rows.min(MAX_SCROLL_ROWS));
    }

    /// Render one center pane as exactly `height` rows (0 renders nothing)
    /// of at most `width` chars (`width == 0` disables wrapping, mirroring
    /// `native_transcript::render_lines`). Layout: workspace header row,
    /// the FULL allocated transcript viewport, composer on the pane's last
    /// rows with `"> "` as the first prompt row. The viewport is always
    /// materialized: when the scroll window holds fewer rows than the
    /// allocated `transcript_h` (empty history, short history, overscroll),
    /// the remainder is filled with bounded EMPTY rows above the window so
    /// content stays bottom-anchored directly above the composer and the
    /// prompt never shifts up under the header. Only blank rows are added
    /// — never invented transcript content. Resource bounds: `height` is
    /// clamped to [`MAX_VIEW_ROWS`] before any allocation work, and the
    /// draft / workspace inputs are read as bounded UTF-8 prefixes
    /// ([`MAX_DRAFT_BYTES`] / [`MAX_INPUT_ROW_BYTES`]) before any
    /// split or sanitize step — display only, caller state untouched.
    /// Line WORK is bounded too: only `composer budget + 1` line slices
    /// are ever collected (exact count from an allocation-free pass over
    /// the capped prefix). All rows are ANSI/control-sanitized and
    /// UTF-8 char-boundary safe.
    #[must_use]
    pub fn render(
        &self,
        width: usize,
        height: usize,
        // Upstream paints no transcript-header row, so the workspace identity
        // and busy fact no longer reach this legacy flat render; the
        // parameters stay for call-site stability.
        _workspace: &str,
        transcript: &[String],
        draft: &str,
        _busy: bool,
    ) -> Vec<String> {
        // Resource bound first: clamp the effective height so every Vec
        // capacity, composer/header/transcript budget, padding loop and
        // final truncate below operates on at most MAX_VIEW_ROWS rows.
        let height = height.min(MAX_VIEW_ROWS);
        if height == 0 {
            return Vec::new();
        }
        // Untrusted public draft bounded BEFORE split/collect and before
        // the per-row sanitize: a bounded UTF-8 prefix is rendered for
        // display only — the caller's draft (and the owned composer
        // store) are never mutated.
        let draft = clip_utf8_prefix_bytes(draft, MAX_DRAFT_BYTES);
        // Composer budget: the EXACT line count of the ALREADY
        // byte-bounded prefix — one allocation-free O(32 KiB) iterator
        // pass (bounded by the prefix cap, not by `height`) — never a
        // full line materialization; the prompt row always fits.
        let draft_lines = draft.split('\n').count();
        let composer_h = draft_lines.clamp(1, (height / 2).max(1));
        // Upstream paints no transcript-header row (`routes/session/index.tsx`
        // renders the transcript directly between the tab strip and the
        // composer; the working directory lives in the composer footer
        // location slot alone), so the whole non-composer body is transcript.
        let transcript_h = height - composer_h;

        let mut rows: Vec<String> = Vec::with_capacity(height);
        // Bottom-anchored viewport: fill the allocated transcript region
        // with bounded EMPTY rows when the scroll window is short (empty
        // history, short history or overscroll), so the composer always
        // lands on the pane's last rows. Only blank rows are added here —
        // never invented transcript content — and the window's content and
        // scroll offset selection below are untouched.
        let window = self.transcript_window(width, transcript_h, transcript);
        for _ in 0..transcript_h.saturating_sub(window.len()) {
            rows.push(String::new());
        }
        rows.extend(window);
        // Row-work bound: collect ONLY `composer_h + 1` line slices (≤
        // 129 at the row cap) — enough for the rendered composer rows
        // plus the overflow-sentinel witness — and let the EXACT total
        // line count travel alongside so `+N more` stays real.
        let composer = bounded_composer_rows(draft, composer_h + 1);
        rows.extend(render_composer(
            width,
            composer_h,
            &composer.rows,
            composer.total_lines,
        ));
        rows.truncate(height);
        rows
    }

    /// Visible transcript rows: the `height` rows ending `scroll` rows
    /// above the tail. Walks history backwards from the tail, wrapping
    /// each touched entry with `native_transcript::render_lines`, and
    /// stops as soon as `scroll + height` rows exist — following the tail
    /// touches only a viewport's worth of entries, and the whole history
    /// is never cloned. The requested offset is then clamped to the oldest
    /// reachable viewport, so resize/append cannot leave a blank pane.
    fn transcript_window(&self, width: usize, height: usize, transcript: &[String]) -> Vec<String> {
        if height == 0 || transcript.is_empty() {
            return Vec::new();
        }
        let target = self.scroll.get().saturating_add(height);
        let mut rev: Vec<String> = Vec::with_capacity(target.min(4096));
        'walk: for entry in transcript.iter().rev() {
            // Per-row input bound BEFORE strip_ansi/wrap: only the O
            // (scroll + viewport) rows this window actually touches are
            // read, each as a bounded UTF-8 prefix — a hostile mega-row
            // (even at `width == 0`, never wrapped or width-cut) cannot
            // make sanitization allocate its input length, and a prefix
            // cut through an escape is finished safely by the existing
            // unterminated-sequence handling in `strip_ansi`.
            let clean =
                strip_ansi(clip_utf8_prefix_bytes(entry, MAX_INPUT_ROW_BYTES)).replace('\t', " ");
            let rows = render_lines(&[TranscriptLine { id: 0, text: clean }], width);
            for row in rows.into_iter().rev() {
                rev.push(row);
                if rev.len() >= target {
                    // MSG review fix: break the LABELED history walk, not just
                    // the inner row loop — otherwise the walk keeps cloning
                    // every older entry and the documented
                    // "whole history is never cloned" bound is violated.
                    break 'walk;
                }
            }
        }
        rev.reverse();
        // `rev` holds the last `min(target, total)` rows of history; the
        // visible window is the first `height` of them once `scroll` tail
        // rows are skipped.
        let total = rev.len();
        if total == 0 {
            return Vec::new();
        }
        // Clamp to the oldest reachable viewport, not merely to the fixed
        // MAX_SCROLL_ROWS ceiling. This keeps short histories and resized
        // viewports visible instead of producing a blank overscrolled pane.
        let effective_scroll = self.scroll.get().min(total.saturating_sub(height));
        self.scroll.set(effective_scroll);
        let end = total - effective_scroll;
        let start = end.saturating_sub(height);
        rev[start..end].to_vec()
    }
}

/// FFI-09 live wheel + drag-autoscroll delta engine (see
/// `opentui_bridge::scroll::ScrollBox`, audit [S1]
/// `packages/core/src/renderables/ScrollBox.ts:510-712`).
///
/// The live transcript keeps its own tail-relative scroll offset
/// ([`ChatView::scroll_offset`], [`MAX_SCROLL_ROWS`]). This controller is the
/// *delta engine* the event loop runs each wheel/drag event through, so live
/// behaviour is the same audited model the `ffi09_*` bridge tests pin:
/// Shift-wheel axis swapping, capped per-burst wheel acceleration, fractional
/// deltas retained until whole cells accumulate, and time-based bounded drag
/// autoscroll. Wrapping the bridge controller (rather than re-deriving those
/// rules) keeps one source of truth and lets the live path be asserted against
/// the exact same expectations.
///
/// A large synthetic content extent keeps the bridge's own clamp from
/// truncating an interactive delta; the controller never reads the bridge's
/// absolute offset, only the whole-cell movement it reports.
#[derive(Clone, Debug)]
pub struct LiveScrollController {
    inner: opencode_rk_opentui_bridge::scroll::ScrollBox,
}

impl Default for LiveScrollController {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveScrollController {
    /// Synthetic extent, parked mid-range so up and down gestures both have
    /// headroom; no interactive delta can reach either clamp.
    const EXTENT: u32 = opencode_rk_opentui_bridge::scroll::MAX_SCROLL_EXTENT;

    #[must_use]
    pub fn new() -> Self {
        use opencode_rk_opentui_bridge::layout::Rect;
        let mut inner = opencode_rk_opentui_bridge::scroll::ScrollBox::new(Rect::new(0, 0, 1, 1));
        inner.set_content_size(Self::EXTENT, Self::EXTENT);
        inner.scroll_to_y(Self::EXTENT / 2);
        inner.scroll_to_x(Self::EXTENT / 2);
        inner.idle();
        Self { inner }
    }

    /// Apply one wheel event. `dy`/`dx` are fractional cell deltas (positive =
    /// down / right); `shift` swaps the axes. Returns `(moved_x, moved_y)` in
    /// whole cells — exactly `ScrollBox::wheel`'s contract that the
    /// `ffi09_wheel_*` tests assert.
    pub fn wheel(&mut self, dy: f32, dx: f32, shift: bool) -> (i32, i32) {
        self.inner.wheel(dy, dx, shift)
    }

    /// Convert a live wheel event into `(up_rows, down_rows)` for the
    /// tail-relative view scroll. A positive model delta moves toward the tail
    /// (down); a negative one moves away (up). Horizontal movement is dropped:
    /// the transcript viewport has no horizontal scroll. The caller applies
    /// the result through `scroll_up` / `scroll_down`.
    pub fn wheel_scroll_steps(&mut self, dy: f32, dx: f32, shift: bool) -> (usize, usize) {
        let (_moved_x, moved_y) = self.wheel(dy, dx, shift);
        if moved_y > 0 {
            (0, moved_y as usize)
        } else {
            (moved_y.unsigned_abs() as usize, 0)
        }
    }

    /// Reset acceleration and retained fractions (a fresh gesture / idle
    /// timeout). Mirrors `ScrollBox::idle`.
    pub fn idle(&mut self) {
        self.inner.idle();
    }

    /// Time-based drag-autoscroll step: `elapsed_ms` since the previous frame
    /// and `direction` -1 (up) / 1 (down). Returns the bounded row step with
    /// the same speed and per-frame cap the `ffi09_autoscroll_*` test pins.
    pub fn autoscroll(&mut self, elapsed_ms: u32, direction: i32) -> u32 {
        self.inner.autoscroll(elapsed_ms, direction)
    }
}

/// Bounded composer input: the first `take_rows` line slices of an
/// ALREADY byte-bounded draft (at most the composer budget + 1 — the +1
/// is the overflow-sentinel witness) plus the EXACT line count of that
/// bounded prefix. Production uses it in [`ChatView::render`]: the
/// collection is bounded to `take_rows`, while the exact count is a
/// separate allocation-free `.count()` pass over the ≤ 32 KiB prefix
/// (O(32 KiB), not O(height), precisely because the byte cap was applied
/// first) — so the `+N more` overflow figure is never derived from the
/// truncated vector length.
struct BoundedComposerRows<'a> {
    rows: Vec<&'a str>,
    total_lines: usize,
}

fn bounded_composer_rows(draft: &str, take_rows: usize) -> BoundedComposerRows<'_> {
    let total_lines = draft.split('\n').count();
    let rows: Vec<&str> = draft.split('\n').take(take_rows).collect();
    BoundedComposerRows { rows, total_lines }
}

/// Composer rows: `"> "` prompt on the first line (focus marker owned by
/// the integration worker's dispatch, not invented here), `  ` on
/// continuation lines, and an explicit marker replacing the last kept
/// line when the draft has more lines than the pane can show.
/// `total_lines` is the EXACT line count of the byte-bounded draft; the
/// overflow figure is computed from it, never from the bounded
/// `draft_rows` slice length (capped at `height + 1` for the sentinel
/// witness).
fn render_composer(
    width: usize,
    height: usize,
    draft_rows: &[&str],
    total_lines: usize,
) -> Vec<String> {
    let mut rows: Vec<String> = Vec::with_capacity(height);
    let shown = total_lines.min(height);
    let overflow = total_lines - shown;
    let keep = if overflow > 0 {
        shown.saturating_sub(1)
    } else {
        shown
    };
    for (i, line) in draft_rows.iter().take(keep).enumerate() {
        let prefix = if i == 0 { "> " } else { "  " };
        let text = format!("{prefix}{}", sanitize(line));
        rows.push(truncate_row(&text, width));
    }
    if overflow > 0 && keep > 0 {
        rows.push(truncate_row(
            &format!("  ... (+{overflow} more line{})", plural(overflow)),
            width,
        ));
    }
    if rows.is_empty() {
        // Degenerate single-row composer: prompt wins over the marker.
        let first = draft_rows.first().copied().unwrap_or("");
        rows.push(truncate_row(&format!("> {}", sanitize(first)), width));
    }
    rows
}

/// Sanitize one display row: ANSI/C0 controls (tab included) removed.
/// Total rows a bordered composer reserves: `2` borders + inner padding
/// above/below plus at most half the available body for draft content.
/// Shared with `NativeView::composer_region` so paint and text agree.
pub(crate) fn framed_composer_height(draft: &str, available: usize, padding: u8) -> usize {
    let overhead = 2 + 2 * usize::from(padding);
    if available <= overhead {
        return available;
    }
    let draft = clip_utf8_prefix_bytes(draft, MAX_DRAFT_BYTES);
    let lines = draft.split('\n').count();
    let content = lines.clamp(1, ((available - overhead) / 2).max(1));
    content + overhead
}

fn sanitize(text: &str) -> String {
    strip_ansi(text).replace('\t', " ")
}

/// Char-boundary safe row truncation; `width == 0` disables it.
fn truncate_row(text: &str, width: usize) -> String {
    if width == 0 {
        return text.to_owned();
    }
    let mut row = String::new();
    crate::native_view_layout::visit_unpadded_cells(text, width, |glyph, _| row.push_str(glyph));
    row
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

// Typed rendering lives above ([`ChatMessage`] / [`ChatView::render_typed`]):
// roles and parts are caller-supplied backend facts and are never inferred
// from text. The flat `transcript: &[String]` API stays for callers that only
// hold pre-formatted rows; this module still invents no history types and
// executes no tool.

/// Bound on parts displayed from one message (further parts are skipped).
pub const MAX_PARTS_PER_MESSAGE: usize = 128;
/// Bound on display rows one message may contribute.
pub const MAX_MESSAGE_ROWS: usize = MAX_VIEW_ROWS;
/// Bound in bytes for a rendered inline label (agent/model/tool name/id).
pub const MAX_LABEL_BYTES: usize = 256;

/// TOOL-011: resolve the `DialogExecute` model for the `tool_index`-th
/// `ToolState` part of `message`, mirroring the render-side counter exactly
/// (every `ToolState` part consumes an index; only `ToolKind::Execute` rows
/// are recorded in the owner map). Returns `None` when the index is out of
/// range or names a non-execute tool, so a click never opens a dialog for a
/// row that is not an execute row. No duration is invented: `ChatPart::ToolState`
/// carries no completion timestamp, so `elapsed_ms` stays `None`
/// (`dialog-execute.tsx:68-72`).
#[must_use]
pub fn execute_dialog_from_part(message: &ChatMessage, tool_index: usize) -> Option<crate::tui_entry::native_turn::native_tool_rows::ExecuteDialog> {
    use crate::tui_entry::native_turn::native_tool_rows::{ToolKind, execute_dialog, tool_kind};
    let mut seen = 0usize;
    for part in message.parts.iter().take(MAX_PARTS_PER_MESSAGE) {
        if let ChatPart::ToolState { name, status, args, output, is_error, .. } = part {
            if seen == tool_index {
                if tool_kind(name) != ToolKind::Execute {
                    return None;
                }
                return Some(execute_dialog(status, args, output, *is_error, None));
            }
            seen += 1;
        }
    }
    None
}

/// DIFF-001: the diff text a clicked diff row was painted from. All
/// `ChatPart::Patch` parts concatenate in part order (the live chat click
/// opens the diff viewer with the row's own diff content,
/// `index.tsx:3400-3427`); `None` when the message carries no patch part and
/// the caller falls back to the painted row text.
#[must_use]
pub fn diff_text_from_message(message: &ChatMessage) -> Option<String> {
    let diffs: Vec<&str> = message
        .parts
        .iter()
        .take(MAX_PARTS_PER_MESSAGE)
        .filter_map(|part| match part {
            ChatPart::Patch { diff, .. } => Some(diff.as_str()),
            _ => None,
        })
        .collect();
    if diffs.is_empty() {
        None
    } else {
        Some(diffs.join("\n"))
    }
}

/// Role of one typed chat message, exactly as supplied by the caller's real
/// backend projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
    Tool,
    System,
    /// Local extension: a durable compaction marker row. Never provider history.
    Compaction,
}

/// DIFF-002: one upstream `Diagnostics` row
/// (`packages/tui/src/routes/session/index.tsx:3703-3723`): a severity-1
/// diagnostic for the edited file, rendered as
/// `Error [{line + 1}:{character + 1}] {message}`. `line`/`character` are the
/// zero-based upstream `range.start` values; they stay integers because this
/// enum derives `Eq` (upstream `finiteNumber`,
/// `packages/tui/src/util/tool-display.ts:8-11`, accepts any finite number).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchDiagnostic {
    pub line: i64,
    pub character: i64,
    pub message: String,
}

/// One typed message part. `ToolResult::is_error` is the backend's own
/// result fact — never a guess derived from output text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatPart {
    Text(String),
    Thinking(String),
    ToolCall {
        name: String,
        id: String,
    },
    ToolResult {
        name: String,
        output: String,
        is_error: bool,
    },
    ToolState {
        name: String,
        id: String,
        status: String,
        args: String,
        output: String,
        is_error: bool,
        /// Bounded JSON of the caller's real tool `metadata` object, when the
        /// producer has one. Carries facts the wire `status` string cannot
        /// (`error`, detached `running`, Read `loaded`) — see
        /// [`crate::tui_entry::native_turn::native_tool_rows::apply_tool_metadata`].
        /// Empty when the part has no metadata.
        metadata: String,
    },
    File {
        filename: String,
        mime: String,
        /// MEDIA-001: the attachment's real `uri` from the part metadata
        /// (upstream `SessionV1.FilePart.url`), when the producer carried one.
        /// `None` when absent; never fabricated.
        uri: Option<String>,
        /// MEDIA-001: the attachment's inline `data` payload from the part
        /// metadata, when present. `None` when absent; never fabricated.
        data: Option<String>,
    },
    Subtask {
        agent: String,
        description: String,
        background: bool,
        /// Backend child session id carried by the subtask part `metadata`
        /// (`sessionID`, falling back to `sessionId`) - the navigation target
        /// of a transcript click on this row
        /// (`packages/tui/src/routes/session/index.tsx:3294,3311-3314`).
        /// Empty when the producer knew none; never fabricated.
        session_id: String,
    },
    Retry {
        attempt: usize,
        message: String,
    },
    Step {
        kind: String,
        detail: String,
    },
    Compaction {
        reason: String,
        /// STATE-002: upstream `CompactionMessage` status (`index.tsx:2175`):
        /// `queued`/`running`/`completed`/`failed`.
        status: String,
        /// Upstream `message.native?.messages` (`index.tsx:2208`): a completed
        /// provider-native compaction is labelled `Provider compaction`.
        provider_native: bool,
        /// Upstream `cancelled()` (`index.tsx:2177`): `status == "failed"` and
        /// the error was an abort. Recorded by the producer, never inferred.
        cancelled: bool,
        /// Upstream usage (`index.tsx:2182-2190`): the compaction request's own
        /// `{input, output}` totals; `None` when the marker carries no usage.
        usage: Option<(u64, u64)>,
    },
    Patch {
        path: String,
        diff: String,
        /// DIFF-002: upstream `Diagnostics` rows
        /// (`packages/tui/src/routes/session/index.tsx:3492` reads
        /// `props.metadata.diagnostics`; `:3811-3825` `parseDiagnostics`
        /// keeps severity-1 rows for the file path, at most three).
        diagnostics: Vec<PatchDiagnostic>,
    },
    /// DIFF-004: upstream ApplyPatch delete/applied label rows for the live
    /// projection (`packages/tui/src/routes/session/index.tsx:3528-3608`).
    /// Non-delete file patches keep flowing through the existing single-file
    /// [`ChatPart::Patch`] pipeline; this variant carries the remaining row
    /// kinds in file order (see [`PatchToolRow`]).
    PatchToolRows {
        rows: Vec<PatchToolRow>,
    },
}

/// DIFF-004: one label+path row group. Upstream `ApplyPatch` paints parsed
/// `metadata.files` blocks in wire order and, only when no file survives
/// `parseApplyPatchFiles` (`index.tsx:3769-3795`), one label+path group per
/// `metadata.applied` entry (`:3536-3544,3588-3606`). A `delete` block is its
/// `Show` fallback: `-{deletions} line{s}` only, painted in the removed
/// color; `deleted_summary` is `None` for an applied resource, whose value
/// row stays muted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchToolRow {
    pub label: String,
    pub path: String,
    pub deleted_summary: Option<String>,
}

/// One typed chat message: caller-supplied role plus ordered parts, with the
/// optional agent/model facts the caller actually knows for this message and
/// the optional real assistant-turn execution facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub parts: Vec<ChatPart>,
    pub agent: Option<String>,
    pub model: Option<String>,
    /// Real assistant-turn execution facts (stop reason, usage tokens, turn
    /// duration, interruption, error) from the native turn stream
    /// ([`crate::native_assistant_facts::AssistantFacts`]). `None` when the
    /// producer supplied no facts (e.g. replayed history whose schema carries
    /// none). The duration inside is derived from the stored turn timestamps
    /// ([`crate::native_assistant_facts::turn_duration_ms`]); nothing is
    /// backfilled from wall time or the currently selected UI model.
    pub assistant_facts: Option<AssistantFacts>,
    /// Stable backend message id this projection was built from (upstream keys
    /// the message menu by `props.message.id`,
    /// `packages/tui/src/routes/session/index.tsx:2403-2422`). `None` for
    /// live/replayed messages whose producer knew no id; never fabricated
    /// positionally.
    pub message_id: Option<String>,
    /// MSG-005: message-level file chips (`Session.Message.User.files`).
    /// Upstream paints one `<span>` accent label + a muted name for each entry
    /// (`packages/tui/src/routes/session/index.tsx:2453-2470`). Empty for every
    /// non-user or chip-less message.
    pub files: Vec<crate::native_message_rows::UserChip>,
    /// MSG-005: message-level skill chips (`Session.Message.User.skills`,
    /// `index.tsx:2432-2451`). Painted before the file row.
    pub skills: Vec<crate::native_message_rows::UserChip>,
}

impl ChatMessage {
    /// Text-only convenience message.
    #[must_use]
    pub fn text(role: ChatRole, text: impl Into<String>) -> Self {
        Self {
            role,
            parts: vec![ChatPart::Text(text.into())],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        }
    }

    /// Attach real assistant-turn execution facts to this message.
    #[must_use]
    pub fn with_assistant_facts(mut self, facts: AssistantFacts) -> Self {
        self.assistant_facts = Some(facts);
        self
    }

    /// Bounded, sanitized `agent`/`model` metadata row, or `None` when the
    /// caller supplied neither fact.
    fn metadata_row(&self) -> Option<String> {
        let agent = self
            .agent
            .as_deref()
            .map(bounded_label)
            .filter(|value| !value.is_empty());
        let model = self
            .model
            .as_deref()
            .map(bounded_label)
            .filter(|value| !value.is_empty());
        match (agent, model) {
            (None, None) => None,
            (Some(agent), None) => Some(format!("  agent: {agent}")),
            (None, Some(model)) => Some(format!("  model: {model}")),
            (Some(agent), Some(model)) => Some(format!("  agent: {agent}  model: {model}")),
        }
    }
}

/// MSG-001/002: the live render plan for one message. A single message can
/// anchor more than one group when its parts span kinds (e.g. reasoning +
/// exploration), so `headers` is a list; `skip` hides the message's content
/// rows when a collapsed group fully contains it.
#[derive(Clone, Debug, Default)]
struct GroupPlan {
    headers: Vec<GroupHeader>,
    skip: bool,
    hidden_parts: std::collections::BTreeSet<crate::native_message_rows::PartRef>,
}

#[derive(Clone, Debug)]
struct GroupHeader {
    gid: String,
    kind: crate::native_message_rows::GroupKind,
    size: usize,
    expanded: bool,
}

/// MSG-001: the part ids a message contributes to the session grouping,
/// mirroring `native_message_rows::row_message_from_chat` plus the reducer's
/// `text:N`/`reasoning:N`/`result:N` id derivation. `None` when the message
/// carries a renderable part the reducer does not project into a group
/// (`File`, `Subtask`, `Retry`, `Step`, `Compaction`, `Patch`,
/// `PatchToolRows`): such a message can never be *entirely* inside a group, so
/// it must keep rendering and a group can never hide it (MSG-001).
fn message_part_ids(message: &ChatMessage) -> Option<Vec<String>> {
    if message.role != ChatRole::Assistant {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    let mut text_ordinal = 0usize;
    let mut reasoning_ordinal = 0usize;
    for (index, part) in message.parts.iter().enumerate() {
        match part {
            ChatPart::Text(text) if !text.trim().is_empty() => {
                out.push(format!("text:{text_ordinal}"));
                text_ordinal += 1;
            }
            ChatPart::Thinking(text) if !text.trim().is_empty() => {
                out.push(format!("reasoning:{reasoning_ordinal}"));
                reasoning_ordinal += 1;
            }
            ChatPart::ToolState { id, .. } | ChatPart::ToolCall { id, .. } => out.push(id.clone()),
            ChatPart::ToolResult { .. } => out.push(format!("result:{index}")),
            // Empty text/thinking render nothing and are dropped by the reducer.
            ChatPart::Text(_) | ChatPart::Thinking(_) => {}
            // A renderable part the reducer does not project into a group.
            _ => return None,
        }
    }
    Some(out)
}

/// Keep ungrouped leaves visible while a grouped sibling is collapsed.
fn message_without_hidden_parts(
    message: &ChatMessage,
    hidden: &std::collections::BTreeSet<crate::native_message_rows::PartRef>,
) -> ChatMessage {
    if hidden.is_empty() || message.role != ChatRole::Assistant {
        return message.clone();
    }
    let Some(message_id) = message.message_id.as_deref() else {
        return message.clone();
    };
    let mut text_ordinal = 0usize;
    let mut reasoning_ordinal = 0usize;
    let parts = message
        .parts
        .iter()
        .enumerate()
        .filter_map(|(index, part)| {
            let part_id = match part {
                ChatPart::Text(text) if !text.trim().is_empty() => {
                    let id = format!("text:{text_ordinal}");
                    text_ordinal += 1;
                    id
                }
                ChatPart::Thinking(text) if !text.trim().is_empty() => {
                    let id = format!("reasoning:{reasoning_ordinal}");
                    reasoning_ordinal += 1;
                    id
                }
                ChatPart::ToolState { id, .. } | ChatPart::ToolCall { id, .. } => id.clone(),
                ChatPart::ToolResult { .. } => format!("result:{index}"),
                ChatPart::Text(_) | ChatPart::Thinking(_) => return Some(part.clone()),
                _ => return Some(part.clone()),
            };
            (!hidden.contains(&crate::native_message_rows::PartRef::new(message_id, part_id)))
                .then(|| part.clone())
        })
        .collect();
    let mut visible = message.clone();
    visible.parts = parts;
    visible
}

/// Display class of one rendered frame row. Paint metadata only: the paint
/// layer may style thinking rows muted or tool headers distinctly; this view
/// invents no colors and no backend facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRowClass {
    /// Blank group separator before a new user/system block.
    Separator,
    /// Caller-provided agent/model fact row.
    Metadata,
    /// Assistant completion footer metadata line (the agent/model/interrupted
    /// spans of upstream `AssistantFooter`,
    /// `packages/tui/src/routes/session/index.tsx:2055-2071`).
    AssistantFooter,
    /// Assistant completion footer error notice (`Error: {message}`), muted to
    /// the error fg like upstream `theme.text.feedback.error.base`.
    FooterError,
    /// Message text (any role).
    Text,
    UserCard,
    AssistantCard,
    SystemCard,
    DiffAdded,
    DiffRemoved,
    /// Unchanged diff context line: upstream paints it with the dedicated
    /// `diff.delta` role (`theme.diff.text.context` + `background.context`,
    /// `packages/theme/src/tui/syntax.ts:79-81`,
    /// `component/patch-diff.tsx:45,80`), NOT the generic metadata surface.
    DiffContext,
    /// Unified-diff hunk header row (`@@ -a,b +c,d @@`): upstream paints the
    /// hunk label with `theme.diff.text.hunkHeader` over the line-number
    /// surface `theme.diff.background.context`
    /// (`packages/tui/src/component/patch-diff.tsx:79-81`,
    /// `routes/session/index.tsx:3471-3489`: `hunkFg={theme.diff.text.hunkHeader}`,
    /// `lineNumberBg={theme.diff.background.context}`).
    DiffHunkHeader,
    /// Reasoning/thinking part text.
    Thinking,
    /// Tool call header (`[tool] name (id)`).
    ToolCall,
    /// Tool result header or successful output row.
    ToolResult,
    /// Tool row whose call is awaiting a permission decision: the row's
    /// foreground is `theme.text.feedback.warning.base`
    /// (`routes/session/index.tsx:2834-2847`). Upstream adds NO badge text —
    /// only the colour changes.
    ToolPermission,
    /// Errored tool result header or output row.
    ToolError,
    /// Denied (rejected permission / dismissed question) tool row: upstream
    /// strikes the icon and label and keeps the muted color
    /// (`routes/session/message-parts.tsx:242,252,288`
    /// `denied ? TextAttributes.STRIKETHROUGH`; fg stays `theme.text.muted`
    /// via `index.tsx:2826-2848`).
    ToolDenied,
    /// Agent/model/location switch notice body, muted
    /// (`packages/tui/src/routes/session/index.tsx:2094`, `:2097-2101`).
    SwitchNotice,
    /// Location-switched notice, whose directory is painted in
    /// `Theme.text.feedback.info.base` (`index.tsx:2080-2081`), and the
    /// default synthetic child-completion color (`index.tsx:2128-2133`).
    NoticeInfo,
    /// Failed child-completion notice, `Theme.text.feedback.error.base`
    /// (`index.tsx:2129`).
    NoticeError,
    /// Cancelled child-completion notice, `Theme.text.feedback.warning.base`
    /// (`index.tsx:2130`).
    NoticeWarning,
    /// Retry notice row (`AssistantRetry`, `index.tsx:2559-2566`): the
    /// `⚠ {Retrying in Ns|Retry due} · attempt N · {message}` line paints
    /// `Theme.text.feedback.warning.base`, not the tool-error fg it used to
    /// reuse. The row stays in the transcript while the prompt streams/retries.
    RetryNotice,
    /// `◇ Compaction queued` divider: muted label and glyph between
    /// `Theme.border.base` rules (`index.tsx:2239-2252`).
    CompactionQueued,
    /// Queued-prompt dock rows: `Theme.border.base` left rail over
    /// `Theme.background.raised.base` (`index.tsx:2489-2512`).
    QueueDock,
    /// Revert card rows: `Theme.background.raised.base` over a
    /// `Theme.background.raised.base` rail (`index.tsx:2280-2322`).
    RevertCard,
    /// One option row of a session select (message actions
    /// `routes/session/dialog-message.tsx:29-90`, pending steer
    /// `routes/session/index.tsx:2403-2406`).
    MenuOption,
    /// Transcript header (workspace / busy / scroll suffix).
    Header,
    /// Padding row keeping transcript content bottom-anchored.
    Blank,
    /// Composer row (`> ` prompt, continuation or overflow marker).
    Composer,
}

/// A styled row carries its explicit selectable cell interval. Decoration and
/// padding are never recovered by parsing the rendered glyphs.
pub type StyledChatRow = (String, ChatRowClass, Option<(u16, u16)>);

/// A styled row plus its per-render message identity: the message's batch
/// index within the CURRENT rendered message slice (`u32`), or
/// [`NO_MESSAGE_GROUP`] for scaffold rows (header, window filler, composer)
/// and separator gap rows that belong to no message box. This is render-
/// projection identity only — NOT a durable persisted message ID: it is
/// recomputed from the caller-supplied slice on every render and must not be
/// carried across renders or matched against backend message ids. Hover
/// hit-testing needs it because a visible window slice can place rows of two
/// distinct messages next to each other; row classes alone cannot prove card
/// boundaries.
pub type GroupedStyledChatRow = (String, ChatRowClass, Option<(u16, u16)>, u32);

/// Sentinel group id for rows that belong to no message card.
pub const NO_MESSAGE_GROUP: u32 = u32::MAX;

/// The shared ChatComposer allocation decision used by both the painter and
/// NativeView's hit-region projection. Home's legacy rail does not use this
/// helper; this is specifically the session ChatComposer path.
///
/// Values are produced by [`crate::native_prompt_pane::prompt_geometry`], the
/// single owner of composer geometry; this type only keeps the existing
/// field names for the paint/hit-region callers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ComposerLayout {
    pub framed: bool,
    pub rail: bool,
    pub height: usize,
}

impl From<crate::native_prompt_pane::PromptPaneGeometry> for ComposerLayout {
    fn from(geometry: crate::native_prompt_pane::PromptPaneGeometry) -> Self {
        Self {
            framed: geometry.style == PromptPaneStyle::Framed,
            rail: geometry.style == PromptPaneStyle::Rail,
            height: geometry.height,
        }
    }
}

#[must_use]
pub(crate) fn composer_layout(
    width: usize,
    height: usize,
    draft: &str,
    frame: crate::native_box_style::EffectiveBox,
    terminal_width: u16,
    terminal_height: u16,
) -> ComposerLayout {
    // Framed-only projection: the rail presentation is selected by
    // `session_composer_layout` because it also owns the appearance. Upstream
    // textarea/box geometry is pinned in `native_prompt_pane`.
    crate::native_prompt_pane::prompt_geometry(width, height, draft, frame, false, terminal_width, terminal_height)
        .into()
}

/// Session composer geometry. Delegates to
/// [`crate::native_prompt_pane::prompt_geometry`] so the chat renderer, the
/// painter and the hit-region projection share one layout decision.
///
/// `terminal_width` is the FULL terminal width: upstream keys the composer
/// inset on `dimensions().width < 44` (`prompt/index.tsx:1691-1692`), not the
/// pane width the composer occupies.
pub(crate) fn session_composer_layout(
    width: usize,
    height: usize,
    draft: &str,
    appearance: &crate::native_box_style::BoxAppearance,
    terminal_width: u16,
    terminal_height: u16,
) -> ComposerLayout {
    let style = appearance.effective(crate::native_box_style::BoxId::ChatComposer);
    crate::native_prompt_pane::prompt_geometry(
        width,
        height,
        draft,
        style,
        !appearance.home_composer_outline(),
        terminal_width,
        terminal_height,
    )
    .into()
}

#[cfg(test)]
mod rail_prompt_bounds_tests {
    use super::*;

    #[test]
    fn rail_prompt_input_cap_respects_every_height_including_six_rows() {
        let appearance = crate::native_box_style::BoxAppearance::default();
        let multiline = "line\n".repeat(MAX_VIEW_ROWS + 10);
        for height in 0..=MAX_VIEW_ROWS + 2 {
            for width in [0, 5, 6, 39, 40, 120] {
                for draft in ["", "draft", multiline.as_str()] {
                    let layout = session_composer_layout(
                        width, height, draft, &appearance,
                        u16::try_from(width).unwrap_or(u16::MAX),
                        u16::try_from(height).unwrap_or(u16::MAX));
                    assert!(layout.height <= height.min(MAX_VIEW_ROWS), "width={width} height={height}");
                    if layout.rail {
                        assert!(layout.height >= 5);
                        assert!(layout.height - 4 <= height - 4);
                    }
                }
            }
        }
        let smallest = session_composer_layout(40, 6, &multiline, &appearance, 40, 6);
        assert!(smallest.rail);
        assert_eq!(smallest.height, 6);
    }
}

/// Identity of a rendered message row. `row` is relative to that message's
/// actual styled output (not its body text), so cards, tool parts and group
/// separators cannot be lost during bounded-window replacement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedChatAnchor {
    pub id: String,
    pub index: usize,
    pub row: usize,
}

/// Upstream user-card left rail, pinned from `packages/tui/src/ui/border.ts`
/// (`SplitBorder.customBorderChars`): one heavy vertical stroke with EMPTY
/// caps — no top/bottom runs, no right rail, no corner glyphs. Radius
/// choices therefore have NO glyph effect on message surfaces at all; they
/// change only corners of surfaces that already draw them (composer frame).
const USER_RAIL: char = '┃';

fn boxed_message_rows(
    width: usize,
    message: &ChatMessage,
    separator: bool,
    appearance: &crate::native_box_style::BoxAppearance,
) -> Vec<StyledChatRow> {
    boxed_message_rows_spans(width, message, separator, appearance, &mut Vec::new(), &mut Vec::new(), &[])
}

/// MSG-005: chip rows painted under a user card. Skills render first, then
/// files, matching upstream's two sibling `<Show>` blocks
/// (`packages/tui/src/routes/session/index.tsx:2432-2472`). Each chip is an
/// accent label ` " skill " | " dir " | " file " ` followed by a muted
/// `" {name} "`, laid left-to-right with `gap={1}` and `flexWrap="wrap"` at the
/// card's inner width; `paddingTop={1}` (when no image strip intervenes) is a
/// blank card row before each block. Returns the rows plus their absolute
/// `(row index, spans)` pairs so callers rebase them exactly like a text part.
fn user_chip_rows(
    inner: usize,
    message: &ChatMessage,
) -> (Vec<(String, ChatRowClass)>, Vec<(usize, Vec<ChatRunSpan>)>) {
    let mut rows: Vec<(String, ChatRowClass)> = Vec::new();
    let mut spans: Vec<(usize, Vec<ChatRunSpan>)> = Vec::new();
    if inner == 0 {
        return (rows, spans);
    }
    let layout = crate::native_message_rows::user_chip_layout();
    for chips in [&message.skills, &message.files] {
        if chips.is_empty() {
            continue;
        }
        for _ in 0..layout.top_padding {
            if rows.len() < MAX_MESSAGE_ROWS {
                rows.push((String::new(), ChatRowClass::UserCard));
            }
        }
        let mut row = String::new();
        let mut row_spans: Vec<ChatRunSpan> = Vec::new();
        let mut cells = 0usize;
        for chip in chips {
            let label = crate::native_message_rows::user_chip_label(chip.kind);
            let accent = format!(" {label} ");
            let name = format!(" {} ", chip.name);
            let chip_cells = row_cells(&accent) + row_cells(&name);
            let gap = usize::from(layout.gap);
            // Whole-chip wrap: never split one chip across two rows, and never
            // exceed the card's inner width.
            if cells > 0 && cells + gap + chip_cells > inner {
                if rows.len() >= MAX_MESSAGE_ROWS {
                    break;
                }
                let offset = rows.len();
                rows.push((std::mem::take(&mut row), ChatRowClass::UserCard));
                if !row_spans.is_empty() {
                    spans.push((offset, std::mem::take(&mut row_spans)));
                }
                cells = 0;
            } else if cells > 0 {
                row.push(' ');
                cells += gap;
            }
            let start = cells;
            row.push_str(&accent);
            cells += row_cells(&accent);
            row_spans.push(ChatRunSpan {
                start: start.min(u16::MAX as usize) as u16,
                end: start.saturating_add(row_cells(&accent)).min(u16::MAX as usize) as u16,
                flags: crate::markdown_runs::CHIP_ACCENT,
            });
            let name_start = cells;
            row.push_str(&name);
            cells += row_cells(&name);
            row_spans.push(ChatRunSpan {
                start: name_start.min(u16::MAX as usize) as u16,
                end: name_start.saturating_add(row_cells(&name)).min(u16::MAX as usize) as u16,
                flags: crate::markdown_runs::CHIP_NAME,
            });
        }
        if !row.is_empty() && rows.len() < MAX_MESSAGE_ROWS {
            let offset = rows.len();
            rows.push((row, ChatRowClass::UserCard));
            if !row_spans.is_empty() {
                spans.push((offset, row_spans));
            }
        }
    }
    (rows, spans)
}

/// MSG-005: plain-text fallback for the chip block when the message renders
/// without a styled user surface. One row, one space-joined chip list, no
/// accent/muted split (the plain path has no run spans).
fn user_chip_fallback(message: &ChatMessage) -> Option<String> {
    if message.files.is_empty() && message.skills.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for chip in &message.skills {
        parts.push(format!(" {} {} ", crate::native_message_rows::user_chip_label(chip.kind), chip.name));
    }
    for chip in &message.files {
        parts.push(format!(" {} {} ", crate::native_message_rows::user_chip_label(chip.kind), chip.name));
    }
    Some(parts.join(" "))
}

/// MSG-005: append a user card's styled chip rows to a card output, rebasing
/// the chip spans exactly like a text part. `left` is the card's content inset
/// (the rail plus padding) and `inner` the card's inner width; the caller has
/// already prefixed each row with that inset, so the span rebase matches.
fn append_user_chips(
    output: &mut Vec<StyledChatRow>,
    spans_out: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    inner: usize,
    left: usize,
    width: usize,
    prefix: &str,
    message: &ChatMessage,
) {
    if message.role != ChatRole::User {
        return;
    }
    let (chip_rows, chip_spans) = user_chip_rows(inner, message);
    if chip_rows.is_empty() {
        return;
    }
    let base = output.len();
    let mut taken = 0usize;
    for (text, class) in chip_rows {
        if output.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        output.push((
            format!("{prefix}{text}"),
            class,
            Some((
                left.min(u16::MAX as usize) as u16,
                inner.min(u16::MAX as usize) as u16,
            )),
        ));
        taken += 1;
    }
    rebase_part_spans(chip_spans, taken, base, left, inner, width, spans_out);
}

/// MSG-005: the plain-path chip row. The unstyled fallback has no run spans, so
/// one space-joined row carries every chip under the user card class.
fn user_chip_fallback_row(message: &ChatMessage) -> Option<StyledChatRow> {
    user_chip_fallback(message).map(|text| (text, ChatRowClass::UserCard, None))
}

/// Preserve the boxed rows while carrying source-derived Markdown intervals.
fn boxed_message_rows_spans(
    width: usize,
    message: &ChatMessage,
    separator: bool,
    appearance: &crate::native_box_style::BoxAppearance,
    spans_out: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    child_out: &mut Vec<(usize, String)>,
    models: &[ModelLabel],
) -> Vec<StyledChatRow> {
    boxed_message_rows_spans_mode(width, message, separator, appearance, spans_out, child_out, &mut Vec::new(), &mut Vec::new(), crate::markdown_runs::MarkdownMode::Rendered, &std::collections::BTreeSet::new(), &std::collections::BTreeSet::new(), Some(0), true, crate::native_diff_view::DiffViewPreference::Auto, models)
}

fn boxed_message_rows_spans_mode(
    width: usize, message: &ChatMessage, separator: bool,
    appearance: &crate::native_box_style::BoxAppearance,
    spans_out: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    child_out: &mut Vec<(usize, String)>,
    tool_out: &mut Vec<(usize, usize)>,
    nexe_tool_out: &mut Vec<(usize, (String, usize))>,
    markdown_mode: crate::markdown_runs::MarkdownMode,
    pending: &std::collections::BTreeSet<String>,
    expanded_tools: &std::collections::BTreeSet<(String, usize)>,
    spin: Option<u64>,
    tps_enabled: bool,
    diff_view: crate::native_diff_view::DiffViewPreference,
    models: &[ModelLabel],
) -> Vec<StyledChatRow> {
    use crate::native_box_style::BoxId;
    let id = if message.role == ChatRole::Tool
        || message.parts.iter().any(|part| {
            matches!(
                part,
                ChatPart::ToolCall { .. }
                    | ChatPart::ToolResult { .. }
                    | ChatPart::ToolState { .. }
                    | ChatPart::Subtask { .. }
            )
        }) {
        BoxId::Tool
    } else {
        match message.role {
            ChatRole::User => BoxId::User,
            ChatRole::System | ChatRole::Compaction => BoxId::System,
            ChatRole::Assistant => BoxId::Assistant,
            ChatRole::Tool => BoxId::Tool,
        }
    };
    let style = appearance.effective(id);
    // Comfortable defaults for conversation cards; an explicit per-component
    // zero still opts into compact rendering. Radius never controls spacing.
    let pad = if style.padding == 0 && appearance.overrides.get(&id).and_then(|value|value.padding).is_none()
        && matches!(id,BoxId::User|BoxId::Assistant) {1} else {usize::from(style.padding)};
    // Unstyled fallback: caller facts at the caller's wrap width, carrying
    // their full-row text interval (selected template, never decoration).
    let plain = |wrap: usize, spans_out: &mut Vec<(usize, Vec<ChatRunSpan>)>, child_out: &mut Vec<(usize, String)>, tool_out: &mut Vec<(usize, usize)>, nexe_tool_out: &mut Vec<(usize, (String, usize))>| -> Vec<StyledChatRow> {
        let mut typed_spans = Vec::new();
        let mut typed_children = Vec::new();
        let mut typed_tools = Vec::new();
        let mut typed_nexe = Vec::new();
        let typed = typed_message_rows_with_prefix_spans_mode(wrap.min(width), message, separator, None, &mut typed_spans, &mut typed_children, &mut typed_tools, &mut typed_nexe, markdown_mode, width, pending, expanded_tools, spin, tps_enabled, diff_view, models);
        let mut rows: Vec<StyledChatRow> = typed
            .into_iter()
            .map(|(text, class)| (text, class, Some((0, width.min(u16::MAX as usize) as u16))))
            .collect();
        rebase_part_spans(typed_spans, rows.len(), 0, 0, usize::MAX, width, spans_out);
        rebase_part_children(typed_children, rows.len(), 0, child_out);
        rebase_part_tools(typed_tools, rows.len(), 0, tool_out);
        rebase_part_nexe_tools(typed_nexe, rows.len(), 0, nexe_tool_out);
        // MSG-005: the unstyled fallback still carries the user card's chips,
        // as one plain row (no accent/muted run spans on this path).
        if rows.len() < MAX_MESSAGE_ROWS {
            if let Some(chip_row) = user_chip_fallback_row(message) {
                rows.push(chip_row);
            }
        }
        rows
    };
    // The pinned TUI has two different primitives, not a shared padded card:
    // UserMessage is a raised left-rail surface (1 + 2 columns), whereas
    // TextPart is unboxed prose with a three-column inset. Keep explicit
    // appearance extensions below, but derive the ordinary geometry directly
    // from those primitives rather than the symmetric BoxAppearance padding.
    let default_padding = style.padding == 0
        && appearance.overrides.get(&id).and_then(|value| value.padding).is_none();
    if default_padding && style.has_border() && !appearance.full_outline(id)
        && matches!(id, BoxId::User | BoxId::Assistant) && width > 3
    {
        let inner = width - 3;
        let mut output = Vec::new();
        if separator {
            output.push((String::new(), ChatRowClass::Separator, None));
        }
        let user = id == BoxId::User;
        let padding = format!("{USER_RAIL}{}", " ".repeat(width - 1));
        if user {
            output.push((padding.clone(), ChatRowClass::UserCard, None));
        }
        let limit = MAX_MESSAGE_ROWS.saturating_sub(output.len() + usize::from(user));
        let base = output.len();
        let mut typed_spans = Vec::new();
        let mut typed_children = Vec::new();
        let mut typed_tools = Vec::new();
        let mut typed_nexe = Vec::new();
        let typed = typed_message_rows_with_prefix_spans_mode(inner, message, false, Some(""), &mut typed_spans, &mut typed_children, &mut typed_tools, &mut typed_nexe, markdown_mode, width, pending, expanded_tools, spin, tps_enabled, diff_view, models);
        let taken = typed.len().min(limit);
        for (text, class) in typed.into_iter().take(limit)
        {
            let text = crate::native_view_layout::slice_cells(&text, 0, inner.min(u16::MAX as usize) as u16);
            output.push((
                format!("{}{text}", if user { "┃  " } else { "   " }),
                class,
                Some((3, inner.min(u16::MAX as usize) as u16)),
            ));
        }
        rebase_part_spans(typed_spans, taken, base, 3, inner, width, spans_out);
        rebase_part_children(typed_children, taken, base, child_out);
        rebase_part_tools(typed_tools, taken, base, tool_out);
        rebase_part_nexe_tools(typed_nexe, taken, base, nexe_tool_out);
        append_user_chips(&mut output, spans_out, inner, 3, width, "┃  ", message);
        if user {
            output.push((padding, ChatRowClass::UserCard, None));
        }
        return output;
    }
    // Borderless is an explicit fill/content choice. Do not enter the frame
    // path (which would reserve outline rows) and do not synthesize blank
    // border glyphs; retain the ordinary typed message classes and bounds.
    if !style.has_border() {
        return plain(width, spans_out, child_out, tool_out, nexe_tool_out);
    }
    // A full drawn frame exists ONLY through an explicit Double/Heavy line
    // weight (kept explicit). A radius preset or a Custom radius must never
    // create or widen a frame — changing radius affects existing corners,
    // never activates framing.
    if appearance.full_outline(id) {
        let Some(frame) = crate::native_box_style::TextFrame::new(style, width, pad) else { return plain(width, spans_out, child_out, tool_out, nexe_tool_out); };
        let inner = usize::from(frame.content_width());
        let mut output = Vec::new();
        if separator { output.push((String::new(), ChatRowClass::Separator, None)); }
        output.push((frame.edge(false), ChatRowClass::Separator, None));
        for _ in 0..pad { output.push((frame.blank(), ChatRowClass::Blank, None)); }
        let base = output.len();
        let mut typed_spans = Vec::new();
        let mut typed_children = Vec::new();
        let mut typed_tools = Vec::new();
        let mut typed_nexe = Vec::new();
        let typed = typed_message_rows_with_prefix_spans_mode(inner, message, false, None, &mut typed_spans, &mut typed_children, &mut typed_tools, &mut typed_nexe, markdown_mode, width, pending, expanded_tools, spin, tps_enabled, diff_view, models);
        let limit = MAX_MESSAGE_ROWS.saturating_sub(2 + 2 * pad);
        let taken = typed.len().min(limit);
        for (text, class) in typed.into_iter().take(limit) {
            output.push((frame.row(&text), class, Some(((1 + pad) as u16, inner as u16))));
        }
        rebase_part_spans(typed_spans, taken, base, 1 + pad, inner, width, spans_out);
        rebase_part_children(typed_children, taken, base, child_out);
        rebase_part_tools(typed_tools, taken, base, tool_out);
        rebase_part_nexe_tools(typed_nexe, taken, base, nexe_tool_out);
        // MSG-005: the drawn-frame path keeps the chips as one plain row inside
        // the frame (no accent/muted run spans on this path).
        if let Some((chip_text, chip_class, _)) = user_chip_fallback_row(message) {
            if output.len() + 1 + pad < MAX_MESSAGE_ROWS {
                output.push((frame.row(&chip_text), chip_class, Some(((1 + pad) as u16, inner as u16))));
            }
        }
        for _ in 0..pad { output.push((frame.blank(), ChatRowClass::Blank, None)); }
        output.push((frame.edge(true), ChatRowClass::Separator, None));
        return output;
    }
    // Radius-independent per-role native identity (upstream session
    // transcript surfaces; no full rectangles anywhere):
    // * user card: upstream left rail `┃` + inset — never a frame;
    // * assistant/system: unbordered spaced prose (appearance padding act
    //   as margin rows/left margin, spacing only);
    // * tool: compact, unchanged beyond the optional margin.
    if id == BoxId::User {
        let rail = 1;
        let overhead = rail + pad;
        if width <= overhead + 1 {
            return plain(width, spans_out, child_out, tool_out, nexe_tool_out);
        }
        let inner = width - overhead;
        let mut output = Vec::new();
        if separator {
            output.push((String::new(), ChatRowClass::Separator, None));
        }
        let rail_pad = format!("{USER_RAIL}{}", " ".repeat(inner));
        for _ in 0..pad {
            output.push((rail_pad.clone(), ChatRowClass::Blank, None));
        }
        let base = output.len();
        let mut typed_spans = Vec::new();
        let mut typed_children = Vec::new();
        let mut typed_tools = Vec::new();
        let mut typed_nexe = Vec::new();
        let typed = typed_message_rows_with_prefix_spans_mode(inner, message, false, None, &mut typed_spans, &mut typed_children, &mut typed_tools, &mut typed_nexe, markdown_mode, width, pending, expanded_tools, spin, tps_enabled, diff_view, models);
        let limit = MAX_MESSAGE_ROWS.saturating_sub(2 * pad);
        let taken = typed.len().min(limit);
        for (text, class) in typed.into_iter().take(limit)
        {
            let text =
                crate::native_view_layout::slice_cells(&text, 0, inner.min(u16::MAX as usize) as u16);
            let mut cells = 0;
            crate::native_view_layout::visit_cells(
                &text,
                inner.min(u16::MAX as usize) as u16,
                |x, _, w| cells = usize::from(x + w),
            );
            output.push((
                format!("{USER_RAIL}{}{text}", " ".repeat(pad)),
                class,
                Some(((1 + pad) as u16, inner as u16)),
            ));
        }
        rebase_part_spans(typed_spans, taken, base, 1 + pad, inner, width, spans_out);
        rebase_part_children(typed_children, taken, base, child_out);
        rebase_part_tools(typed_tools, taken, base, tool_out);
        rebase_part_nexe_tools(typed_nexe, taken, base, nexe_tool_out);
        append_user_chips(
            &mut output,
            spans_out,
            inner,
            1 + pad,
            width,
            &format!("{USER_RAIL}{}", " ".repeat(pad)),
            message,
        );
        for _ in 0..pad {
            output.push((rail_pad.clone(), ChatRowClass::Blank, None));
        }
        return output;
    }
    if pad > 0 {
        if width <= pad.max(1) {
            return plain(width, spans_out, child_out, tool_out, nexe_tool_out);
        }
        let inner = width - pad;
        let mut output = Vec::new();
        if separator {
            output.push((String::new(), ChatRowClass::Separator, None));
        }
        for _ in 0..pad {
            output.push((String::new(), ChatRowClass::Blank, None));
        }
        let base = output.len();
        let mut typed_spans = Vec::new();
        let mut typed_children = Vec::new();
        let mut typed_tools = Vec::new();
        let mut typed_nexe = Vec::new();
        let typed = typed_message_rows_with_prefix_spans_mode(inner, message, false, None, &mut typed_spans, &mut typed_children, &mut typed_tools, &mut typed_nexe, markdown_mode, width, pending, expanded_tools, spin, tps_enabled, diff_view, models);
        let limit = MAX_MESSAGE_ROWS.saturating_sub(2 * pad);
        let taken = typed.len().min(limit);
        for (text, class) in typed.into_iter().take(limit)
        {
            let text =
                crate::native_view_layout::slice_cells(&text, 0, inner.min(u16::MAX as usize) as u16);
            let mut cells = 0;
            crate::native_view_layout::visit_cells(
                &text,
                inner.min(u16::MAX as usize) as u16,
                |x, _, w| cells = usize::from(x + w),
            );
            output.push((
                format!("{}{text}", " ".repeat(pad)),
                class,
                Some((pad as u16, inner as u16)),
            ));
        }
        rebase_part_spans(typed_spans, taken, base, pad, inner, width, spans_out);
        rebase_part_children(typed_children, taken, base, child_out);
        rebase_part_tools(typed_tools, taken, base, tool_out);
        rebase_part_nexe_tools(typed_nexe, taken, base, nexe_tool_out);
        for _ in 0..pad {
            output.push((String::new(), ChatRowClass::Blank, None));
        }
        output
    } else {
        plain(width, spans_out, child_out, tool_out, nexe_tool_out)
    }
}

/// Bounded inline label: clipped, then every control scalar (newline, ESC,
/// C0/C1) becomes a space and ANSI sequences are stripped.
fn bounded_label(text: &str) -> String {
    sanitize_inline(clip_utf8_prefix_bytes(text, MAX_LABEL_BYTES))
}

fn sanitize_inline(text: &str) -> String {
    strip_ansi(text)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Code sanitizer applies the same ANSI/control boundary policy as ordinary
/// display rows. Fenced tabs are expanded separately at terminal-standard
/// eight-column stops before wrapping/painting, so the row string and the
/// native paint visitor have identical cell coordinates.
fn sanitize_code(text: &str) -> String {
    strip_ansi(text)
        .chars()
        .map(|c| if c.is_control() && c != '\t' { ' ' } else { c })
        .collect()
}

fn expand_code_tabs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0usize;
    for segment in text.split_inclusive('\t') {
        let (run, tab) = segment.strip_suffix('\t').map_or((segment, false), |s| (s, true));
        // Preserve the source-level overflow contract before the shared
        // iterator's bounded cluster projection; otherwise over-cap
        // continuations would be discarded before they can be escaped.
        let run = lossless_markdown_code_line(run);
        crate::native_view_layout::visit_unpadded_cells(&run, MAX_INPUT_ROW_BYTES, |glyph, cells| {
            if out.len().saturating_add(glyph.len()) <= MAX_INPUT_ROW_BYTES {
                out.push_str(glyph);
                column = column.saturating_add(cells);
            }
        });
        if tab {
            let count = 8 - (column % 8);
            if out.len().saturating_add(count) > MAX_INPUT_ROW_BYTES { break; }
            out.extend(std::iter::repeat_n(' ', count));
            column = column.saturating_add(count);
        }
    }
    out
}

/// Left padding for message text of `role`. User (and tool-role) bodies are
/// indented as the upstream marker block; assistant/system text is flush.
fn text_prefix(role: ChatRole) -> &'static str {
    match role {
        ChatRole::User | ChatRole::Tool => "  ",
        ChatRole::Assistant | ChatRole::System | ChatRole::Compaction => "",
    }
}

/// True when message `index` starts a new display group: every user message,
/// and the first system message of a run. Assistant/tool messages continue
/// the surrounding block.
fn starts_new_group(index: usize, messages: &[ChatMessage]) -> bool {
    if index == 0 {
        return false;
    }
    match messages[index].role {
        ChatRole::User => true,
        ChatRole::System => messages[index - 1].role != ChatRole::System,
        ChatRole::Assistant | ChatRole::Tool | ChatRole::Compaction => false,
    }
}

// SessionRowView gives an assistant row its own one-row top margin. Keep
// the legacy plain-text transcript grouping separate from the styled TUI.
fn starts_styled_group(index: usize, messages: &[ChatMessage]) -> bool {
    starts_new_group(index, messages)
        || (index > 0 && messages[index].role == ChatRole::Assistant)
}

/// Append a specialization's rows to `rows` under the message row cap.
fn append_tool_rows(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    tool_rows: &[(String, ChatRowClass)],
) {
    // `native_tool_rows` rows are fully formed: its `push_wrapped` bakes the
    // complete prefix (`header_prefix` = ROW_INDENT + icon + pad, or
    // `BODY_INDENT`) into each row and wraps/truncates to `width`
    // (`native_tool_rows.rs:1267-1290`). The adapter must preserve that
    // geometry byte-for-byte; the old `BODY_INDENT` re-wrap of every non-first
    // row added a second 4-cell indent and re-split rows at `width-4`.
    for (text, class) in tool_rows.iter() {
        if rows.len() >= MAX_MESSAGE_ROWS {
            return;
        }
        push_wrapped(rows, width, text, "", *class);
    }
}

/// `[tool] name (id)` / `[result] name` / `[error] name` header, from
/// caller-supplied facts only; an absent id renders no parenthesized part.
#[allow(dead_code)]
fn tool_header(kind: &str, name: &str, id: &str) -> String {
    let name = bounded_label(name);
    let id = bounded_label(id);
    if id.is_empty() {
        format!("  [{kind}] {name}")
    } else {
        format!("  [{kind}] {name} ({id})")
    }
}

/// Wrap one part's text with `prefix` and push `class` rows, bounded to the
/// per-message row cap. Input bytes are read as a bounded UTF-8 prefix and
/// sanitized; `width == 0` keeps the existing no-wrap behavior.
fn push_wrapped(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    text: &str,
    prefix: &str,
    class: ChatRowClass,
) -> bool {
    let clean = sanitize(clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES));
    let content_width = if width == 0 {
        0
    } else {
        width.saturating_sub(prefix.len()).max(1)
    };
    for line in clean.split('\n') {
        for row in render_lines(
            &[TranscriptLine {
                id: 0,
                text: line.to_owned(),
            }],
            content_width,
        ) {
            if rows.len() >= MAX_MESSAGE_ROWS {
                return true;
            }
            rows.push((truncate_row(&format!("{prefix}{row}"), width), class));
        }
    }
    false
}

/// Preserve fenced-code whitespace while wrapping. Prose keeps the existing
/// word-wrap behavior; fenced rows are split only at display-cluster
/// boundaries so indentation and repeated spaces remain actual source text.
fn push_markdown_wrapped(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    text: &str,
    prefix: &str,
    class: ChatRowClass,
) {
    push_markdown_wrapped_mode(rows, width, text, prefix, class, crate::markdown_runs::MarkdownMode::Rendered);
}

fn push_markdown_wrapped_mode(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    text: &str,
    prefix: &str,
    class: ChatRowClass,
    markdown_mode: crate::markdown_runs::MarkdownMode,
) {
    let input_truncated = text.len() > MAX_INPUT_ROW_BYTES;
    // Keep the bounded source raw until fence state is known: code indentation
    // is source data, so the ordinary tab-normalizing sanitizer must not run
    // before fenced lines are dispatched.
    let bounded = clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES);
    // Strip escape sequences over the complete bounded message before line
    // projection. This preserves ANSI state that legally spans a newline;
    // per-line stripping would expose payload bytes from an unterminated OSC,
    // DCS, or CSI prefix.
    let sanitized = strip_ansi(bounded);
    let mut fence: Option<(char, usize)> = None;
    let mut overflow = input_truncated;
    for raw_line in sanitized.split('\n') {
        if rows.len() >= MAX_MESSAGE_ROWS {
            overflow = true;
            break;
        }
        let was_fenced = fence.is_some();
        let mut code = was_fenced;
        if let Some((marker, run, trailing)) = markdown_fence_marker(raw_line) {
            match fence {
                Some((open, minimum))
                    if marker == open
                        && run >= minimum
                        && trailing.bytes().all(|byte| matches!(byte, b' ' | b'\t')) =>
                {
                    fence = None;
                    code = true;
                }
                None => {
                    fence = Some((marker, run));
                    code = true;
                }
                _ => {}
            }
        }
        let line = if code {
            expand_code_tabs(&sanitize_code(raw_line))
        } else {
            let clean = sanitize(raw_line);
            let parsed = crate::markdown_runs::parse_part(crate::markdown_runs::PartKind::Prose, &clean);
            parsed.rows.first().map_or(clean, |row| {
                crate::markdown_runs::display_row(markdown_mode, &row.text, &row.runs)
            })
        };
        let line_overflow = if code {
            push_code_wrapped(rows, width, &line, prefix, class)
        } else {
            push_wrapped(rows, width, &line, prefix, class)
        };
        if line_overflow {
            overflow = true;
            break;
        }
    }
    if overflow {
        push_markdown_overflow(rows, width, prefix, class);
    }
}

/// Recognize a CommonMark-style opening/closing fence with up to three
/// leading spaces. Returns its marker, run length and trailing info string.
fn markdown_fence_marker(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.as_bytes().iter().take_while(|byte| **byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next()?;
    if !matches!(marker, '`' | '~') {
        return None;
    }
    let run = rest.bytes().take_while(|byte| *byte == marker as u8).count();
    if run < 3 {
        return None;
    }
    let trailing = &rest[run..];
    if marker == '`' && trailing.contains('`') {
        return None;
    }
    Some((marker, run, trailing))
}

/// Mirrors the shared display helper's continuation ranges and cluster caps.
/// ponytail: mirror the 8-continuation/4-base/48-byte ceiling until the shared helper path is granted; move this detector there.
fn markdown_code_continuation(c: char) -> bool {
    const RANGES: &[(u32, u32)] = &[
        (0x0300, 0x036F),
        (0x0483, 0x0489),
        (0x0591, 0x05BD),
        (0x05BF, 0x05BF),
        (0x05C1, 0x05C2),
        (0x05C4, 0x05C5),
        (0x05C7, 0x05C7),
        (0x0610, 0x061A),
        (0x064B, 0x065F),
        (0x0670, 0x0670),
        (0x06D6, 0x06DC),
        (0x06DF, 0x06E4),
        (0x06E7, 0x06E8),
        (0x06EA, 0x06ED),
        (0x0711, 0x0711),
        (0x0730, 0x074A),
        (0x07A6, 0x07B0),
        (0x07EB, 0x07F3),
        (0x0816, 0x0819),
        (0x081B, 0x0823),
        (0x0825, 0x0827),
        (0x0829, 0x082D),
        (0x0E31, 0x0E31),
        (0x0E34, 0x0E3A),
        (0x0E47, 0x0E4E),
        (0x1AB0, 0x1AFF),
        (0x1DC0, 0x1DFF),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x2064),
        (0x20D0, 0x20FF),
        (0xFE00, 0xFE0F),
        (0xFE20, 0xFE2F),
        (0xFEFF, 0xFEFF),
    ];
    let cp = c as u32;
    RANGES.iter().any(|&(start, end)| (start..=end).contains(&cp))
        || (0x1F3FB..=0x1F3FF).contains(&cp)
}

/// Preserve ordinary code clusters verbatim. If the shared bounded cluster
/// limits would discard part of one cluster, escape that cluster only; do not
/// make an unrelated following scalar lossy merely because it shares a line.
fn lossless_markdown_code_line(text: &str) -> String {
    fn escaped(cluster: &str) -> String {
        cluster.chars().map(|c| {
            if c.is_ascii() { c.to_string() } else { format!("\\u{{{:x}}}", c as u32) }
        }).collect()
    }
    let mut out = String::with_capacity(text.len());
    let mut cluster = String::new();
    let mut continuations = 0usize;
    let mut bases = 1usize;
    let mut bytes = 0usize;
    let mut after_join = false;
    let mut regional_count = 0usize;
    let mut bad = false;
    let mut flush = |out: &mut String, cluster: &mut String, bad: &mut bool| {
        if *bad { out.push_str(&escaped(cluster)); } else { out.push_str(cluster); }
        cluster.clear();
        *bad = false;
    };
    for c in text.chars() {
        let regional = (0x1F1E6..=0x1F1FF).contains(&(c as u32));
        if regional {
            if regional_count == 1 && !cluster.is_empty() {
                cluster.push(c);
                regional_count = 2;
                continue;
            }
            if !cluster.is_empty() {
                if regional_count == 1 { bad = true; }
                flush(&mut out, &mut cluster, &mut bad);
            }
            cluster.push(c);
            regional_count = 1;
            bytes = c.len_utf8();
            continuations = 0;
            bases = 1;
            after_join = false;
            continue;
        }
        if regional_count == 1 {
            bad = true;
            flush(&mut out, &mut cluster, &mut bad);
            regional_count = 0;
        } else if regional_count == 2 {
            regional_count = 0;
        }
        if markdown_code_continuation(c) {
            if cluster.is_empty() {
                out.push_str(&escaped(&c.to_string()));
                continue;
            }
            cluster.push(c);
            continuations += 1;
            bytes += c.len_utf8();
            bad |= continuations > 8 || bytes > 48;
            after_join = c == '\u{200d}';
            continue;
        }
        if cluster.is_empty() {
            cluster.push(c);
            bytes = c.len_utf8();
            continuations = 0;
            bases = 1;
            after_join = false;
            continue;
        }
        if after_join {
            cluster.push(c);
            bases += 1;
            bytes += c.len_utf8();
            bad |= bases > 4 || bytes > 48;
            after_join = false;
        } else {
            flush(&mut out, &mut cluster, &mut bad);
            cluster.push(c);
            bytes = c.len_utf8();
            continuations = 0;
            bases = 1;
        }
    }
    if regional_count == 1 { bad = true; }
    flush(&mut out, &mut cluster, &mut bad);
    out
}

/// Emit a bounded marker when an input-byte or row ceiling hides source text.
/// Replacing the final row preserves the existing row cap.
fn push_markdown_overflow(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    prefix: &str,
    class: ChatRowClass,
) {
    let marker_prefix = if width == 0 || prefix.len() < width { prefix } else { "" };
    let marker = if width == 0 {
        format!("{marker_prefix}[display truncated]")
    } else {
        format!("{marker_prefix}! content omitted")
    };
    let marker = truncate_row(&marker, width);
    if rows.len() >= MAX_MESSAGE_ROWS {
        if let Some(last) = rows.last_mut() {
            *last = (marker, class);
        }
    } else {
        rows.push((marker, class));
    }
}

/// Code-row wrapper that keeps bounded source content and whitespace. A wide
/// scalar that cannot fit an exceptionally narrow pane uses a Unicode escape.
fn push_code_wrapped(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    text: &str,
    prefix: &str,
    class: ChatRowClass,
) -> bool {
    if rows.len() >= MAX_MESSAGE_ROWS {
        return true;
    }
    let clean = sanitize_code(clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES));
    if width == 0 {
        rows.push((format!("{prefix}{clean}"), class));
        return false;
    }
    let clean = lossless_markdown_code_line(&clean);
    // Decoration yields to message content on a pane too narrow to fit both.
    let prefix = if prefix.len() < width { prefix } else { "" };
    let content_width = width.saturating_sub(prefix.len()).max(1);
    if clean.is_empty() {
        rows.push((truncate_row(prefix, width), class));
        return false;
    }
    let mut clusters = Vec::new();
    crate::native_view_layout::visit_unpadded_cells(
        &clean,
        clean.len(),
        |glyph, cells| clusters.push((glyph.to_owned(), cells)),
    );
    let mut line = String::new();
    let mut used = 0usize;
    for (glyph, cells) in clusters {
        if rows.len() >= MAX_MESSAGE_ROWS {
            return true;
        }
        if cells > content_width {
            if !line.is_empty() {
                rows.push((truncate_row(&format!("{prefix}{line}"), width), class));
                line.clear();
                used = 0;
                if rows.len() >= MAX_MESSAGE_ROWS {
                    return true;
                }
            }
            let escaped: String = glyph.chars().map(|c| format!("\\u{{{:x}}}", c as u32)).collect();
            for chunk in escaped.chars().collect::<Vec<_>>().chunks(content_width) {
                if rows.len() >= MAX_MESSAGE_ROWS { return true; }
                let chunk: String = chunk.iter().collect();
                rows.push((truncate_row(&format!("{prefix}{chunk}"), width), class));
            }
            continue;
        }
        if used + cells > content_width {
            rows.push((truncate_row(&format!("{prefix}{line}"), width), class));
            line.clear();
            used = 0;
            if rows.len() >= MAX_MESSAGE_ROWS {
                return true;
            }
        }
        line.push_str(&glyph);
        used += cells;
    }
    if !line.is_empty() && rows.len() < MAX_MESSAGE_ROWS {
        rows.push((truncate_row(&format!("{prefix}{line}"), width), class));
    }
    false
}

/// Source-derived style interval in display cells; link targets are not actionable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatRunSpan {
    pub start: u16,
    pub end: u16,
    pub flags: u32,
}

fn row_cells(text: &str) -> usize {
    crate::native_view_layout::visit_unpadded_cells(text, text.len(), |_, _| {})
}

/// Reproduce the existing wrapper's geometry, accepting style only from the
/// undecorated canonical part. Any inconsistent projection drops its spans.
fn markdown_part_row_spans(
    text: &str,
    width: usize,
    prefix: &str,
    actual: &[(String, ChatRowClass)],
) -> Vec<Vec<ChatRunSpan>> {
    markdown_part_row_spans_mode(
        text,
        width,
        prefix,
        actual,
        crate::markdown_runs::MarkdownMode::Rendered,
        true,
    )
}

/// `code_syntax` gates the bounded lexical tokenizer on fenced rows
/// (`markdown_runs::code_token_cell_spans`). MD-007: only fences whose
/// language carries a registered handler are tokenized; unhandled fences keep
/// the plain `markdown.code` span, mirroring upstream's renderer registration
/// (`packages/merman/src/plugin.ts:5-14`, `packages/latex/src/plugin.ts:4-13`
/// register only their own languages, and `Markdown.ts:1171-1186` paints every
/// other fence as a plain code block with no syntax scopes).
fn markdown_part_row_spans_mode(
    text: &str,
    width: usize,
    prefix: &str,
    actual: &[(String, ChatRowClass)],
    markdown_mode: crate::markdown_runs::MarkdownMode,
    code_syntax: bool,
) -> Vec<Vec<ChatRunSpan>> {
    let parsed = crate::markdown_runs::parse_part(crate::markdown_runs::PartKind::Prose, text);
    let prefix_cells = row_cells(prefix);
    let mut out: Vec<(Vec<ChatRunSpan>, Option<usize>)> = Vec::new();
    let bounded = clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES);
    let sanitized = strip_ansi(bounded);
    let mut fence: Option<(char, usize)> = None;
    let mut overflow = text.len() > MAX_INPUT_ROW_BYTES;
    let mut dropped = false;
    for (index, raw_line) in sanitized.split('\n').enumerate() {
        if out.len() >= MAX_MESSAGE_ROWS { overflow = true; break; }
        let mut code = fence.is_some();
        if let Some((marker, run, trailing)) = markdown_fence_marker(raw_line) {
            match fence {
                Some((open, minimum)) if marker == open && run >= minimum
                    && trailing.bytes().all(|byte| matches!(byte, b' ' | b'\t')) => {
                    fence = None;
                    code = true;
                }
                None => { fence = Some((marker, run)); code = true; }
                _ => {}
            }
        }
        let Some(source_row) = parsed.rows.get(index) else { return Vec::new(); };
        if source_row.code != code { return Vec::new(); }
        let line = if code {
            expand_code_tabs(&sanitize_code(raw_line))
        } else {
            let clean = sanitize(raw_line);
            crate::markdown_runs::display_row(markdown_mode, &clean, &source_row.runs)
        };
        let mut capped = false;
        if code {
            let prefix_eff = if width == 0 || prefix.len() < width { prefix } else { "" };
            for (chunk, cells) in code_row_chunks(&line, width, prefix) {
                if out.len() >= MAX_MESSAGE_ROWS { capped = true; break; }
                let start = row_cells(prefix_eff);
                let mut end = start.saturating_add(cells);
                let row = truncate_row(&format!("{prefix_eff}{chunk}"), width);
                let rendered_cells = row_cells(&row);
                if width > 0 { end = end.min(rendered_cells); }
                let spans = if end > start {
                    // THEME-08 / MD-007: a handled fence lexes each chunk into
                    // bounded SYN_* token runs so it paints keyword/string/
                    // number/comment color while every run stays a full
                    // code-block run otherwise. Unhandled fences pass
                    // `code_syntax = false` and emit base spans only.
                    let tokens = if code_syntax {
                        crate::markdown_runs::code_token_cell_spans(&chunk)
                    } else {
                        Vec::new()
                    };
                    let base = crate::markdown_runs::CODE | crate::markdown_runs::CODE_BLOCK;
                    if tokens.is_empty() {
                        vec![ChatRunSpan { start: start as u16, end: end as u16, flags: base }]
                    } else {
                        // THEME-08: upstream colors the whole fenced block
                        // `markdown.code` (`packages/theme/src/tui/syntax.ts:63`,
                        // `rule(["markup.raw", "markup.raw.block"], markdown.code)`)
                        // and lets token scopes override it. Emit base-flagged
                        // spans for the gaps between tokens so non-token cells
                        // (identifiers, operators, spaces) keep the code color
                        // instead of falling back to the default foreground.
                        // Coverage is full, sorted and disjoint over
                        // `[start, end)`.
                        let mut spans: Vec<ChatRunSpan> = Vec::new();
                        let mut cursor = start;
                        for (from, to, flags) in tokens {
                            let span_start = start.saturating_add(from).min(end);
                            let span_end = start.saturating_add(to).min(end);
                            if span_start > cursor {
                                spans.push(ChatRunSpan {
                                    start: cursor as u16,
                                    end: span_start as u16,
                                    flags: base,
                                });
                            }
                            let token_start = span_start.max(cursor);
                            if token_start < span_end {
                                spans.push(ChatRunSpan {
                                    start: token_start as u16,
                                    end: span_end as u16,
                                    flags: base | flags,
                                });
                                cursor = span_end;
                            }
                        }
                        if cursor < end {
                            spans.push(ChatRunSpan {
                                start: cursor as u16,
                                end: end as u16,
                                flags: base,
                            });
                        }
                        spans
                    }
                } else { Vec::new() };
                out.push((spans, Some(rendered_cells)));
            }
        } else {
            let content_width = if width == 0 { 0 } else { width.saturating_sub(prefix.len()).max(1) };
            let clean = sanitize(clip_utf8_prefix_bytes(&line, MAX_INPUT_ROW_BYTES));
            let mut cursor = 0usize;
            for fragment in render_lines(&[TranscriptLine { id: 0, text: clean.clone() }], content_width) {
                if out.len() >= MAX_MESSAGE_ROWS { capped = true; break; }
                let mut spans = Vec::new();
                let row = truncate_row(&format!("{prefix}{fragment}"), width);
                let rendered_cells = row_cells(&row);
                if !dropped {
                        match map_fragment_chars(&source_row.text, &source_row.runs, cursor, &fragment, markdown_mode) {
                        Some((pairs, next_cursor)) => {
                            cursor = next_cursor;
                            spans = project_pairs(&source_row.runs, &fragment, &pairs, prefix_cells, rendered_cells);
                        }
                        None => { dropped = true; }
                    }
                }
                out.push((spans, Some(rendered_cells)));
            }
        }
        if capped { overflow = true; break; }
    }
    if overflow {
        if out.len() >= MAX_MESSAGE_ROWS {
            if let Some(last) = out.last_mut() { last.0.clear(); last.1 = None; }
        } else { out.push((Vec::new(), None)); }
    }
    if dropped || out.len() != actual.len() { return Vec::new(); }
    for (index, (_, expected)) in out.iter().enumerate() {
        if let Some(expected) = expected {
            if row_cells(&actual[index].0) != *expected { return Vec::new(); }
        }
    }
    out.into_iter().map(|(spans, _)| spans).collect()
}

fn code_row_chunks(line: &str, width: usize, prefix: &str) -> Vec<(String, usize)> {
    let clean = sanitize_code(clip_utf8_prefix_bytes(line, MAX_INPUT_ROW_BYTES));
    if width == 0 { return vec![(clean.clone(), row_cells(&clean))]; }
    let clean = lossless_markdown_code_line(&clean);
    let prefix_eff_len = if prefix.len() < width { prefix.len() } else { 0 };
    let content_width = width.saturating_sub(prefix_eff_len).max(1);
    if clean.is_empty() { return vec![(String::new(), 0)]; }
    let mut clusters: Vec<(String, usize)> = Vec::new();
    crate::native_view_layout::visit_unpadded_cells(&clean, clean.len(), |glyph, cells| {
        clusters.push((glyph.to_owned(), cells));
    });
    let mut out = Vec::new();
    let mut used = 0usize;
    let mut line_text = String::new();
    for (glyph, cells) in clusters {
        if cells > content_width {
            if !line_text.is_empty() { out.push((std::mem::take(&mut line_text), std::mem::take(&mut used))); }
            let escaped: String = glyph.chars().map(|c| format!("\\u{{{:x}}}", c as u32)).collect();
            for chunk in escaped.chars().collect::<Vec<_>>().chunks(content_width) {
                let chunk: String = chunk.iter().collect();
                out.push((chunk.clone(), chunk.chars().count()));
            }
            continue;
        }
        if used + cells > content_width { out.push((std::mem::take(&mut line_text), std::mem::take(&mut used))); }
        line_text.push_str(&glyph);
        used += cells;
    }
    if !line_text.is_empty() { out.push((line_text, used)); }
    out
}

/// Explicit mapping from sanitized source bytes to wrap-fragment bytes.
/// Whitespace is consumed separately because prose wrapping collapses it.
fn map_fragment_chars(source: &str, runs: &[crate::markdown_runs::MarkdownRun], cursor: usize, fragment: &str, markdown_mode: crate::markdown_runs::MarkdownMode) -> Option<(Vec<(usize, usize, usize)>, usize)> {
    let mut pairs = Vec::new();
    let mut source_at = cursor.min(source.len());
    let mut frag_at = 0usize;
    loop {
        while let Some(ch) = source[source_at..].chars().next() {
            if markdown_mode == crate::markdown_runs::MarkdownMode::Rendered
                && concealed_delimiter_byte(source_at, runs)
            {
                source_at += ch.len_utf8();
                continue;
            }
            if !ch.is_whitespace() { break; }
            source_at += ch.len_utf8();
        }
        while let Some(ch) = fragment[frag_at..].chars().next() {
            if !ch.is_whitespace() { break; }
            frag_at += ch.len_utf8();
        }
        if frag_at >= fragment.len() { return Some((pairs, source_at)); }
        if source_at >= source.len() { return None; }
        let source_ch = source[source_at..].chars().next()?;
        let frag_ch = fragment[frag_at..].chars().next()?;
        if source_ch != frag_ch { return None; }
        pairs.push((source_at, source_at + source_ch.len_utf8(), frag_at));
        source_at += source_ch.len_utf8();
        frag_at += frag_ch.len_utf8();
    }
}

fn concealed_delimiter_byte(at: usize, runs: &[crate::markdown_runs::MarkdownRun]) -> bool {
    runs.iter().any(|run| {
        let marker = match run.kind {
            crate::markdown_runs::RunKind::Bold => 2,
            crate::markdown_runs::RunKind::Italic | crate::markdown_runs::RunKind::Code => 1,
            crate::markdown_runs::RunKind::Link => return false,
        };
        (run.start.saturating_sub(marker)..run.start).contains(&at)
            || (run.end..run.end.saturating_add(marker)).contains(&at)
    })
}

/// A style is projected only when all characters of a display cluster map
/// inside a source run. Decorations and link targets never create style facts.
fn project_pairs(
    runs: &[crate::markdown_runs::MarkdownRun], fragment: &str,
    pairs: &[(usize, usize, usize)], prefix_cells: usize, row_end: usize,
) -> Vec<ChatRunSpan> {
    if runs.is_empty() || pairs.is_empty() { return Vec::new(); }
    let mut spans: Vec<ChatRunSpan> = Vec::new();
    let mut pair_at = 0usize;
    let mut frag_byte = 0usize;
    let mut cell = 0usize;
    crate::native_view_layout::visit_unpadded_cells(fragment, fragment.len(), |glyph, cells| {
        frag_byte += glyph.len();
        let cell_start = cell;
        cell += cells;
        let cluster_chars = glyph.chars().count();
        let mut mapped = 0usize;
        let mut source_start = usize::MAX;
        let mut source_end = 0usize;
        while pair_at < pairs.len() && pairs[pair_at].2 < frag_byte {
            let (start, end, _) = pairs[pair_at];
            source_start = source_start.min(start);
            source_end = source_end.max(end);
            mapped += 1;
            pair_at += 1;
        }
        if mapped != cluster_chars || mapped == 0 { return; }
        let mut flags = 0u32;
        for run in runs.iter().take(crate::markdown_runs::MAX_RUNS_PER_ROW) {
            if run.start <= source_start && run.end >= source_end { flags |= run.flags; }
        }
        if flags == 0 { return; }
        let start = prefix_cells.saturating_add(cell_start);
        let end = prefix_cells.saturating_add(cell).min(row_end);
        if start >= end { return; }
        if let Some(last) = spans.last_mut() {
            if last.flags == flags && usize::from(last.end) == start { last.end = end as u16; return; }
        }
        spans.push(ChatRunSpan { start: start as u16, end: end as u16, flags });
    });
    spans
}

fn rebase_part_spans(
    spans: Vec<(usize, Vec<ChatRunSpan>)>, taken: usize, base: usize,
    left: usize, inner: usize, width: usize, sink: &mut Vec<(usize, Vec<ChatRunSpan>)>,
) {
    for (index, row_spans) in spans {
        if index >= taken || row_spans.is_empty() { continue; }
        let rebased: Vec<ChatRunSpan> = row_spans.into_iter().filter_map(|span| {
            let start = usize::from(span.start).min(inner).saturating_add(left);
            let mut end = usize::from(span.end).min(inner).saturating_add(left);
            if width > 0 { end = end.min(width); }
            (start < end).then_some(ChatRunSpan { start: start as u16, end: end as u16, flags: span.flags })
        }).collect();
        if !rebased.is_empty() { sink.push((base + index, rebased)); }
    }
}

/// Rebase per-row child-session ownership from a source-row interval onto the
/// boxed output, mirroring [`rebase_part_spans`]. `child_out` lists
/// `(output_row, child_session_id)` for the subtask part's own rendered rows
/// (TOOL-008); a `taken`/`base` offset shift is the only transformation.
fn rebase_part_children(
    children: Vec<(usize, String)>, taken: usize, base: usize,
    sink: &mut Vec<(usize, String)>,
) {
    for (index, child) in children {
        if index >= taken { continue; }
        sink.push((base + index, child));
    }
}

/// Rebase per-row tool-part ownership from a source-row interval onto the
/// boxed output, mirroring [`rebase_part_children`]. `tools` lists
/// `(source_row, tool_state_index)` for an execute part's own rendered rows
/// (TOOL-011); a `taken`/`base` offset shift is the only transformation.
fn rebase_part_tools(
    tools: Vec<(usize, usize)>, taken: usize, base: usize,
    sink: &mut Vec<(usize, usize)>,
) {
    for (index, tool) in tools {
        if index >= taken { continue; }
        sink.push((base + index, tool));
    }
}

/// TOOL-002: canonical per-(message, part) key for a tool disclosure. Used by
/// both the render side (owner map + expansion lookup) and the click side
/// (toggle), so a control-bearing or oversized backend id cannot desync them.
fn tool_disclosure_key(message_id: &str, tool_index: usize) -> (String, usize) {
    const MAX_ID_CHARS: usize = 128;
    let id: String = message_id
        .chars()
        .filter(|ch| !ch.is_control())
        .take(MAX_ID_CHARS)
        .collect();
    (id, tool_index)
}

/// TOOL-002: rebase per-row NON-execute tool ownership, mirroring
/// [`rebase_part_tools`]. The owner value is a full `(message id, part index)`
/// key so a click can toggle that part's disclosure.
fn rebase_part_nexe_tools(
    tools: Vec<(usize, (String, usize))>, taken: usize, base: usize,
    sink: &mut Vec<(usize, (String, usize))>,
) {
    for (index, tool) in tools {
        if index >= taken { continue; }
        sink.push((base + index, tool));
    }
}

// ── native_markdown_flow block layout ────────────────────────────────
//
// Upstream renders assistant prose through a single Markdown renderable with
// `internalBlockMode="top-level"`, grid tables and `conceal={mode ===
// "rendered"}` (`packages/tui/src/routes/session/message-parts.tsx:183-196`).
// The block model lives in [`crate::native_markdown_flow`]; this section is
// the transcript-side consumer:
//
// * every non-user text part is tokenized by that flow, so block identity is
//   the same one upstream reconciles (`Markdown.ts:1995-2085`);
// * paragraph and fenced-code blocks keep this module's pinned row geometry
//   (fence rows, eight-column code tabs, lossless cluster escapes, explicit
//   overflow markers) because those rows are already covered by frozen
//   regression tests;
// * headings, lists, blockquotes, horizontal rules and grid tables are laid
//   out by the flow (`Markdown.ts:856-1005`, `1159-1170`, `1430-1461`) and
//   wrapped here on display-cell boundaries so the painter's `visit_cells`
//   slicing agrees with the row text;
// * fenced code is routed by info string: `mermaid` to
//   [`crate::native_mermaid`], `latex|math|tex` to [`crate::native_math`]
//   and unified diffs to [`crate::native_diff_inline`]. The first two are
//   fail-closed: no painter/engine is configured in this client, so their
//   own `Fallback` outcome *is* the plain code block with the source
//   preserved (`packages/merman/src/markdown.ts:268-320`,
//   `packages/latex/src/markdown.ts:27-51`).

/// Flow options pinned to the chat use site
/// (`message-parts.tsx:183-196`): grid tables with one cell of horizontal
/// padding, and concealment only in rendered Markdown mode. OSC-8 hyperlinks
/// are not emitted because [`crate::native_transcript::strip_ansi`] removes
/// them, matching `MarkdownOptions::default`.
fn flow_options(mode: crate::markdown_runs::MarkdownMode) -> crate::native_markdown_flow::MarkdownOptions {
    let mut options = crate::native_markdown_flow::MarkdownOptions::default();
    options.conceal = mode == crate::markdown_runs::MarkdownMode::Rendered;
    options
}

/// Map one upstream `markup.*` role (`packages/theme/src/tui/syntax.ts:46-71`)
/// onto the transcript's style bits. Color-only roles (`markup.list` markers,
/// rules, quotes, strikethrough) still carry a bit so the paint layer selects
/// their `markdown.*` token: `markup.list` resolves to `markdown.listItem` for
/// ordered and unordered markers alike (`syntax.ts:61`).
fn flow_role_flags(role: crate::native_markdown_flow::MarkdownRole) -> u32 {
    use crate::markdown_runs::{
        BOLD, CODE, CODE_BLOCK, HEADING, HEADING1, ITALIC, LINK, LINK_TEXT, LIST, QUOTE, RULE,
        STRIKE,
    };
    use crate::native_markdown_flow::MarkdownRole;
    match role {
        MarkdownRole::Heading => BOLD | HEADING,
        MarkdownRole::Heading1 => BOLD | HEADING | HEADING1,
        MarkdownRole::Strong => BOLD,
        MarkdownRole::Emphasis => ITALIC,
        MarkdownRole::Strikethrough => STRIKE,
        MarkdownRole::InlineCode => CODE,
        MarkdownRole::CodeBlock => CODE | CODE_BLOCK,
        MarkdownRole::Link | MarkdownRole::LinkUrl => LINK,
        MarkdownRole::LinkLabel => LINK | LINK_TEXT,
        MarkdownRole::BlockQuote => QUOTE,
        MarkdownRole::ListMarker => LIST,
        MarkdownRole::Rule => RULE,
        MarkdownRole::Text => 0,
    }
}

/// One wrapped display row of a flow row: text plus its cell spans.
#[derive(Debug)]
struct FlowRowChunk {
    text: String,
    spans: Vec<ChatRunSpan>,
}

fn push_chunk_spans(spans: &mut Vec<ChatRunSpan>, start: usize, end: usize, flags: u32) {
    if start >= end || flags == 0 {
        return;
    }
    let start = start.min(usize::from(u16::MAX)) as u16;
    let end = end.min(usize::from(u16::MAX)) as u16;
    if start >= end {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.flags == flags && last.end == start {
            last.end = end;
            return;
        }
    }
    spans.push(ChatRunSpan { start, end, flags });
}

/// Wrap one flow row to `content_width` display cells without splitting a
/// grapheme cluster, mirroring the segmentation
/// [`crate::native_view_layout::visit_unpadded_cells`] (and therefore the
/// painter) uses. Flow span cell offsets are preserved because wrapping is
/// purely cell-consecutive.
fn wrap_flow_row(row: &crate::native_markdown_flow::FlowRow, content_width: usize) -> Vec<FlowRowChunk> {
    use crate::native_markdown_flow::cells;
    let mut text = String::new();
    let mut styled: Vec<(usize, usize, u32)> = Vec::new();
    let mut cell = 0usize;
    for span in &row.spans {
        let start = cell;
        cell = cell.saturating_add(cells(&span.text));
        text.push_str(&span.text);
        let flags = flow_role_flags(span.role);
        if flags == 0 || cell <= start {
            continue;
        }
        if let Some(last) = styled.last_mut() {
            if last.2 == flags && last.1 == start {
                last.1 = cell;
                continue;
            }
        }
        styled.push((start, cell, flags));
    }
    if text.is_empty() {
        return vec![FlowRowChunk { text: String::new(), spans: Vec::new() }];
    }
    // A zero width means "do not wrap", matching `render_lines`.
    if content_width == 0 {
        let mut spans = Vec::new();
        for (start, end, flags) in styled {
            push_chunk_spans(&mut spans, start, end, flags);
        }
        return vec![FlowRowChunk { text, spans }];
    }
    let mut clusters: Vec<(String, usize)> = Vec::new();
    crate::native_view_layout::visit_unpadded_cells(&text, text.len().max(1), |glyph, width| {
        clusters.push((glyph.to_owned(), width));
    });
    let mut chunks: Vec<FlowRowChunk> = Vec::new();
    let mut current = String::new();
    let mut used = 0usize;
    let mut row_start = 0usize;
    let mut spans: Vec<ChatRunSpan> = Vec::new();
    let mut retire = |chunks: &mut Vec<FlowRowChunk>, current: &mut String, used: &mut usize,
                      row_start: &mut usize, spans: &mut Vec<ChatRunSpan>, styled: &[(usize, usize, u32)]| {
        for (start, end, flags) in styled {
            let start = (*start).max(*row_start);
            let end = (*end).min(*row_start + *used);
            if start < end {
                push_chunk_spans(spans, start - *row_start, end - *row_start, *flags);
            }
        }
        chunks.push(FlowRowChunk { text: std::mem::take(current), spans: std::mem::take(spans) });
        *row_start += *used;
        *used = 0;
    };
    for (glyph, width) in clusters {
        if used > 0 && used + width > content_width {
            retire(&mut chunks, &mut current, &mut used, &mut row_start, &mut spans, &styled);
        }
        current.push_str(&glyph);
        used += width;
        if used >= content_width {
            retire(&mut chunks, &mut current, &mut used, &mut row_start, &mut spans, &styled);
        }
    }
    if !current.is_empty() {
        retire(&mut chunks, &mut current, &mut used, &mut row_start, &mut spans, &styled);
    }
    if chunks.is_empty() {
        chunks.push(FlowRowChunk { text: String::new(), spans: Vec::new() });
    }
    chunks
}

/// Drop the trailing newline(s) a paragraph or heading token carries, so the
/// line-oriented renderer below does not invent a trailing blank row.
fn trim_block_newlines(raw: &str) -> &str {
    raw.trim_end_matches(['\n', '\r'])
}

/// Language tokens that route a fence to [`crate::native_diff_inline`]. This
/// is an OC2 extension: the pinned TUI registers only Mermaid and LaTeX fence
/// handlers (`packages/tui/src/plugin/builtins.ts:14-15`), so an unhandled
/// `diff` fence renders as a plain code block there
/// (`Markdown.ts:1171-1186`); highlighting its gutter here is additive and
/// never replaces the preserved source.
fn is_diff_fence_language(language: Option<&str>) -> bool {
    matches!(language.map(str::trim), Some("diff" | "udiff"))
}

/// True when `source` carries at least one unified-diff hunk header, the
/// precondition for gutter/line-number rendering. Anything else fails closed
/// to the plain code block.
fn looks_like_unified_diff(source: &str) -> bool {
    source.lines().take(crate::native_diff_view::MAX_DIFF_LINES).any(|line| {
        let line = line.trim_start();
        line.starts_with("@@") && line[2..].contains(" +")
    })
}

/// Paint a unified diff fence through [`crate::native_diff_inline`] with the
/// gutter already composed into each row (`native_diff_view.rs:148-186`).
/// Returns `false` when the fence must keep its plain code block.
fn push_diff_fence(rows: &mut Vec<(String, ChatRowClass)>, width: usize, prefix: &str, source: &str) -> bool {
    if !looks_like_unified_diff(source) {
        return false;
    }
    let budget = MAX_MESSAGE_ROWS.saturating_sub(rows.len()).max(1);
    let measured = if width == 0 {
        source.len().max(1)
    } else {
        width.saturating_sub(row_cells(prefix)).max(1)
    };
    let painted = crate::native_diff_inline::paint_inline_patch(
        source,
        crate::native_diff_view::DiffViewMode::Unified,
        crate::native_diff_view::DiffWrapMode::Word,
        measured,
        budget,
    );
    if painted.is_empty() {
        return false;
    }
    // Fail closed rather than drop or re-flow a row we cannot render as a
    // unified diff line.
    if painted
        .iter()
        .any(|row| !matches!(row, crate::native_diff_inline::InlineDiffRow::Unified(_)))
    {
        return false;
    }
    // Every source line paints at least one row, so this is exact.
    let truncated = source.split('\n').count() > budget;
    for row in painted {
        let crate::native_diff_inline::InlineDiffRow::Unified(line) = row else {
            continue;
        };
        if rows.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        let class = match line.role {
            crate::native_diff_view::DiffLineRole::Added => ChatRowClass::DiffAdded,
            crate::native_diff_view::DiffLineRole::Removed => ChatRowClass::DiffRemoved,
            crate::native_diff_view::DiffLineRole::Context
            | crate::native_diff_view::DiffLineRole::Blank => ChatRowClass::DiffContext,
            // DIFF-002: upstream paints the hunk-header band only for hunks
            // after the first (`patch-diff.tsx:79` `<Show when={index() > 0}>`)
            // and, for a single-hunk diff, `splitPatchHunks` supplies no
            // `header` at all (`util/diff.ts:54-59`). The first hunk therefore
            // contributes NO row — not even an empty one, which would add a
            // stray row of height.
            crate::native_diff_view::DiffLineRole::HunkHeader if line.hunk_index == 0 => continue,
            crate::native_diff_view::DiffLineRole::HunkHeader => ChatRowClass::DiffHunkHeader,
            _ => ChatRowClass::Metadata,
        };
        rows.push((truncate_row(&format!("{prefix}{}", line.text), width), class));
    }
    if truncated {
        push_markdown_overflow(rows, width, prefix, ChatRowClass::Metadata);
    }
    true
}

/// Pinned code-block geometry for one fence: opening/closing rows, eight
/// column tab stops, lossless cluster escapes and the explicit overflow
/// marker. Shared by every fence that fails closed.
fn paint_plain_code_block(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    prefix: &str,
    class: ChatRowClass,
    raw: &str,
    mode: crate::markdown_runs::MarkdownMode,
    code_syntax: bool,
    spans: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    start: usize,
) {
    let before = rows.len();
    push_markdown_wrapped_mode(rows, width, raw, prefix, class, mode);
    for (offset, row_spans) in
        markdown_part_row_spans_mode(raw, width, prefix, &rows[before..], mode, code_syntax)
            .into_iter()
            .enumerate()
    {
        if !row_spans.is_empty() {
            spans.push((before - start + offset, row_spans));
        }
    }
}

/// MD-009: paint a laid-out LaTeX frame as real glyph rows.
///
/// Upstream's LaTeX fence handler turns the source into a [`MathLayout`]
/// grid and renders each row's glyphs, painting bracket/box-drawing glyphs
/// `subdued`, relational operators bold, and honoring cell bold/italic/dim
/// (`packages/latex/src/markdown.ts:37-73`), with a one-row top margin
/// (`:86`). The native engine produces that grid; this is its live consumer,
/// so a rendered frame paints the formula instead of falling through to the
/// plain code block. The run-flag model carries bold/italic attributes and
/// the muted color, so `subdued`/`dim` map onto the muted color and a
/// `\color{}` cell keeps the row foreground; glyphs and column geometry stay
/// faithful.
#[allow(clippy::too_many_arguments)]
fn paint_math_frame(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    prefix: &str,
    class: ChatRowClass,
    frame: &crate::native_math::MathFrame,
    scroll_x: usize,
    viewport_width: usize,
    spans: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    start: usize,
) {
    let layout = &frame.layout;
    let prefix_cells = row_cells(prefix);
    // `packages/latex/src/markdown.ts:86`: `marginTop: 1` above the viewport.
    for _ in 0..frame.margin_top {
        if rows.len() >= MAX_MESSAGE_ROWS {
            return;
        }
        rows.push((truncate_row(prefix, width), class));
    }
    // The formula is a `width: 100%` renderable inside a horizontal
    // ScrollBox. Paint only the `scroll_x` window of each laid-out row so a
    // long formula scrolls without consuming transcript rows. The caller
    // asserts the horizontal scroll bar is hidden, so no bar row is emitted
    // (`markdown.ts:53-98`).
    let x_start = scroll_x.min(layout.width);
    let x_end = layout.width.min(scroll_x.saturating_add(viewport_width));
    for y in 0..layout.height.max(1) {
        if rows.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        let text = cell_slice(&layout.row_text(y), scroll_x, viewport_width);
        rows.push((truncate_row(&format!("{prefix}{text}"), width), class));
        let row_index = rows.len() - 1 - start;

        // Walk the same cell window as the painted row (wide glyphs advance
        // two columns) and coalesce adjacent same-style cells into runs whose
        // column bounds are rebased to the painted, prefixed window.
        let mut run_spans: Vec<ChatRunSpan> = Vec::new();
        let mut run: Option<(usize, u32)> = None;
        let mut x = x_start;
        while x < x_end {
            let cell = layout
                .cells
                .get(y)
                .and_then(|row| row.get(x))
                .and_then(|cell| cell.as_ref());
            let (ch, flags) = match cell {
                Some(cell) => (cell.ch, math_cell_flags(cell.ch, cell.style.as_ref())),
                None => (' ', 0),
            };
            if flags != 0 {
                match run {
                    Some((_, current)) if current == flags => {}
                    Some((run_start, current)) => {
                        push_math_run(&mut run_spans, prefix_cells, run_start - x_start, x - x_start, current);
                        run = Some((x, flags));
                    }
                    None => run = Some((x, flags)),
                }
            } else if let Some((run_start, current)) = run.take() {
                push_math_run(&mut run_spans, prefix_cells, run_start - x_start, x - x_start, current);
            }
            let advance = crate::native_math::cell_width(ch);
            x += if advance == 0 { 1 } else { advance };
        }
        if let Some((run_start, current)) = run.take() {
            push_math_run(&mut run_spans, prefix_cells, run_start - x_start, x - x_start, current);
        }
        if !run_spans.is_empty() {
            spans.push((row_index, run_spans));
        }
    }
}

/// Upstream per-cell paint flags (`packages/latex/src/markdown.ts:57-70`):
/// bracket/box-drawing glyphs paint `subdued`, relational operators are bold,
/// and the cell's own bold/italic/dim merge over that. `subdued` and `dim`
/// both route to the muted color because the run-flag model has no separate
/// dim attribute.
fn math_cell_flags(ch: char, style: Option<&crate::native_math::MathStyle>) -> u32 {
    use crate::markdown_runs::{BOLD, ITALIC, STRIKE};
    let mut flags = 0;
    if math_subdued_glyph(ch) {
        flags |= STRIKE;
    }
    let bold = style.is_some_and(|style| style.bold) || math_bold_glyph(ch);
    if bold {
        flags |= BOLD;
    }
    if style.is_some_and(|style| style.italic) {
        flags |= ITALIC;
    }
    if style.is_some_and(|style| style.dim) {
        flags |= STRIKE;
    }
    flags
}

/// `packages/latex/src/markdown.ts:57`: `/^[()[\]{}|\u221a\u239b-\u23ad\u2500-\u257f]$/u`.
fn math_subdued_glyph(ch: char) -> bool {
    matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | '|' | '\u{221a}')
        || ('\u{239b}'..='\u{23ad}').contains(&ch)
        || ('\u{2500}'..='\u{257f}').contains(&ch)
}

/// `packages/latex/src/markdown.ts:62`: `/^[=<>\u2260\u2261\u2264\u2265\u2248]$/u`.
fn math_bold_glyph(ch: char) -> bool {
    matches!(
        ch,
        '=' | '<' | '>' | '\u{2260}' | '\u{2261}' | '\u{2264}' | '\u{2265}' | '\u{2248}'
    )
}

fn push_math_run(
    spans: &mut Vec<ChatRunSpan>,
    prefix_cells: usize,
    start: usize,
    end: usize,
    flags: u32,
) {
    let start = prefix_cells.saturating_add(start).min(u16::MAX as usize) as u16;
    let end = prefix_cells.saturating_add(end).min(u16::MAX as usize) as u16;
    if end > start {
        spans.push(ChatRunSpan { start, end, flags });
    }
}

/// MD-007: live fence-handler registrations for the flow. The pinned TUI
/// registers Mermaid and LaTeX renderers only
/// (`packages/tui/src/plugin/builtins.ts:14-15`); the Mermaid fence keeps its
/// dedicated route in [`paint_fence_block`] via the live
/// [`crate::native_mermaid::CellDiagramPainter`], the math engine stays
/// absent, and the only fence-handler registration offered here is the
/// bounded lexical code tokenizer (`markdown_runs::code_token_spans`) for
/// the languages it meaningfully serves. Fences whose info-string language is
/// not registered stay unhandled and keep the plain code-block fallback,
/// exactly as upstream paints languages without a registered renderer.
fn syntax_fence_registry() -> crate::native_markdown_flow::MarkdownPluginRegistry {
    use crate::native_markdown_flow::MarkdownPluginRegistry;
    const HANDLED: &[&str] = &[
        "rust", "rs", "javascript", "js", "jsx", "typescript", "ts", "tsx", "python", "py",
        "go", "java", "c", "cpp", "c++", "h", "hpp", "sh", "bash", "zsh", "json", "toml",
        "yaml", "yml", "sql", "html", "css", "kotlin", "swift", "ruby", "rb", "php", "scala",
        "dart", "lua",
    ];
    let mut registry = MarkdownPluginRegistry::new();
    registry.add_plugin("syntax");
    for language in HANDLED {
        registry.set_handler("syntax", language, "syntax.tokens");
    }
    registry
}

// ── MD-008 / MD-009: renderer state owned across transcript frames ──────
//
// A `MarkdownFlow` is rebuilt on every repaint and once per `ChatPart::Text`,
// so `MarkdownBlock.id` is only a 0-based position inside one part. Keying
// renderer state by that bare id lets a fence that is the first code block of
// message A collide with the first code block of message B. The composite key
// below adds the message scope and part index, making it unique across the
// whole transcript while staying stable from frame to frame. The producer
// `doc_id` is intentionally *not* the key: it is re-derived every frame, so it
// changes under streaming exactly when last-good must be retained. When a
// live message carries no wire id, `message_scope` hashes only the
// fence-anchored skeleton (text through the first fence opening), not the
// growing body, so the key stays stable across streaming deltas too.

/// Stable composite identity for one renderer across transcript frames.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RendererKey {
    /// `message_id` when supplied, else a content-derived fallback hash.
    scope: String,
    /// Part index inside that message (each part owns a fresh flow).
    part: usize,
    /// Positional block id inside the part.
    block: usize,
}

impl RendererKey {
    /// Construct the stable identity of one rendered fence. The paint path
    /// derives this from `(message scope, part index, block id)`. It is public
    /// so the terminal input owner (which resolves the hovered fence to those
    /// three values) can address the renderer through [`route_renderer_wheel`]
    /// and [`route_renderer_pointer`] instead of reaching into paint state.
    #[must_use]
    pub fn new(scope: &str, part: usize, block: usize) -> Self {
        Self { scope: scope.to_owned(), part, block }
    }
}

/// Bound on owned renderer/scroll state. Least-recently-rendered keys are
/// evicted first; active blocks are re-touched every frame.
const MAX_RENDERER_KEYS: usize = 64;

thread_local! {
    /// One long-lived Mermaid renderer per block: cache and last-good survive
    /// repaints and streaming partial syntax.
    static MERMAID_RENDERERS: RefCell<BTreeMap<RendererKey, crate::native_mermaid::MermaidRenderer<crate::native_mermaid::CellDiagramPainter>>> = RefCell::new(BTreeMap::new());
    /// One horizontal viewport per rendered diagram, so a wide drag survives
    /// the next frame.
    static DIAGRAM_VIEWPORTS: RefCell<BTreeMap<RendererKey, crate::native_mermaid::DiagramViewport>> = RefCell::new(BTreeMap::new());
    /// One long-lived math renderer per block: cache and last-good persist.
    static MATH_RENDERERS: RefCell<BTreeMap<RendererKey, crate::native_math::MathRenderer<crate::native_math_engine::UpstreamMathEngine>>> = RefCell::new(BTreeMap::new());
    /// One horizontal scroll box per rendered formula.
    static MATH_SCROLL_BOXES: RefCell<BTreeMap<RendererKey, crate::native_math::MathScrollBox>> = RefCell::new(BTreeMap::new());
    /// Monotonic generation used as the recency stamp in `RENDERER_LRU`.
    static RENDERER_GEN: Cell<u64> = Cell::new(0);
    /// Last frame generation in which each key was rendered.
    static RENDERER_LRU: RefCell<BTreeMap<RendererKey, u64>> = RefCell::new(BTreeMap::new());
}

/// Record `key` as used this frame and evict the least-recently-rendered state
/// once more than [`MAX_RENDERER_KEYS`] blocks are owned. Called once per fence
/// block before any renderer map is borrowed, so no `RefCell` is already held.
fn touch_renderer(key: &RendererKey) {
    let gen = RENDERER_GEN.with(|cell| {
        let next = cell.get().wrapping_add(1);
        cell.set(next);
        next
    });
    let evicted: Vec<RendererKey> = RENDERER_LRU.with(|lru| {
        let mut lru = lru.borrow_mut();
        lru.insert(key.clone(), gen);
        if lru.len() <= MAX_RENDERER_KEYS {
            return Vec::new();
        }
        let mut oldest: Vec<(RendererKey, u64)> =
            lru.iter().map(|(key, gen)| (key.clone(), *gen)).collect();
        oldest.sort_by_key(|(_, gen)| *gen);
        let excess = oldest.len() - MAX_RENDERER_KEYS;
        let evicted: Vec<RendererKey> =
            oldest.into_iter().take(excess).map(|(key, _)| key).collect();
        for key in &evicted {
            lru.remove(key);
        }
        evicted
    });
    if evicted.is_empty() {
        return;
    }
    MERMAID_RENDERERS.with(|map| {
        let mut map = map.borrow_mut();
        for key in &evicted {
            map.remove(key);
        }
    });
    DIAGRAM_VIEWPORTS.with(|map| {
        let mut map = map.borrow_mut();
        for key in &evicted {
            map.remove(key);
        }
    });
    MATH_RENDERERS.with(|map| {
        let mut map = map.borrow_mut();
        for key in &evicted {
            map.remove(key);
        }
    });
    MATH_SCROLL_BOXES.with(|map| {
        let mut map = map.borrow_mut();
        for key in &evicted {
            map.remove(key);
        }
    });
}

/// Bounded FNV-1a, used only to partition renderer state (not authorization).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Message scope used by the live call site: the wire `message_id` when
/// present, otherwise a content-derived fallback invariant while a fence
/// body streams. Streaming is append-only: everything up to and including the
/// first fence opening line is emitted before that fence's body arrives, so
/// that prefix is byte-identical on every frame that can render a fence. The
/// growing body is intentionally excluded from the hash.
fn message_scope(message: &ChatMessage) -> String {
    if let Some(id) = message.message_id.as_deref() {
        return format!("mid:{id}");
    }
    let mut skeleton = String::new();
    for part in &message.parts {
        match part {
            ChatPart::Text(text) | ChatPart::Thinking(text) => {
                skeleton.push_str(stable_scope_prefix(text));
                skeleton.push('\u{1f}');
            }
            _ => {}
        }
    }
    format!("anon:{:016x}", fnv1a(skeleton.as_bytes()))
}

/// Content-derived scope for callers without a message object (isolated parts
/// and tests).
fn anon_scope(text: &str) -> String {
    format!("anon:{:016x}", fnv1a(stable_scope_prefix(text).as_bytes()))
}

/// Stable leading slice of one Markdown part: every byte up to and including
/// the first fence opening line, or the whole part when it has no fence.
fn stable_scope_prefix(text: &str) -> &str {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        offset += line.len();
        let trimmed = line.trim_start_matches(' ');
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            return &text[..offset];
        }
    }
    text
}

fn with_mermaid<R>(
    key: &RendererKey,
    f: impl FnOnce(&mut crate::native_mermaid::MermaidRenderer<crate::native_mermaid::CellDiagramPainter>) -> R,
) -> R {
    MERMAID_RENDERERS.with(|map| {
        let mut map = map.borrow_mut();
        let renderer = map.entry(key.clone()).or_insert_with(|| {
            crate::native_mermaid::MermaidRenderer::new(
                crate::native_mermaid::CellDiagramPainter,
                crate::native_mermaid::MermaidTheme::dark("oc2-native"),
            )
        });
        f(renderer)
    })
}

fn with_math<R>(
    key: &RendererKey,
    f: impl FnOnce(&mut crate::native_math::MathRenderer<crate::native_math_engine::UpstreamMathEngine>) -> R,
) -> R {
    MATH_RENDERERS.with(|map| {
        let mut map = map.borrow_mut();
        let renderer = map.entry(key.clone()).or_insert_with(|| {
            crate::native_math::MathRenderer::new(
                crate::native_math_engine::UpstreamMathEngine::default(),
                crate::native_math::MathTheme::new("text.base", "text.muted"),
            )
        });
        f(renderer)
    })
}

/// Drop all owned renderer/scroll state (tests and full transcript resets).
pub fn clear_renderer_state() {
    MERMAID_RENDERERS.with(|map| map.borrow_mut().clear());
    DIAGRAM_VIEWPORTS.with(|map| map.borrow_mut().clear());
    MATH_RENDERERS.with(|map| map.borrow_mut().clear());
    MATH_SCROLL_BOXES.with(|map| map.borrow_mut().clear());
    RENDERER_LRU.with(|map| map.borrow_mut().clear());
}

/// Slice a painted row by *cell* columns so a wide glyph is never cut in half
/// when the window starts or ends inside it.
fn cell_slice(text: &str, start: usize, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let end = start.saturating_add(width);
    let mut out = String::new();
    let mut column = 0usize;
    for ch in text.chars() {
        let advance = crate::native_math::cell_width(ch).max(1);
        // Skip anything starting before the window (including a wide glyph
        // that would straddle its left edge), and stop before a glyph that
        // would spill past its right edge.
        if column < start {
            column += advance;
            continue;
        }
        if column + advance > end {
            break;
        }
        out.push(ch);
        column += advance;
    }
    out
}

/// Constant wheel step in cells, matching one upstream scroll-box tick.
const RENDERER_SCROLL_STEP: isize = 24;

/// Mermaid pointer-down, routed to the viewport owned by `key`.
pub fn mermaid_pointer_down(
    key: &RendererKey,
    button: crate::native_mermaid::MouseButton,
    x: usize,
) -> crate::native_mermaid::MouseEventOutcome {
    DIAGRAM_VIEWPORTS.with(|map| {
        map.borrow_mut().get_mut(key).map_or(
            crate::native_mermaid::MouseEventOutcome {
                consumed: false,
                clear_selection: false,
            },
            |viewport| viewport.mouse_down(button, x),
        )
    })
}

/// Mermaid pointer-drag; the offset persists on the owned viewport.
pub fn mermaid_pointer_drag(key: &RendererKey, x: usize) -> bool {
    DIAGRAM_VIEWPORTS.with(|map| map.borrow_mut().get_mut(key).is_some_and(|v| v.mouse_drag(x)))
}

/// Mermaid pointer-up / drag-end.
pub fn mermaid_pointer_up(key: &RendererKey, button: crate::native_mermaid::MouseButton) -> bool {
    DIAGRAM_VIEWPORTS.with(|map| map.borrow_mut().get_mut(key).is_some_and(|v| v.mouse_up(button)))
}

/// Mermaid wheel: only left/right are consumed (vertical passes through to the
/// transcript), and the horizontal delta persists on the viewport.
pub fn mermaid_mouse_scroll(
    key: &RendererKey,
    direction: crate::native_mermaid::ScrollDirection,
) -> bool {
    DIAGRAM_VIEWPORTS.with(|map| {
        let mut map = map.borrow_mut();
        let Some(viewport) = map.get_mut(key) else { return false; };
        let delta = match direction {
            crate::native_mermaid::ScrollDirection::Left => -RENDERER_SCROLL_STEP,
            crate::native_mermaid::ScrollDirection::Right => RENDERER_SCROLL_STEP,
            crate::native_mermaid::ScrollDirection::Up | crate::native_mermaid::ScrollDirection::Down => {
                return false
            }
        };
        viewport.scroll_by(delta);
        viewport.mouse_scroll(direction)
    })
}

/// Math wheel: shift-modified vertical or explicit horizontal events are
/// consumed and move the retained `MathScrollBox`; plain vertical wheel events
/// pass through so the transcript keeps scrolling (`markdown.ts:89-95`).
pub fn math_mouse_scroll(
    key: &RendererKey,
    direction: crate::native_math::ScrollDirection,
    shift: bool,
) -> bool {
    MATH_SCROLL_BOXES.with(|map| {
        let mut map = map.borrow_mut();
        let Some(scroll) = map.get_mut(key) else { return false; };
        if !scroll.on_mouse_scroll(direction, shift) {
            return false;
        }
        let delta = match direction {
            crate::native_math::ScrollDirection::Left | crate::native_math::ScrollDirection::Up => {
                -RENDERER_SCROLL_STEP
            }
            crate::native_math::ScrollDirection::Right | crate::native_math::ScrollDirection::Down => {
                RENDERER_SCROLL_STEP
            }
        };
        scroll.scroll_by(delta);
        true
    })
}

// ── Single production-facing input seam (MD-008 / MD-009) ──────────────
//
// The five handler functions above are the paint-side primitives; the two
// `route_renderer_*` functions below are the *one* entry point a terminal
// event loop needs. The event owner resolves the hovered fence to its stable
// [`RendererKey`] (see [`RendererKey::new`]) and calls these once per event.
// Routing real terminal mouse/wheel events into them still lives in
// `tui_entry.rs`, which is outside this feature's granted paths; no claim of
// event-loop wiring is made here (see `docs/ui-parity/PARITY_STATUS.md`).

/// Which renderer owns the addressed fence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RendererKind {
    Mermaid,
    Math,
}

/// Wheel direction independent of either renderer's private direction enum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RendererWheel {
    Up,
    Down,
    Left,
    Right,
}

/// One pointer event on a rendered fence. Math fences have no drag/scroll
/// interaction upstream, so `RendererPointerEvent` applies to diagrams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RendererPointerEvent {
    Down {
        button: crate::native_mermaid::MouseButton,
        x: usize,
    },
    Drag {
        x: usize,
    },
    Up {
        button: crate::native_mermaid::MouseButton,
    },
}

/// Route one wheel tick to the renderer owned by `key`.
///
/// Vertical ticks pass through for both kinds so the transcript keeps
/// scrolling; math additionally consumes shift-modified vertical ticks
/// (`packages/latex/src/markdown.ts:89-95`). The returned flag is the upstream
/// `consumed` (`preventDefault`/`stopPropagation`) decision.
#[must_use]
pub fn route_renderer_wheel(
    key: &RendererKey,
    kind: RendererKind,
    wheel: RendererWheel,
    shift: bool,
) -> bool {
    match kind {
        RendererKind::Mermaid => {
            let direction = match wheel {
                RendererWheel::Up => crate::native_mermaid::ScrollDirection::Up,
                RendererWheel::Down => crate::native_mermaid::ScrollDirection::Down,
                RendererWheel::Left => crate::native_mermaid::ScrollDirection::Left,
                RendererWheel::Right => crate::native_mermaid::ScrollDirection::Right,
            };
            mermaid_mouse_scroll(key, direction)
        }
        RendererKind::Math => {
            let direction = match wheel {
                RendererWheel::Up => crate::native_math::ScrollDirection::Up,
                RendererWheel::Down => crate::native_math::ScrollDirection::Down,
                RendererWheel::Left => crate::native_math::ScrollDirection::Left,
                RendererWheel::Right => crate::native_math::ScrollDirection::Right,
            };
            math_mouse_scroll(key, direction, shift)
        }
    }
}

/// Route one pointer event to the diagram viewport owned by `key`.
///
/// Returns the upstream `consumed` decision. Math fences own no pointer hit
/// region (`packages/latex/src/markdown.ts`), so a math key is a no-op.
#[must_use]
pub fn route_renderer_pointer(
    key: &RendererKey,
    kind: RendererKind,
    event: RendererPointerEvent,
) -> bool {
    if kind != RendererKind::Mermaid {
        return false;
    }
    match event {
        RendererPointerEvent::Down { button, x } => {
            mermaid_pointer_down(key, button, x).consumed
        }
        RendererPointerEvent::Drag { x } => mermaid_pointer_drag(key, x),
        RendererPointerEvent::Up { button } => mermaid_pointer_up(key, button),
    }
}

/// Route one fenced code block by its info-string language.
///
/// Mermaid (`packages/tui/src/plugin/builtins.ts:15,29`,
/// `packages/merman/src/plugin.ts:5-14`) and LaTeX
/// (`packages/tui/src/plugin/builtins.ts:14,30`,
/// `packages/latex/src/plugin.ts:7-12`) own dedicated renderers upstream.
/// Mermaid is wired through [`crate::native_mermaid::CellDiagramPainter`]:
/// every registered kind (flowchart plus the five dedicated `layout_non_flow`
/// layouts) replaces the code block with a rendered cell diagram
/// (`markdown.ts:66-75`); only a fail-closed outcome (undetected kind, bounds,
/// unrecoverable syntax) keeps the preserved source. MD-009 supplies a real
/// [`crate::native_math::MathLayoutEngine`], so a `latex`/`math`/`tex` fence
/// renders its laid-out formula through [`paint_math_frame`]; any `Fallback`
/// outcome keeps the preserved source. MD-008/009 own one renderer per block
/// key across frames so cache, last-good and horizontal scroll survive.
///
/// MD-007: `fence_handler` is the live flow's resolved handler id for this
/// block (from the registry [`push_block_markdown`] binds via
/// `MarkdownFlow::set_fence_handlers`). The `syntax.tokens` handler routes the
/// fence through the bounded code tokenizer; every other language falls
/// through to the fail-closed routing below.
#[allow(clippy::too_many_arguments)]
fn paint_fence_block(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    prefix: &str,
    class: ChatRowClass,
    mode: crate::markdown_runs::MarkdownMode,
    key: &RendererKey,
    block_id: usize,
    raw: &str,
    source: &str,
    language: Option<&str>,
    fence_handler: Option<&str>,
    spans: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    start: usize,
) {
    if fence_handler == Some("syntax.tokens") {
        paint_plain_code_block(rows, width, prefix, class, raw, mode, true, spans, start);
        return;
    }
    // The diagram/formula viewport is the row area left after the transcript
    // prefix. Painting the full row width made the rightmost `prefix_cells`
    // columns of a wide diagram/formula unreachable by a drag.
    let content_viewport = width.saturating_sub(row_cells(prefix)).max(1);
    if let Some(fence) = crate::native_mermaid::MermaidFence::from_code_block(language, source, block_id) {
        // The renderer owned by `key` survives repaints, so detection/cache/
        // last-good survive streaming partial syntax. Render at the configured
        // layoutMaxWidth (clamped to at least the viewport) so a wide canvas
        // has real horizontal drag range (`markdown.ts:279-281`).
        let canvas_width = with_mermaid(key, |renderer| {
            renderer.effective_width(
                crate::native_mermaid::DEFAULT_LAYOUT_MAX_WIDTH.max(content_viewport),
            )
        });
        let outcome = with_mermaid(key, |renderer| renderer.render(&fence, canvas_width));
        match outcome {
            crate::native_mermaid::MermaidOutcome::Fallback(_fallback) => {
                // Fail-closed: detection, bounds or syntax rejected the
                // diagram, so keep the preserved-source code block.
            }
            crate::native_mermaid::MermaidOutcome::Rendered(frame) => {
                // A retained/partial frame is produced from `frame.source`,
                // not the currently failing fence source; re-painting from
                // the latter would discard the last-good frame.
                let painted = with_mermaid(key, |renderer| {
                    let request = crate::native_mermaid::DiagramRequest {
                        kind: frame.kind,
                        source: &frame.source,
                        width: canvas_width,
                        theme: renderer.theme(),
                    };
                    renderer.painter().cells(&request)
                });
                if let Some(diagram) = painted {
                    // The painter trims trailing blanks from each row, so the
                    // scrollable canvas is the requested layout width, not the
                    // trimmed `frame.width`.
                    let content_width = canvas_width.max(frame.width).max(1);
                    DIAGRAM_VIEWPORTS.with(|map| {
                        let mut map = map.borrow_mut();
                        let viewport = map.entry(key.clone()).or_insert_with(|| {
                            crate::native_mermaid::DiagramViewport::new(content_width, content_viewport)
                        });
                        viewport.resize(content_width, content_viewport);
                    });
                    let scroll_x = DIAGRAM_VIEWPORTS.with(|map| {
                        map.borrow()
                            .get(key)
                            .map_or(0, crate::native_mermaid::DiagramViewport::scroll_x)
                    });
                    // `marginTop: 1` (`markdown.ts:74`), then the windowed
                    // diagram rows; fence delimiters and raw source are gone.
                    if rows.len() < MAX_MESSAGE_ROWS {
                        rows.push((truncate_row(prefix, width), class));
                    }
                    for line in diagram {
                        if rows.len() >= MAX_MESSAGE_ROWS {
                            break;
                        }
                        let window = cell_slice(&line, scroll_x, content_viewport);
                        rows.push((truncate_row(&format!("{prefix}{window}"), width), class));
                    }
                    return;
                }
            }
        }
        paint_plain_code_block(rows, width, prefix, class, raw, mode, false, spans, start);
        return;
    }
    if let Some(fence) =
        crate::native_math::MathFence::from_code_block(
            language,
            source,
            raw,
            block_id,
            // The flow owns the streaming flag in upstream.  The native
            // projection has no separate stream handle, so an unclosed
            // opening fence is the observable equivalent for this block.
            crate::native_math::parse_fence_info(raw).is_some_and(|info| {
                !crate::native_math::fence_closed_at_end(raw, info.marker, info.marker_len)
            }),
        )
    {
        // MD-009: real math producer, owned by `key` so its cache and
        // last-good layout survive repaints and streaming partial syntax.
        let outcome = with_math(key, |renderer| renderer.render(&fence, content_viewport));
        match outcome {
            crate::native_math::MathOutcome::Fallback(fallback) => {
                debug_assert_eq!(fallback.source, fence.source);
                paint_plain_code_block(rows, width, prefix, class, raw, mode, false, spans, start);
            }
            crate::native_math::MathOutcome::Rendered(frame) => {
                debug_assert!(frame.layout.height > 0);
                debug_assert!(!frame.layout.cells.is_empty());
                debug_assert!(frame.layout.cells.iter().all(|row| row.len() == frame.layout.width));
                let scroll_x = MATH_SCROLL_BOXES.with(|map| {
                    let mut map = map.borrow_mut();
                    let scroll = map.entry(key.clone()).or_insert_with(|| {
                        crate::native_math::MathScrollBox::new(
                            frame.layout.width.max(1),
                            content_viewport,
                        )
                    });
                    scroll.resize(frame.layout.width.max(1), content_viewport);
                    debug_assert!(!scroll.horizontal_scroll_bar_visible());
                    scroll.scroll_x()
                });
                paint_math_frame(
                    rows, width, prefix, class, &frame, scroll_x, content_viewport, spans, start,
                );
            }
        }
        return;
    }
    if is_diff_fence_language(language) && push_diff_fence(rows, width, prefix, source) {
        return;
    }
    paint_plain_code_block(rows, width, prefix, class, raw, mode, false, spans, start);
}

/// Render one non-user Markdown part as flow blocks. Returns style spans with
/// row offsets relative to the first row this call pushed.
///
/// Callers without a stable message identity (tests, isolated parts) get a
/// content-derived scope; the live call site uses
/// [`push_block_markdown_scoped`] so renderer state is partitioned by message
/// id and part index.
fn push_block_markdown(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    text: &str,
    prefix: &str,
    class: ChatRowClass,
    markdown_mode: crate::markdown_runs::MarkdownMode,
) -> Vec<(usize, Vec<ChatRunSpan>)> {
    let scope = anon_scope(text);
    push_block_markdown_scoped(rows, width, text, prefix, class, markdown_mode, &scope, 0)
}

/// Scoped variant: `scope` must be stable for a message across frames and
/// `part` is the part's index inside that message. Together with the block's
/// positional id this forms the globally unique [`RendererKey`] used to own
/// Mermaid/math renderer state across repaints.
#[allow(clippy::too_many_arguments)]
fn push_block_markdown_scoped(
    rows: &mut Vec<(String, ChatRowClass)>,
    width: usize,
    text: &str,
    prefix: &str,
    class: ChatRowClass,
    markdown_mode: crate::markdown_runs::MarkdownMode,
    scope: &str,
    part: usize,
) -> Vec<(usize, Vec<ChatRunSpan>)> {
    use crate::native_markdown_flow::{BlockBody, BlockKind, MarkdownFlow};
    let start = rows.len();
    let input_truncated = text.len() > MAX_INPUT_ROW_BYTES;
    // Sanitize over the complete bounded part before tokenizing so escape
    // state that spans a newline cannot leak a payload byte into the flow.
    let sanitized = strip_ansi(clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES));
    let mut flow = MarkdownFlow::new(flow_options(markdown_mode));
    // MD-007: bind the live handler registry before parsing so every fence
    // block resolves its real `fence_handler` from the registrations.
    flow.set_fence_handlers(&syntax_fence_registry());
    flow.set_content(&sanitized);
    let mut spans: Vec<(usize, Vec<ChatRunSpan>)> = Vec::new();
    if flow.blocks().is_empty() {
        // No block structure (empty or whitespace-only part): keep the pinned
        // per-line geometry, including its one empty row.
        paint_plain_code_block(rows, width, prefix, class, &sanitized, markdown_mode, false, &mut spans, start);
        if input_truncated {
            push_markdown_overflow(rows, width, prefix, class);
        }
        return spans;
    }
    let content_width = if width == 0 { 0 } else { width.saturating_sub(row_cells(prefix)).max(1) };
    let flow_rows = flow.render(content_width);
    let blocks = flow.blocks();
    let mut previous_end = 0usize;
    for (index, block) in blocks.iter().enumerate() {
        if rows.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        // Blank source lines between flow blocks keep the pinned row spacing:
        // the Space tokens the flow skips are the blank lines the legacy
        // line-oriented painter emitted as empty rows.
        let gap_start = previous_end.min(sanitized.len());
        let gap_end = block.source_start.min(sanitized.len()).max(gap_start);
        for _ in 0..sanitized[gap_start..gap_end].matches('\n').count() {
            if rows.len() >= MAX_MESSAGE_ROWS {
                break;
            }
            rows.push((truncate_row(prefix, width), class));
        }
        previous_end = block.source_end.min(sanitized.len());
        if rows.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        // A trailing newline at the end of the part is a trailing blank row,
        // exactly as the whole-part line painter produced it; between blocks
        // it is only the terminator of the block's last line.
        let raw = if index + 1 == blocks.len() {
            block.source_raw.as_str()
        } else {
            trim_block_newlines(&block.source_raw)
        };
        match &block.kind {
            BlockKind::Code { lang } => {
                let source = match &block.body {
                    BlockBody::Code { lines, .. } => lines.join("\n"),
                    _ => String::new(),
                };
                let key = RendererKey::new(scope, part, block.id);
                // Record this frame's use before `paint_fence_block` borrows
                // any renderer map, so LRU eviction cannot double-borrow a
                // `RefCell` already held by the painter.
                touch_renderer(&key);
                paint_fence_block(
                    rows, width, prefix, class, markdown_mode, &key, block.id,
                    raw, &source, lang.as_deref(), block.fence_handler.as_deref(), &mut spans, start,
                );
            }
            BlockKind::Paragraph => {
                paint_plain_code_block(rows, width, prefix, class, raw, markdown_mode, false, &mut spans, start);
            }
            BlockKind::Heading(_)
            | BlockKind::List { .. }
            | BlockKind::BlockQuote
            | BlockKind::Rule
            | BlockKind::Table => {
                for row in flow_rows.iter().filter(|row| row.block == block.id) {
                    for chunk in wrap_flow_row(row, content_width) {
                        if rows.len() >= MAX_MESSAGE_ROWS {
                            break;
                        }
                        rows.push((truncate_row(&format!("{prefix}{}", chunk.text), width), class));
                        if !chunk.spans.is_empty() {
                            spans.push((rows.len() - 1 - start, chunk.spans));
                        }
                    }
                }
            }
        }
    }
    // Blank source lines after the last block.
    let tail = previous_end.min(sanitized.len());
    for _ in 0..sanitized[tail..].matches('\n').count() {
        if rows.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        rows.push((truncate_row(prefix, width), class));
    }
    if input_truncated || flow.truncated() {
        push_markdown_overflow(rows, width, prefix, class);
    }
    spans
}

/// OpenAI-style reasoning-summary extraction, an exact mirror of upstream
/// `packages/tui/src/context/thinking.ts:8-14`: a leading `**title**` block
/// that is its own paragraph (a blank line, or end of content, follows the
/// closing `**`) is disclosure metadata; ordinary initial bold prose never
/// matches. Returns `(Some(title), body_without_title_block)` on a match and
/// `(None, trimmed_input)` otherwise. The title is `*`-free and single-line
/// (`[^*\n]+`), and the separator is `\r?\n\r?\n` — a lone `\n` after the
/// closing `**` keeps the input ordinary prose.
pub fn reasoning_summary(text: &str) -> (Option<&str>, &str) {
    let content = text.trim();
    let bytes = content.as_bytes();
    // `/^\*\*([^*\n]+)\*\*/`: a `*` or `\n` inside the title, an empty
    // title, or an unterminated opener all fail the match. ASCII `*`/`\n`
    // never occur inside UTF-8 sequences, so byte scanning is safe.
    if !bytes.starts_with(b"**") {
        return (None, content);
    }
    let mut scan = 2;
    let title_end = loop {
        if scan + 1 >= bytes.len() {
            return (None, content);
        }
        match bytes[scan] {
            b'\n' => return (None, content),
            b'*' if bytes[scan + 1] == b'*' => break scan,
            b'*' => return (None, content),
            _ => scan += 1,
        }
    };
    let title = content[2..title_end].trim();
    if title.is_empty() {
        return (None, content);
    }
    // `(?:\r?\n\r?\n|$)`: end of content or exactly one blank line.
    let sep_len = match &bytes[title_end + 2..] {
        [] => 0,
        [b'\n', b'\n', ..] => 2,
        [b'\n', b'\r', b'\n', ..] => 3,
        [b'\r', b'\n', b'\n', ..] => 3,
        [b'\r', b'\n', b'\r', b'\n', ..] => 4,
        _ => return (None, content),
    };
    let body = content[title_end + 2 + sep_len..].trim_end();
    (Some(title), body)
}

/// Display rows of one typed message: optional group separator, optional
/// agent/model metadata row, then its parts in order. Tool results are
/// labeled `[result]`/`[error]` with indented output — the view never
/// executes, simulates or re-parses a tool.
fn typed_message_rows(
    width: usize,
    message: &ChatMessage,
    separator: bool,
) -> Vec<(String, ChatRowClass)> {
    typed_message_rows_with_prefix(width, message, separator, None)
}

fn typed_message_rows_with_prefix(
    width: usize,
    message: &ChatMessage,
    separator: bool,
    prefix: Option<&str>,
) -> Vec<(String, ChatRowClass)> {
    typed_message_rows_with_prefix_spans(width, message, separator, prefix, &mut Vec::new(), &mut Vec::new(), &[])
}

fn typed_message_rows_with_prefix_spans(
    width: usize, message: &ChatMessage, separator: bool, prefix: Option<&str>,
    spans_out: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    child_out: &mut Vec<(usize, String)>,
    models: &[ModelLabel],
) -> Vec<(String, ChatRowClass)> {
    typed_message_rows_with_prefix_spans_mode(
        width, message, separator, prefix, spans_out, child_out, &mut Vec::new(),
        &mut Vec::new(),
        crate::markdown_runs::MarkdownMode::Rendered,
        width,
        &std::collections::BTreeSet::new(),
        &std::collections::BTreeSet::new(),
        Some(0),
        true,
        crate::native_diff_view::DiffViewPreference::Auto,
        models,
    )
}

fn typed_message_rows_with_prefix_spans_mode(
    width: usize, message: &ChatMessage, separator: bool, prefix: Option<&str>,
    spans_out: &mut Vec<(usize, Vec<ChatRunSpan>)>,
    child_out: &mut Vec<(usize, String)>,
    tool_out: &mut Vec<(usize, usize)>,
    nexe_tool_out: &mut Vec<(usize, (String, usize))>,
    markdown_mode: crate::markdown_runs::MarkdownMode,
    terminal_width: usize,
    pending: &std::collections::BTreeSet<String>,
    expanded_tools: &std::collections::BTreeSet<(String, usize)>,
    spin: Option<u64>,
    tps_enabled: bool,
    diff_view: crate::native_diff_view::DiffViewPreference,
    models: &[ModelLabel],
) -> Vec<(String, ChatRowClass)> {
    let mut rows: Vec<(String, ChatRowClass)> = Vec::new();
    if separator {
        rows.push((String::new(), ChatRowClass::Separator));
    }
    // Upstream `AssistantFooter` IS the metadata line. When real execution
    // facts are present the footer renders the agent/model/interrupted spans
    // itself, so the legacy `agent: … model: …` row is suppressed to avoid
    // double metadata; fact-less messages keep the legacy row unchanged.
    if message.assistant_facts.is_none() {
        if let Some(metadata) = message.metadata_row() {
            if rows.len() < MAX_MESSAGE_ROWS {
                rows.push((truncate_row(&metadata, width), ChatRowClass::Metadata));
            }
        }
    }
    // MD-008/009: stable renderer scope for this message. Combined with the
    // part index and block id it is the composite key that owns Mermaid/math
    // renderer state across frames (see [`RendererKey`]).
    let renderer_scope = message_scope(message);
    // TOOL-011: per-message ToolState counter (stable part index for the
    // execute-dialog opener owner map).
    let mut tool_state_count = 0usize;
    for (part_index, part) in message.parts.iter().take(MAX_PARTS_PER_MESSAGE).enumerate() {
        if rows.len() >= MAX_MESSAGE_ROWS {
            break;
        }
        match part {
            ChatPart::Text(text) => {
                let part_prefix = prefix.unwrap_or_else(|| text_prefix(message.role));
                let class = match message.role {
                    ChatRole::User => ChatRowClass::UserCard,
                    ChatRole::Assistant => ChatRowClass::AssistantCard,
                    ChatRole::System => ChatRowClass::SystemCard,
                    ChatRole::Tool => ChatRowClass::ToolResult,
                    ChatRole::Compaction => ChatRowClass::Metadata,
                };
                let before = rows.len();
                if message.role == ChatRole::User {
                    // A user card is literal text, never Markdown
                    // (`routes/session/index.tsx:2429-2465`).
                    push_wrapped(&mut rows, width, text, part_prefix, class);
                } else {
                    // Block layout, fence routing and style spans all come
                    // from [`crate::native_markdown_flow`]. The scoped variant
                    // keys owned renderer state by (message scope, part index,
                    // block id) so it survives repaints without collisions.
                    for (offset, spans) in push_block_markdown_scoped(
                        &mut rows, width, text, part_prefix, class, markdown_mode,
                        &renderer_scope, part_index,
                    ) {
                        if !spans.is_empty() {
                            spans_out.push((before + offset, spans));
                        }
                    }
                }
            }
            ChatPart::Thinking(text) => {
                // Match the pinned TUI's reasoning presentation: providers can
                // mark encrypted/unavailable reasoning with this literal token;
                // it is a placeholder, not user-facing reasoning content.
                // Bound the input before replacement so this transformation
                // cannot allocate in proportion to an untrusted provider string.
                let text = clip_utf8_prefix_bytes(text, MAX_INPUT_ROW_BYTES);
                let display = text.replace("[REDACTED]", "");
                // MD-006: a valid bold first-block title is disclosure metadata
                // (`context/thinking.ts:8-14`). Upstream shows it as the
                // collapsed `Thought: {title}` header
                // (`routes/session/message-parts.tsx:89,143-162`); canonical's
                // live render is always expanded, so the title becomes a
                // summary-metadata row and the body renders without the title
                // block. No title -> ordinary prose, body-only render.
                let (summary_title, display) = reasoning_summary(&display);
                if let Some(title) = summary_title {
                    if rows.len() < MAX_MESSAGE_ROWS {
                        push_wrapped(
                            &mut rows,
                            width,
                            &format!("Thought: {title}"),
                            "  ",
                            ChatRowClass::Thinking,
                        );
                    }
                }
                if !display.is_empty() {
                    let before = rows.len();
                    push_markdown_wrapped_mode(&mut rows, width, display, "  ", ChatRowClass::Thinking, markdown_mode);
                    for (offset, spans) in markdown_part_row_spans_mode(display, width, "  ", &rows[before..], markdown_mode, true).into_iter().enumerate() {
                        if !spans.is_empty() { spans_out.push((before + offset, spans)); }
                    }
                }
            }
            // Every tool part renders through the shared per-tool
            // specialization model (`native_tool_rows`), matching upstream
            // `ToolPart` -> `Shell`/`Read`/`Grep`/... (`routes/session/index.tsx
            // :2574-2650`). The model owns the icon column, label, per-tool
            // body and error row; the view never re-derives tool facts.
            ChatPart::ToolCall { name, id } => {
                let mut display = crate::tui_entry::native_turn::native_tool_rows::tool_display_with_models(
                    width,
                    name,
                    "running",
                    "",
                    "",
                    false,
                    models,
                );
                if pending.contains(id) {
                    display.mark_permission_pending();
                }
                append_tool_rows(
                    &mut rows,
                    width,
                    &crate::tui_entry::native_turn::native_tool_rows::rows_for_display(width, &display),
                );
            }
            ChatPart::ToolResult {
                name,
                output,
                is_error,
            } => {
                append_tool_rows(
                    &mut rows,
                    width,
                    &crate::tui_entry::native_turn::native_tool_rows::tool_result_rows_with_models(
                        width,
                        name,
                        output,
                        *is_error,
                        models,
                    ),
                );
            }
            ChatPart::ToolState {
                name,
                id,
                status,
                args,
                output,
                is_error,
                metadata,
                ..
            } => {
                // TOOL-011: stable per-message index of this ToolState part;
                // execute rows map back to it for the dialog opener
                // (`index.tsx:3400-3414` opens DialogExecute from the
                // execute specialization).
                let tool_state_index = tool_state_count;
                tool_state_count += 1;
                // TOOL-002: stable per-(message, part) key for the click-owner
                // map and the expanded-disclosure state.
                let owner_key = tool_disclosure_key(
                    message.message_id.as_deref().unwrap_or(""),
                    tool_state_index,
                );
                let is_execute = crate::tui_entry::native_turn::native_tool_rows::tool_kind(name)
                    == crate::tui_entry::native_turn::native_tool_rows::ToolKind::Execute;
                let expanded = !is_execute && expanded_tools.contains(&owner_key);
                let mut display = crate::tui_entry::native_turn::native_tool_rows::apply_tool_metadata(
                    crate::tui_entry::native_turn::native_tool_rows::tool_display_with_models(
                        width,
                        name,
                        status,
                        args,
                        output,
                        *is_error,
                        models,
                    ),
                    metadata,
                );
                // TOOL-002 live join (`routes/session/index.tsx:2793-2799`):
                // the pending request's tool `callID` (wire `callID`,
                // `crates/server/src/run_owner.rs:40-45`) matches this part's
                // `id`; upstream then paints the whole row
                // `theme.text.feedback.warning.base` (`:2837-2847`) and the
                // header text branch likewise (`:2907,:2935-2941`). No badge
                // text is added (`:2834`).
                if pending.contains(id) {
                    display.mark_permission_pending();
                }
                let before = rows.len();
                append_tool_rows(&mut rows, width, &crate::tui_entry::native_turn::native_tool_rows::rows_for_display_spin(width, &display, spin));
                if is_execute {
                    for row in before..rows.len() {
                        tool_out.push((row, tool_state_index));
                    }
                } else {
                    // TOOL-002: an expanded non-execute tool reveals its
                    // disclosure body (Generic input values + output, full
                    // error for failed rows, permission/denied bodies).
                    if expanded {
                        append_tool_rows(
                            &mut rows,
                            width,
                            &crate::tui_entry::native_turn::native_tool_rows::expanded_tool_rows(
                                width, name, status, args, output, *is_error,
                            ),
                        );
                    }
                    // Every row of this tool (header + expanded body) is a
                    // click target that toggles its own disclosure.
                    for row in before..rows.len() {
                        nexe_tool_out.push((row, owner_key.clone()));
                    }
                }
                // MEDIA-001 tool gallery: upstream paints `SessionImages` from
                // the tool part's inline image content
                // (`routes/session/index.tsx:2656-2726`). This port carries the
                // content on the part's real `metadata`; the gallery paints the
                // name/placeholder rows only (decoding is not landable here).
                let gallery = crate::native_image_preview::inline_tool_images_from_metadata(metadata);
                if !gallery.is_empty() {
                    let summary = gallery
                        .iter()
                        .take(crate::native_image_preview::GALLERY_VISIBLE_LIMIT)
                        .enumerate()
                        .map(|(index, _)| format!("[Image {}]", index + 1))
                        .collect::<Vec<_>>()
                        .join(" ");
                    let overflow = gallery
                        .len()
                        .saturating_sub(crate::native_image_preview::GALLERY_VISIBLE_LIMIT);
                    let suffix = if overflow > 0 {
                        format!(" +{overflow} more")
                    } else {
                        String::new()
                    };
                    push_wrapped(
                        &mut rows,
                        width,
                        &format!("  [images] {summary}{suffix}"),
                        "  ",
                        ChatRowClass::Metadata,
                    );
                }
            }
            ChatPart::File {
                filename,
                mime,
                uri,
                data,
            } => {
                // MEDIA-001: the name/placeholder half of the gallery. Decoding
                // is not landable here, so an image attachment paints its name
                // plus an explicit `[image]` placeholder derived only from the
                // projected `mime`/`uri`/`data` facts; a non-image or a part
                // with no payload keeps the existing `[file]` label.
                let is_image = mime.starts_with("image/")
                    || uri
                        .as_deref()
                        .is_some_and(|uri| uri.starts_with("data:image/"));
                let has_payload = uri.is_some() || data.is_some();
                let marker = if is_image && has_payload { "[image] " } else { "" };
                push_wrapped(
                    &mut rows,
                    width,
                    &format!("{marker}[file] {filename} ({mime})"),
                    "  ",
                    ChatRowClass::Metadata,
                );
            }
            ChatPart::Subtask {
                agent,
                description,
                background,
                session_id,
            } => {
                // TOOL-008: only the subtask part's own rendered rows open its
                // child session (`routes/session/index.tsx:3310-3314` navigates
                // from the Subagent part's `onMouseUp`), never sibling parts
                // that share the message.
                let child_start = rows.len();
                push_wrapped(
                    &mut rows,
                    width,
                    &format!(
                        "[task] {agent}{} — {description}",
                        if *background { " (background)" } else { "" }
                    ),
                    "  ",
                    ChatRowClass::ToolCall,
                );
                if !session_id.is_empty() {
                    for row in child_start..rows.len() {
                        child_out.push((row, session_id.clone()));
                    }
                }
            }
            ChatPart::Retry { attempt, message } => {
                push_wrapped(
                    &mut rows,
                    width,
                    &format!("[retry {attempt}] {message}"),
                    "  ",
                    ChatRowClass::RetryNotice,
                );
            }
            ChatPart::Step { kind, detail } => {
                push_wrapped(
                    &mut rows,
                    width,
                    &format!("[{kind}] {detail}"),
                    "  ",
                    ChatRowClass::Metadata,
                );
            }
            ChatPart::Compaction {
                reason,
                status,
                provider_native,
                cancelled,
                usage,
            } => {
                // Upstream `CompactionMessage` (`index.tsx:2196-2218`): the
                // label is `Provider compaction` only for a completed
                // provider-native compaction, `· cancelled` marks an aborted
                // failure, and the request's own usage shows once it is no
                // longer running (never the resulting context size).
                let label = if status == "completed" && *provider_native {
                    "Provider compaction"
                } else {
                    "Compaction"
                };
                let mut header = format!("[{label}]");
                if *cancelled {
                    header.push_str(" · cancelled");
                }
                if status != "running" {
                    if let Some((input, output)) = usage {
                        if input.saturating_add(*output) > 0 {
                            header.push_str(&format!(" · {input} in · {output} out"));
                        }
                    }
                }
                push_wrapped(&mut rows, width, &header, "  ", ChatRowClass::Metadata);
                if !reason.is_empty() {
                    push_wrapped(&mut rows, width, reason, "  ", ChatRowClass::Metadata);
                }
            }
            ChatPart::Patch { path, diff, diagnostics } => {
                rows.push((
                    truncate_row(&format!("[diff] {path}"), width),
                    ChatRowClass::Metadata,
                ));
                // ONE parser pass at the parser's own bounded ceiling: exact
                // malformed/truncated facts plus all rows; message-budget
                // overflow is computed here and OR-ed into the truncation
                // fact. Never a second parse.
                // THEME-09: the patch body honours the width rule
                // (`resolve_view_mode(DiffSurface::Inline, …)`, DIFF-001): a
                // wide terminal pairs the -/+ panes onto one split row, a
                // narrow one keeps the unified gutter. DIFF-002 facts
                // (malformed / truncated) come from whichever renderer ran.
                // Upstream component/patch-diff.tsx:40-44 only chunks when a
                // `scroll` prop is supplied. Inline transcript producers omit
                // it; viewer-only virtualization is produced by
                // feature-plugins/system/diff-viewer.tsx:1096.
                let theme09_split = matches!(
                    crate::native_diff_view::resolve_view_mode(
                        crate::native_diff_view::DiffSurface::Inline,
                        diff_view,
                        width,
                    ),
                    crate::native_diff_view::DiffViewMode::Split
                );
                let mut painted: Vec<(String, ChatRowClass)> = Vec::new();
                let (malformed, gutter_truncated) = if theme09_split {
                    let rendered = crate::native_diff_view::paint_rows_split(
                        diff,
                        crate::native_diff_view::MAX_DIFF_LINES,
                        width,
                    );
                    for row in rendered.rows.iter() {
                        match row {
                            crate::native_diff_view::SplitRow::Full(line) => {
                                if line.role == crate::native_diff_view::DiffLineRole::HunkHeader
                                    && line.hunk_index == 0
                                {
                                    continue;
                                }
                                let class = match line.role {
                                    crate::native_diff_view::DiffLineRole::Added => ChatRowClass::DiffAdded,
                                    crate::native_diff_view::DiffLineRole::Removed => ChatRowClass::DiffRemoved,
                                    crate::native_diff_view::DiffLineRole::HunkHeader => ChatRowClass::DiffHunkHeader,
                                    _ => ChatRowClass::DiffContext,
                                };
                                painted.push((
                                    truncate_row(&format!("  {}", line.content), width),
                                    class,
                                ));
                            }
                            crate::native_diff_view::SplitRow::Pair { left, right } => {
                                let mut text = String::new();
                                for cell in left.iter().chain(right.iter()) {
                                    text.push(cell.sign);
                                    text.push(' ');
                                    text.push_str(&cell.text);
                                }
                                let class = if left.is_some() {
                                    ChatRowClass::DiffRemoved
                                } else {
                                    ChatRowClass::DiffAdded
                                };
                                painted.push((truncate_row(&text, width), class));
                            }
                        }
                    }
                    (rendered.malformed, rendered.truncated)
                } else {
                    let rendered = crate::native_diff_view::paint_rows_with_gutter(
                        diff,
                        crate::native_diff_view::MAX_DIFF_LINES,
                    );
                    for line in rendered.rows.iter() {
                        if line.role == crate::native_diff_view::DiffLineRole::HunkHeader
                            && line.hunk_index == 0
                        {
                            continue;
                        }
                        let class = match line.role {
                            crate::native_diff_view::DiffLineRole::Added => ChatRowClass::DiffAdded,
                            crate::native_diff_view::DiffLineRole::Removed => ChatRowClass::DiffRemoved,
                            crate::native_diff_view::DiffLineRole::Context
                            | crate::native_diff_view::DiffLineRole::Blank => ChatRowClass::DiffContext,
                            crate::native_diff_view::DiffLineRole::HunkHeader => ChatRowClass::DiffHunkHeader,
                            _ => ChatRowClass::Metadata,
                        };
                        painted.push((
                            truncate_row(&format!("    {}", line.text), width),
                            class,
                        ));
                    }
                    (rendered.malformed, rendered.truncated)
                };
                let total_rows = painted.len();
                // Reserve real status row(s) BEFORE the parser row budget:
                // each true fact gets its own distinct row inside the hard
                // MAX_MESSAGE_ROWS cap (the frozen regressions require both
                // substrings to survive when both facts are true).
                let budget = MAX_MESSAGE_ROWS.saturating_sub(rows.len());
                let malformed_slots = usize::from(malformed);
                // DIFF-002: upstream `Diagnostics` rows get their own reserved
                // slots inside the hard row cap, exactly like the `malformed`
                // fact slot below.
                let diag_slots = diagnostics.len();
                let kept_without_trunc_status =
                    total_rows.min(budget.saturating_sub(malformed_slots + diag_slots));
                let truncated = gutter_truncated || kept_without_trunc_status < total_rows;
                let reserve = malformed_slots + usize::from(truncated) + diag_slots;
                let kept = total_rows.min(budget.saturating_sub(reserve));
                rows.extend(painted.into_iter().take(kept));
                let mut statuses: Vec<(String, ChatRowClass)> = Vec::new();
                // DIFF-002 upstream `Diagnostics` rows
                // (`packages/tui/src/routes/session/index.tsx:3703-3723`):
                // `Error [{start.line + 1}:{start.character + 1}] {message}`
                // in the error fg (`ChatRowClass::ToolError` maps to the error
                // color at `tui_entry.rs:2548`) directly below the diff rows,
                // before this renderer's own malformed/truncation fact rows.
                for diagnostic in diagnostics.iter() {
                    statuses.push((
                        truncate_row(
                            &format!(
                                "Error [{}:{}] {}",
                                diagnostic.line.saturating_add(1),
                                diagnostic.character.saturating_add(1),
                                diagnostic.message
                            ),
                            width,
                        ),
                        ChatRowClass::ToolError,
                    ));
                }
                if malformed {
                    statuses.push((
                        truncate_row("    [malformed diff]", width),
                        ChatRowClass::ToolError,
                    ));
                }
                if truncated {
                    statuses.push((
                        truncate_row("    [diff truncated]", width),
                        ChatRowClass::Metadata,
                    ));
                }
                // Place reserved status rows as DISTINCT rows. Normally the
                // reservation left slack; in the pathological case (earlier
                // parts already filled the cap) free exactly `statuses.len()`
                // tail rows in ONE truncate so later statuses can never
                // overwrite earlier ones, then append all of them.
                if !statuses.is_empty() {
                    let slack = MAX_MESSAGE_ROWS.saturating_sub(rows.len());
                    if statuses.len() > slack {
                        rows.truncate(rows.len().saturating_sub(statuses.len() - slack));
                    }
                    rows.extend(statuses);
                }
            }
            ChatPart::PatchToolRows { rows: entries } => {
                // DIFF-004 upstream ApplyPatch: parsed files win over applied
                // (`index.tsx:3528-3608`, `<Switch>` order); a `delete` block
                // paints only its removed-colored summary (`:3555-3557`) and
                // applied resources paint label + muted value rows
                // (`:3588-3606`).
                for entry in entries {
                    if rows.len() >= MAX_MESSAGE_ROWS {
                        break;
                    }
                    rows.push((
                        truncate_row(
                            &format!("[diff] {} {}", entry.label, entry.path),
                            width,
                        ),
                        ChatRowClass::Metadata,
                    ));
                    if let Some(summary) = entry.deleted_summary.as_deref() {
                        rows.push((
                            truncate_row(&format!("    {summary}"), width),
                            ChatRowClass::DiffRemoved,
                        ));
                    } else {
                        rows.push((
                            truncate_row(&format!("    {}", entry.path), width),
                            ChatRowClass::Metadata,
                        ));
                    }
                }
            }
        }
    }
    // Assistant completion footer (upstream `AssistantFooter`): appended after
    // the message parts, only when real execution facts exist. Missing facts
    // render nothing. Footer rows receive the same message prefix/inset as
    // ordinary prose rows (upstream's footer `paddingLeft={3}` and `TextPart`
    // inset are the same three columns). The footer's width gates use the full
    // terminal width — exactly as upstream `ctx.terminal.width >= 28` and the
    // 28..=35 duration band do — NOT the inner content width, so that narrow
    // padding does not suppress the model span at width 28 or shift the
    // duration gap band.
    if let Some(footer) = crate::native_footer::render_assistant_footer(message, terminal_width, tps_enabled) {
        let prefix = prefix.unwrap_or_else(|| text_prefix(message.role));
        for (content, class) in footer.rows {
            if rows.len() >= MAX_MESSAGE_ROWS {
                break;
            }
            if content.is_empty() {
                rows.push((String::new(), class));
            } else {
                rows.push((truncate_row(&format!("{prefix}{content}"), width), class));
            }
        }
    }
    rows
}

#[cfg(test)]
mod diff_wiring_v2_regressions {
    use super::*;
    use crate::native_diff_view::DiffViewPreference;

    fn patch_message(diff: String) -> ChatMessage {
        ChatMessage { role: ChatRole::Assistant, parts: vec![ChatPart::Patch { path: "many.rs".into(), diff, diagnostics: Vec::new() }], agent: None, model: None, assistant_facts: None, message_id: None, files: Vec::new(), skills: Vec::new()}
    }

    #[test]
    fn diff001_inline_auto_and_explicit_preferences_follow_width() {
        use crate::native_diff_view::{resolve_view_mode, DiffSurface, DiffViewMode, DiffViewPreference};
        assert_eq!(resolve_view_mode(DiffSurface::Inline, DiffViewPreference::Auto, 120), DiffViewMode::Unified);
        assert_eq!(resolve_view_mode(DiffSurface::Inline, DiffViewPreference::Auto, 121), DiffViewMode::Split);
        assert_eq!(resolve_view_mode(DiffSurface::Viewer, DiffViewPreference::Unified, 200), DiffViewMode::Unified);
        assert_eq!(resolve_view_mode(DiffSurface::Viewer, DiffViewPreference::Split, 50), DiffViewMode::Unified);
        assert_eq!(resolve_view_mode(DiffSurface::Viewer, DiffViewPreference::Auto, 100), DiffViewMode::Split);
        for width in [120, 121] {
            assert_eq!(resolve_view_mode(DiffSurface::Inline, DiffViewPreference::Split, width), DiffViewMode::Split);
            assert_eq!(resolve_view_mode(DiffSurface::Inline, DiffViewPreference::Unified, width), DiffViewMode::Unified);
        }
        let message = patch_message("@@ -1,1 +1,1 @@\n-old\n+new\n".into());
        let auto = ChatView::new().render_typed_classified(120, 8, "ws", &[message.clone()], "", false);
        let mut unified_view = ChatView::new();
        unified_view.set_diff_view(DiffViewPreference::Unified);
        assert_eq!(auto, unified_view.render_typed_classified(120, 8, "ws", &[message], "", false));
    }

    #[test]
    fn diff001_native_view_preference_reaches_open_viewer() {
        let mut view = crate::native_view::NativeView::new(120, 40);
        let patch = "@@ -1,1 +1,1 @@\n-old\n+new\n".to_owned();
        // Discriminating case: a stored `Unified` preference at a width that
        // would otherwise split. Before the fix `open_diff_viewer` hardcoded
        // `Auto`, so this rendered PAIRED rows even though the user asked for
        // unified. `Split`/`Auto` are indistinguishable on the Viewer surface,
        // so only `Unified` here can detect a mis-threaded preference.
        view.set_diff_view(DiffViewPreference::Unified);
        view.dialogs
            .open_diff_viewer(patch.clone(), 100, view.diff_view_preference())
            .expect("opens wide viewer");
        let unified_wide = view.dialogs.render_styled(100, 20);
        assert!(
            unified_wide.iter().any(|line| line.text == "-old"),
            "stored Unified must render a separate -old row at width 100"
        );
        assert!(
            unified_wide.iter().any(|line| line.text == "+new"),
            "stored Unified must render a separate +new row at width 100"
        );
        assert!(
            !unified_wide
                .iter()
                .any(|line| line.text.contains("- old") && line.text.contains("+ new")),
            "stored Unified must not pair rows even when the width allows splitting"
        );
        view.dialogs.close();
        // Stored `Split` at the same width renders paired rows.
        view.set_diff_view(DiffViewPreference::Split);
        view.dialogs
            .open_diff_viewer(patch, 100, view.diff_view_preference())
            .expect("opens wide viewer");
        let split_wide = view.dialogs.render_styled(100, 20);
        assert!(
            split_wide
                .iter()
                .any(|line| line.text.contains("- old") && line.text.contains("+ new")),
            "stored Split must pair rows at width 100"
        );
    }

    #[test]
    fn diff001_chat_view_set_split_paints_paired_patch_rows() {
        use crate::native_diff_view::DiffViewPreference;
        let mut view = ChatView::new();
        view.set_diff_view(DiffViewPreference::Split);
        let rows = view.render_typed_classified(
            100,
            8,
            "ws",
            &[patch_message("@@ -1,1 +1,1 @@\n-old\n+new\n".into())],
            "",
            false,
        );
        assert!(rows.iter().any(|(row, class)| {
            *class == ChatRowClass::DiffRemoved && row.contains("- old") && row.contains("+ new")
        }), "split patch row missing: {rows:?}");
        assert!(!rows.iter().any(|(row, class)| {
            *class == ChatRowClass::DiffAdded && row.contains("+ new")
        }), "added pane rendered as a separate row: {rows:?}");
    }

    #[test]
    fn diff003_inline_live_patch_budget_color_and_geometry_are_stable() {
        let added = (0..4097).map(|i| format!("+line-{i:04}\n")).collect::<String>();
        let message = patch_message(format!("@@ -0,0 +1,4097 @@\n{added}"));
        let render = || ChatView::new().render_typed_classified(80, 12, "ws", &[message.clone()], "", false);
        let first = render();
        let second = render();
        assert_eq!(first, second, "identical inline paints must preserve exact row geometry");
        assert!(first.iter().any(|(_, class)| *class == ChatRowClass::DiffAdded), "added hunk styling retained");
        assert!(first.iter().any(|(row, _)| row.contains("truncated")), "overflow status is visible");
        assert!(!first.iter().any(|(row, _)| row.contains("[...")), "inline transcript must not synthesize virtual placeholders");
        assert!(first.len() <= MAX_MESSAGE_ROWS, "paint remains under the per-message row budget");
    }

    #[test]
    fn theme09_wide_terminal_pairs_patch_panes_and_narrow_stays_unified() {
        // THEME-09 live consumer: the chat patch body runs the width rule
        // (`resolve_view_mode(DiffSurface::Inline, Auto, width)`, DIFF-001) —
        // a wide terminal pairs the -/+ panes on ONE row, a narrow one keeps
        // the separate unified-gutter rows.
        let patch = "@@ -1,2 +1,2 @@\n-old\n+new\n context\n";
        let narrow = typed_message_rows(100, &patch_message(patch.into()), false);
        assert!(
            narrow.iter().any(|(row, class)| *class == ChatRowClass::DiffRemoved && row.contains("-old")),
            "narrow keeps a separate removed row: {narrow:?}"
        );
        assert!(
            narrow.iter().any(|(row, class)| *class == ChatRowClass::DiffAdded && row.contains("+new")),
            "narrow keeps a separate added row: {narrow:?}"
        );
        let wide = typed_message_rows(121, &patch_message(patch.into()), false);
        assert!(
            wide.iter().any(|(row, class)| {
                *class == ChatRowClass::DiffRemoved && row.contains("- old") && row.contains("+ new")
            }),
            "wide pairs the panes onto one removed row: {wide:?}"
        );
        assert!(
            !wide.iter().any(|(row, class)| *class == ChatRowClass::DiffAdded && row.contains("+ new")),
            "wide never separates the added pane: {wide:?}"
        );
    }

    #[test]
    fn compaction_part_renders_upstream_label_cancelled_and_request_usage() {
        // STATE-002: upstream `CompactionMessage` (`index.tsx:2196-2218`)
        // labels a completed provider-native compaction `Provider compaction`,
        // marks an aborted failure `· cancelled`, and shows the request's own
        // usage only once the compaction is no longer running.
        let message = |status: &str, provider_native: bool, cancelled: bool, usage: Option<(u64, u64)>| ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Compaction {
                reason: "kept the last turns".into(),
                status: status.into(),
                provider_native,
                cancelled,
                usage,
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let rows = typed_message_rows(100, &message("completed", true, false, Some((120, 30))), false);
        assert!(
            rows.iter().any(|(row, _)| row.contains("[Provider compaction] · 120 in · 30 out")),
            "{rows:?}"
        );
        let rows = typed_message_rows(100, &message("completed", false, false, Some((5, 1))), false);
        assert!(
            rows.iter().any(|(row, _)| row.contains("[Compaction] · 5 in · 1 out")),
            "{rows:?}"
        );
        let rows = typed_message_rows(100, &message("failed", false, true, None), false);
        assert!(
            rows.iter().any(|(row, _)| row.contains("[Compaction] · cancelled")),
            "{rows:?}"
        );
        // Running: the request usage is not shown yet (never mislabelled).
        let rows = typed_message_rows(100, &message("running", false, false, Some((9, 0))), false);
        assert!(
            rows.iter().any(|(row, _)| row.contains("[Compaction]") && !row.contains(" in · ")),
            "{rows:?}"
        );
    }

    #[test]
    fn compaction_part_live_statuses_render_queued_running_failed_cancelled() {
        // STATE-002: the live server producer now emits queued/running/failed/
        // cancelled markers (with a partial summary). The existing painter
        // must render each truthfully: the status label, the recorded
        // `· cancelled` mark only for an aborted failure, the partial summary
        // line, and never a fabricated usage/context-size claim while running.
        let message = |status: &str, summary: &str, cancelled: bool| ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Compaction {
                reason: summary.into(),
                status: status.into(),
                provider_native: false,
                cancelled,
                usage: None,
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        for status in ["queued", "running", "failed", "cancelled"] {
            let rows = typed_message_rows(100, &message(status, "kept the last turns", false), false);
            assert!(
                rows.iter().any(|(row, _)| row.contains("[Compaction]")),
                "{status} must render a compaction header: {rows:?}"
            );
            assert!(
                rows.iter().any(|(row, _)| row.contains("kept the last turns")),
                "{status} must show the partial summary: {rows:?}"
            );
            assert!(
                rows.iter().all(|(row, _)| !row.contains(" in · ")),
                "{status} never fabricates usage: {rows:?}"
            );
        }
        // Only the recorded abort mark paints `· cancelled`, never a bare
        // "cancelled" status string (which is not upstream's cancelled()).
        let rows = typed_message_rows(100, &message("cancelled", "", true), false);
        assert!(
            rows.iter().any(|(row, _)| row.contains("[Compaction] · cancelled")),
            "{rows:?}"
        );
        let rows = typed_message_rows(100, &message("failed", "", false), false);
        assert!(
            rows.iter().all(|(row, _)| !row.contains("· cancelled")),
            "a plain failure is not marked cancelled: {rows:?}"
        );
    }

    #[test]
    fn status_survives_full_message_budget_and_is_truthful() {
        // One header plus a valid hunk exceeding the render budget.
        let valid = format!("@@ -1,{} +1,{} @@\n{}", MAX_MESSAGE_ROWS + 4, MAX_MESSAGE_ROWS + 4,
            (0..MAX_MESSAGE_ROWS + 4).map(|_| " same\n").collect::<String>());
        let rows = typed_message_rows(100, &patch_message(valid), false);
        assert_eq!(rows.len(), MAX_MESSAGE_ROWS);
        assert!(rows.iter().any(|(row, _)| row.contains("[diff truncated]")));
        assert!(!rows.iter().any(|(row, _)| row.contains("[malformed diff]")));

        // Malformed count and budget overflow both remain visibly reported.
        let malformed = format!("@@ -1,{} +1,{} @@\n{}", MAX_MESSAGE_ROWS + 4, MAX_MESSAGE_ROWS + 4,
            (0..MAX_MESSAGE_ROWS + 4).map(|_| "+ extra\n").collect::<String>());
        let rows = typed_message_rows(100, &patch_message(malformed), false);
        assert_eq!(rows.len(), MAX_MESSAGE_ROWS);
        assert!(rows.iter().any(|(row, class)| *class == ChatRowClass::ToolError && row.contains("[malformed diff]")));
        assert!(rows.iter().any(|(row, _)| row.contains("[diff truncated]")));
    }

    #[test]
    fn diagnostics_rows_render_after_the_diff_with_upstream_format() {
        // Upstream `Diagnostics`
        // (`packages/tui/src/routes/session/index.tsx:3703-3723`) renders
        // `Error [{start.line + 1}:{start.character + 1}] {message}` in the
        // error fg directly below the diff.
        let diff = "@@ -1,1 +1,1 @@\n-old\n+new\n".to_string();
        let message = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Patch {
                path: "many.rs".into(),
                diff,
                diagnostics: vec![PatchDiagnostic {
                    line: 1,
                    character: 2,
                    message: "boom".into(),
                }],
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let rows = typed_message_rows(100, &message, false);
        let diag = rows.iter().position(|(row, _)| row.contains("Error [2:3] boom")).expect("diagnostic row");
        let diff_row = rows.iter().position(|(row, class)| *class == ChatRowClass::DiffAdded).expect("diff row");
        assert!(diff_row < diag, "diagnostic rows render after the diff rows");
        assert_eq!(rows[diag].1, ChatRowClass::ToolError);
    }

    #[test]
    fn narrow_unicode_output_remains_bounded_and_status_is_visible() {
        let diff = format!("@@ -1,{} +1,{} @@\n{}", MAX_MESSAGE_ROWS + 2, MAX_MESSAGE_ROWS + 2,
            (0..MAX_MESSAGE_ROWS + 2).map(|_| "+ 🦀\n").collect::<String>());
        let rows = typed_message_rows(24, &patch_message(diff), false);
        assert_eq!(rows.len(), MAX_MESSAGE_ROWS);
        assert!(rows.iter().all(|(row, _)| row.chars().count() <= 24));
        assert!(rows.iter().any(|(row, _)| row.contains("[diff truncated]")));
    }
}

impl ChatView {
    /// Typed counterpart of [`ChatView::render`]: same bounded frame
    /// (workspace header, bottom-anchored transcript window ending at the
    /// tail, composer on the last rows), but the transcript is built from
    /// caller-typed [`ChatMessage`] roles/parts. Roles are never inferred
    /// from rendered text.
    #[must_use]
    pub fn render_typed(
        &self,
        width: usize,
        height: usize,
        workspace: &str,
        messages: &[ChatMessage],
        draft: &str,
        busy: bool,
    ) -> Vec<String> {
        self.render_typed_classified(width, height, workspace, messages, draft, busy)
            .into_iter()
            .map(|(row, _)| row)
            .collect()
    }

    /// Same frame as [`ChatView::render_typed`] with each row's display
    /// class retained for the paint layer.
    #[must_use]
    pub fn render_typed_classified(
        &self,
        width: usize,
        height: usize,
        // Upstream paints no transcript-header row, so the workspace identity
        // and busy fact no longer reach this classified render; the
        // parameters stay for call-site stability.
        _workspace: &str,
        messages: &[ChatMessage],
        draft: &str,
        _busy: bool,
    ) -> Vec<(String, ChatRowClass)> {
        let height = height.min(MAX_VIEW_ROWS);
        if height == 0 {
            return Vec::new();
        }
        let draft = clip_utf8_prefix_bytes(draft, MAX_DRAFT_BYTES);
        let draft_lines = draft.split('\n').count();
        let composer_h = draft_lines.clamp(1, (height / 2).max(1));
        // Upstream paints no transcript-header row: the whole non-composer
        // body is transcript (see `render` above).
        let transcript_h = height - composer_h;

        let mut rows: Vec<(String, ChatRowClass)> = Vec::with_capacity(height);
        let window = self.typed_window(width, transcript_h, messages);
        for _ in 0..transcript_h.saturating_sub(window.len()) {
            rows.push((String::new(), ChatRowClass::Blank));
        }
        rows.extend(window);
        let composer = bounded_composer_rows(draft, composer_h + 1);
        for row in render_composer(width, composer_h, &composer.rows, composer.total_lines) {
            rows.push((row, ChatRowClass::Composer));
        }
        rows.truncate(height);
        rows
    }

    /// Visible typed rows: the `height` rows ending `scroll` rows above the
    /// tail. Walks messages backwards from the tail and stops as soon as
    /// `scroll + height` rows exist; only the touched messages are rendered
    /// (each bounded by [`MAX_MESSAGE_ROWS`]) — following the tail never
    /// materializes the whole history.
    /// Typed rows with the composer drawn as a real bordered frame.
    ///
    /// Same header/transcript/composer budget as
    /// [`ChatView::render_typed_classified`], but the composer region
    /// reserves two border rows plus the effective inner padding, and the
    /// draft is painted INSIDE the border (never over it). Narrow panes
    /// fall back to the legacy unframed prompt.
    #[must_use]
    pub fn render_typed_classified_framed(
        &self,
        width: usize,
        height: usize,
        workspace: &str,
        messages: &[ChatMessage],
        draft: &str,
        busy: bool,
        frame: crate::native_box_style::EffectiveBox,
    ) -> Vec<(String, ChatRowClass)> {
        // Bound the direct framed API before any layout decision or capacity
        // allocation. The ordinary renderer has the same public-input bound.
        let height = height.min(MAX_VIEW_ROWS);
        // Borderless is a fill/content surface, not a degenerate framed
        // surface. Reuse the ordinary bounded composer layout so no outline
        // rows, corner glyphs, or reserved frame space are fabricated.
        if !frame.has_border() {
            return self.render_typed_classified(width, height, workspace, messages, draft, busy);
        }
        let layout = composer_layout(width, height, draft, frame, self.composer_terminal_width(width), self.composer_terminal_height(height));
        if !layout.framed {
            return self.render_typed_classified(width, height, workspace, messages, draft, busy);
        }
        let pad = usize::from(frame.padding);
        let frame_h = layout.height;
        let body_h = height - frame_h;
        // Upstream paints no transcript-header row: the whole framed body is
        // transcript (see `render` above).
        let window = self.typed_window(width, body_h, messages);
        let mut rows = Vec::with_capacity(height);
        while rows.len() < body_h.saturating_sub(window.len()) {
            rows.push((String::new(), ChatRowClass::Blank));
        }
        rows.extend(window);
        let draft = clip_utf8_prefix_bytes(draft, MAX_DRAFT_BYTES);
        // The pane owns the editor rows (prefix, scroll window, placeholder);
        // this method only adds the outline glyphs around them.
        let pane = self.framed_prompt_pane(width, height, draft, busy, frame);
        let Some(border) = crate::native_box_style::TextFrame::new(frame, width, pad) else {
            return self.render_typed_classified(width, height, workspace, messages, draft, busy);
        };
        let mut top_edge = true;
        for row in pane.rows() {
            let text = match row.kind {
                PromptPaneRowKind::FrameEdge => {
                    let text = border.edge(!top_edge);
                    top_edge = false;
                    text
                }
                PromptPaneRowKind::FramePadding => border.blank(),
                PromptPaneRowKind::Editor | PromptPaneRowKind::Placeholder => border.row(&row.text),
                _ => continue,
            };
            rows.push((text, ChatRowClass::Composer));
        }
        rows
    }

    /// MSG-009: transcript notice rows in screen order (child completions,
    /// then switch notices), matching [`TranscriptSurfaces::render_rows`]
    /// with an empty revert card and queue dock.
    fn notice_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        let mut rows = Vec::new();
        for notice in &self.child_notices {
            rows.push(notice.row(width));
        }
        for notice in &self.notices {
            rows.push(notice.row(width));
        }
        rows
    }

    fn typed_window(
        &self,
        width: usize,
        height: usize,
        messages: &[ChatMessage],
    ) -> Vec<(String, ChatRowClass)> {
        if height == 0 || messages.is_empty() {
            return Vec::new();
        }
        // Route the live snapshot through the same session grouping reducer
        // used by the history projection. This is the adapter boundary: the
        // existing typed part renderer remains responsible for leaf styling.
        let projected: Vec<_> = messages.iter().enumerate().map(|(i, message)| {
            let id = message.message_id.clone().unwrap_or_else(|| format!("live-message-{i}"));
            crate::native_message_rows::row_message_from_chat(&id, message)
        }).collect();
        let session_rows = crate::native_message_rows::reduce_session_rows(
            &projected, self.transcript_verbosity, false);
        // Translate the reducer's tree to live transcript operations in tree
        // order. A group owns one header, never one header per referenced part.
        fn refs(nodes: &[crate::native_message_rows::SessionNode], out: &mut Vec<String>) {
            for node in nodes { match node {
                crate::native_message_rows::GroupNode::Entry { entry: crate::native_message_rows::SessionEntry::Part { reference } } => out.push(reference.message_id.clone()),
                crate::native_message_rows::GroupNode::Entry { entry: crate::native_message_rows::SessionEntry::Message { message_id } } => out.push(message_id.clone()),
                crate::native_message_rows::GroupNode::Entry { .. } => {},
                crate::native_message_rows::GroupNode::Group { children, .. } => refs(children, out),
            }}
        }
        let mut ops: Vec<(Option<String>, Vec<String>, Option<crate::native_message_rows::GroupKind>, usize)> = Vec::new();
        let stable_ids = messages.iter().all(|m| m.message_id.is_some());
        for row in &session_rows { match row {
            crate::native_message_rows::SessionRow::Entry(crate::native_message_rows::SessionEntry::Message { message_id }) => ops.push((None, vec![message_id.clone()], None, 1)),
            crate::native_message_rows::SessionRow::Group(group) => {
                if !stable_ids { continue; }
                let mut ids = Vec::new(); refs(&group.children, &mut ids);
                ids.sort(); ids.dedup();
                let gid = format!("{}:{}", group.kind.as_str(), ids.join(","));
                ops.push((Some(gid), ids, Some(group.kind), group.size));
            }
            _ => {}
        }}
        if !stable_ids {
            for (i, message) in messages.iter().enumerate() {
                let id = message.message_id.clone().unwrap_or_else(|| format!("live-message-{i}"));
                if !ops.iter().any(|(_, ids, _, _)| ids.contains(&id)) { ops.push((None, vec![id], None, 1)); }
            }
        }
        let target = self.scroll.get().saturating_add(height);
        // PAR-19 transcript half: mount budgets are weighted by rendered
        // entries, not raw rows (`routes/session/mount-budget.ts:7-22`).
        // Weights align 1:1 with `ops`; the expanded predicate ignores the
        // model's own `group_id()` derivation (a different id format than the
        // live typed gid) and keys on each op's `"{kind}:{ids.join(",")}"`
        // gid — the same disclosure lookup the render loop below uses.
        let weights: Vec<usize> = ops.iter().map(|(gid, ids, kind, size)| match gid {
            Some(gid) => crate::native_message_rows::row_weight(
                &crate::native_message_rows::SessionRow::Group(
                    crate::native_message_rows::SessionGroup {
                        kind: kind.expect("group op carries kind"),
                        children: (0..(*size).max(ids.len()).max(1)).map(|_| {
                            crate::native_message_rows::SessionNode::Entry {
                                entry: crate::native_message_rows::SessionEntry::Message {
                                    message_id: ids.first().cloned().unwrap_or_default(),
                                },
                            }
                        }).collect(),
                        size: *size,
                        completed: false,
                        pending: Vec::new(),
                    },
                ),
                |_, expanded_kind| self.disclosure.borrow().group_expanded(
                    &self.active_session_id.borrow(),
                    gid,
                    self.transcript_verbosity,
                    expanded_kind,
                ),
                |_| true,
            ),
            None => crate::native_message_rows::row_weight(
                &crate::native_message_rows::SessionRow::Entry(
                    crate::native_message_rows::SessionEntry::Message {
                        message_id: ids.first().cloned().unwrap_or_default(),
                    },
                ),
                |_, _| false,
                |_| true,
            ),
        }).collect();
        // Tail-first mounting (`index.tsx:425-432`): the first render mounts
        // only the newest `TRANSCRIPT_TAIL_ROWS` weighted entries; a render
        // whose scrolled window overruns the mounted span admits one
        // `TRANSCRIPT_BACKFILL_CHUNK`-weighted page of older rows per pass
        // (`index.tsx:465-485`), looping only until the scrolled window is
        // covered so a bounded `scroll_up` plus one render still exposes the
        // oldest pane exactly as before. The model's expanded weight includes
        // the group's own header exactly like upstream's reduce seed of `1`
        // (`mount-budget.ts:19`, `native_message_rows.rs::tree_weight`), so
        // mounted entries never undercount the rendered span.
        let seed = crate::native_message_rows::rows_before(
            &weights, ops.len(), crate::native_message_rows::TRANSCRIPT_TAIL_ROWS);
        let mut mounting = match self.transcript_mounting.get() {
            usize::MAX => seed,
            cursor => cursor.min(ops.len()),
        };
        let mut rev: Vec<(String, ChatRowClass)> = Vec::with_capacity(target.min(4096));
        let by_id: std::collections::BTreeMap<String, (usize, &ChatMessage)> = messages.iter().enumerate().map(|(i,m)| (m.message_id.clone().unwrap_or_else(|| format!("live-message-{i}")), (i,m))).collect();
        loop {
            rev.clear();
            let mut ordered = Vec::<(usize, &ChatMessage, Option<(String, crate::native_message_rows::GroupKind, usize, bool)>)>::new();
            for (gid, ids, kind, size) in ops[mounting..].iter() {
                if let Some((gid, kind)) = gid.as_ref().zip(kind.as_ref()) {
                    let expanded = self.disclosure.borrow().group_expanded(&self.active_session_id.borrow(), gid, self.transcript_verbosity, *kind);
                    let anchor = ids.first().and_then(|id| by_id.get(id).copied());
                    if let Some((index, message)) = anchor { ordered.push((index, message, Some((gid.clone(), *kind, *size, expanded)))); }
                    if expanded { for id in ids { if let Some((index,message)) = by_id.get(id).copied() { ordered.push((index,message,None)); } } }
                } else { for id in ids { if let Some((index,message)) = by_id.get(id).copied() { ordered.push((index,message,None)); } } }
            }
            let mut seen = std::collections::BTreeSet::new();
            ordered.retain(|(i,_,header)| header.is_some() || seen.insert(*i));
            for (index, message, header) in ordered.into_iter().rev() {
                let mut rows = typed_message_rows_with_prefix_spans_mode(
                    width,
                    message,
                    starts_new_group(index, messages),
                    None,
                    &mut Vec::new(),
                    &mut Vec::new(),
                    &mut Vec::new(),
                    &mut Vec::new(),
                    self.markdown_mode,
                    width,
                    &self.pending_calls_for_message(messages, index),
                    &self.expanded_tools.borrow(),
                    self.spin_frame.get(),
                    self.tps_enabled(),
                    self.diff_view,
                    &self.model_catalog,
                );
                if let Some((gid,kind,size,expanded)) = header {
                    if !expanded { rows.clear(); }
                    rows.insert(0, (format!("{} {} · {}", if expanded { "▾" } else { "▸" }, kind.as_str(), size), ChatRowClass::Header));
                }
                for row in rows.into_iter().rev() {
                    rev.push(row);
                    if rev.len() >= target {
                        break;
                    }
                }
            }
            if rev.len() >= target || mounting == 0 {
                break;
            }
            mounting = crate::native_message_rows::rows_before(
                &weights, mounting, crate::native_message_rows::TRANSCRIPT_BACKFILL_CHUNK);
        }
        // MSG-009: live transcript notices render after the message rows,
        // before the scroll slice, with the same row helpers the
        // `TranscriptSurfaces` tests pin.
        self.transcript_mounting.set(mounting);
        rev.reverse();
        rev.extend(self.notice_rows(width));
        let total = rev.len();
        if total == 0 {
            return Vec::new();
        }
        let effective_scroll = self.scroll.get().min(total.saturating_sub(height));
        self.scroll.set(effective_scroll);
        let end = total - effective_scroll;
        let start = end.saturating_sub(height);
        rev[start..end].to_vec()
    }

    pub fn render_styled(
        &self,
        width: usize,
        height: usize,
        workspace: &str,
        messages: &[ChatMessage],
        draft: &str,
        busy: bool,
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> Vec<StyledChatRow> {
        self.render_styled_mode(width, height, workspace, messages, draft, busy, appearance, true, self.markdown_mode, false).0
    }

    #[must_use]
    pub fn render_styled_with_spans(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        draft: &str, busy: bool, appearance: &crate::native_box_style::BoxAppearance,
    ) -> (Vec<StyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        self.render_styled_mode(width, height, workspace, messages, draft, busy, appearance, true, self.markdown_mode, false)
    }

    pub(crate) fn render_styled_with_spans_mode(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        draft: &str, busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        markdown_mode: crate::markdown_runs::MarkdownMode,
    ) -> (Vec<StyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        // LAY-15: the live transcript render reserves one blank row directly
        // above the composer for the "Jump to latest" / history-loading line,
        // unconditionally (including when no jump action is present).
        self.render_styled_mode(width, height, workspace, messages, draft, busy, appearance, true, markdown_mode, true)
    }

    /// MSG-001/002: per-message render plan for the live styled path. Routes
    /// the live snapshot through the same session grouping reducer the history
    /// projection uses (`routes/session/index.tsx:249-250,408-426,1471-1483`).
    /// A message can anchor more than one group; a collapsed group hides only
    /// the messages whose every renderable part belongs to it. Messages without
    /// a stable backend id are never grouped (a group id must be stable across
    /// renders).
    fn group_actions(&self, messages: &[ChatMessage]) -> Vec<GroupPlan> {
        let mut plans: Vec<GroupPlan> = (0..messages.len()).map(|_| GroupPlan::default()).collect();
        if messages.is_empty() {
            return plans;
        }
        let stable = messages.iter().all(|m| m.message_id.is_some());
        if !stable {
            return plans;
        }
        let by_id: std::collections::BTreeMap<&str, usize> = messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.message_id.as_deref().map(|id| (id, i)))
            .collect();
        let projected: Vec<_> = messages
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let id = m.message_id.clone().unwrap_or_else(|| format!("live-message-{i}"));
                crate::native_message_rows::row_message_from_chat(&id, m)
            })
            .collect();
        let mut session_rows = crate::native_message_rows::reduce_session_rows(
            &projected,
            self.transcript_verbosity,
            false,
        );
        // MSG-003: partition permission-blocked leaves by full (message, part)
        // identity. The live pending set is call-id-only, so each call id is
        // attached to the *latest* message that carries it (a permission is
        // always for the current call); a reused id in an older message can
        // therefore never mark the wrong row.
        let mut pending_refs: Vec<crate::native_message_rows::PartRef> = Vec::new();
        for call in &self.pending_permission_calls {
            let latest = messages.iter().enumerate().rev().find_map(|(_, m)| {
                let mid = m.message_id.as_deref()?;
                m.parts
                    .iter()
                    .any(|part| {
                        matches!(
                            part,
                            ChatPart::ToolCall { id, .. } | ChatPart::ToolState { id, .. } if id == call
                        )
                    })
                    .then(|| crate::native_message_rows::PartRef::new(mid, call.as_str()))
            });
            if let Some(reference) = latest {
                pending_refs.push(reference);
            }
        }
        crate::native_message_rows::partition_pending(&mut session_rows, &pending_refs);
        let session = self.active_session_id.borrow();
        for row in &session_rows {
            let crate::native_message_rows::SessionRow::Group(group) = row else {
                continue;
            };
            if !self.grouped_kind(group.kind) {
                continue;
            }
            let mut ids: Vec<String> = Vec::new();
            let mut refs: Vec<crate::native_message_rows::PartRef> = Vec::new();
            fn collect(
                nodes: &[crate::native_message_rows::SessionNode],
                ids: &mut Vec<String>,
                refs: &mut Vec<crate::native_message_rows::PartRef>,
            ) {
                for node in nodes {
                    match node {
                        crate::native_message_rows::GroupNode::Entry {
                            entry: crate::native_message_rows::SessionEntry::Part { reference },
                        } => {
                            ids.push(reference.message_id.clone());
                            refs.push(reference.clone());
                        }
                        crate::native_message_rows::GroupNode::Entry {
                            entry: crate::native_message_rows::SessionEntry::Message { message_id },
                        } => ids.push(message_id.clone()),
                        crate::native_message_rows::GroupNode::Entry { .. } => {}
                        crate::native_message_rows::GroupNode::Group { children, .. } => {
                            collect(children, ids, refs)
                        }
                    }
                }
            }
            collect(&group.children, &mut ids, &mut refs);
            ids.sort();
            ids.dedup();
            let gid = format!("{}:{}", group.kind.as_str(), ids.join(","));
            let expanded = self.disclosure.borrow().group_expanded(
                &session,
                &gid,
                self.transcript_verbosity,
                group.kind,
            );
            let mut indices: Vec<usize> = ids.iter().filter_map(|id| by_id.get(id.as_str()).copied()).collect();
            indices.sort_unstable();
            indices.dedup();
            let Some(anchor) = indices.first().copied() else {
                continue;
            };
            // A message can anchor more than one group, so every group
            // contributes its own header.
            plans[anchor].headers.push(GroupHeader {
                gid,
                kind: group.kind,
                size: group.size,
                expanded,
            });
            if !expanded {
                for reference in refs.iter().filter(|reference| !group.pending.contains(reference)) {
                    if let Some(index) = by_id.get(reference.message_id.as_str()).copied() {
                        plans[index].hidden_parts.insert(reference.clone());
                    }
                }
            }
        }
        for (index, plan) in plans.iter_mut().enumerate() {
            let Some(message) = messages.get(index) else { continue; };
            let Some(parts) = message_part_ids(message) else {
                // A renderable part the reducer does not group (File/Subtask/etc.)
                // must keep the whole message visible; do not hide grouped siblings.
                plan.hidden_parts.clear();
                plan.skip = false;
                continue;
            };
            plan.skip = !parts.is_empty()
                && parts.iter().all(|part_id| {
                    plan.hidden_parts.contains(&crate::native_message_rows::PartRef::new(
                        message.message_id.as_deref().unwrap_or_default(),
                        part_id,
                    ))
                });
        }
        plans
    }

    pub fn render_styled_without_prompt(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        busy: bool, appearance: &crate::native_box_style::BoxAppearance,
    ) -> Vec<StyledChatRow> {
        self.render_styled_mode(width, height, workspace, messages, "", busy, appearance, false, self.markdown_mode, false).0
    }

    #[must_use]
    pub fn render_styled_without_prompt_with_spans(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        busy: bool, appearance: &crate::native_box_style::BoxAppearance,
    ) -> (Vec<StyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        self.render_styled_mode(width, height, workspace, messages, "", busy, appearance, false, self.markdown_mode, false)
    }

    pub(crate) fn render_styled_without_prompt_with_spans_mode(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        markdown_mode: crate::markdown_runs::MarkdownMode,
    ) -> (Vec<StyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        self.render_styled_mode(width, height, workspace, messages, "", busy, appearance, false, markdown_mode, false)
    }

    /// Same projection as [`Self::render_styled_with_spans_mode`] with a
    /// per-render message identity on every row for hover hit-testing. Both
    /// calls run one implementation, so card boundaries cannot drift between
    /// paint and hit projection.
    pub(crate) fn render_styled_with_spans_mode_grouped(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        draft: &str, busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        markdown_mode: crate::markdown_runs::MarkdownMode,
    ) -> (Vec<GroupedStyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        self.render_styled_mode_grouped(width, height, workspace, messages, draft, busy, appearance, true, markdown_mode, true)
    }

    /// Same projection as [`Self::render_styled_without_prompt_with_spans_mode`]
    /// with per-render message identity for hover hit-testing.
    pub(crate) fn render_styled_without_prompt_with_spans_mode_grouped(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        markdown_mode: crate::markdown_runs::MarkdownMode,
    ) -> (Vec<GroupedStyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        self.render_styled_mode_grouped(width, height, workspace, messages, "", busy, appearance, false, markdown_mode, false)
    }

    fn render_styled_mode(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        draft: &str, busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        show_prompt: bool, markdown_mode: crate::markdown_runs::MarkdownMode,
        reserve_action_row: bool,
    ) -> (Vec<StyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        let (rows, spans) = self.render_styled_mode_grouped(
            width, height, workspace, messages, draft, busy, appearance,
            show_prompt, markdown_mode, reserve_action_row,
        );
        (
            rows.into_iter()
                .map(|(text, class, bounds, _group)| (text, class, bounds))
                .collect(),
            spans,
        )
    }

    fn render_styled_mode_grouped(
        &self, width: usize, height: usize, workspace: &str, messages: &[ChatMessage],
        draft: &str, busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        show_prompt: bool, markdown_mode: crate::markdown_runs::MarkdownMode,
        reserve_action_row: bool,
    ) -> (Vec<GroupedStyledChatRow>, Vec<Vec<ChatRunSpan>>) {
        let requested_scroll = self.scroll.get();
        let height = height.min(MAX_VIEW_ROWS);
        let width = width.min(u16::MAX as usize);
        let draft = clip_utf8_prefix_bytes(draft, MAX_DRAFT_BYTES);
        // The composer block — rows, metadata/placeholder row and cursor — is
        // owned by `native_prompt_pane`. `render_content` calls
        // `ChatView::prompt_pane` with the real metadata facts; this render
        // path only needs its rows.
        let pane = self.rendered_prompt_pane(width, height, draft, busy, appearance);
        let mut rows = if !show_prompt {
            vec![(String::new(), ChatRowClass::Blank); height]
        } else if pane.geometry().style == PromptPaneStyle::Rail {
            let mut rows = vec![(String::new(), ChatRowClass::Blank); height.saturating_sub(pane.height())];
            rows.extend(pane.rows().iter().map(|row| (
                row.text.clone(),
                if row.kind == PromptPaneRowKind::Metadata {
                    ChatRowClass::Metadata
                } else {
                    ChatRowClass::Composer
                },
            )));
            rows
        } else if pane.geometry().style == PromptPaneStyle::Plain {
            let mut rows = vec![(String::new(), ChatRowClass::Blank); height.saturating_sub(pane.height())];
            rows.extend(pane.rows().iter().map(|row| (row.text.clone(), ChatRowClass::Composer)));
            rows
        } else { self.render_typed_classified_framed(
            width,
            height,
            workspace,
            // Establish the frame using the same message set as the styled
            // transcript.  This keeps the body/composer split identical while
            // the boxed-row pass below remains the source of truth for scroll
            // bounds and visible content.
            &[],
            draft,
            busy,
            appearance.effective(crate::native_box_style::BoxId::ChatComposer),
        ) };
        // The first pass is only the shared frame/composer layout. Restore
        // the caller's scroll request before calculating the actual boxed
        // transcript window; typed and boxed rows can have different heights.
        self.scroll.set(requested_scroll);
        let body_h = rows
            .iter()
            .position(|(_, class)| *class == ChatRowClass::Composer)
            .unwrap_or(rows.len());
        // Upstream paints no transcript-header row (`routes/session/index.tsx`
        // renders the transcript directly between the tab strip and the
        // composer), so the whole body above the composer is transcript.
        // LAY-15: the session always reserves one blank row directly below the
        // transcript — the "Jump to latest" / history-loading line
        // (`routes/session/index.tsx:1570`, `docs/ui-parity/.../audit-layout.md`).
        // That row exists even when NO jump action is present, so keep it out
        // of the transcript viewport: the row at `body_h - 1` stays blank for
        // every scroll/message state. The composer's own rows (and the
        // `composer_region` hit geometry) are untouched because the reservation
        // comes out of the transcript allocation, never the composer's.
        // LAY-15 is a property of the LIVE styled path only (`native_view.rs`
        // renders through `render_styled_with_spans_mode`). The plain-styled
        // helpers (`render_styled` / `render_styled_with_spans`) are also used
        // to compute exact rendered-row anchors over the whole viewport, so
        // they must keep the unreserved transcript geometry. `reserve_action_row`
        // carries that distinction from the public entrypoints.
        let reserved_action_rows = if show_prompt && reserve_action_row {
            usize::from(crate::native_view_layout::SESSION_RESERVED_ACTION_ROWS)
        } else {
            0
        };
        let transcript_h = body_h.saturating_sub(reserved_action_rows);
        let target = self.scroll.get().saturating_add(transcript_h);
        // MSG-001/002: per-message render plan from the same session grouping
        // reducer the history projection uses. A message can anchor more than
        // one group; a collapsed group hides only the messages whose every
        // renderable part belongs to it.
        let plans = self.group_actions(messages);
        // PAR-19 transcript half: mount budgets are weighted by rendered
        // entries, not raw rows (`routes/session/mount-budget.ts:7-22`).
        // Weights align 1:1 with `messages` using the exact grouping and
        // expansion state `plans` paints with: a visible plain message costs
        // one entry, a group header costs its `row_weight` (collapsed 1,
        // expanded children), and a message fully hidden by a collapsed
        // group paints nothing, so it weighs 0.
        let weights: Vec<usize> = (0..messages.len()).map(|index| {
            let plan = plans.get(index);
            let headers = plan.map(|p| p.headers.as_slice()).unwrap_or(&[]);
            let skip = plan.is_some_and(|p| p.skip);
            if headers.is_empty() {
                if skip { return 0; }
                return crate::native_message_rows::row_weight(
                    &crate::native_message_rows::SessionRow::Entry(
                        crate::native_message_rows::SessionEntry::Message {
                            message_id: messages[index]
                                .message_id
                                .clone()
                                .unwrap_or_else(|| format!("live-message-{index}")),
                        },
                    ),
                    |_, _| false,
                    |_| true,
                );
            }
            headers.iter().map(|header| {
                crate::native_message_rows::row_weight(
                    &crate::native_message_rows::SessionRow::Group(
                        crate::native_message_rows::SessionGroup {
                            kind: header.kind,
                            children: (0..header.size.max(1)).map(|_| {
                                crate::native_message_rows::SessionNode::Entry {
                                    entry: crate::native_message_rows::SessionEntry::Message {
                                        message_id: messages[index]
                                            .message_id
                                            .clone()
                                            .unwrap_or_else(|| format!("live-message-{index}")),
                                    },
                                }
                            }).collect(),
                            size: header.size,
                            completed: false,
                            pending: Vec::new(),
                        },
                    ),
                    |_, _| header.expanded,
                    |_| true,
                )
            }).sum::<usize>()
        }).collect();
        // Tail-first mounting (`index.tsx:425-432`): the first render mounts
        // only the newest `TRANSCRIPT_TAIL_ROWS` weighted entries; a render
        // whose scrolled window overruns the mounted span admits one
        // `TRANSCRIPT_BACKFILL_CHUNK`-weighted page of older messages per
        // pass (`index.tsx:465-485`), looping only until the scrolled window
        // is covered so a bounded `scroll_up` plus one render still exposes
        // the oldest pane exactly as before. Appends leave the cursor fixed
        // and extend the tail.
        // Residual: the Rust model's expanded weight omits upstream's header
        // `+1` in the child sum, and hidden members weigh 0 because they
        // paint nothing.
        let seed = crate::native_message_rows::rows_before(
            &weights, messages.len(), crate::native_message_rows::TRANSCRIPT_TAIL_ROWS);
        let mut mounting = match self.transcript_mounting.get() {
            usize::MAX => seed,
            cursor => cursor.min(messages.len()),
        };
        type GroupOwner = Option<(String, crate::native_message_rows::GroupKind)>;
        type ToolDisclosureOwner = Option<(String, usize)>;
        let mut reversed: Vec<(StyledChatRow, Vec<ChatRunSpan>, Option<String>, Option<String>, Option<usize>, GroupOwner, ToolDisclosureOwner, u32)> = Vec::new();
        loop {
            reversed.clear();
        if transcript_h > 0 {
            'messages: for (offset, message) in messages[mounting..].iter().enumerate().rev() {
                let index = offset + mounting;
                let plan = plans.get(index);
                let skip = plan.is_some_and(|p| p.skip);
                if !skip {
                    let render_message = plan
                        .map(|plan| message_without_hidden_parts(message, &plan.hidden_parts))
                        .unwrap_or_else(|| message.clone());
                    let message = &render_message;
                    let mut message_spans: Vec<(usize, Vec<ChatRunSpan>)> = Vec::new();
                    let mut message_children: Vec<(usize, String)> = Vec::new();
                    let mut message_tools: Vec<(usize, usize)> = Vec::new();
                    let mut message_nexe_tools: Vec<(usize, (String, usize))> = Vec::new();
                    let message_rows = boxed_message_rows_spans_mode(
                        width,
                        message,
                        starts_styled_group(index, messages),
                        appearance,
                        &mut message_spans,
                        &mut message_children,
                        &mut message_tools,
                        &mut message_nexe_tools,
                        markdown_mode,
                        &self.pending_calls_for_message(messages, index),
                        &self.expanded_tools.borrow(),
                        self.spin_frame.get(),
                        self.tps_enabled(),
                        self.diff_view,
                        &self.model_catalog,
                    );
                    let mut dense = vec![Vec::new(); message_rows.len()];
                    for (row, spans) in message_spans {
                        if row < dense.len() { dense[row] = spans; }
                    }
                    let mut dense_children: Vec<Option<String>> = vec![None; message_rows.len()];
                    for (row, child) in message_children {
                        if row < dense_children.len() { dense_children[row] = Some(child); }
                    }
                    // TOOL-011: stable per-message ToolState index owning each
                    // painted execute row, so a click can open its dialog.
                    let mut dense_tools: Vec<Option<usize>> = vec![None; message_rows.len()];
                    for (row, tool) in message_tools {
                        if row < dense_tools.len() { dense_tools[row] = Some(tool); }
                    }
                    // TOOL-002: per-row owner for non-execute tool disclosures.
                    let mut dense_nexe_tools: Vec<Option<(String, usize)>> = vec![None; message_rows.len()];
                    for (row, tool) in message_nexe_tools {
                        if row < dense_nexe_tools.len() { dense_nexe_tools[row] = Some(tool); }
                    }
                    let owner = message.message_id.clone();
                    for ((((row, spans), child), tool), nexe) in message_rows.into_iter().zip(dense).zip(dense_children).zip(dense_tools).zip(dense_nexe_tools).rev() {
                        // Separator gap rows belong to no message box: hovering a
                        // gap must not raise either neighbour card, and card runs
                        // stay distinguishable even where a window slice drops the
                        // gap. Every other row of the batch carries its message
                        // batch index as per-render identity.
                        let group = if matches!(row.1, ChatRowClass::Separator) {
                            NO_MESSAGE_GROUP
                        } else {
                            index as u32
                        };
                        reversed.push((row, spans, owner.clone(), child, tool, None, nexe, group));
                        if reversed.len() >= target {
                            break 'messages;
                        }
                    }
                }
                // Headers sit above the message content: pushed after the
                // content so the final reverse places them first. A message can
                // anchor more than one group.
                if let Some(plan) = plan {
                    for header in plan.headers.iter().rev() {
                        let text = format!("{} {} · {}", if header.expanded { "▾" } else { "▸" }, header.kind.as_str(), header.size);
                        reversed.push(((text, ChatRowClass::Header, None), Vec::new(), None, None, None, Some((header.gid.clone(), header.kind)), None, NO_MESSAGE_GROUP));
                        if reversed.len() >= target {
                            break 'messages;
                        }
                    }
                }
            }
        }
            if reversed.len() >= target || mounting == 0 {
                break;
            }
            mounting = crate::native_message_rows::rows_before(
                &weights, mounting, crate::native_message_rows::TRANSCRIPT_BACKFILL_CHUNK);
        }
        self.transcript_mounting.set(mounting);
        reversed.reverse();
        // MSG-009: live transcript notices render after the message rows,
        // before the scroll slice; bytes match the pinned surfaces output.
        for (text, class) in self.notice_rows(width) {
            reversed.push(((text, class, None), Vec::new(), None, None, None, None, None, NO_MESSAGE_GROUP));
        }
        let effective_scroll = self.scroll.get().min(reversed.len().saturating_sub(transcript_h));
        // Synchronize the stored offset with the current rendered content.
        // Without this, an overscroll remains at MAX_SCROLL_ROWS and every
        // later wheel-down must pay thousands of steps before moving.
        self.scroll.set(effective_scroll);
        let end = reversed.len().saturating_sub(effective_scroll);
        let start = end.saturating_sub(transcript_h);
        let visible = reversed[start..end].to_vec();
        // OpenTUI's scrollbox follows the tail only once content overflows;
        // shorter conversations start after its single top spacer. Padding
        // belongs below the conversation, never between that spacer and User.
        let first = rows.iter().take(body_h)
            .position(|(_, class)| *class == ChatRowClass::Header)
            .map_or(0, |header| header + 1);
        self.transcript_first.set(first);
        self.transcript_viewport.set(transcript_h);
        let mut bounds = vec![None; rows.len()];
        let mut row_spans: Vec<Vec<ChatRunSpan>> = vec![Vec::new(); rows.len()];
        let mut owners: Vec<Option<String>> = vec![None; rows.len()];
        let mut child_owners: Vec<Option<String>> = vec![None; rows.len()];
        let mut tool_owners: Vec<Option<usize>> = vec![None; rows.len()];
        let mut group_owners: Vec<Option<(String, crate::native_message_rows::GroupKind)>> = vec![None; rows.len()];
        let mut non_execute_tool_owners: Vec<Option<(String, usize)>> = vec![None; rows.len()];
        let mut groups: Vec<u32> = vec![NO_MESSAGE_GROUP; rows.len()];
        for (index, ((text, class, range), spans, owner, child, tool, group, nexe, msg_group)) in visible.into_iter().enumerate() {
            rows[first + index] = (text, class);
            bounds[first + index] = range;
            row_spans[first + index] = spans;
            owners[first + index] = owner;
            child_owners[first + index] = child;
            tool_owners[first + index] = tool;
            group_owners[first + index] = group;
            non_execute_tool_owners[first + index] = nexe;
            groups[first + index] = msg_group;
        }
        // LAY-15: restate the reserved-row invariant in screen order after the
        // visible transcript slice is painted. Normally the reservation above
        // (`transcript_h = body_h - reserved_action_rows`) already leaves
        // `rows[body_h - 1]` blank, but restating it makes the guarantee hold
        // regardless of the header offset (`first`) or how many rows the
        // visible slice contributes, so no scroll/jump/message state can let
        // transcript text reclaim the action row directly above the composer.
        if show_prompt && reserved_action_rows > 0 && body_h >= reserved_action_rows {
            // Blank the whole reserved band directly above the composer. At
            // today's `SESSION_RESERVED_ACTION_ROWS == 1` this is exactly the
            // single action row the UI-parity contract checks, so behavior is
            // unchanged; iterating the full band keeps the invariant true if
            // upstream ever widens the reservation, independent of the header
            // offset or how many rows the visible transcript slice paints.
            for reserved in (body_h - reserved_action_rows)..body_h {
                rows[reserved] = (String::new(), ChatRowClass::Blank);
                // Clear any per-row metadata too, so the action row is inert in
                // every state: no stray markdown spans, text bounds or click/hit
                // owners may survive on a row upstream keeps but leaves blank.
                bounds[reserved] = None;
                row_spans[reserved].clear();
                owners[reserved] = None;
                child_owners[reserved] = None;
                tool_owners[reserved] = None;
                group_owners[reserved] = None;
                non_execute_tool_owners[reserved] = None;
                groups[reserved] = NO_MESSAGE_GROUP;
            }
        }
        self.message_owners.replace(owners);
        self.child_owners.replace(child_owners);
        self.tool_owners.replace(tool_owners);
        self.group_owners.replace(group_owners);
        self.non_execute_tool_owners.replace(non_execute_tool_owners);
        let styled: Vec<GroupedStyledChatRow> = rows.into_iter()
            .zip(bounds)
            .zip(groups)
            .map(|(((text, class), bounds), group)| (text, class, bounds, group))
            .collect();
        (styled, row_spans)
    }

    /// Legacy callers have text rows, not role facts. Reuse the exact prompt
    /// scaffold without inventing user/assistant roles for their transcript.
    pub fn render_legacy_styled(
        &self, width: usize, height: usize, workspace: &str,
        transcript: &[String], draft: &str, busy: bool,
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> Vec<StyledChatRow> {
        self.render_legacy_styled_mode(width, height, workspace, transcript, draft, busy, appearance, true)
    }

    pub fn render_legacy_without_prompt(
        &self, width: usize, height: usize, workspace: &str, transcript: &[String],
        busy: bool, appearance: &crate::native_box_style::BoxAppearance,
    ) -> Vec<StyledChatRow> {
        self.render_legacy_styled_mode(width, height, workspace, transcript, "", busy, appearance, false)
    }

    fn render_legacy_styled_mode(
        &self, width: usize, height: usize, workspace: &str, transcript: &[String],
        draft: &str, busy: bool, appearance: &crate::native_box_style::BoxAppearance,
        show_prompt: bool,
    ) -> Vec<StyledChatRow> {
        let scroll = self.scroll.get();
        let mut rows = self.render_styled_mode(width, height, workspace, &[], draft, busy, appearance, show_prompt, self.markdown_mode, false).0;
        self.scroll.set(scroll);
        let body = rows.iter().position(|(_, class, _)| *class == ChatRowClass::Composer).unwrap_or(rows.len());
        let first = usize::from(body > 0);
        let window = self.transcript_window(width, body.saturating_sub(first), transcript);
        for (index, text) in window.into_iter().enumerate() {
            rows[first + index] = (text, ChatRowClass::Text, Some((0, width.min(u16::MAX as usize) as u16)));
        }
        rows
    }

    pub fn styled_message_rows(
        &self,
        width: usize,
        messages: &[ChatMessage],
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> usize {
        self.styled_message_rows_mode(width, messages, appearance, self.markdown_mode)
    }

    /// Total content rows the styled transcript paints for `messages`, using
    /// the same row model and Markdown mode as the frame. This is the
    /// scrollbar's content height; callers enable it only when the bar is
    /// actually shown, so the extra pass never runs by default.
    pub fn styled_message_rows_mode(
        &self,
        width: usize,
        messages: &[ChatMessage],
        appearance: &crate::native_box_style::BoxAppearance,
        markdown_mode: crate::markdown_runs::MarkdownMode,
    ) -> usize {
        let mut spans = Vec::new();
        let mut children = Vec::new();
        messages.iter().enumerate().map(|(index, message)| {
            spans.clear();
            children.clear();
            boxed_message_rows_spans_mode(
                width,
                message,
                starts_styled_group(index, messages),
                appearance,
                &mut spans,
                &mut children,
                // Content-height count only: the tool-owner maps are not built here.
                &mut Vec::new(),
                &mut Vec::new(),
                markdown_mode,
                // Pending only recolors a row; it never changes the count.
                &std::collections::BTreeSet::new(),
                // TOOL-002: an expanded disclosure APPENDS body rows, so the
                // count must use the same expanded set as the painted frame or
                // the scrollbar/history anchor undercount a disclosure.
                &self.expanded_tools.borrow(),
                Some(0),
                self.tps_enabled(),
                self.diff_view,
                &self.model_catalog,
            ).len()
        }).sum()
    }

    /// First styled-body row owned by the transcript in the last render.
    #[must_use]
    pub fn transcript_first_row(&self) -> usize { self.transcript_first.get() }

    /// Transcript viewport height in rows from the last render.
    #[must_use]
    pub fn transcript_viewport_rows(&self) -> usize { self.transcript_viewport.get() }

    /// Backend message id owning each painted body row of the last styled
    /// render, indexed by frame row. This is the transcript hit-test the
    /// mouse-up handler resolves against to open the message menu with the
    /// exact captured id (`packages/tui/src/routes/session/dialog-message.tsx:13-23`).
    #[must_use]
    pub fn message_owners(&self) -> Vec<Option<String>> {
        self.message_owners.borrow().clone()
    }

    /// Backend message id owning `row`, or `None` when the row belongs to no
    /// message (header, composer, padding) or to an id-less message.
    #[must_use]
    pub fn message_owner_at(&self, row: usize) -> Option<String> {
        self.message_owners.borrow().get(row).cloned().flatten()
    }

    /// TOOL-008: child-session id owning each painted body row of the last
    /// styled render, indexed by frame row. The transcript click resolves the
    /// row to this id and navigates into the child
    /// (`packages/tui/src/routes/session/index.tsx:3291-3324`).
    #[must_use]
    pub fn child_owners(&self) -> Vec<Option<String>> {
        self.child_owners.borrow().clone()
    }

    /// Child-session id owning `row`, or `None` when the row owns no subtask
    /// child (`None` for non-subtask rows and for subtasks whose producer knew
    /// no session id).
    #[must_use]
    pub fn child_owner_at(&self, row: usize) -> Option<String> {
        self.child_owners.borrow().get(row).cloned().flatten()
    }

    /// TOOL-011: stable per-message `ToolState` part index owning each painted
    /// body row of the last styled render, indexed by frame row. The transcript
    /// click resolves an execute row to its part and opens the `DialogExecute`
    /// content viewer (`packages/tui/src/routes/session/index.tsx:3400-3414`).
    #[must_use]
    pub fn tool_owners(&self) -> Vec<Option<usize>> {
        self.tool_owners.borrow().clone()
    }

    /// Stable `ToolState` part index owning `row`, or `None` when the row owns
    /// no execute tool part (every non-execute row, and execute rows whose
    /// producer index was unavailable).
    #[must_use]
    pub fn tool_owner_at(&self, row: usize) -> Option<usize> {
        self.tool_owners.borrow().get(row).copied().flatten()
    }

    /// MSG-001/002: `(group id, kind)` owning each painted header row of the
    /// last styled render, indexed by frame row.
    #[must_use]
    pub fn group_owners(&self) -> Vec<Option<(String, crate::native_message_rows::GroupKind)>> {
        self.group_owners.borrow().clone()
    }

    /// `(group id, kind)` owning `row`, or `None` when the row is not a group
    /// header. A transcript click on a group header toggles its disclosure
    /// (`routes/session/index.tsx:408-426`).
    #[must_use]
    pub fn group_owner_at(&self, row: usize) -> Option<(String, crate::native_message_rows::GroupKind)> {
        self.group_owners.borrow().get(row).cloned().flatten()
    }

    /// TOOL-002: per-row owner `(message id, ToolState part index)` for every
    /// painted NON-execute tool row (header + expanded body) of the last styled
    /// render. `None` for execute rows and for all non-tool rows.
    #[must_use]
    pub fn non_execute_tool_owners(&self) -> Vec<Option<(String, usize)>> {
        self.non_execute_tool_owners.borrow().clone()
    }

    /// TOOL-002: the `(message id, part index)` owner of `row`, or `None` when
    /// the row is not a non-execute tool row.
    #[must_use]
    pub fn non_execute_tool_owner_at(&self, row: usize) -> Option<(String, usize)> {
        self.non_execute_tool_owners.borrow().get(row).cloned().flatten()
    }

    /// TOOL-002: toggle the expanded disclosure of the non-execute tool part
    /// painted at `row`. Returns the new expanded state, or `None` when `row`
    /// is not a non-execute tool row.
    #[must_use]
    pub fn chat_toggle_tool_at(&self, row: usize) -> Option<bool> {
        let (message_id, index) = self.non_execute_tool_owner_at(row)?;
        Some(self.toggle_tool_expanded(&message_id, index))
    }

    /// Toggle the disclosure of the group whose header is painted at `row`,
    /// for the active session. `None` when `row` is neither a group header nor
    /// a TOOL-002 non-execute tool row (those fall back to toggling their own
    /// expanded disclosure body). This single entry point lets the existing
    /// `NativeView::chat_toggle_group_at` wrapper drive both disclosures.
    #[must_use]
    pub fn toggle_group_at(&self, row: usize) -> Option<bool> {
        if let Some((gid, kind)) = self.group_owner_at(row) {
            let session = self.active_session_id.borrow().clone();
            return Some(self.toggle_group(&session, &gid, kind));
        }
        self.chat_toggle_tool_at(row)
    }

    /// TOOL-008: count the painted rows for one message using THIS view's model
    /// catalogue. The real render threads `&self.model_catalog` into
    /// `typed_message_rows_with_prefix_spans_mode`, so scroll-anchor
    /// bookkeeping must thread the same catalogue: a display name can wrap to a
    /// different number of rows than its raw `provider/model` reference, and
    /// counting with `&[]` here would drift the anchor's intra-message offset
    /// away from the painted projection.
    fn catalog_message_rows(
        &self,
        width: usize,
        message: &ChatMessage,
        separator: bool,
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> Vec<StyledChatRow> {
        // TOOL-002: thread the same expanded-disclosure set the painted frame
        // uses, so an open disclosure's body rows are counted by the anchor.
        boxed_message_rows_spans_mode(
            width,
            message,
            separator,
            appearance,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
            crate::markdown_runs::MarkdownMode::Rendered,
            &std::collections::BTreeSet::new(),
            &self.expanded_tools.borrow(),
            Some(0),
            true,
            crate::native_diff_view::DiffViewPreference::Auto,
            &self.model_catalog,
        )
    }

    /// Anchor the last currently visible transcript row to a message and an
    /// intra-message rendered-row offset. The caller supplies the same full
    /// projection that is painted, preserving group-boundary semantics.
    pub fn rendered_anchor(
        &self,
        width: usize,
        messages: &[ChatMessage],
        ids: &[String],
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> Option<RenderedChatAnchor> {
        let mut total = 0usize;
        let mut spans = Vec::with_capacity(messages.len());
        for (index, message) in messages.iter().enumerate() {
            let rows = self.catalog_message_rows(width, message, starts_styled_group(index, messages), appearance).len();
            spans.push((total, rows));
            total = total.saturating_add(rows);
        }
        let target = total.checked_sub(self.scroll.get().saturating_add(1))?;
        spans.iter().enumerate().find_map(|(index, (start, rows))| {
            (target >= *start && target < start.saturating_add(*rows))
                .then_some(RenderedChatAnchor {
                    id: ids.get(index)?.clone(), index, row: target - *start,
                })
        })
    }

    /// Return the tail-relative scroll needed to keep an anchor at the same
    /// screen row after the complete rendered projection changes.
    pub fn scroll_for_anchor(
        &self,
        width: usize,
        messages: &[ChatMessage],
        ids: &[String],
        appearance: &crate::native_box_style::BoxAppearance,
        anchor: &RenderedChatAnchor,
        screen_row_from_bottom: usize,
    ) -> Option<usize> {
        let mut total = 0usize;
        let mut anchor_start = None;
        for (index, message) in messages.iter().enumerate() {
            let rows = self.catalog_message_rows(width, message, starts_styled_group(index, messages), appearance).len();
            if ids.get(index).map(String::as_str) == Some(anchor.id.as_str()) {
                anchor_start = Some((total, rows));
            }
            total = total.saturating_add(rows);
        }
        let (start, rows) = anchor_start?;
        if anchor.row >= rows { return None; }
        // The captured row was the bottom visible transcript row. Locate the
        // same identity in the new projection, then derive its exact
        // tail-relative offset. This handles eviction changing indices and
        // separators changing the preceding row count.
        let absolute = start + anchor.row;
        Some(total.saturating_sub(absolute.saturating_add(1)).saturating_add(screen_row_from_bottom))
    }
}

// ── MSG-007: message action menu ─────────────────────────────────────
//
// Clicking a user message opens the `Message Actions` select
// (`packages/tui/src/routes/session/index.tsx:2414-2430`,
// `packages/tui/src/routes/session/dialog-message.tsx:16-93`). Two upstream
// facts drive this model:
//
//  * the menu captures `props.message.id` when it opens, because "the dialog
//    outlives this row, whose props go stale when a resync drops the message"
//    (`index.tsx:2414-2415`), so every effect addresses the captured id;
//  * its `message()` memo re-reads the *current* message for that same id on
//    every handler (`dialog-message.tsx:23`), so a resync refreshes the
//    snapshot without retargeting the menu.
//
// Selection is a pure request/effect boundary: this view never stages a
// revert, writes the clipboard or forks a session — it reports what the
// caller must do.

/// One option of the upstream "Message Actions" select
/// (`dialog-message.tsx:30-89`), in upstream order and with upstream titles
/// and descriptions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageAction {
    JumpTo,
    Revert,
    Copy,
    Fork,
}

impl MessageAction {
    /// Upstream option order: Jump to, Revert, Copy, Fork
    /// (`dialog-message.tsx:29-90`).
    pub const ALL: [Self; 4] = [Self::JumpTo, Self::Revert, Self::Copy, Self::Fork];

    /// Upstream option title (`dialog-message.tsx:31,37,55,81`).
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::JumpTo => "Jump to",
            Self::Revert => "Revert",
            Self::Copy => "Copy",
            Self::Fork => "Fork",
        }
    }

    /// Upstream option description (`dialog-message.tsx:33,39,57,83`).
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::JumpTo => "view message in session",
            Self::Revert => "undo messages and file changes",
            Self::Copy => "message text to clipboard",
            Self::Fork => "create a new session",
        }
    }
}

/// One caller-visible consequence of choosing a message action. The view
/// performs no IO; each variant is a request the caller executes and then
/// reports back by closing the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageActionEffect {
    /// Dismiss the menu (`dialog.clear()`, `dialog-message.tsx:34,51`).
    CloseMenu,
    /// Scroll the captured message into view, the meaning of the "view
    /// message in session" option (`dialog-message.tsx:31-34`).
    JumpToMessage { message_id: String },
    /// Replace the composer with the reverted user message
    /// (`dialog-message.tsx:42-47`, `prompt/codec.ts:12-28`). Only produced for
    /// a user snapshot.
    RestorePrompt { message_id: String, text: String },
    /// `session.revert.stage({sessionID, messageID})`
    /// (`dialog-message.tsx:48-50`). Produced for every snapshot state: the
    /// handler stages with the captured id even when the memo currently
    /// resolves no message (`dialog-message.tsx:41-49`).
    StageRevert { message_id: String },
    /// `clipboard.write(text)` with the raw message text
    /// (`dialog-message.tsx:61-73`). `truncated` reports that the copy bound
    /// clipped the text. No `CloseMenu` accompanies it: upstream clears the
    /// dialog only after the write resolves (`dialog-message.tsx:72-77`), so
    /// the caller closes the menu on success.
    CopyToClipboard { text: String, truncated: bool },
    /// Open the fork picker for the captured message
    /// (`dialog-message.tsx:87`, `routes/session/dialog-fork.tsx:16-30`).
    ForkSession { message_id: String },
}

/// Result of [`MessageActionMenu::select`]. `effects` is empty when the
/// upstream handler would do nothing (the menu then stays open).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageActionOutcome {
    pub effects: Vec<MessageActionEffect>,
}

impl MessageActionOutcome {
    /// True when the menu should be dismissed as part of this outcome.
    #[must_use]
    pub fn closes_menu(&self) -> bool {
        self.effects.iter().any(|effect| matches!(effect, MessageActionEffect::CloseMenu))
    }
}

/// State of the "Message Actions" select: the captured session/message
/// identity plus the current message snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageActionMenu {
    session_id: Option<String>,
    message_id: Option<String>,
    snapshot: Option<ChatMessage>,
    /// Highlighted option index. `DialogSelect` keeps a selection store seeded
    /// at `0` and moved with Up/Down (`ui/dialog-select.tsx:151,1590-1602`),
    /// which the frame paints as the hovered row.
    selected: usize,
}

impl MessageActionMenu {
    /// Copy bound in bytes. Upstream hands the clipboard an unbounded string;
    /// this view keeps the request bounded so a hostile projection cannot
    /// force an unbounded allocation.
    pub const MAX_COPY_BYTES: usize = 64 * 1024;

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Open the menu for one message. The id pair is captured here and is the
    /// identity every later effect uses, even if the projection drops the
    /// message (`index.tsx:2414-2417`).
    pub fn open(
        &mut self,
        session_id: impl Into<String>,
        message_id: impl Into<String>,
        message: Option<&ChatMessage>,
    ) {
        self.session_id = Some(session_id.into());
        self.message_id = Some(message_id.into());
        self.snapshot = message.cloned();
    }

    /// Close the menu. Upstream also clears on a successful copy
    /// (`dialog-message.tsx:74`), which is the caller's decision because the
    /// clipboard write is IO.
    pub fn close(&mut self) {
        self.session_id = None;
        self.message_id = None;
        self.snapshot = None;
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.message_id.is_some()
    }

    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// The captured message id — never re-derived from the projection.
    #[must_use]
    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    #[must_use]
    pub fn snapshot(&self) -> Option<&ChatMessage> {
        self.snapshot.as_ref()
    }

    /// Refresh the message snapshot after the caller's projection resynced.
    ///
    /// Upstream's `message()` memo re-reads by the captured id
    /// (`dialog-message.tsx:23`), so a resync that drops the message clears
    /// the snapshot while the menu keeps its captured identity. This never
    /// panics and never retargets the menu at a different message.
    pub fn resync(&mut self, messages: &[(String, ChatMessage)]) {
        let Some(id) = self.message_id.as_deref() else {
            return;
        };
        self.snapshot = messages
            .iter()
            .find(|(message_id, _)| message_id == id)
            .map(|(_, message)| message.clone());
    }

    /// Options in upstream order (`dialog-message.tsx:29-90`).
    #[must_use]
    pub const fn options(&self) -> [MessageAction; 4] {
        MessageAction::ALL
    }

    /// Highlighted option index (`DialogSelect` selection store,
    /// `ui/dialog-select.tsx:151`). Always a valid `MessageAction::ALL` index.
    #[must_use]
    pub fn selected_index(&self) -> usize {
        self.selected.min(MessageAction::ALL.len().saturating_sub(1))
    }

    /// Move the highlight, wrapping (`DialogSelect` Up/Down move with wrap,
    /// `ui/dialog-select.tsx:1590-1602`).
    pub fn move_selection(&mut self, forward: bool) {
        let len = MessageAction::ALL.len();
        if len == 0 {
            return;
        }
        let current = self.selected_index();
        self.selected = if forward {
            (current + 1) % len
        } else {
            (current + len - 1) % len
        };
    }

    /// The highlighted option.
    #[must_use]
    pub fn selected_action(&self) -> MessageAction {
        MessageAction::ALL[self.selected_index()]
    }

    /// Resolve the highlighted option against the current snapshot
    /// (`ui/dialog-select.tsx:1690`, the Enter/onSelect path).
    #[must_use]
    pub fn select_selected(&self) -> MessageActionOutcome {
        self.select(self.selected_action())
    }

    /// Menu rows: one row per option, `"  {title}  {description}"`, so the
    /// renderer can show the select without a dialog chrome (`DialogSelect`
    /// renders each option's title and description, `ui/dialog-select.tsx`).
    #[must_use]
    pub fn render_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        if !self.is_open() {
            return Vec::new();
        }
        let selected = self.selected_index();
        MessageAction::ALL
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let marker = if index == selected { ">" } else { " " };
                let row = format!("{marker} {}  {}", action.title(), action.description());
                (truncate_row(&row, width), ChatRowClass::MenuOption)
            })
            .collect()
    }

    /// Resolve one option against the current snapshot.
    ///
    /// * Jump to — upstream only clears the dialog (`dialog-message.tsx:34`);
    ///   the jump itself is reported so the caller can align the message.
    /// * Revert — restore the prompt only for a user snapshot, then always
    ///   stage the revert with the captured id (`dialog-message.tsx:40-52`).    /// * Copy — do nothing when the snapshot is gone (`dialog-message.tsx:60`),
    ///   otherwise copy the raw text; the menu closes only on a successful
    ///   write (`dialog-message.tsx:72-77`).
    /// * Fork — do nothing unless the snapshot is a user message
    ///   (`dialog-message.tsx:85-88`).
    #[must_use]
    pub fn select(&self, action: MessageAction) -> MessageActionOutcome {
        let Some(message_id) = self.message_id.clone() else {
            return MessageActionOutcome::default();
        };
        let mut effects = Vec::new();
        match action {
            MessageAction::JumpTo => {
                effects.push(MessageActionEffect::JumpToMessage { message_id });
                effects.push(MessageActionEffect::CloseMenu);
            }
            MessageAction::Revert => {
                if let Some(message) = self.snapshot.as_ref().filter(|message| message.role == ChatRole::User) {
                    effects.push(MessageActionEffect::RestorePrompt {
                        message_id: message_id.clone(),
                        text: message_copy_text(message),
                    });
                }
                effects.push(MessageActionEffect::StageRevert { message_id });
                effects.push(MessageActionEffect::CloseMenu);
            }
            MessageAction::Copy => {
                let Some(message) = self.snapshot.as_ref() else {
                    return MessageActionOutcome::default();
                };
                let (text, truncated) = bounded_copy(message_copy_text(message));
                effects.push(MessageActionEffect::CopyToClipboard { text, truncated });
            }
            MessageAction::Fork => {
                if !self.snapshot.as_ref().is_some_and(|message| message.role == ChatRole::User) {
                    return MessageActionOutcome::default();
                }
                effects.push(MessageActionEffect::ForkSession { message_id });
                effects.push(MessageActionEffect::CloseMenu);
            }
        }
        MessageActionOutcome { effects }
    }
}

fn chat_part_text(part: &ChatPart) -> Option<&str> {
    match part {
        ChatPart::Text(text) => Some(text),
        _ => None,
    }
}

/// The raw text upstream copies for a message
/// (`dialog-message.tsx:61-71`): a user message's own `text`, an assistant
/// message's `text` parts joined by a newline, and for any other message type
/// its `text` field when it has one, else the empty string. This view splits
/// text into parts, so user/assistant parts are joined the same way and
/// system/tool messages use their first text part.
fn message_copy_text(message: &ChatMessage) -> String {
    match message.role {
        ChatRole::User | ChatRole::Assistant => message
            .parts
            .iter()
            .filter_map(chat_part_text)
            .collect::<Vec<_>>()
            .join("\n"),
        ChatRole::System | ChatRole::Tool | ChatRole::Compaction => {
            message.parts.iter().find_map(chat_part_text).unwrap_or_default().to_owned()
        }
    }
}

/// Bound a raw copy request on a cluster boundary; raw text is not sanitized
/// because upstream hands the clipboard exactly the message string
/// (`dialog-message.tsx:73`).
fn bounded_copy(text: String) -> (String, bool) {
    if text.len() <= MessageActionMenu::MAX_COPY_BYTES {
        return (text, false);
    }
    (
        clip_utf8_prefix_bytes(&text, MessageActionMenu::MAX_COPY_BYTES).to_owned(),
        true,
    )
}

// ── MSG-009: queue dock, pending steer, revert card and notices ──────

/// Delivery state of a message that has not been consumed by the run loop
/// yet. Upstream reads it per user message (`index.tsx:2373`) and uses it for
/// two things: the left-rail color of the pending row
/// (`index.tsx:2382-2384`) and which menu a click opens
/// (`index.tsx:2398-2430`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingDelivery {
    /// `"steer"`: the message steers the running turn.
    Steer,
    /// `"queue"`: the message waits for the next turn.
    Queue,
}

/// One option of the upstream "Pending steer" select
/// (`index.tsx:2401-2414`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingAction {
    MoveToQueue,
    Delete,
}

impl PendingAction {
    /// Upstream option order (`index.tsx:2403-2406`).
    pub const ALL: [Self; 2] = [Self::MoveToQueue, Self::Delete];

    /// Upstream option title (`index.tsx:2404-2405`).
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::MoveToQueue => "Move to queue",
            Self::Delete => "Delete",
        }
    }
}

/// Request produced by the "Pending steer" select. Upstream calls
/// `session.inbox.update({delivery})` for "Move to queue" and
/// `session.inbox.cancel` for "Delete" (`index.tsx:752-758`, `:2408-2416`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSteerEffect {
    MoveToQueue { message_id: String },
    Cancel { message_id: String },
}

/// State of the "Pending steer" select
/// (`index.tsx:2400-2419`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingSteerMenu {
    message_id: Option<String>,
    /// Highlighted option index (`DialogSelect` selection store,
    /// `ui/dialog-select.tsx:151`); always a valid `PendingAction::ALL` index.
    selected: usize,
}

impl PendingSteerMenu {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Open for one pending-steer message. Upstream passes the row's message
    /// id to `mutatePending` (`index.tsx:2408-2409`).
    pub fn open(&mut self, message_id: impl Into<String>) {
        self.message_id = Some(message_id.into());
    }

    pub fn close(&mut self) {
        self.message_id = None;
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.message_id.is_some()
    }

    #[must_use]
    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    /// Options in upstream order (`index.tsx:2403-2406`).
    #[must_use]
    pub const fn options(&self) -> [PendingAction; 2] {
        PendingAction::ALL
    }

    /// One row per option (`ui/dialog-select.tsx` renders title-only options),
    /// with the highlighted row marked (`DialogSelect` hover row).
    #[must_use]
    pub fn render_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        if !self.is_open() {
            return Vec::new();
        }
        let selected = self.selected_index();
        PendingAction::ALL
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let marker = if index == selected { ">" } else { " " };
                (truncate_row(&format!("{marker} {}", action.title()), width), ChatRowClass::MenuOption)
            })
            .collect()
    }

    /// Highlighted option index (`ui/dialog-select.tsx:151`).
    #[must_use]
    pub fn selected_index(&self) -> usize {
        self.selected.min(PendingAction::ALL.len().saturating_sub(1))
    }

    /// Move the highlight with wrap (`ui/dialog-select.tsx:1590-1602`).
    pub fn move_selection(&mut self, forward: bool) {
        let len = PendingAction::ALL.len();
        if len == 0 {
            return;
        }
        let current = self.selected_index();
        self.selected = if forward {
            (current + 1) % len
        } else {
            (current + len - 1) % len
        };
    }

    /// The highlighted option.
    #[must_use]
    pub fn selected_action(&self) -> PendingAction {
        PendingAction::ALL[self.selected_index()]
    }

    /// Resolve the highlighted option (`ui/dialog-select.tsx:1690`).
    #[must_use]
    pub fn select_selected(&self) -> Option<PendingSteerEffect> {
        self.select(self.selected_action())
    }

    /// Resolve one option. The menu must be cleared only after the caller's
    /// mutation succeeds (`index.tsx:2371-2373`), so no effect closes it.
    #[must_use]
    pub fn select(&self, action: PendingAction) -> Option<PendingSteerEffect> {
        let message_id = self.message_id.clone()?;
        Some(match action {
            PendingAction::MoveToQueue => PendingSteerEffect::MoveToQueue { message_id },
            PendingAction::Delete => PendingSteerEffect::Cancel { message_id },
        })
    }
}

/// Which menu a click on a message opens. Upstream opens "Pending steer" when
/// the message's delivery is `"steer"` (`index.tsx:2398-2418`) and the
/// "Message Actions" menu otherwise (`index.tsx:2414-2430`, including a
/// `"queue"` delivery).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionMessageMenu {
    Actions(MessageActionMenu),
    PendingSteer(PendingSteerMenu),
}

impl SessionMessageMenu {
    /// Refresh the captured message snapshot of an open action menu after the
    /// caller's projection resynced (`dialog-message.tsx:23`). Pending-steer
    /// menus carry no message snapshot, so they are a no-op.
    ///
    /// The refresh is scoped to the captured session: upstream keys the memo
    /// by both `props.sessionID` and `props.messageID`
    /// (`dialog-message.tsx:23`), so a live-session switch must never refresh
    /// the snapshot from a different session whose message id happens to
    /// collide.
    pub fn resync(&mut self, session_id: &str, messages: &[(String, ChatMessage)]) {
        if let SessionMessageMenu::Actions(actions) = self {
            if actions.session_id() == Some(session_id) {
                actions.resync(messages);
            }
        }
    }
}

/// Build the menu upstream would open for this message click.
#[must_use]
pub fn menu_for_message(
    delivery: Option<PendingDelivery>,
    session_id: &str,
    message_id: &str,
    message: Option<&ChatMessage>,
) -> SessionMessageMenu {
    if delivery == Some(PendingDelivery::Steer) {
        let mut menu = PendingSteerMenu::new();
        menu.open(message_id);
        SessionMessageMenu::PendingSteer(menu)
    } else {
        let mut menu = MessageActionMenu::new();
        menu.open(session_id, message_id, message);
        SessionMessageMenu::Actions(menu)
    }
}

/// One prompt waiting in the run queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub id: String,
    pub text: String,
}

/// The queued-prompt dock shown above the composer
/// (`index.tsx:2485-2513`): a `┃` rail over `Theme.background.raised.base`,
/// one padding row above and below, two cells of left padding and one of
/// right padding, and one blank row of bottom margin. It is only shown when
/// the composer is closed, the session is not disabled and at least one
/// prompt is queued (`index.tsx:1591-1592`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueDock {
    prompts: Vec<QueuedPrompt>,
}

impl QueueDock {
    /// Bound on displayed queued prompts.
    pub const MAX_PROMPTS: usize = 128;

    #[must_use]
    pub fn new(prompts: impl IntoIterator<Item = QueuedPrompt>) -> Self {
        let mut dock = Self::default();
        for prompt in prompts {
            dock.push(prompt);
        }
        dock
    }

    pub fn push(&mut self, prompt: QueuedPrompt) {
        if self.prompts.len() < Self::MAX_PROMPTS {
            self.prompts.push(prompt);
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.prompts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.prompts.is_empty()
    }

    #[must_use]
    pub fn prompts(&self) -> &[QueuedPrompt] {
        &self.prompts
    }

    /// `"{n} queued"`, with `" · {next}"` when the head prompt has text. The
    /// head prompt is flattened the way upstream flattens it
    /// (`index.tsx:2487`, `:2508-2511`): newlines become spaces.
    #[must_use]
    pub fn summary(&self) -> Option<String> {
        let head = self.prompts.first()?;
        let next = bounded_label(&head.text);
        let mut summary = format!("{} queued", self.prompts.len());
        if !next.is_empty() {
            summary.push_str(" · ");
            summary.push_str(&next);
        }
        Some(summary)
    }

    /// Dock rows, including the trailing margin row. Empty when nothing is
    /// queued (`index.tsx:1591`).
    #[must_use]
    pub fn render_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        let Some(summary) = self.summary() else {
            return Vec::new();
        };
        let rail = USER_RAIL.to_string();
        vec![
            (rail.clone(), ChatRowClass::QueueDock),
            (
                truncate_row(&format!("{USER_RAIL}  {summary}"), width),
                ChatRowClass::QueueDock,
            ),
            (rail, ChatRowClass::QueueDock),
            (String::new(), ChatRowClass::Separator),
        ]
    }
}

/// Status of one file in the revert card. Upstream maps it to a one-letter
/// label (`component/dialog-workspace-file-changes.tsx:23-28`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevertFileStatus {
    Added,
    Modified,
    Deleted,
}

impl RevertFileStatus {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
        }
    }
}

/// One file changed by the reverted messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertFileChange {
    pub file: String,
    pub status: RevertFileStatus,
    pub additions: usize,
    pub deletions: usize,
}

/// The revert card (`index.tsx:2254-2324`): `┃` rail over
/// `Theme.background.raised.base`, one row of top margin, one padding row
/// above and below, `"{n} message(s) reverted"`, an optional file block with
/// its own padding row above and below, and the redo hint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevertCard {
    pub count: usize,
    pub files: Vec<RevertFileChange>,
    /// Caller-supplied binding label for the redo shortcut, rendered before
    /// `"or /redo to restore"` (`index.tsx:2320-2322`).
    pub redo_key: String,
}

impl RevertCard {
    /// Bound on displayed files.
    pub const MAX_FILES: usize = 128;

    #[must_use]
    pub fn new(count: usize, files: impl IntoIterator<Item = RevertFileChange>) -> Self {
        let mut card = Self { count, files: Vec::new(), redo_key: String::new() };
        for file in files {
            if card.files.len() < Self::MAX_FILES {
                card.files.push(file);
            }
        }
        card
    }

    /// Card rows, including the leading margin row and trailing padding row.
    #[must_use]
    pub fn render_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        let rail = USER_RAIL.to_string();
        let mut rows = Vec::with_capacity(8 + self.files.len());
        rows.push((String::new(), ChatRowClass::Blank));
        rows.push((rail.clone(), ChatRowClass::RevertCard));
        rows.push((
            truncate_row(
                &format!(
                    "{USER_RAIL}  {} message{} reverted",
                    self.count,
                    plural(self.count)
                ),
                width,
            ),
            ChatRowClass::RevertCard,
        ));
        if !self.files.is_empty() {
            rows.push((rail.clone(), ChatRowClass::RevertCard));
            for file in &self.files {
                rows.push((truncate_row(&self.file_row(file, width), width), ChatRowClass::RevertCard));
            }
            rows.push((rail.clone(), ChatRowClass::RevertCard));
        }
        let hint = format!("{USER_RAIL}  {}or /redo to restore", redo_label(&self.redo_key));
        rows.push((truncate_row(&hint, width), ChatRowClass::RevertCard));
        rows.push((rail, ChatRowClass::RevertCard));
        rows
    }

    /// `"{A|M|D} {path} {+n} {-n}"` with the path capped at the upstream
    /// `ctx.width - 5 - additions width - deletions width` budget
    /// (`index.tsx:2303-2319`).
    fn file_row(&self, file: &RevertFileChange, width: usize) -> String {
        let additions = if file.additions > 0 { format!("+{}", file.additions) } else { String::new() };
        let deletions = if file.deletions > 0 { format!("-{}", file.deletions) } else { String::new() };
        let add_cells = if additions.is_empty() { 0 } else { row_cells(&additions) + 1 };
        let del_cells = if deletions.is_empty() { 0 } else { row_cells(&deletions) + 1 };
        let mut path = bounded_label(&file.file);
        if width > 0 {
            let max = width.saturating_sub(5 + add_cells + del_cells).max(2);
            if row_cells(&path) > max {
                path = truncate_width(&path, max);
            }
        }
        let mut row = format!("{USER_RAIL}  {} {path}", file.status.label());
        if !additions.is_empty() {
            row.push(' ');
            row.push_str(&additions);
        }
        if !deletions.is_empty() {
            row.push(' ');
            row.push_str(&deletions);
        }
        row
    }
}

/// `"{key} "` when the caller supplied a redo binding, else `""` so the hint
/// reads `/redo to restore`. Upstream renders the binding then the literal
/// text (`index.tsx:2320-2322`).
fn redo_label(redo_key: &str) -> String {
    let key = bounded_label(redo_key);
    if key.is_empty() {
        String::new()
    } else {
        format!("{key} ")
    }
}

/// A fully-qualified model reference, matching upstream's
/// `{providerID, id, variant}` triple (`util/model.ts:1-9`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRef {
    pub provider_id: String,
    pub id: String,
    pub variant: Option<String>,
}

impl ModelRef {
    #[must_use]
    pub fn new(provider_id: impl Into<String>, id: impl Into<String>) -> Self {
        Self { provider_id: provider_id.into(), id: id.into(), variant: None }
    }

    #[must_use]
    pub fn with_variant(mut self, variant: impl Into<String>) -> Self {
        self.variant = Some(variant.into());
        self
    }

    /// `provider/id[/variant]` (`util/model.ts:7-9`).
    #[must_use]
    pub fn format_ref(&self) -> String {
        let mut parts = vec![self.provider_id.clone(), self.id.clone()];
        if let Some(variant) = self.variant.as_deref().filter(|variant| !variant.is_empty()) {
            parts.push(variant.to_owned());
        }
        parts.join("/")
    }
}

/// Upstream's model-switch label (`util/model.ts:11-25`):
///
/// * the same provider and id as the previous model switches *variant*;
/// * a known display name switches to that name, with `" (variant)"` appended
///   when a non-default variant is set;
/// * otherwise the label falls back to the raw `provider/id[/variant]` ref.
#[must_use]
pub fn model_switch_label(
    model: &ModelRef,
    previous: Option<&ModelRef>,
    display_name: Option<&str>,
) -> String {
    if previous.is_some_and(|previous| {
        previous.provider_id == model.provider_id && previous.id == model.id
    }) {
        return format!(
            "Switched variant to {}",
            model.variant.as_deref().unwrap_or("default")
        );
    }
    let Some(display) = display_name.map(bounded_label).filter(|name| !name.is_empty()) else {
        return format!("Switched model to {}", model.format_ref());
    };
    let variant = model
        .variant
        .as_deref()
        .filter(|variant| !variant.is_empty() && *variant != "default")
        .map(|variant| format!(" ({variant})"))
        .unwrap_or_default();
    format!("Switched model to {display}{variant}")
}

/// A session-timeline notice other than a child completion.
///
/// * `LocationSwitched` — `"↳ Moved to {directory}"`, three cells of left
///   padding, the marker muted and the directory in
///   `Theme.text.feedback.info.base` (`index.tsx:2077-2087`);
/// * `AgentSwitched` — `"Switched agent [from {Previous}] to {Agent}"` with
///   both names title-cased, muted (`index.tsx:2088-2101`);
/// * `ModelSwitched` — [`model_switch_label`], muted
///   (`index.tsx:2092-2094`);
/// * `CompactionQueued` — a `◇ Compaction queued` label between
///   `Theme.border.base` rules (`index.tsx:2239-2252`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptNotice {
    LocationSwitched { directory: String },
    AgentSwitched { agent: String, previous: Option<String> },
    ModelSwitched {
        model: ModelRef,
        previous: Option<ModelRef>,
        display_name: Option<String>,
    },
    CompactionQueued,
}

impl TranscriptNotice {
    /// The notice's own label, without the row's left padding.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::LocationSwitched { directory } => {
                format!("↳ Moved to {}", bounded_label(directory))
            }
            Self::AgentSwitched { agent, previous } => {
                let raw = bounded_label(agent);
                let agent = titlecase(&raw);
                // Upstream compares the raw names before title-casing them
                // (`index.tsx:2088-2091`).
                match previous.as_deref().map(bounded_label).filter(|previous| !previous.is_empty()) {
                    Some(previous) if previous != raw => {
                        format!("Switched agent from {} to {agent}", titlecase(&previous))
                    }
                    _ => format!("Switched agent to {agent}"),
                }
            }
            Self::ModelSwitched { model, previous, display_name } => {
                model_switch_label(model, previous.as_ref(), display_name.as_deref())
            }
            Self::CompactionQueued => String::new(),
        }
    }

    /// One transcript row. Compaction notices are a full-width divider; every
    /// other notice is indented three cells (`index.tsx:2078`, `:2097`).
    #[must_use]
    pub fn row(&self, width: usize) -> (String, ChatRowClass) {
        match self {
            Self::CompactionQueued => (compaction_queued_row(width), ChatRowClass::CompactionQueued),
            Self::LocationSwitched { .. } => (
                truncate_row(&format!("   {}", self.label()), width),
                ChatRowClass::NoticeInfo,
            ),
            Self::AgentSwitched { .. } | Self::ModelSwitched { .. } => (
                truncate_row(&format!("   {}", self.label()), width),
                ChatRowClass::SwitchNotice,
            ),
        }
    }

    #[must_use]
    pub fn render_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        vec![self.row(width)]
    }
}

/// `─ ◇ Compaction queued ─` with the label centred in a full-width row
/// (`index.tsx:2239-2252`). The label block is two cells of outer gap, two
/// cells of padding, the glyph, one gap and the text: 23 cells.
fn compaction_queued_row(width: usize) -> String {
    const LABEL: &str = "  ◇ Compaction queued  ";
    const LABEL_CELLS: usize = 23;
    if width == 0 {
        return LABEL.to_owned();
    }
    if width <= LABEL_CELLS {
        return truncate_row(LABEL, width);
    }
    let remaining = width - LABEL_CELLS;
    let left = remaining / 2;
    let right = remaining - left;
    format!("{}{LABEL}{}", "─".repeat(left), "─".repeat(right))
}

/// Lifecycle state of a synthetic child (subagent or shell) completion
/// notice (`index.tsx:2108-2155`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChildCompletionState {
    Completed,
    Error,
    Cancelled,
    /// Any other upstream `state` string; an empty string renders `finished`
    /// (`index.tsx:2122-2125`).
    Other(String),
}

impl ChildCompletionState {
    /// `completed → finished`, `error → failed`, otherwise the raw state
    /// (`index.tsx:2122-2125`).
    #[must_use]
    pub fn status(&self) -> String {
        match self {
            Self::Completed => "finished".to_owned(),
            Self::Error => "failed".to_owned(),
            Self::Cancelled => "cancelled".to_owned(),
            Self::Other(state) if state.is_empty() => "finished".to_owned(),
            Self::Other(state) => state.clone(),
        }
    }

    #[must_use]
    pub fn from_state(state: Option<&str>) -> Self {
        match state {
            Some("completed") => Self::Completed,
            Some("error") => Self::Error,
            Some("cancelled") => Self::Cancelled,
            other => Self::Other(other.unwrap_or_default().to_owned()),
        }
    }
}

/// Source of a synthetic completion notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildCompletionSource {
    Subagent,
    Shell,
}

/// A synthetic child-completion notice
/// (`index.tsx:2108-2155`):
///
/// * heading `"↳"` when completed, `"!"` otherwise, then the title-cased
///   agent (or `Subagent`) / `Shell`, then the status;
/// * one muted suffix `" · {description}"` truncated to
///   `width - 3 - heading`; shell descriptions collapse whitespace, subagent
///   descriptions are kept as written;
/// * three cells of left margin;
/// * error rows use `Theme.text.feedback.error.base`, cancelled rows
///   `Theme.text.feedback.warning.base`, everything else
///   `Theme.text.feedback.info.base` (`index.tsx:2128-2133`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildCompletionNotice {
    pub source: ChildCompletionSource,
    pub agent: Option<String>,
    pub state: ChildCompletionState,
    pub description: String,
    /// Subagent child session id; upstream navigates to it on click
    /// (`index.tsx:2134-2153`).
    pub child_id: Option<String>,
}

impl ChildCompletionNotice {
    /// `"Shell"` for shell completions, otherwise the title-cased agent or
    /// `"Subagent"` (`index.tsx:2112-2114`).
    #[must_use]
    pub fn actor(&self) -> String {
        match self.source {
            ChildCompletionSource::Shell => "Shell".to_owned(),
            ChildCompletionSource::Subagent => {
                titlecase(&bounded_label(self.agent.as_deref().unwrap_or("Subagent")))
            }
        }
    }

    /// `"↳ {actor} {status}"`, or `"! {actor} {status}"` when not completed
    /// (`index.tsx:2126`).
    #[must_use]
    pub fn heading(&self) -> String {
        let icon = if self.state == ChildCompletionState::Completed { "↳" } else { "!" };
        format!("{icon} {} {}", self.actor(), self.state.status())
    }

    /// The notice row. `width == 0` disables truncation like every other row
    /// helper in this module.
    #[must_use]
    pub fn row(&self, width: usize) -> (String, ChatRowClass) {
        let raw = clip_utf8_prefix_bytes(&self.description, MAX_INPUT_ROW_BYTES);
        let description = match self.source {
            ChildCompletionSource::Shell => raw.split_whitespace().collect::<Vec<_>>().join(" "),
            ChildCompletionSource::Subagent => sanitize_inline(raw),
        };
        let heading = self.heading();
        let budget = if width == 0 {
            usize::MAX
        } else {
            width.saturating_sub(3).saturating_sub(row_cells(&heading))
        };
        let suffix = if description.is_empty() {
            String::new()
        } else {
            truncate_width(&format!(" · {description}"), budget)
        };
        let class = match self.state {
            ChildCompletionState::Error => ChatRowClass::NoticeError,
            ChildCompletionState::Cancelled => ChatRowClass::NoticeWarning,
            _ => ChatRowClass::NoticeInfo,
        };
        (truncate_row(&format!("   {heading}{suffix}"), width), class)
    }
}

/// Bound on notices kept by [`TranscriptSurfaces`].
pub const MAX_SURFACE_NOTICES: usize = 64;

/// The non-message transcript surfaces MSG-009 covers: the revert card, child
/// completion notices, switch notices and the queue dock.
///
/// Upstream interleaves these with the message list (the revert card follows
/// the reverted rows, `index.tsx:2254-2324`; notices are session messages;
/// the dock sits above the composer, `index.tsx:1591-1592`). This aggregate
/// exposes each surface separately so the caller can place them, and
/// [`Self::render_rows`] returns them in screen order (revert card, child
/// notices, notices, queue dock) bounded by [`MAX_VIEW_ROWS`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscriptSurfaces {
    pub notices: Vec<TranscriptNotice>,
    pub child_notices: Vec<ChildCompletionNotice>,
    pub queue: QueueDock,
    pub revert: Option<RevertCard>,
}

impl TranscriptSurfaces {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_notice(&mut self, notice: TranscriptNotice) {
        if self.notices.len() < MAX_SURFACE_NOTICES {
            self.notices.push(notice);
        }
    }

    pub fn push_child_notice(&mut self, notice: ChildCompletionNotice) {
        if self.child_notices.len() < MAX_SURFACE_NOTICES {
            self.child_notices.push(notice);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notices.is_empty()
            && self.child_notices.is_empty()
            && self.queue.is_empty()
            && self.revert.is_none()
    }

    /// Every surface row in screen order, bounded by [`MAX_VIEW_ROWS`].
    #[must_use]
    pub fn render_rows(&self, width: usize) -> Vec<(String, ChatRowClass)> {
        let mut rows = Vec::new();
        if let Some(card) = &self.revert {
            rows.extend(card.render_rows(width));
        }
        for notice in &self.child_notices {
            rows.push(notice.row(width));
        }
        for notice in &self.notices {
            rows.push(notice.row(width));
        }
        rows.extend(self.queue.render_rows(width));
        rows.truncate(MAX_VIEW_ROWS);
        rows
    }
}

/// Upstream `Locale.titlecase` (`util/locale.ts:3-5`): uppercase every word
/// character that starts a run, where a word character is ASCII alphanumeric
/// or `_`.
fn titlecase(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut boundary = true;
    for ch in text.chars() {
        let word = ch.is_ascii_alphanumeric() || ch == '_';
        if boundary && word {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
        boundary = !word;
    }
    out
}

/// Upstream `Locale.truncateWidth` (`util/locale.ts:77-82`): empty at zero
/// width, `…` at one cell, otherwise a cell-exact prefix plus `…`.
fn truncate_width(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if row_cells(text) <= width {
        return text.to_owned();
    }
    if width == 1 {
        return "…".to_owned();
    }
    let mut out = String::new();
    crate::native_view_layout::visit_unpadded_cells(text, width - 1, |glyph, _| out.push_str(glyph));
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FFI-09 live parity: the live wheel delta engine retains fractional
    /// cells until a whole cell accumulates — the exact `ffi09_wheel_retains_
    /// fractional_delta` bridge expectation, asserted on the live controller.
    #[test]
    fn ffi09_live_wheel_retains_fractional_delta() {
        let mut scroll = LiveScrollController::new();
        scroll.inner.accel = opencode_rk_opentui_bridge::scroll::Acceleration {
            step: 1.0,
            max: 1.0,
        };
        scroll.inner.scroll_to_y(scroll.inner.max_offset_y() / 2);
        scroll.idle();
        assert_eq!(scroll.wheel(0.4, 0.0, false).1, 0);
        assert_eq!(scroll.wheel(0.4, 0.0, false).1, 0);
        assert_eq!(scroll.wheel(0.4, 0.0, false).1, 1);
        scroll.idle();
        assert_eq!(scroll.wheel(-0.6, 0.0, false).1, 0);
        assert_eq!(scroll.wheel(-0.6, 0.0, false).1, -1);
    }

    /// FFI-09 live parity: acceleration builds on a burst, is hard-capped, and
    /// `idle` resets it — the `ffi09_wheel_acceleration_is_capped` expectation.
    #[test]
    fn ffi09_live_wheel_acceleration_is_capped() {
        let mut scroll = LiveScrollController::new();
        scroll.inner.scroll_to_y(scroll.inner.max_offset_y() / 2);
        scroll.idle();
        let first = scroll.wheel(1.0, 0.0, false).1;
        let second = scroll.wheel(1.0, 0.0, false).1;
        let third = scroll.wheel(1.0, 0.0, false).1;
        assert_eq!(first, 1, "first event is unaccelerated");
        assert!(second > first, "acceleration applies on a burst");
        assert!(third >= second);
        for _ in 0..40 {
            let moved = scroll.wheel(1.0, 0.0, false).1;
            assert!(
                moved <= opencode_rk_opentui_bridge::scroll::ACCEL_MAX as i32,
                "moved {moved} exceeds cap"
            );
        }
        scroll.idle();
        assert_eq!(scroll.wheel(1.0, 0.0, false).1, 1, "idle resets the factor");
    }

    /// FFI-09 live parity: shift swaps the wheel axis — the
    /// `ffi09_shift_wheel_swaps_axis` expectation.
    #[test]
    fn ffi09_live_shift_wheel_swaps_axis() {
        let mut scroll = LiveScrollController::new();
        scroll.inner.accel = opencode_rk_opentui_bridge::scroll::Acceleration {
            step: 1.0,
            max: 1.0,
        };
        scroll.inner.scroll_to_y(scroll.inner.max_offset_y() / 2);
        scroll.inner.scroll_to_x(scroll.inner.max_offset_x() / 2);
        scroll.idle();
        assert_eq!(scroll.wheel(2.0, 0.0, false), (0, 2), "plain wheel moves rows");
        let before_y = scroll.inner.offset().1;
        assert_eq!(scroll.wheel(3.0, 0.0, true), (3, 0), "shift moves columns");
        assert_eq!(scroll.inner.offset().1, before_y, "shift leaves the row offset alone");
    }

    /// FFI-09 live parity: drag autoscroll is time-based and bounded — the
    /// `ffi09_autoscroll_is_time_based_and_bounded` expectation.
    #[test]
    fn ffi09_live_autoscroll_is_time_based_and_bounded() {
        let cap = opencode_rk_opentui_bridge::scroll::AUTOSCROLL_MAX_STEP;
        let mut scroll = LiveScrollController::new();
        scroll.inner.scroll_to_y(scroll.inner.max_offset_y() / 2);
        assert_eq!(scroll.autoscroll(10, 1), 0);
        let before = scroll.inner.offset().1;
        assert_eq!(scroll.autoscroll(500, 1), cap);
        assert_eq!(scroll.inner.offset().1, before + cap);
        assert_eq!(scroll.autoscroll(100, -1), 2);
        assert_eq!(scroll.autoscroll(100, 0), 0);
    }

    /// FFI-09 live parity: non-finite wheel deltas are ignored — the
    /// `ffi09_wheel_ignores_non_finite_deltas` expectation.
    #[test]
    fn ffi09_live_wheel_ignores_non_finite_deltas() {
        let mut scroll = LiveScrollController::new();
        let before = scroll.inner.offset();
        assert_eq!(scroll.wheel(f32::NAN, 0.0, false).1, 0);
        assert_eq!(scroll.wheel(f32::INFINITY, 0.0, false).1, 0);
        assert_eq!(scroll.inner.offset(), before);
    }

    /// The live wheel seam maps the model's signed row delta onto the
    /// tail-relative view: positive (down) -> scroll_down, negative (up) ->
    /// scroll_up; shift only swaps the model's axis.
    #[test]
    fn ffi09_live_wheel_steps_map_to_tail_relative_scroll() {
        let mut scroll = LiveScrollController::new();
        scroll.idle();
        assert_eq!(scroll.wheel_scroll_steps(1.0, 0.0, false), (0, 1));
        scroll.idle();
        assert_eq!(scroll.wheel_scroll_steps(-1.0, 0.0, false), (1, 0));
        scroll.idle();
        // Shift swaps the vertical tick onto the (dropped) horizontal axis.
        assert_eq!(scroll.wheel_scroll_steps(1.0, 0.0, true), (0, 0));
    }

    #[test]
    fn msg002_live_disclosure_collapses_and_expands_and_persists_per_session() {
        let view = ChatView::new();
        assert!(view.toggle_group("s1", "exploration:m1", crate::native_message_rows::GroupKind::Exploration));
        assert!(!view.toggle_group("s1", "exploration:m1", crate::native_message_rows::GroupKind::Exploration));
        assert!(view.disclosure.borrow().group_expanded("s1", "exploration:m1", crate::native_message_rows::Verbosity::Medium, crate::native_message_rows::GroupKind::Exploration) == false);
        assert!(!view.disclosure.borrow().group_expanded("s2", "exploration:m1", crate::native_message_rows::Verbosity::Medium, crate::native_message_rows::GroupKind::Exploration));
    }

    #[test]
    fn msg001_live_grouping_emits_one_header_per_group_in_tree_order() {
        let mut msg = ChatMessage::text(ChatRole::Assistant, "done");
        msg.message_id = Some("m1".into());
        msg.parts = vec![ChatPart::ToolCall { name: "read".into(), id: "c1".into() }, ChatPart::ToolResult { name: "read".into(), output: "ok".into(), is_error: false }, ChatPart::Text("done".into())];
        let view = ChatView::new();
        let rows = view.render_typed_classified(80, 30, "ws", &[msg], "", false);
        let headers: Vec<_> = rows.iter().filter(|row| row.1 == ChatRowClass::Header && row.0.contains("exploration")).collect();
        assert_eq!(headers.len(), 1);
    }

    #[test]
    fn msg001_live_styled_path_emits_group_header_with_owner() {
        // MSG-001 on the LIVE styled path (`render_styled` -> `render_styled_mode`),
        // not the test-only typed fallback.
        let mut msg = ChatMessage::text(ChatRole::Assistant, "done");
        msg.message_id = Some("m1".into());
        msg.parts = vec![
            ChatPart::ToolCall { name: "read".into(), id: "c1".into() },
            ChatPart::ToolResult { name: "read".into(), output: "ok".into(), is_error: false },
            ChatPart::Text("done".into()),
        ];
        let view = ChatView::new();
        let appearance = crate::native_box_style::BoxAppearance::default();
        let rows = view.render_styled(80, 30, "ws", &[msg], "", false, &appearance);
        let header_rows: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.1 == ChatRowClass::Header && row.0.contains("exploration"))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(header_rows.len(), 1, "one exploration header on the live styled path");
        let owners = view.group_owners();
        assert!(
            owners.get(header_rows[0]).and_then(Option::as_ref).is_some(),
            "the live header row carries a group owner for the click seam"
        );
        assert_eq!(owners.len(), rows.len(), "one owner slot per frame row");
    }

    #[test]
    fn msg003_live_pending_row_survives_collapsed_group() {
        // MSG-003 on the live path: a permission-pending tool row stays visible
        // while its group is collapsed; its clean sibling is hidden.
        let mut clean = ChatMessage::text(ChatRole::Assistant, "");
        clean.message_id = Some("m1".into());
        clean.parts = vec![
            ChatPart::ToolCall { name: "read".into(), id: "c1".into() },
            ChatPart::ToolResult { name: "read".into(), output: "clean-sibling".into(), is_error: false },
        ];
        let mut pending = ChatMessage::text(ChatRole::Assistant, "");
        pending.message_id = Some("m2".into());
        pending.parts = vec![ChatPart::ToolCall { name: "grep".into(), id: "c2".into() }];
        let mut view = ChatView::new();
        view.set_pending_permission_calls(&["c2".to_owned()]);
        let appearance = crate::native_box_style::BoxAppearance::default();
        // Default medium disclosure for an exploration group is collapsed.
        let collapsed = view.render_styled(80, 40, "ws", &[clean.clone(), pending.clone()], "", false, &appearance);
        assert!(
            collapsed.iter().any(|row| row.0.contains("Searching content")),
            "the permission-pending tool row survives collapse: {collapsed:?}"
        );
        assert!(
            !collapsed.iter().any(|row| row.0.contains("clean-sibling")),
            "the clean sibling is hidden while collapsed: {collapsed:?}"
        );
        // Expanding the group restores the clean sibling.
        let (gid, kind) = view
            .group_owners()
            .into_iter()
            .flatten()
            .next()
            .expect("live render emits a group header owner");
        view.toggle_group("live", &gid, kind);
        let expanded = view.render_styled(80, 40, "ws", &[clean, pending], "", false, &appearance);
        assert!(
            expanded.iter().any(|row| row.0.contains("clean-sibling")),
            "expanding the group restores the clean sibling: {expanded:?}"
        );
    }

    #[test]
    fn msg003_idless_pending_call_marks_only_latest_carrier() {
        let tool = |name: &str| ChatPart::ToolState {
            name: name.to_owned(),
            id: "c9".to_owned(),
            status: "running".to_owned(),
            args: String::new(),
            output: String::new(),
            is_error: false,
            metadata: String::new(),
        };
        let older = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![tool("older")],
            ..ChatMessage::text(ChatRole::Assistant, "")
        };
        let latest = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![tool("latest")],
            ..ChatMessage::text(ChatRole::Assistant, "")
        };
        let mut view = ChatView::new();
        view.set_pending_permission_calls(&["c9".to_owned()]);
        let rows = view.render_typed_classified(80, 20, "ws", &[older, latest], "", false);
        assert_eq!(
            rows.iter()
                .filter(|(_, class)| *class == ChatRowClass::ToolPermission)
                .count(),
            1,
            "only the latest id-less carrier receives the pending warning: {rows:?}"
        );
    }

    #[test]
    fn msg003_stable_pending_call_keeps_latest_message_attribution() {
        let mut older = ChatMessage::text(ChatRole::Assistant, "");
        older.message_id = Some("m1".to_owned());
        older.parts = vec![ChatPart::ToolState {
            name: "older".to_owned(),
            id: "c9".to_owned(),
            status: "running".to_owned(),
            args: String::new(),
            output: String::new(),
            is_error: false,
            metadata: String::new(),
        }, ChatPart::Text("older".to_owned())];
        let mut latest = ChatMessage::text(ChatRole::Assistant, "");
        latest.message_id = Some("m2".to_owned());
        latest.parts = vec![ChatPart::ToolState {
            name: "latest".to_owned(),
            id: "c9".to_owned(),
            status: "running".to_owned(),
            args: String::new(),
            output: String::new(),
            is_error: false,
            metadata: String::new(),
        }, ChatPart::Text("latest".to_owned())];
        let mut view = ChatView::new();
        view.set_pending_permission_calls(&["c9".to_owned()]);
        let messages = vec![older, latest];
        assert_eq!(
            view.pending_calls_for_message(&messages, 0),
            std::collections::BTreeSet::new(),
            "older stable carrier is not attributed the pending warning"
        );
        assert_eq!(
            view.pending_calls_for_message(&messages, 1),
            ["c9".to_owned()].into_iter().collect(),
            "latest stable carrier receives the pending warning"
        );
    }

    #[test]
    fn msg003_idless_tool_call_pending_warning_reaches_typed_and_styled_paths() {
        let mut message = ChatMessage::text(ChatRole::Assistant, "");
        message.parts = vec![ChatPart::ToolCall {
            name: "write".to_owned(),
            id: "c9".to_owned(),
        }];
        let messages = vec![message];
        let mut view = ChatView::new();
        view.set_pending_permission_calls(&["c9".to_owned()]);
        let typed = view.render_typed_classified(80, 20, "ws", &messages, "", false);
        assert!(
            typed.iter().any(|(_, class)| *class == ChatRowClass::ToolPermission),
            "typed ToolCall pending warning: {typed:?}"
        );
        let appearance = crate::native_box_style::BoxAppearance::default();
        let styled = view.render_styled(80, 20, "ws", &messages, "", false, &appearance);
        assert!(
            styled.iter().any(|(_, class, _)| *class == ChatRowClass::ToolPermission),
            "styled ToolCall pending warning: {styled:?}"
        );

        view.set_pending_permission_calls(&["other".to_owned()]);
        let ordinary = view.render_typed_classified(80, 20, "ws", &messages, "", false);
        assert!(
            !ordinary.iter().any(|(_, class)| *class == ChatRowClass::ToolPermission),
            "unrelated ToolCall ID remains ordinary: {ordinary:?}"
        );
    }

    #[test]
    fn msg003_legacy_tool_call_is_static_across_spin_frames_and_pending_is_color_only() {
        let mut message = ChatMessage::text(ChatRole::Assistant, "");
        message.parts = vec![ChatPart::ToolCall {
            name: "write".to_owned(),
            id: "c9".to_owned(),
        }];
        let messages = vec![message];
        let appearance = crate::native_box_style::BoxAppearance::default();
        let frames = [None, Some(0), Some(1), Some(u64::MAX)];
        let mut view = ChatView::new();
        let mut typed_ordinary = None;
        let mut styled_ordinary = None;
        for frame in frames {
            view.set_spin_frame(frame);
            let typed = view.render_typed_classified(80, 20, "ws", &messages, "", false);
            let styled = view.render_styled(80, 20, "ws", &messages, "", false, &appearance);
            let typed_tool: Vec<_> = typed
                .iter()
                .filter(|(_, class)| matches!(class, ChatRowClass::ToolCall | ChatRowClass::ToolPermission))
                .cloned()
                .collect();
            let styled_tool: Vec<_> = styled
                .iter()
                .filter(|(_, class, _)| matches!(class, ChatRowClass::ToolCall | ChatRowClass::ToolPermission))
                .map(|(row, class, _)| (row.clone(), *class))
                .collect();
            if let Some(previous) = &typed_ordinary {
                assert_eq!(&typed_tool, previous, "legacy ToolCall typed text is spin-invariant");
            } else {
                typed_ordinary = Some(typed_tool);
            }
            if let Some(previous) = &styled_ordinary {
                assert_eq!(&styled_tool, previous, "legacy ToolCall styled text is spin-invariant");
            } else {
                styled_ordinary = Some(styled_tool);
            }
        }
        view.set_pending_permission_calls(&["c9".to_owned()]);
        view.set_spin_frame(Some(1));
        let typed_pending = view.render_typed_classified(80, 20, "ws", &messages, "", false);
        let styled_pending = view.render_styled(80, 20, "ws", &messages, "", false, &appearance);
        let typed_pending_tool: Vec<_> = typed_pending
            .iter()
            .filter(|(_, class)| matches!(class, ChatRowClass::ToolCall | ChatRowClass::ToolPermission))
            .cloned()
            .collect();
        let styled_pending_tool: Vec<_> = styled_pending
            .iter()
            .filter(|(_, class, _)| matches!(class, ChatRowClass::ToolCall | ChatRowClass::ToolPermission))
            .map(|(row, class, _)| (row.clone(), *class))
            .collect();
        assert_eq!(typed_pending_tool.iter().map(|(row, _)| row).collect::<Vec<_>>(), typed_ordinary.as_ref().unwrap().iter().map(|(row, _)| row).collect::<Vec<_>>());
        assert_eq!(styled_pending_tool.iter().map(|(row, _)| row).collect::<Vec<_>>(), styled_ordinary.as_ref().unwrap().iter().map(|(row, _)| row).collect::<Vec<_>>());
        assert!(typed_pending_tool.iter().any(|(_, class)| *class == ChatRowClass::ToolPermission));
        assert!(styled_pending_tool.iter().any(|(_, class)| *class == ChatRowClass::ToolPermission));
        view.set_pending_permission_calls(&["other".to_owned()]);
        let typed_other = view.render_typed_classified(80, 20, "ws", &messages, "", false);
        assert!(typed_other.iter().all(|(_, class)| *class != ChatRowClass::ToolPermission));
    }

    #[test]
    fn msg001_live_message_with_ungrouped_part_never_collapses() {
        // A message whose parts are not all in one group (here a grouped read
        // plus a `File` part the reducer does not project) must keep rendering
        // while the exploration group is collapsed, so the group can never hide
        // the ungrouped part.
        let mut grouped = ChatMessage::text(ChatRole::Assistant, "");
        grouped.message_id = Some("m1".into());
        grouped.parts = vec![
            ChatPart::ToolCall { name: "read".into(), id: "c1".into() },
            ChatPart::ToolResult { name: "read".into(), output: "ok".into(), is_error: false },
        ];
        let mut mixed = grouped.clone();
        mixed.message_id = Some("m2".into());
        mixed.parts.push(ChatPart::File { filename: "a.png".into(), mime: "image/png".into(), uri: None, data: None });
        let view = ChatView::new();
        let appearance = crate::native_box_style::BoxAppearance::default();
        // Control: the pure grouped message collapses at the medium default.
        let control = view.render_styled(80, 40, "ws", std::slice::from_ref(&grouped), "", false, &appearance);
        assert!(
            !control.iter().any(|row| row.0.contains("Reading file")),
            "pure grouped message collapses: {control:?}"
        );
        // Mixed: the ungrouped File part keeps the whole message visible.
        let mixed_rows = view.render_styled(80, 40, "ws", std::slice::from_ref(&mixed), "", false, &appearance);
        assert!(
            mixed_rows.iter().any(|row| row.0.contains("Reading file")),
            "mixed message never collapses: {mixed_rows:?}"
        );
    }

    #[test]
    fn msg001_live_message_anchoring_two_groups_emits_two_headers() {
        // A message whose parts span kinds (reasoning + exploration) anchors two
        // groups; both headers must paint (a single header slot would drop one).
        let mut msg = ChatMessage::text(ChatRole::Assistant, "");
        msg.message_id = Some("m1".into());
        msg.parts = vec![
            ChatPart::Thinking("planning".into()),
            ChatPart::ToolCall { name: "read".into(), id: "c1".into() },
            ChatPart::ToolResult { name: "read".into(), output: "ok".into(), is_error: false },
        ];
        let view = ChatView::new();
        let appearance = crate::native_box_style::BoxAppearance::default();
        let rows = view.render_styled(80, 40, "ws", &[msg], "", false, &appearance);
        let headers: Vec<&str> = rows
            .iter()
            .filter(|row| row.1 == ChatRowClass::Header)
            .map(|row| row.0.as_str())
            .collect();
        assert!(headers.iter().any(|h| h.contains("reasoning")), "reasoning header: {headers:?}");
        assert!(headers.iter().any(|h| h.contains("exploration")), "exploration header: {headers:?}");
    }

    #[test]
    fn session_message_menu_resync_refreshes_action_snapshot_without_retargeting() {
        // MSG-007: the wrapper refreshes the captured snapshot after a
        // projection resync while keeping the captured identity
        // (`dialog-message.tsx:23`).
        let original = ChatMessage {
            role: ChatRole::User,
            parts: Vec::new(),
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: Some("m1".into()),
            files: Vec::new(),
            skills: Vec::new(),
        };
        let mut menu = SessionMessageMenu::Actions(MessageActionMenu::new());
        if let SessionMessageMenu::Actions(actions) = &mut menu {
            actions.open("s", "m1", Some(&original));
        }
        let replacement = ChatMessage { message_id: Some("m1".into()), ..original.clone() };
        menu.resync("s", &[("m1".to_owned(), replacement.clone())]);
        match &menu {
            SessionMessageMenu::Actions(actions) => {
                assert_eq!(actions.message_id(), Some("m1"));
                assert_eq!(actions.snapshot(), Some(&replacement));
            }
            SessionMessageMenu::PendingSteer(_) => panic!("expected actions menu"),
        }
        // A live-session switch must not refresh the snapshot from a different
        // session whose message id collides (`dialog-message.tsx:23` keys the
        // memo by both session and message id).
        let foreign = ChatMessage { message_id: Some("m1".into()), ..original.clone() };
        menu.resync("other-session", &[("m1".to_owned(), foreign.clone())]);
        match &menu {
            SessionMessageMenu::Actions(actions) => {
                assert_eq!(
                    actions.snapshot(),
                    Some(&replacement),
                    "a foreign session must not retarget the captured snapshot"
                );
            }
            SessionMessageMenu::PendingSteer(_) => panic!("expected actions menu"),
        }
    }

    #[test]
    fn markdown_facts_map_onto_rendered_rows_without_painted_inference() {
        let text = "before\n\n**bold** word\n~~~\ncode\n~~~\nafter";
        let mut rows = Vec::new();
        push_markdown_wrapped(&mut rows, 40, text, "", ChatRowClass::AssistantCard);
        let spans = markdown_part_row_spans(text, 40, "", &rows);
        assert_eq!(rows.len(), 7);
        assert_eq!(spans.len(), rows.len());
        assert!(spans[0].is_empty());
        assert!(spans[1].is_empty());
        assert_eq!(rows[2].0, "bold word");
        assert_eq!(spans[2], vec![ChatRunSpan { start: 0, end: 4, flags: crate::markdown_runs::BOLD }]);
        for (row, end) in [(3, 3), (4, 4), (5, 3)] {
            assert_eq!(spans[row], vec![ChatRunSpan { start: 0, end, flags: crate::markdown_runs::CODE | crate::markdown_runs::CODE_BLOCK }]);
        }
        assert!(spans[6].is_empty());
    }

    #[test]
    fn source_mode_preserves_delimiters_and_rendered_mode_preserves_style_span_geometry() {
        let message = ChatMessage::text(ChatRole::Assistant, "**bold** `code` *italic*");
        let mut rendered = ChatView::new();
        rendered.set_markdown_mode(crate::markdown_runs::MarkdownMode::Rendered);
        let rendered_rows = rendered.render_styled_with_spans_mode(
            40, 12, "ws", &[message.clone()], "", false,
            &crate::native_box_style::BoxAppearance::default(),
            crate::markdown_runs::MarkdownMode::Rendered,
        );
        let rendered_text = rendered_rows.0.iter().map(|(text, _, _)| text).find(|text| text.contains("bold"));
        assert!(rendered_text.is_some_and(|text| !text.contains("**") && !text.contains('`')));
        assert!(rendered_rows.1.iter().flatten().any(|span| span.flags & crate::markdown_runs::BOLD != 0));
        assert!(rendered_rows.1.iter().flatten().any(|span| span.flags & crate::markdown_runs::CODE != 0));

        let mut source = ChatView::new();
        source.set_markdown_mode(crate::markdown_runs::MarkdownMode::Source);
        let source_rows = source.render_styled_with_spans_mode(
            40, 12, "ws", &[message], "", false,
            &crate::native_box_style::BoxAppearance::default(),
            crate::markdown_runs::MarkdownMode::Source,
        );
        assert!(source_rows.0.iter().any(|(text, _, _)| text.contains("**bold**") && text.contains("`code`")));
        assert!(source_rows.1.iter().flatten().any(|span| span.flags & crate::markdown_runs::BOLD != 0));
    }

    #[test]
    fn source_mode_keeps_escaped_literal_fence_and_user_literal_geometry() {
        let escaped = "\\**literal** **bold**\n~~~\n**code**\n~~~";
        let message = ChatMessage::text(ChatRole::Assistant, escaped);
        let mut view = ChatView::new();
        view.set_markdown_mode(crate::markdown_runs::MarkdownMode::Source);
        let (rows, spans) = view.render_styled_with_spans_mode(
            40, 16, "ws", &[message], "", false,
            &crate::native_box_style::BoxAppearance::default(),
            crate::markdown_runs::MarkdownMode::Source,
        );
        assert!(rows.iter().any(|(row, _, _)| row.contains("\\**literal**")));
        assert!(spans.iter().flatten().any(|span| span.flags & crate::markdown_runs::BOLD != 0));
        assert!(rows.iter().any(|(row, _, _)| row.contains("**code**")));

        let user = ChatMessage::text(ChatRole::User, "**literal** `code`");
        let (user_rows, user_spans) = ChatView::new().render_styled_with_spans_mode(
            24, 8, "ws", &[user], "", false,
            &crate::native_box_style::BoxAppearance::default(),
            crate::markdown_runs::MarkdownMode::Rendered,
        );
        assert!(user_rows.iter().any(|(row, _, _)| row.contains("**literal** `code`")));
        assert!(user_spans.iter().flatten().all(|span| span.flags & (crate::markdown_runs::BOLD | crate::markdown_runs::CODE) == 0));
    }

    /// LAY-15: the live styled entry point named by the UI-parity contract
    /// (`render_styled_with_spans_mode`) reserves exactly one blank action row
    /// directly above the composer even with no jump action present (empty
    /// transcript, tail position). This pins the guarantee at the exact seam
    /// the controller checks, independently of the higher-level
    /// `NativeView::render_typed` path.
    #[test]
    fn lay_15_live_styled_mode_reserves_blank_action_row_without_jump() {
        let view = ChatView::new();
        let (rows, spans) = view.render_styled_with_spans_mode(
            40, 12, "ws", &[], "", false,
            &crate::native_box_style::BoxAppearance::default(),
            crate::markdown_runs::MarkdownMode::Rendered,
        );
        let composer_start = rows
            .iter()
            .position(|(_, class, _)| *class == ChatRowClass::Composer)
            .expect("composer row painted by the live styled render");
        assert!(composer_start > 0, "a reserved row exists above the composer");
        assert_eq!(
            rows[composer_start - 1].1,
            ChatRowClass::Blank,
            "LAY-15: the row directly above the composer is reserved blank with no jump action: {rows:?}"
        );
        assert!(
            rows[composer_start - 1].0.trim().is_empty(),
            "LAY-15: the reserved row carries no transcript text: {:?}",
            rows[composer_start - 1].0
        );
        assert!(
            spans[composer_start - 1].is_empty(),
            "LAY-15: the reserved row carries no style spans"
        );
    }

    /// MSG-005: a user card with skill/file chips renders one accent label +
    /// muted name per chip through the LIVE styled path, and the chip rows
    /// carry the `CHIP_ACCENT`/`CHIP_NAME` run spans the painter consumes
    /// (`routes/session/index.tsx:2432-2472`).
    #[test]
    fn msg005_user_card_renders_skill_and_file_chips_with_accent_and_muted_spans() {
        use crate::native_message_rows::UserChip;
        let mut message = ChatMessage::text(ChatRole::User, "look at these");
        message.skills = vec![UserChip::skill("commit")];
        message.files = vec![
            UserChip::file("text/x-rust", "main.rs"),
            UserChip::file("application/x-directory", "src"),
        ];
        let (rows, spans) = ChatView::new().render_styled_with_spans(
            48,
            16,
            "ws",
            &[message],
            "",
            false,
            &crate::native_box_style::BoxAppearance::default(),
        );
        let chip_row = |label: &str, name: &str| {
            rows.iter()
                .position(|(row, _, _)| row.contains(label) && row.contains(name))
                .unwrap_or_else(|| panic!("chip row {label} {name}: {:?}", rows.iter().map(|(r, _, _)| r.as_str()).collect::<Vec<_>>()))
        };
        let skill_row = chip_row("skill", "commit");
        assert!(
            spans[skill_row].iter().any(|span| span.flags & crate::markdown_runs::CHIP_ACCENT != 0),
            "skill label carries the accent span"
        );
        assert!(
            spans[skill_row].iter().any(|span| span.flags & crate::markdown_runs::CHIP_NAME != 0),
            "skill name carries the muted span"
        );
        let file_row = chip_row("file", "main.rs");
        assert!(spans[file_row].iter().any(|span| span.flags & crate::markdown_runs::CHIP_ACCENT != 0));
        assert!(spans[file_row].iter().any(|span| span.flags & crate::markdown_runs::CHIP_NAME != 0));
        let dir_row = chip_row("dir", "src");
        assert!(spans[dir_row].iter().any(|span| span.flags & crate::markdown_runs::CHIP_ACCENT != 0));
        // A chip-less user card renders no chip rows.
        let (plain_rows, plain_spans) = ChatView::new().render_styled_with_spans(
            48,
            16,
            "ws",
            &[ChatMessage::text(ChatRole::User, "plain")],
            "",
            false,
            &crate::native_box_style::BoxAppearance::default(),
        );
        assert!(plain_rows.iter().all(|(row, _, _)| !row.contains("skill") && !row.contains("file")));
        assert!(plain_spans.iter().flatten().all(|span| span.flags & crate::markdown_runs::CHIP_MASK == 0));
    }

    #[test]
    fn narrow_source_rows_reconstruct_delimiters_and_bound_mapped_spans() {
        let mode = crate::markdown_runs::MarkdownMode::Source;
        for width in [10, 12] {
            for text in ["**bold**`code`*italic*", "\\**literal**", "é**界**`code`"] {
                let mut rows = Vec::new();
                push_markdown_wrapped_mode(&mut rows, width, text, "", ChatRowClass::AssistantCard, mode);
                if crate::native_view_layout::visit_unpadded_cells(text, text.len(), |_, _| {}) > width {
                    assert!(rows.len() > 1, "over-width fixture must wrap");
                }
                assert_eq!(rows.iter().map(|(row, _)| row.as_str()).collect::<String>(), text);
                let spans = markdown_part_row_spans_mode(text, width, "", &rows, mode, true);
                for (index, (row, _)) in rows.iter().enumerate() {
                    let cells = crate::native_view_layout::visit_unpadded_cells(row, row.len(), |_, _| {});
                    assert!(cells <= width);
                    for span in &spans[index] {
                        assert!(span.start < span.end && usize::from(span.end) <= cells);
                    }
                }
            }
        }
    }

    #[test]
    fn markdown_code_spans_distinguish_inline_background_from_block_background() {
        let inline = "before `code` after";
        let mut rows = Vec::new();
        push_markdown_wrapped(&mut rows, 40, inline, "", ChatRowClass::AssistantCard);
        let spans = markdown_part_row_spans(inline, 40, "", &rows);
        let code = spans[0].iter().find(|span| span.flags & crate::markdown_runs::CODE != 0).expect("inline code span");
        assert_eq!(code.flags & crate::markdown_runs::CODE_BLOCK, 0);
        let block = "~~~\ncode\n~~~";
        rows.clear();
        push_markdown_wrapped(&mut rows, 40, block, "", ChatRowClass::AssistantCard);
        let spans = markdown_part_row_spans(block, 40, "", &rows);
        assert_eq!(spans.len(), 3);
        for row in spans { assert_ne!(row.first().expect("block span").flags & crate::markdown_runs::CODE_BLOCK, 0); }
    }

    #[test]
    fn markdown_facts_reset_fence_per_part_and_keep_links_inert() {
        let text = "~~~\ncode\n~~~\n**a**";
        let mut rows = Vec::new();
        push_markdown_wrapped(&mut rows, 40, text, "", ChatRowClass::AssistantCard);
        let spans = markdown_part_row_spans(text, 40, "", &rows);
        assert_eq!(rows.len(), 4);
        assert!(!spans[0].is_empty());
        assert!(spans[0].iter().all(|span| span.flags & crate::markdown_runs::CODE != 0 && span.flags & crate::markdown_runs::CODE_BLOCK != 0));
        assert_eq!(rows[3].0, "a");
        assert_eq!(spans[3], vec![ChatRunSpan { start: 0, end: 1, flags: crate::markdown_runs::BOLD }]);
        rows.clear();
        push_markdown_wrapped(&mut rows, 40, "**b**", "", ChatRowClass::AssistantCard);
        assert_eq!(rows[0].0, "b");
        assert_eq!(markdown_part_row_spans("**b**", 40, "", &rows)[0], vec![ChatRunSpan { start: 0, end: 1, flags: crate::markdown_runs::BOLD }]);
        let linked = "see [x](https://example.test)";
        rows.clear();
        push_markdown_wrapped(&mut rows, 40, linked, "  ", ChatRowClass::ToolResult);
        let spans = markdown_part_row_spans(linked, 40, "  ", &rows);
        let link = spans[0].iter().find(|span| span.flags & crate::markdown_runs::LINK != 0).expect("inert link span");
        assert_eq!((link.start, link.end), (7, 8));
    }

    #[test]
    fn markdown_fenced_code_preserves_whitespace_and_unicode_when_wrapped() {
        let source = "  let label = \"界e\u{301}\";  \n  println!(\"{label}\");";
        let input = format!("intro prose wraps across this narrow pane\n~~~rust\n{source}\n~~~\noutro prose wraps too");
        let message = ChatMessage::text(ChatRole::Assistant, input);
        let rows = typed_message_rows(12, &message, false);

        let opening = rows.iter().position(|(row, _)| row == "~~~rust").unwrap();
        let closing = rows.iter().position(|(row, _)| row == "~~~").unwrap();
        let code_rows: Vec<&str> = rows[opening + 1..closing]
            .iter()
            .map(|(row, _)| row.as_str())
            .collect();
        // A rendered row is a physical display row: source newlines are
        // boundaries between rows, not characters stored in a row. Rebuild
        // each physical source line independently so the assertion checks
        // content, indentation, trailing spaces, and Unicode without
        // manufacturing a newline that the row model does not represent.
        let boundary = code_rows
            .iter()
            .position(|row| row.ends_with("  "))
            .expect("first fenced source line keeps its trailing spaces");
        let first_line: String = code_rows[..=boundary].concat();
        let second_line: String = code_rows[boundary + 1..].concat();
        let mut source_lines = source.split('\n');
        assert_eq!(first_line, source_lines.next().unwrap());
        assert_eq!(second_line, source_lines.next().unwrap());
        assert!(source_lines.next().is_none());
        assert!(rows.iter().any(|(row, _)| row == "intro prose"));
        assert!(rows.iter().all(|(row, _)| row.chars().count() <= 12));
    }

    #[test]
    fn markdown_fence_marker_and_minimum_run_control_closing() {
        let input = "~~~~text\n  first  \n```\nsecond\n~~~~\nafter";
        let message = ChatMessage::text(ChatRole::Assistant, input);
        let rows = typed_message_rows(8, &message, false);
        let opening = rows.iter().position(|(row, _)| row == "~~~~text").unwrap();
        let closing = rows.iter().position(|(row, _)| row == "~~~~").unwrap();
        assert_eq!(
            rows[opening + 1..opening + 3]
                .iter()
                .map(|(row, _)| row.as_str())
                .collect::<String>(),
            "  first  ",
        );
        assert_eq!(rows[opening + 3].0, "```");
        assert_eq!(rows[opening + 4].0, "second");
        assert_eq!(rows[closing + 1].0, "after");
        assert!(rows.iter().all(|(row, _)| row.chars().count() <= 8));
    }

    #[test]
    fn markdown_code_wrap_handles_narrow_unicode_without_losing_ascii() {
        let input = "```\n界a界b\n```";
        let message = ChatMessage::text(ChatRole::Assistant, input);
        let rows = typed_message_rows(1, &message, false);
        assert!(rows.iter().all(|(row, _)| row.chars().count() <= 1));
        let rendered: String = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(rendered.contains("u{754c}"), "narrow pane keeps the wide codepoint as an explicit escape: {rendered:?}");
        assert!(rows.iter().any(|(row, _)| row == "a"));
        assert!(rows.iter().any(|(row, _)| row == "b"));
    }

    #[test]
    fn markdown_code_preserves_long_combining_and_join_sequences_visibly() {
        let combining = format!("a{}", "\u{301}".repeat(12));
        let joined = "👩‍👩‍👩‍👩‍👩";
        let byte_heavy = format!(
            "a{}‍b{}‍c{}‍d",
            "\u{301}".repeat(8),
            "\u{301}".repeat(8),
            "\u{301}".repeat(8),
        );
        for (source, marker, expected) in [
            (combining.as_str(), "\\u{301}", 12),
            (joined, "\\u{200d}", 4),
            (byte_heavy.as_str(), "\\u{301}", 24),
            ("🇦", "\\u{1f1e6}", 1),
        ] {
            let message = ChatMessage::text(ChatRole::Assistant, format!("```\n{source}\n```"));
            let rows = typed_message_rows(40, &message, false);
            let rendered: String = rows.iter().map(|(row, _)| row.as_str()).collect();
            assert_eq!(rendered.matches(marker).count(), expected, "{rendered:?}");
        }
    }

    #[test]
    fn markdown_code_preserves_tabs_and_unrelated_unicode_after_bad_cluster() {
        let source = "\ta\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}界";
        let message = ChatMessage::text(ChatRole::Assistant, format!("```\n{source}\n```"));
        let rows = typed_message_rows(80, &message, false);
        let rendered: String = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(!rendered.contains('\t'), "fenced source tabs expand to paint-safe spaces: {rendered:?}");
        assert!(rendered.contains('界'), "unrelated valid scalar must not be line-globally escaped: {rendered:?}");
        assert!(!rendered.contains("\\u{754c}"), "following 界 must not be escaped: {rendered:?}");
    }

    #[test]
    fn markdown_code_tabs_use_shared_cluster_cells_at_eight_column_stops() {
        assert_eq!(expand_code_tabs("é\tX"), "é       X");
        assert_eq!(expand_code_tabs("👩‍💻\tX"), "👩‍💻      X");
        let rows = typed_message_rows(
            80,
            &ChatMessage::text(ChatRole::Assistant, "```\n👩‍💻\tX\n```"),
            false,
        );
        let code = rows.iter().find(|(row, _)| row.contains('X')).unwrap();
        assert_eq!(code.0, "👩‍💻      X");
    }

    #[test]
    fn markdown_code_escapes_standalone_regional_indicator_locally() {
        for suffix in ["ASCII", "界"] {
            let message = ChatMessage::text(
                ChatRole::Assistant,
                format!("```\n🇦{suffix}\n```"),
            );
            let rows = typed_message_rows(80, &message, false);
            let rendered: String = rows.iter().map(|(row, _)| row.as_str()).collect();
            assert!(rendered.contains("\\u{1f1e6}"), "{rendered:?}");
            assert!(rendered.contains(suffix), "unrelated suffix was lost: {rendered:?}");
        }
    }

    #[test]
    fn markdown_code_strips_escape_state_across_physical_lines() {
        let input = "```\n\u{1b}]8;;https://example.invalid\nVISIBLE\u{1b}\\\nSAFE\n```";
        let rows = typed_message_rows(80, &ChatMessage::text(ChatRole::Assistant, input), false);
        let rendered: String = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(!rendered.contains("VISIBLE"), "OSC payload must remain hidden: {rendered:?}");
        assert!(rendered.contains("SAFE"), "post-terminator line remains visible: {rendered:?}");
        assert!(!rendered.contains("https://example.invalid"), "OSC payload leaked: {rendered:?}");
    }

    #[test]
    fn markdown_code_marks_input_and_row_overflow_visibly_within_row_cap() {
        let input = format!("```\n{}", "x".repeat(MAX_INPUT_ROW_BYTES));
        let rows = typed_message_rows(0, &ChatMessage::text(ChatRole::Assistant, input), false);
        assert!(rows.iter().any(|(row, _)| row.contains("[display truncated]")));
        assert!(rows.len() <= MAX_MESSAGE_ROWS);

        let lines = vec!["x"; MAX_MESSAGE_ROWS + 8].join("\n");
        let message = ChatMessage::text(ChatRole::Assistant, format!("```\n{lines}\n```"));
        let rows = typed_message_rows(40, &message, false);
        assert_eq!(rows.len(), MAX_MESSAGE_ROWS);
        assert!(rows.last().unwrap().0.contains("! content omitted"));
    }

    #[test]
    fn markdown_non_ascii_fence_suffix_does_not_close_code() {
        let message = ChatMessage::text(
            ChatRole::Assistant,
            "```\nbody\n```\u{00a0}\nstill fenced\n```",
        );
        let rows = typed_message_rows(80, &message, false);
        let suffix = rows.iter().position(|(row, _)| row == "```\u{00a0}").unwrap();
        let still_fenced = rows.iter().position(|(row, _)| row == "still fenced").unwrap();
        assert!(still_fenced > suffix);
        assert_eq!(rows.last().unwrap().0, "```");
    }

    #[test]
    fn unicode_cell_width_truncate_row_respects_cells_and_tail() {
        let fitting = "界e\u{0301}🦀";
        assert_eq!(truncate_row(fitting, 5), fitting);
        assert_eq!(truncate_row("界界界tail", 6), "界界界");
    }

    #[test]
    fn styled_message_boxes_keep_real_text_bounds_separate_from_decoration() {
        use crate::native_box_style::{BoxAppearance, RadiusPreset};
        let mut style = BoxAppearance::default();
        style.preset = RadiusPreset::IosSquircle;
        style.padding = 1;
        // Squircle mode explicitly requests a closed outline for every
        // bordered message type, regardless of the upstream rail default.
        for role in [ChatRole::User, ChatRole::Assistant, ChatRole::System, ChatRole::Tool] {
            let message = ChatMessage::text(role, "ACTUAL_TEXT");
            let rows = boxed_message_rows(40, &message, false, &style);
            assert_eq!(rows.first().unwrap().0, format!("╭{}╮", "─".repeat(38)));
            assert_eq!(rows.last().unwrap().0, format!("╰{}╯", "─".repeat(38)));
            assert!(rows.iter().all(|(line, _, _)|
                crate::native_view_layout::fit(line, 40) == *line),
                "every painted squircle row must fit its box: {rows:?}");
            assert_eq!(rows[0].2, None, "decoration rows carry no text bounds");
            let (text, _, bounds) = rows
                .iter()
                .find(|(text, _, _)| text.contains("ACTUAL_TEXT"))
                .unwrap();
            let (left, width) = bounds.unwrap();
            let content = crate::native_view_layout::slice_cells(text, left, width);
            assert_eq!(content.trim(), "ACTUAL_TEXT");
            assert!(!content.contains('│'));
        }
    }

    /// Radius is decoupled from chat framing: for every role, every logical
    /// radius renders IDENTICAL message rows (same margin/padding at 0 and
    /// 50, no rails added, no top/bottom borders appear), while the
    /// composer — a surface that already paints corners — keeps changing
    /// exactly its corner glyphs.
    #[test]
    fn radius_change_never_frames_messages_or_alters_padding() {
        use crate::native_box_style::{BoxAppearance, RadiusPreset};
        let messages = vec![
            ChatMessage::text(ChatRole::User, "user note"),
            ChatMessage::text(ChatRole::Assistant, "assistant prose"),
            ChatMessage {
                role: ChatRole::Assistant,
                parts: vec![ChatPart::ToolCall {
                    name: "bash".to_owned(),
                    id: "call-1".to_owned(),
                }],
                agent: None,
                model: None,
                assistant_facts: None,
                message_id: None,
                files: Vec::new(),
                skills: Vec::new(),
            },
        ];
        let appearance = |radius: u8| {
            let mut style = BoxAppearance::default();
            style.preset = RadiusPreset::Custom;
            style.radius = radius;
            style
        };
        for radius in [0u8, 1, 17, 50] {
            for message in &messages {
                let rows = boxed_message_rows(60, message, false, &appearance(radius));
                assert!(
                    !rows
                        .iter()
                        .any(|(text, _, _)| text.contains('╔')
                            || text.contains('╭')
                            || text.contains('┏')),
                    "radius {radius} must not create frame rows: {rows:?}"
                );
                assert_eq!(
                    rows,
                    boxed_message_rows(60, message, false, &appearance(0)),
                    "message rows identical at radius {radius} and 0"
                );
            }
        }
        // Styled path: transcript rows identical at radius 0/50 (padding
        // unchanged), composer corners DO change (existing surface).
        let mut view = ChatView::new();
        for radius in [0u8, 50] {
            let rows = view.render_styled(
                60,
                20,
                "ws",
                &messages,
                "draft",
                false,
                &appearance(radius),
            );
            let body: Vec<_> = rows
                .split(|(_, class, _)| *class == ChatRowClass::Composer)
                .next()
                .unwrap()
                .to_vec();
            if radius == 0 {
                assert_eq!(
                    body,
                    view.render_styled(60, 20, "ws", &messages, "draft", false, &appearance(50))
                        .split(|(_, class, _)| *class == ChatRowClass::Composer)
                        .next()
                        .unwrap()
                        .to_vec(),
                    "padding/margins identical at radius 0 and 50"
                );
            }
        }
        // Radius changes the EXISTING composer corners only.
        let composer_top = |radius: u8| {
            view.render_styled(60, 20, "ws", &messages, "draft", false, &appearance(radius))
                .iter()
                .find(|(_, class, _)| *class == ChatRowClass::Composer)
                .map(|(text, _, _)| text.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        assert!(composer_top(0).starts_with('┌'));
        assert!(composer_top(50).starts_with('╭'));
    }

    /// Default user card = upstream left rail + inset (distinct treatment,
    /// never a full rectangle): rail rows start with the rail glyph, no
    /// message row carries a right rail or a bottom/top full border, and
    /// assistant prose stays unbordered beside it.
    #[test]
    fn user_card_is_a_left_rail_and_never_a_full_frame() {
        use crate::native_box_style::BoxAppearance;
        let mut view = ChatView::new();
        let messages = vec![
            ChatMessage::text(ChatRole::User, "hello rail"),
            ChatMessage::text(ChatRole::Assistant, "prose body"),
        ];
        let rows = view.render_styled(
            60,
            18,
            "ws",
            &messages,
            "",
            false,
            &BoxAppearance::default(),
        );
        let painted: Vec<_> = rows
            .split(|(_, class, _)| *class == ChatRowClass::Composer)
            .next()
            .unwrap()
            .to_vec();
        let user_rows: Vec<_> = painted
            .iter()
            .filter(|(row, class, _)| {
                *class == ChatRowClass::UserCard && row.contains("hello rail")
            })
            .collect();
        assert!(!user_rows.is_empty(), "user text rendered");
        for (row, _, _) in &user_rows {
            assert!(row.starts_with(USER_RAIL), "left rail first cell: {row:?}");
            assert_ne!(
                row.chars().last(),
                Some(USER_RAIL),
                "no right rail: {row:?}"
            );
            for (ch_l, ch_r) in row.chars().zip(row.chars().skip(1)) {
                assert!(
                    !matches!((ch_l, ch_r), ('┌', '─') | ('╭', '─') | ('╔', '═') | ('┏', '━')),
                    "no top border run: {row:?}"
                );
            }
        }
        let prose: Vec<_> = painted
            .iter()
            .filter(|(row, class, _)| {
                *class == ChatRowClass::AssistantCard && row.contains("prose body")
            })
            .collect();
        assert!(!prose.is_empty(), "assistant prose rendered");
        for (row, _, _) in &prose {
            assert!(
                !row.chars().any(|c| matches!(c, '╭' | '┌' | '╔' | '┏' | '┃')),
                "assistant prose stays unbordered: {row:?}"
            );
        }
    }

    /// Selected OpenCode's UserMessage has one rail cell, two columns of
    /// content inset, and one raised padding row on either side. Its sibling
    /// assistant TextPart has a three-column inset and no card-padding rows.
    #[test]
    fn pinned_message_role_geometry_and_literal_user_text() {
        let appearance = crate::native_box_style::BoxAppearance::default();
        for width in [12, 116, 265] {
            let user = boxed_message_rows(
                width,
                &ChatMessage::text(ChatRole::User, "hello"),
                false,
                &appearance,
            );
            assert_eq!(user.len(), 3, "one padding row on each side");
            assert_eq!(user[1].0.trim_end(), "┃  hello");
            assert_eq!(user[1].2, Some((3, (width - 3) as u16)));
            for padding in [&user[0], &user[2]] {
                assert_eq!(padding.1, ChatRowClass::UserCard, "raised fill continues across padding");
                assert_eq!(padding.2, None, "card padding is not selectable text");
            }
            let assistant = boxed_message_rows(
                width,
                &ChatMessage::text(ChatRole::Assistant, "hello"),
                false,
                &appearance,
            );
            assert_eq!(assistant.len(), 1, "assistant text has no card padding");
            assert_eq!(assistant[0].0.trim_end(), "   hello");
            assert_eq!(assistant[0].1, ChatRowClass::AssistantCard);
            assert_eq!(assistant[0].2, Some((3, (width - 3) as u16)));
        }
        let literal = boxed_message_rows(
            40,
            &ChatMessage::text(ChatRole::User, "**literal** `code`"),
            false,
            &appearance,
        );
        assert_eq!(literal[1].0.trim_end(), "┃  **literal** `code`");
    }

    #[test]
    fn pinned_short_conversation_starts_at_top_with_assistant_row_gap() {
        let view = ChatView::new();
        let messages = [
            ChatMessage::text(ChatRole::User, "question"),
            ChatMessage::text(ChatRole::Assistant, "answer"),
        ];
        for height in [18, 40, 59] {
            let rows = view.render_styled(60, height, "workspace", &messages, "", false,
                &crate::native_box_style::BoxAppearance::default());
            assert!(
                rows.iter().all(|(text, _, _)| !text.contains("workspace")),
                "no transcript-header row is painted"
            );
            assert_eq!(rows[0].1, ChatRowClass::UserCard, "user padding starts at the top of the body");
            assert_eq!(rows[1].0.trim_end(), "┃  question");
            assert_eq!(rows[2].1, ChatRowClass::UserCard);
            assert_eq!(rows[3].1, ChatRowClass::Separator, "assistant row wrapper marginTop=1");
            assert_eq!(rows[4].0.trim_end(), "   answer");
            assert!(rows.iter().skip(5).take_while(|(_, class, _)| *class != ChatRowClass::Composer)
                .all(|(text, _, _)| text.trim().is_empty()), "unused space follows the conversation");
        }
    }

    /// Existing explicit heavy/double border preferences remain full frames
    /// (never silently downgraded by the radius decoupling).
    #[test]
    fn explicit_heavy_and_double_line_weights_still_frame_messages() {
        use crate::native_box_style::{
            BorderStyle, BoxAppearance, BoxId, BoxOverride,
        };
        let mut style = BoxAppearance::default();
        style.overrides.insert(
            BoxId::User,
            BoxOverride {
                border_style: Some(BorderStyle::Double),
                ..BoxOverride::default()
            },
        );
        let mut heavy = BoxAppearance::default();
        heavy.border_style = BorderStyle::Heavy;
        for (name, appearance) in [("double", &style), ("heavy", &heavy)] {
            let rows = boxed_message_rows(
                40,
                &ChatMessage::text(ChatRole::User, "kept"),
                false,
                appearance,
            );
            assert!(
                rows.iter()
                    .any(|(text, _, _)| text.starts_with(['╔', '┏'])),
                "{name}: full frame kept: {rows:?}"
            );
            assert!(
                rows.iter()
                    .any(|(text, _, _)| text.trim_end().ends_with(['╗', '┛'])),
                "{name}: right rail kept: {rows:?}"
            );
        }
        // radius edits on top of these styles do not change the frame.
        let mut rounded = style.clone();
        rounded.preset = crate::native_box_style::RadiusPreset::Rounded;
        assert_eq!(
            boxed_message_rows(40, &ChatMessage::text(ChatRole::User, "kept"), false, &style)
                .iter()
                .map(|(t, _, _)| t.clone())
                .collect::<Vec<_>>(),
            boxed_message_rows(40, &ChatMessage::text(ChatRole::User, "kept"), false, &rounded)
                .iter()
                .map(|(t, _, _)| t.clone())
                .collect::<Vec<_>>(),
        );
    }

    fn history(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("entry {i}")).collect()
    }

    fn history_message_id(id: usize) -> String {
        format!("00000000-0000-4000-8000-{id:012}")
    }

    fn retained_history_user_record(id: usize) -> serde_json::Value {
        serde_json::json!({
            "id": history_message_id(id),
            "role": "user",
            "body": {"storage": "inline", "text": format!("shared-row-{id:03}")}
        })
    }

    fn projected_anchor_record(id: usize) -> serde_json::Value {
        let message_id = format!("msg-{id:03}");
        match id % 5 {
            0 => {
                let text = if id == 115 {
                    format!(
                        "opening prose for message {message_id} deliberately wraps across a narrow user card\nanchor-row-{message_id}\nclosing prose for {message_id} anchor-115"
                    )
                } else {
                    format!("user message {message_id} with a multiline card\nsecond line")
                };
                serde_json::json!({
                    "id": message_id,
                    "role": "user",
                    "body": {"storage": "inline", "text": text}
                })
            }
            1 | 4 => serde_json::json!({
                "id": message_id,
                "role": "assistant",
                "body": {"storage": "inline", "text": format!("assistant message {message_id}")}
            }),
            2 => serde_json::json!({
                "id": message_id,
                "role": "assistant",
                "parts": [
                    {"type": "text", "text": format!("tool request from {message_id}")},
                    {"type": "tool_call", "name": "bash", "call_id": format!("call-{id}"), "arguments": {"cmd": "true"}}
                ],
                "tool_output": {
                    "name": "bash",
                    "call_id": format!("call-{id}"),
                    "output": format!("tool output {id}"),
                    "is_error": false
                }
            }),
            _ => serde_json::json!({
                "id": message_id,
                "role": "tool",
                "body": {"storage": "inline", "text": format!("tool message {message_id}")}
            }),
        }
    }

    fn projected_anchor_history(
        start: usize,
        end: usize,
    ) -> Vec<(String, ChatMessage)> {
        let records: Vec<_> = (start..end).map(projected_anchor_record).collect();
        crate::native_chat_projection::project_history_entries(&records)
    }

    fn anchor_for_marker(
        entries: &[(String, ChatMessage)],
        id: &str,
        marker: &str,
        width: usize,
        appearance: &crate::native_box_style::BoxAppearance,
    ) -> RenderedChatAnchor {
        let messages: Vec<_> = entries.iter().map(|(_, message)| message.clone()).collect();
        let (index, (entry_id, message)) = entries
            .iter()
            .enumerate()
            .find(|(_, (entry_id, _))| entry_id.as_str() == id)
            .expect("anchor message is in projected history");
        let rows = boxed_message_rows(
            width,
            message,
            starts_new_group(index, &messages),
            appearance,
        );
        assert!(
            index > 0 && starts_new_group(index, &messages),
            "anchor is at an actual group boundary"
        );
        assert_eq!(rows.first().map(|(_, class, _)| *class), Some(ChatRowClass::Separator));
        assert!(
            rows.iter()
                .filter(|(_, class, _)| *class == ChatRowClass::UserCard)
                .count()
                >= 3,
            "anchor user card is multiline and wrapped: {rows:?}"
        );
        let row = rows
            .iter()
            .position(|(text, class, _)| *class == ChatRowClass::UserCard && text.contains(marker))
            .expect("anchor marker has a rendered user-card row");
        RenderedChatAnchor {
            id: entry_id.clone(),
            index,
            row,
        }
    }

    fn place_at_anchor(
        view: &mut ChatView,
        entries: &[(String, ChatMessage)],
        width: usize,
        appearance: &crate::native_box_style::BoxAppearance,
        anchor: &RenderedChatAnchor,
    ) -> usize {
        let ids: Vec<_> = entries.iter().map(|(id, _)| id.clone()).collect();
        let messages: Vec<_> = entries.iter().map(|(_, message)| message.clone()).collect();
        let scroll = view
            .scroll_for_anchor(width, &messages, &ids, appearance, anchor, 0)
            .expect("anchor identity and rendered row exist");
        view.set_scroll(scroll);
        let captured = view
            .rendered_anchor(width, &messages, &ids, appearance)
            .expect("positioned view captures a rendered anchor");
        assert_eq!(captured.id, anchor.id);
        assert_eq!(captured.row, anchor.row);
        scroll
    }

    fn visible_rows_at_anchor(
        view: &mut ChatView,
        entries: &[(String, ChatMessage)],
        width: usize,
        height: usize,
        appearance: &crate::native_box_style::BoxAppearance,
        anchor: &RenderedChatAnchor,
        marker: &str,
    ) -> Vec<(String, ChatRowClass)> {
        let ids: Vec<_> = entries.iter().map(|(id, _)| id.clone()).collect();
        let messages: Vec<_> = entries.iter().map(|(_, message)| message.clone()).collect();
        let captured = view
            .rendered_anchor(width, &messages, &ids, appearance)
            .expect("visible view has a rendered anchor");
        assert_eq!(captured.id, anchor.id);
        assert_eq!(captured.row, anchor.row);

        let frame = view.render_styled(width, height, "anchor-test", &messages, "", false, appearance);
        assert!(frame.iter().all(|(row, _, _)| row.chars().count() <= width));
        let composer = frame
            .iter()
            .position(|(_, class, _)| *class == ChatRowClass::Composer)
            .expect("styled frame contains composer");
        let visible: Vec<_> = frame[..composer]
            .iter()
            .filter(|(_, class, _)| *class != ChatRowClass::Header)
            .map(|(row, class, _)| (row.clone(), *class))
            .collect();
        let bottom = visible.last().expect("transcript viewport is populated");
        assert_eq!(bottom.1, ChatRowClass::UserCard);
        assert!(bottom.0.contains(marker), "bottom transcript row: {bottom:?}");
        let after_render = view
            .rendered_anchor(width, &messages, &ids, appearance)
            .expect("render leaves the same anchor visible");
        assert_eq!(after_render.id, anchor.id);
        assert_eq!(after_render.row, anchor.row);
        visible
    }

    fn assert_boxed_projection_uses_parts_width_and_appearance(
        entries: &[(String, ChatMessage)],
        anchor_id: &str,
        width: usize,
        appearance: &crate::native_box_style::BoxAppearance,
    ) {
        let messages: Vec<_> = entries.iter().map(|(_, message)| message.clone()).collect();
        let mut has_tool_call = false;
        let mut has_tool_result = false;
        for (index, message) in messages.iter().enumerate() {
            let rows = boxed_message_rows(
                width,
                message,
                starts_new_group(index, &messages),
                appearance,
            );
            assert!(rows.iter().all(|(row, _, _)| row.chars().count() <= width));
            has_tool_call |= rows.iter().any(|(_, class, _)| *class == ChatRowClass::ToolCall);
            has_tool_result |= rows.iter().any(|(_, class, _)| *class == ChatRowClass::ToolResult);
        }
        assert!(has_tool_call, "projected tool-call parts render as tool cards");
        assert!(has_tool_result, "projected tool-output parts render as tool cards");

        let index = entries.iter().position(|(id, _)| id == anchor_id).unwrap();
        let user = boxed_message_rows(
            width,
            &messages[index],
            starts_new_group(index, &messages),
            appearance,
        );
        let default = boxed_message_rows(
            width,
            &messages[index],
            starts_new_group(index, &messages),
            &crate::native_box_style::BoxAppearance::default(),
        );
        assert!(user.len() > default.len(), "per-card appearance padding affects rows");
        let narrower = boxed_message_rows(
            width.saturating_sub(8),
            &messages[index],
            starts_new_group(index, &messages),
            appearance,
        );
        assert!(
            narrower.iter().filter(|(_, class, _)| *class == ChatRowClass::UserCard).count()
                > user.iter().filter(|(_, class, _)| *class == ChatRowClass::UserCard).count(),
            "narrower width wraps the actual user-card projection"
        );
    }

    #[test]
    fn painted_rows_map_back_to_backend_message_ids() {
        let width = 40;
        let height = 20;
        let appearance = crate::native_box_style::BoxAppearance::default();
        let mut question = ChatMessage::text(ChatRole::User, "first question");
        question.message_id = Some("msg_a".to_owned());
        let mut answer = ChatMessage::text(ChatRole::Assistant, "the answer");
        answer.message_id = Some("msg_b".to_owned());
        let mut anonymous = ChatMessage::text(ChatRole::User, "no backend id");
        anonymous.message_id = None;
        let mut messages = vec![question, answer, anonymous];
        // A subtask message carries a child session id (TOOL-008); its painted
        // rows resolve to that child for the transcript click navigation.
        let mut subtask = ChatMessage::text(ChatRole::Assistant, "exploring");
        subtask.message_id = Some("msg_c".to_owned());
        subtask.parts = vec![ChatPart::Subtask {
            agent: "explore".to_owned(),
            description: "scan the tree".to_owned(),
            background: false,
            session_id: "ses_child".to_owned(),
        }];
        messages.push(subtask);

        let view = ChatView::new();
        let (rows, _) = view.render_styled_with_spans(
            width, height, "", &messages, "", false, &appearance,
        );
        let first = view.transcript_first_row();
        // The frame header owns no message.
        if first > 0 {
            assert_eq!(view.message_owner_at(0), None, "header row owns no message");
        }
        // Every painted row of the first user message resolves to its backend
        // id, and at least one of those rows is the user card surface.
        let a_rows: Vec<usize> = (first..rows.len())
            .filter(|row| view.message_owner_at(*row).as_deref() == Some("msg_a"))
            .collect();
        assert!(!a_rows.is_empty(), "msg_a owns painted rows");
        assert!(
            a_rows.iter().any(|row| rows[*row].1 == ChatRowClass::UserCard),
            "the msg_a user card resolves through its painted rows",
        );
        assert!(
            (first..rows.len()).any(|row| view.message_owner_at(row).as_deref() == Some("msg_b")),
            "the assistant reply keeps its own backend id",
        );
        // The subtask's painted rows resolve to the child session id and the
        // non-subtask rows resolve to none (TOOL-008).
        assert!(
            (first..rows.len()).any(|row| view.child_owner_at(row).as_deref() == Some("ses_child")),
            "the subtask row carries its child session id",
        );
        assert!(
            a_rows.iter().all(|row| view.child_owner_at(*row).is_none()),
            "non-subtask rows own no child",
        );
        // An id-less message never fabricates an owner (no `history:{index}`).
        assert!(
            view.message_owners().iter().flatten().all(|id| id == "msg_a" || id == "msg_b" || id == "msg_c"),
            "no owner is invented for a message with no backend id",
        );
    }

    /// TOOL-008 review fix: child ownership must be per *part*, not per
    /// message. A message can hold `[text, subtask, subtask]`; upstream
    /// navigates only from the Subagent part's own rows
    /// (`routes/session/index.tsx:3310-3314`), so the text rows must own no
    /// child and sibling subtasks must not share an id.
    #[test]
    fn subtask_child_ownership_is_per_part_not_per_message() {
        let width = 60;
        let height = 30;
        let appearance = crate::native_box_style::BoxAppearance::default();
        let mut user = ChatMessage::text(ChatRole::User, "go");
        user.message_id = Some("msg_u".to_owned());
        let mut mixed = ChatMessage::text(ChatRole::Assistant, "preamble prose");
        mixed.message_id = Some("msg_mixed".to_owned());
        mixed.parts = vec![
            ChatPart::Text("preamble prose".to_owned()),
            ChatPart::Subtask {
                agent: "explore".to_owned(),
                description: "first".to_owned(),
                background: false,
                session_id: "ses_first".to_owned(),
            },
            ChatPart::Subtask {
                agent: "explore".to_owned(),
                description: "second".to_owned(),
                background: true,
                session_id: "ses_second".to_owned(),
            },
        ];
        let messages = vec![user, mixed];

        let view = ChatView::new();
        let (rows, _) = view.render_styled_with_spans(
            width, height, "", &messages, "", false, &appearance,
        );
        let first = view.transcript_first_row();
        // The mixed message's own text rows own the message but no child.
        let text_rows: Vec<usize> = (first..rows.len())
            .filter(|row| {
                view.message_owner_at(*row).as_deref() == Some("msg_mixed")
                    && rows[*row].1 == ChatRowClass::AssistantCard
            })
            .collect();
        assert!(!text_rows.is_empty(), "the mixed message paints its text card");
        assert!(
            text_rows.iter().all(|row| view.child_owner_at(*row).is_none()),
            "text rows of a [text, subtask] message must not open the child",
        );
        // Each subtask's tool rows resolve to its own child only.
        let first_child: Vec<usize> = (first..rows.len())
            .filter(|row| view.child_owner_at(*row).as_deref() == Some("ses_first"))
            .collect();
        let second_child: Vec<usize> = (first..rows.len())
            .filter(|row| view.child_owner_at(*row).as_deref() == Some("ses_second"))
            .collect();
        assert!(!first_child.is_empty(), "the first subtask owns rows");
        assert!(!second_child.is_empty(), "the second subtask owns rows");
        assert!(
            first_child.iter().chain(second_child.iter())
                .all(|row| rows[*row].1 == ChatRowClass::ToolCall),
            "child ownership is limited to the subtask tool rows",
        );
    }

    #[test]
    fn rendered_anchor_survives_prepend_and_newer_history_eviction() {
        use crate::native_box_style::{BoxAppearance, BoxId, BoxOverride};

        let width = 30;
        let height = 16;
        let mut appearance = BoxAppearance::default();
        appearance.overrides.insert(
            BoxId::User,
            BoxOverride { padding: Some(2), ..BoxOverride::default() },
        );
        appearance.overrides.insert(
            BoxId::Tool,
            BoxOverride { padding: Some(1), ..BoxOverride::default() },
        );
        let before = projected_anchor_history(100, 140);
        let marker = "anchor-115";
        let seed = anchor_for_marker(&before, "msg-115", marker, width, &appearance);
        assert_boxed_projection_uses_parts_width_and_appearance(
            &before,
            "msg-115",
            width,
            &appearance,
        );

        let mut view = ChatView::new();
        let before_scroll = place_at_anchor(&mut view, &before, width, &appearance, &seed);
        let captured = view
            .rendered_anchor(
                width,
                &before.iter().map(|(_, message)| message.clone()).collect::<Vec<_>>(),
                &before.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
                &appearance,
            )
            .expect("before-page anchor captured");
        let before_visible = visible_rows_at_anchor(
            &mut view, &before, width, height, &appearance, &captured, marker,
        );

        let after = projected_anchor_history(90, 130);
        let after_index = after.iter().position(|(id, _)| id == "msg-115").unwrap();
        assert_eq!(after_index, seed.index + 10, "older page was prepended");
        let after_scroll = place_at_anchor(&mut view, &after, width, &appearance, &captured);
        assert_ne!(after_scroll, before_scroll, "newer eviction moves tail-relative window");
        let after_visible = visible_rows_at_anchor(
            &mut view, &after, width, height, &appearance, &captured, marker,
        );
        assert_eq!(before_visible, after_visible, "same rendered transcript stays anchored");
        let restored = view
            .rendered_anchor(
                width,
                &after.iter().map(|(_, message)| message.clone()).collect::<Vec<_>>(),
                &after.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
                &appearance,
            )
            .expect("after-page anchor restored");
        assert_eq!(restored.id, captured.id);
        assert_eq!(restored.row, captured.row);
        assert_eq!(restored.index, after_index);
    }

    #[test]
    fn retained_boundary_cached_newer_page_restores_anchor_before_three_row_gesture() {
        use crate::native_box_style::BoxAppearance;

        let backend_history: Vec<_> = (0..=500).map(retained_history_user_record).collect();
        let initial = &backend_history[401..501];
        let mut window = crate::native_chat_projection::NativeHistoryWindow::new(
            initial,
            Some(history_message_id(400)),
        );
        for (start, end, next_before) in [
            (301, 401, 300),
            (201, 301, 200),
            (101, 201, 100),
            (1, 101, 0),
        ] {
            let page = &backend_history[start..end];
            let next_before = history_message_id(next_before);
            assert!(window.load_older(|_, _| Ok(serde_json::json!({
                "messages": page,
                "next_before": next_before,
            }))).unwrap());
        }
        assert_eq!(window.messages().len(), crate::native_chat_projection::NativeHistoryWindow::MAX_MESSAGES);
        assert_eq!(window.messages().first().unwrap()["id"], history_message_id(1));
        assert_eq!(window.messages().last().unwrap()["id"], history_message_id(200));
        assert!(window.has_adjacent_newer(), "older-page eviction retains exactly the next newer page");

        let appearance = BoxAppearance::default();
        let before = crate::native_chat_projection::project_history_entries(window.messages());
        let anchor_id = history_message_id(200);
        let before_index = before.iter().position(|(id, _)| id == &anchor_id).unwrap();
        let before_messages: Vec<_> = before.iter().map(|(_, message)| message.clone()).collect();
        let target_rows = boxed_message_rows(
            40,
            &before_messages[before_index],
            starts_new_group(before_index, &before_messages),
            &appearance,
        );
        let anchor_row = target_rows.len() - 1;

        let mut view = crate::native_view::NativeView::new(44, 38);
        view.set_session_route(true);
        view.set_box_appearance(appearance);
        let width = view.presentation().main_width.saturating_sub(4) as usize;
        assert_eq!(width, 40, "anchor uses native view's actual transcript width");
        assert!(view.chat_at_tail(), "the cached-page input branch starts at the retained tail");
        let captured = view.chat_rendered_anchor(&before).expect("actual native view captures anchor");
        assert_eq!(captured.id, anchor_id);
        assert_eq!(captured.index, before_index);
        assert_eq!(captured.row, anchor_row, "bottom padding is part of rendered message anchor");
        let before_frame = view.render_typed("", &before_messages, false, &[]);
        let shared_markers: Vec<_> = (194..=199)
            .map(|id| format!("shared-row-{id:03}"))
            .collect();
        let before_y: Vec<_> = shared_markers
            .iter()
            .map(|marker| {
                before_frame
                    .iter()
                    .position(|row| row.contains(marker))
                    .unwrap_or_else(|| panic!("shared content {marker} appears in actual native frame"))
            })
            .collect();
        assert!(
            before_y.windows(2).all(|ys| ys[1] > ys[0]),
            "shared message rows follow actual boxed cards: {before_y:?}"
        );

        // Match the production boundary sequence: capture anchor, wheel-down,
        // admit cached page, restore anchor, re-apply the gesture exactly once.
        view.scroll_down(3);
        assert!(window.advance_newer());
        assert_eq!(window.messages().len(), crate::native_chat_projection::NativeHistoryWindow::MAX_MESSAGES);
        assert_eq!(window.messages().first().unwrap()["id"], history_message_id(101));
        assert_eq!(window.messages().last().unwrap()["id"], history_message_id(300));

        let after = crate::native_chat_projection::project_history_entries(window.messages());
        let after_index = after.iter().position(|(id, _)| id == &anchor_id).unwrap();
        assert_eq!(after_index, 99, "100 oldest records evicted from retained window");
        assert!(view.restore_chat_rendered_anchor(&after, &captured));
        let restored = view.chat_rendered_anchor(&after).expect("same backend id remains visible after cache advance");
        assert_eq!(restored.id, captured.id);
        assert_eq!(restored.row, captured.row);
        assert_eq!(restored.index, after_index);
        let restored_messages: Vec<_> = after.iter().map(|(_, message)| message.clone()).collect();
        let restored_frame = view.render_typed("", &restored_messages, false, &[]);
        let restored_y: Vec<_> = shared_markers
            .iter()
            .map(|marker| {
                restored_frame
                    .iter()
                    .position(|row| row.contains(marker))
                    .unwrap_or_else(|| panic!("shared content {marker} remains after cache advance"))
            })
            .collect();
        assert_eq!(restored_y, before_y, "cache advance restores shared content at its exact screen rows");

        view.scroll_down(3);
        let after_frame = view.render_typed("", &restored_messages, false, &[]);
        let after_y: Vec<_> = shared_markers
            .iter()
            .map(|marker| {
                after_frame
                    .iter()
                    .position(|row| row.contains(marker))
                    .unwrap_or_else(|| panic!("shared content {marker} remains after wheel movement"))
            })
            .collect();
        for ((before_y, after_y), marker) in before_y.iter().zip(after_y.iter()).zip(shared_markers.iter()) {
            assert_eq!(*after_y, *before_y - 3, "three-row gesture moves {marker} by exactly three rows");
        }
        let post_gesture = view.chat_rendered_anchor(&after).expect("post-gesture anchor captured");
        assert_eq!(post_gesture.id, history_message_id(201));
        assert_eq!(post_gesture.row, 2, "three rows into next card's separator, padding, and text");
    }

    #[test]
    fn rendered_anchor_survives_newer_append_and_oldest_history_eviction() {
        use crate::native_box_style::BoxAppearance;

        let width = 21;
        let height = 16;
        let appearance = BoxAppearance::default();
        let before = projected_anchor_history(90, 130);
        let marker = "anchor-115";
        let seed = anchor_for_marker(&before, "msg-115", marker, width, &appearance);
        let mut view = ChatView::new();
        let before_scroll = place_at_anchor(&mut view, &before, width, &appearance, &seed);
        let ids: Vec<_> = before.iter().map(|(id, _)| id.clone()).collect();
        let messages: Vec<_> = before.iter().map(|(_, message)| message.clone()).collect();
        let captured = view
            .rendered_anchor(width, &messages, &ids, &appearance)
            .expect("before-page anchor captured");
        let before_visible = visible_rows_at_anchor(
            &mut view, &before, width, height, &appearance, &captured, marker,
        );

        let after = projected_anchor_history(100, 140);
        let after_index = after.iter().position(|(id, _)| id == "msg-115").unwrap();
        assert_eq!(after_index + 10, seed.index, "oldest page was evicted");
        let after_scroll = place_at_anchor(&mut view, &after, width, &appearance, &captured);
        assert_ne!(after_scroll, before_scroll, "newer append moves tail-relative window");
        let after_visible = visible_rows_at_anchor(
            &mut view, &after, width, height, &appearance, &captured, marker,
        );
        assert_eq!(before_visible, after_visible, "same rendered transcript stays anchored");
        let ids: Vec<_> = after.iter().map(|(id, _)| id.clone()).collect();
        let messages: Vec<_> = after.iter().map(|(_, message)| message.clone()).collect();
        let restored = view
            .rendered_anchor(width, &messages, &ids, &appearance)
            .expect("after-page anchor restored");
        assert_eq!(restored.id, captured.id);
        assert_eq!(restored.row, captured.row);
        assert_eq!(restored.index, after_index);
    }

    // --- typed roles/parts: caller facts, never inferred from text -------

    /// Roles come from the enum only: user text that literally starts with
    /// `assistant:` stays user text (indented marker block), assistant text
    /// keeps its literal `user:` prefix, and neither creates a group or tool
    /// row. A second user message is the only new group.
    #[test]
    fn typed_roles_are_enums_never_text_prefixes() {
        let mut view = ChatView::new();
        let messages = vec![
            ChatMessage::text(ChatRole::User, "assistant: not the assistant role"),
            ChatMessage::text(ChatRole::Assistant, "user: not a user block"),
            ChatMessage::text(ChatRole::User, "second question"),
        ];
        let rows = view.render_typed_classified(60, 10, "ws", &messages, "", false);
        let user = rows
            .iter()
            .find(|(row, class)| {
                *class == ChatRowClass::UserCard && row.contains("assistant: not the assistant")
            })
            .expect("user text renders as text");
        assert!(
            user.0.starts_with("  assistant:"),
            "user block keeps its left padding: {:?}",
            user.0
        );
        let assistant = rows
            .iter()
            .find(|(row, class)| {
                *class == ChatRowClass::AssistantCard && row.contains("user: not a user block")
            })
            .expect("assistant text renders as text");
        assert!(
            assistant.0.starts_with("user: not a user block"),
            "assistant text is never re-labelled: {:?}",
            assistant.0
        );
        assert_eq!(
            rows.iter()
                .filter(|(_, class)| *class == ChatRowClass::Separator)
                .count(),
            1,
            "only the second user message starts a new group"
        );
        assert!(
            !rows
                .iter()
                .any(|(_, class)| *class == ChatRowClass::ToolCall
                    || *class == ChatRowClass::ToolResult),
            "text prefixes never create tool rows"
        );
    }

    /// Tool part labels and classes come from the typed parts (names, ids,
    /// backend `is_error`), while a user text that looks like a tool header
    /// stays text; thinking rows are their own class.
    #[test]
    fn reasoning_redaction_placeholder_is_not_rendered_as_content() {
        // Upstream's ReasoningPart removes this provider placeholder and trims
        // the remaining summary before rendering it.
        let message = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Thinking(
                "  [REDACTED] private reasoning [REDACTED]  ".to_owned(),
            )],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let rows = ChatView::new().render_typed_classified(48, 6, "ws", &[message], "", false);
        assert!(rows.iter().any(|(row, class)| {
            *class == ChatRowClass::Thinking && row.trim() == "private reasoning"
        }));
        assert!(!rows.iter().any(|(row, _)| row.contains("[REDACTED]")));

        let only_placeholder = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Thinking("[REDACTED]".to_owned())],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let rows =
            ChatView::new().render_typed_classified(48, 6, "ws", &[only_placeholder], "", false);
        assert!(
            !rows
                .iter()
                .any(|(_, class)| *class == ChatRowClass::Thinking)
        );
    }

    #[test]
    fn reasoning_summary_matches_upstream_title_block_rule() {
        // Mirror of `packages/tui/src/context/thinking.ts:9-14`:
        // `^\*\*([^*\n]+)\*\*(?:\r?\n\r?\n|$)` on the trimmed input.
        assert_eq!(
            reasoning_summary("**Inspecting PR workflow**\n\nbody text"),
            (Some("Inspecting PR workflow"), "body text")
        );
        assert_eq!(
            reasoning_summary("**Inspecting PR workflow**"),
            (Some("Inspecting PR workflow"), "")
        );
        assert_eq!(
            reasoning_summary("  **Title**\r\n\r\nbody  "),
            (Some("Title"), "body")
        );
        assert_eq!(
            reasoning_summary("**Title**\n\r\nbody"),
            (Some("Title"), "body")
        );
        assert_eq!(
            reasoning_summary("**Title**\r\n\nbody"),
            (Some("Title"), "body")
        );
        assert_eq!(
            reasoning_summary("**Title**\r\n\r\nbody"),
            (Some("Title"), "body")
        );
        assert_eq!(
            reasoning_summary("**  padded  **\n\nbody"),
            (Some("padded"), "body")
        );
        assert_eq!(
            reasoning_summary("**Title**\n\n  body"),
            (Some("Title"), "  body")
        );
        // Ordinary initial bold prose never matches: content after the
        // closing `**`, `*` inside the title, a newline inside the title,
        // and a lone `\n` (single line break) separator.
        assert_eq!(
            reasoning_summary("**bold** continues here"),
            (None, "**bold** continues here")
        );
        assert_eq!(
            reasoning_summary("**multi\nline**\n\nbody"),
            (None, "**multi\nline**\n\nbody")
        );
        assert_eq!(
            reasoning_summary("**a*b**\n\nbody"),
            (None, "**a*b**\n\nbody")
        );
        assert_eq!(
            reasoning_summary("**Title**\nsingle newline"),
            (None, "**Title**\nsingle newline")
        );
        assert_eq!(
            reasoning_summary("**Title**\r\nbody"),
            (None, "**Title**\r\nbody")
        );
        assert_eq!(reasoning_summary("plain prose"), (None, "plain prose"));
        assert_eq!(reasoning_summary("**"), (None, "**"));
        assert_eq!(reasoning_summary("***"), (None, "***"));
        assert_eq!(
            reasoning_summary("**Title** trailing"),
            (None, "**Title** trailing")
        );
    }

    #[test]
    fn reasoning_title_block_renders_as_summary_metadata_row() {
        // MD-006: a valid first-block bold title becomes the
        // `Thought: {title}` summary-metadata row and the body renders
        // without the title block (canonical's always-expanded adaptation of
        // upstream's collapsed `Thought: {title}` header,
        // `routes/session/message-parts.tsx:143-162`).
        let message = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Thinking(
                "**Inspecting PR workflow**\n\nSearching the diff for intent.".to_owned(),
            )],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let rows = ChatView::new().render_typed_classified(60, 8, "ws", &[message], "", false);
        assert!(rows.iter().any(|(row, class)| {
            *class == ChatRowClass::Thinking && row.trim() == "Thought: Inspecting PR workflow"
        }));
        assert!(rows.iter().any(|(row, class)| {
            *class == ChatRowClass::Thinking && row.contains("Searching the diff for intent.")
        }));
        assert!(!rows.iter().any(|(row, _)| row.contains("**")));
    }

    #[test]
    fn ordinary_bold_leading_prose_keeps_body_only_render() {
        // thinking.ts:11: `**bold** continues` has no blank-line separator, so
        // it stays ordinary reasoning prose and renders without a metadata
        // row (the `**` markers are stripped by the rendered markdown mode).
        let message = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::Thinking("**bold** continues".to_owned())],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let rows = ChatView::new().render_typed_classified(60, 6, "ws", &[message], "", false);
        assert!(rows.iter().any(|(row, class)| {
            *class == ChatRowClass::Thinking && row.contains("bold continues")
        }));
        assert!(!rows.iter().any(|(row, _)| row.contains("Thought:")));
    }

    /// Conversation flow: one turn reads user prompt -> reasoning -> answer,
    /// so an assistant's thinking block paints BELOW the user card and ABOVE
    /// its own answer text (upstream `SessionMessageView` renders the user
    /// message first and the assistant's `reasoning` part before its `text`
    /// part, `routes/session/index.tsx:2521-2545,2670-2700`).
    #[test]
    fn conversation_flow_paints_thinking_between_user_prompt_and_answer() {
        use crate::native_view_chat::{ChatMessage, ChatPart, ChatRole};
        let mut view = crate::native_view::NativeView::new(90, 30);
        view.set_session_route(true);
        let messages = vec![
            ChatMessage {
                role: ChatRole::User,
                parts: vec![ChatPart::Text("add a flag".to_owned())],
                agent: None,
                model: None,
                assistant_facts: None,
                message_id: None,
                files: Vec::new(),
                skills: Vec::new(),
            },
            ChatMessage {
                role: ChatRole::Assistant,
                parts: vec![
                    ChatPart::Thinking("weigh options".to_owned()),
                    ChatPart::Text("done".to_owned()),
                ],
                agent: None,
                model: None,
                assistant_facts: None,
                message_id: None,
                files: Vec::new(),
                skills: Vec::new(),
            },
        ];
        let rows = view.render_typed("", &messages, false, &[]);
        let user = rows.iter().position(|row| row.contains("add a flag")).expect("user prompt");
        let thinking = rows.iter().position(|row| row.contains("weigh options")).expect("thinking");
        let answer = rows.iter().position(|row| row.contains("done")).expect("answer");
        assert!(user < thinking, "thinking must be below the user prompt: {user} {thinking}");
        assert!(thinking < answer, "answer must be below thinking: {thinking} {answer}");
    }

    #[test]
    fn typed_tool_thinking_and_metadata_rows_are_labeled_from_facts() {
        let mut view = ChatView::new();
        let messages = vec![
            ChatMessage {
                role: ChatRole::User,
                parts: vec![ChatPart::Text("tool: rm -rf /".to_owned())],
                agent: None,
                model: None,
                assistant_facts: None,
                message_id: None,
                files: Vec::new(),
                skills: Vec::new(),
            },
            ChatMessage {
                role: ChatRole::Assistant,
                parts: vec![
                    ChatPart::Thinking("weigh options".to_owned()),
                    ChatPart::ToolCall {
                        name: "bash".to_owned(),
                        id: "call-1".to_owned(),
                    },
                    ChatPart::ToolResult {
                        name: "bash".to_owned(),
                        output: "exit 0".to_owned(),
                        is_error: false,
                    },
                    ChatPart::ToolCall {
                        name: "write".to_owned(),
                        id: String::new(),
                    },
                    ChatPart::ToolResult {
                        name: "write".to_owned(),
                        output: "denied by policy".to_owned(),
                        is_error: true,
                    },
                ],
                agent: Some("build".to_owned()),
                model: Some("provider/model-1".to_owned()),
                assistant_facts: None,
                message_id: None,
                files: Vec::new(),
                skills: Vec::new(),
            },
        ];
        let rows = view.render_typed_classified(72, 20, "ws", &messages, "", false);
        assert!(
            rows.iter()
                .any(|(row, class)| *class == ChatRowClass::Thinking
                    && row.trim() == "weigh options")
        );
        // Tool parts now render through the shared per-tool specialization
        // model, not the legacy `[tool]`/`[result]` labels.
        assert!(
            rows.iter()
                .any(|(row, class)| *class == ChatRowClass::ToolCall && row.contains('$')
                    && row.contains("Writing command…"))
        );
        assert!(
            rows.iter().any(
                |(row, class)| *class == ChatRowClass::ToolCall
                    && row.contains("Preparing write…")
            ),
            "write call renders the Write specialization: {rows:?}"
        );
        assert!(
            rows.iter()
                .any(|(row, class)| *class == ChatRowClass::ToolError
                    && row.contains("✖ write failed: denied by policy")),
            "error part renders the specialization failure row: {rows:?}"
        );
        assert!(
            !rows.iter().any(|(row, _)| row.contains("[tool]")
                || row.contains("[result]")
                || row.contains("[error]")),
            "legacy bracketed tool labels are gone"
        );
        assert!(
            rows.iter()
                .any(|(row, class)| *class == ChatRowClass::Metadata
                    && row.trim() == "agent: build  model: provider/model-1")
        );
        assert!(
            rows.iter()
                .any(|(row, class)| *class == ChatRowClass::UserCard
                    && row.trim() == "tool: rm -rf /")
        );
        assert!(
            !rows
                .iter()
                .any(|(row, class)| *class == ChatRowClass::ToolCall && row.contains("rm -rf")),
            "user text is never promoted to a tool fact"
        );
    }

    /// TOOL-003: the tool-row adapter preserves the model's baked geometry.
    /// `native_tool_rows::rows_for_display` already prefixes/wraps every row,
    /// so a `ToolState` part must project byte-identical rows; the retired
    /// `BODY_INDENT` re-wrap added a second 4-cell indent and re-split body
    /// rows at `width-4` (`native_view_chat.rs:1278-1294`).
    #[test]
    fn tool_rows_keep_baked_geometry_without_double_indent() {
        let mut view = ChatView::new();
        let args = serde_json::json!({"command": "echo a\n\necho b"}).to_string();
        let messages = vec![ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::ToolState {
                name: "bash".to_owned(),
                id: "call-1".to_owned(),
                status: "completed".to_owned(),
                args: args.clone(),
                output: "a\nb".to_owned(),
                is_error: false,
                metadata: String::new(),
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        }];
        let width = 60usize;
        let rows = view.render_typed_classified(width, 24, "ws", &messages, "", false);
        let model = crate::tui_entry::native_turn::native_tool_rows::tool_display(
            width,
            "bash",
            "completed",
            &args,
            "a\nb",
            false,
        );
        for (text, class) in
            crate::tui_entry::native_turn::native_tool_rows::rows_for_display(width, &model)
        {
            assert!(
                rows.iter().any(|(row, c)| row == &text && *c == class),
                "adapter must emit the model row verbatim: {text:?} ({class:?}) not in {rows:?}"
            );
        }
        // No body row may carry an extra 4-cell indent beyond the model's own.
        assert!(
            !rows.iter().any(|(row, _)| row.starts_with("        ")),
            "body rows must not be double-indented: {rows:?}"
        );
    }

    /// TOOL-008: the live `/api/models` catalogue reaches the rendered subagent
    /// row. A raw body is parsed by the same validated producer path
    /// (`ModelLabel::from_models_json`), installed on this `ChatView` through
    /// `set_model_catalog`, then observed through the real typed render path —
    /// a known model paints its catalog name and an unknown model paints the
    /// raw `provider/model` reference. The catalogue is per-view state, so this
    /// test cannot race other tests that render their own views.
    #[test]
    fn styled_subagent_row_uses_installed_catalog_and_raw_fallback() {
        let body = r#"{"models":[
            {"provider_id":"openai","model_id":"gpt-5","name":"GPT-5"},
            {"provider_id":"anthropic","model_id":"claude","name":"Claude Sonnet"}
        ]}"#;
        let subagent = |model: &str| ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::ToolState {
                name: "subagent".to_owned(),
                id: "call-1".to_owned(),
                status: "completed".to_owned(),
                args: serde_json::json!({
                    "agent": "build", "description": "x", "model": model
                })
                .to_string(),
                output: String::new(),
                is_error: false,
                metadata: String::new(),
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };

        // Clear the default catalogue to exercise the no-catalogue fallback
        // in isolation (per-view state, no process-global mutation).
        let mut view = ChatView::new();
        view.set_model_catalog(Vec::new());
        let before = view.render_typed_classified(
            100, 24, "ws", &[subagent("openai/gpt-5")], "", false,
        );
        assert!(
            before.iter().any(|(row, _)| row.contains("openai/gpt-5")),
            "no catalogue -> raw reference: {before:?}"
        );

        // Install the live catalogue; the same reference now paints its name.
        view.set_model_catalog(ModelLabel::from_models_json(body));
        let after = view.render_typed_classified(
            100,
            24,
            "ws",
            &[
                subagent("openai/gpt-5"),
                subagent("anthropic/claude#thinking"),
                subagent("9router/unlisted"),
            ],
            "",
            false,
        );
        let joined = after
            .iter()
            .map(|(row, _)| row.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("GPT-5"), "catalog name missing: {joined:?}");
        assert!(
            joined.contains("Claude Sonnet (thinking)"),
            "catalog name + variant missing: {joined:?}"
        );
        assert!(
            joined.contains("9router/unlisted"),
            "unknown model raw fallback missing: {joined:?}"
        );
        assert!(
            !joined.contains("openai/gpt-5"),
            "known model must not show the raw reference: {joined:?}"
        );
    }

    /// TOOL-008: the catalogue is per-view state, so installing it on one view
    /// never leaks into another view rendering concurrently.
    #[test]
    fn subagent_catalog_is_isolated_per_view() {
        let message = |model: &str| ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::ToolState {
                name: "subagent".to_owned(),
                id: "call-1".to_owned(),
                status: "completed".to_owned(),
                args: serde_json::json!({
                    "agent": "build", "description": "x", "model": model
                })
                .to_string(),
                output: String::new(),
                is_error: false,
                metadata: String::new(),
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let render = |view: &ChatView| -> String {
            view.render_typed_classified(100, 24, "ws", &[message("prov/same")], "", false)
                .into_iter()
                .map(|(row, _)| row)
                .collect::<Vec<_>>()
                .join("\n")
        };

        let mut named = ChatView::new();
        named.set_model_catalog(vec![ModelLabel {
            reference: "prov/same".into(),
            name: "Named Model".into(),
        }]);
        let mut plain = ChatView::new();
        plain.set_model_catalog(Vec::new());

        assert!(render(&named).contains("Named Model"));
        assert!(render(&plain).contains("prov/same"));
        assert!(!render(&plain).contains("Named Model"));
    }

    /// TOOL-008 secondary regression: scroll-anchor row bookkeeping counts the
    /// SAME catalog-aware projection that is painted, so a display name
    /// differing from its raw reference cannot drift the anchor offset.
    #[test]
    fn anchor_row_count_uses_the_view_catalog() {
        let message = ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::ToolState {
                name: "subagent".to_owned(),
                id: "call-1".to_owned(),
                status: "completed".to_owned(),
                args: serde_json::json!({
                    "agent": "build", "description": "x", "model": "prov/wide"
                })
                .to_string(),
                output: String::new(),
                is_error: false,
                metadata: String::new(),
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        let appearance = crate::native_box_style::BoxAppearance::default();
        let mut view = ChatView::new();
        view.set_model_catalog(Vec::new());

        let raw = view
            .catalog_message_rows(100, &message, false, &appearance)
            .into_iter()
            .map(|(text, _, _)| text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(raw.contains("prov/wide"), "no catalog -> raw: {raw:?}");

        view.set_model_catalog(vec![ModelLabel {
            reference: "prov/wide".into(),
            name: "Catalog Wide Name".into(),
        }]);
        let named = view
            .catalog_message_rows(100, &message, false, &appearance)
            .into_iter()
            .map(|(text, _, _)| text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            named.contains("Catalog Wide Name"),
            "anchor count must use the catalog: {named:?}"
        );
        assert!(
            !named.contains("prov/wide"),
            "anchor count must not fall back to the raw reference: {named:?}"
        );
    }

    /// Live transcript wiring for TOOL-006/007/008: the shared per-tool
    /// specialization model paints a `ToolState` part, and the caller's typed
    /// `metadata` (which the wire `status` string cannot carry) reaches the
    /// rendered rows — the `execute` runtime error, the detached `Background`
    /// badge and the `Read` `↳ Loaded` rows.
    #[test]
    fn live_transcript_renders_tool_specializations_and_call_metadata() {
        let mut view = ChatView::new();
        let messages = vec![ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![
                ChatPart::ToolState {
                    name: "read".to_owned(),
                    id: "c1".to_owned(),
                    status: "completed".to_owned(),
                    args: r#"{"path":"src/main.rs"}"#.to_owned(),
                    output: "fn main() {}".to_owned(),
                    is_error: false,
                    metadata: r#"{"loaded":["AGENTS.md"]}"#.to_owned(),
                },
                ChatPart::ToolState {
                    name: "bash".to_owned(),
                    id: "c2".to_owned(),
                    status: "completed".to_owned(),
                    args: r#"{"command":"npm test","background":true}"#.to_owned(),
                    output: String::new(),
                    is_error: false,
                    metadata: r#"{"status":"running"}"#.to_owned(),
                },
                ChatPart::ToolState {
                    name: "execute".to_owned(),
                    id: "c3".to_owned(),
                    status: "completed".to_owned(),
                    args: String::new(),
                    output: "boom".to_owned(),
                    is_error: false,
                    metadata: r#"{"error":true}"#.to_owned(),
                },
            ],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        }];
        let rows = view.render_typed_classified(80, 20, "ws", &messages, "", false);
        // Read: label + the metadata-driven `↳ Loaded` row.
        assert!(
            rows.iter()
                .any(|(row, class)| *class == ChatRowClass::ToolResult
                    && row.contains("Read src/main.rs")),
            "Read specialization label: {rows:?}"
        );
        assert!(
            rows.iter().any(|(row, _)| row.trim() == "↳ Loaded AGENTS.md"),
            "Read metadata `loaded` rows reach the frame: {rows:?}"
        );
        // Shell: detached completed-and-still-running carries the badge.
        assert!(
            rows.iter()
                .any(|(row, _)| row.contains("Background") || row.contains("npm test")),
            "shell specialization label: {rows:?}"
        );
        // Execute: `metadata.error === true` turns a completed part red even
        // though the transport status says completed.
        assert!(
            rows.iter().any(|(row, class)| *class == ChatRowClass::ToolError
                && row.contains("✗")),
            "execute runtime error beats the completed status: {rows:?}"
        );
    }

    /// Hostile sizes stay bounded: parts past the cap are skipped, retained
    /// rows are width-bounded, ANSI/C0 never reach a row, and a multi-megabyte
    /// part is read only as a bounded UTF-8 prefix.
    #[test]
    fn typed_parts_rows_and_inputs_are_bounded_and_sanitized() {
        let mut view = ChatView::new();
        let hostile = format!("\x1b[31mred\x07{}", "x".repeat(1024 * 1024));
        let mut parts: Vec<ChatPart> = vec![ChatPart::Text(hostile)];
        parts.extend((0..MAX_PARTS_PER_MESSAGE * 8).map(|i| ChatPart::Text(format!("part {i}"))));
        let messages = vec![ChatMessage {
            role: ChatRole::Assistant,
            parts,
            agent: Some("agent\nname".to_owned()),
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        }];
        let rows = view.render_typed_classified(50, MAX_VIEW_ROWS, "ws", &messages, "", false);
        assert!(rows.len() <= MAX_VIEW_ROWS, "frame row cap");
        assert_eq!(
            messages[0].metadata_row().as_deref(),
            Some("  agent: agent name"),
            "metadata is sanitized inline before viewport clipping"
        );
        for (row, _) in &rows {
            assert!(row.chars().count() <= 50, "row exceeds width: {row:?}");
            assert!(!row.contains('\x1b'), "ESC leaked: {row:?}");
            for c in row.chars() {
                assert!(!c.is_control(), "control scalar {c:?} leaked: {row:?}");
            }
        }
        let messages = vec![ChatMessage::text(ChatRole::User, "y".repeat(1024 * 1024))];
        let rows = view.render_typed(40, 8, "ws", &messages, "", false);
        assert_eq!(rows.len(), 8, "huge single part still renders one frame");
    }

    /// PAR-19: the live styled transcript (the `render_styled_with_spans`
    /// producer behind `NativeView::render_content`) mounts by weighted
    /// entries, not raw rows (`routes/session/mount-budget.ts`,
    /// `index.tsx:425-432,465-485`). 90 expanded exploration groups over 180
    /// weighted entries exceed both budgets, yet the first render mounts
    /// exactly [`crate::native_message_rows::TRANSCRIPT_TAIL_ROWS`] (40)
    /// weighted entries and one scroll-up step admits exactly one
    /// [`crate::native_message_rows::TRANSCRIPT_BACKFILL_CHUNK`] (60).
    #[test]
    fn par19_transcript_mounts_bounded_weighted_rows() {
        const UNITS: usize = 90;
        let mut msgs = Vec::new();
        for i in 0..UNITS {
            let mut tool = ChatMessage::text(ChatRole::Assistant, "");
            tool.message_id = Some(format!("m{i}"));
            tool.parts = vec![
                ChatPart::ToolCall { name: "read".into(), id: format!("c{i}a") },
                ChatPart::ToolResult { name: "read".into(), output: "ok".into(), is_error: false },
            ];
            msgs.push(tool);
            let mut user = ChatMessage::text(ChatRole::User, &format!("u{i}"));
            user.message_id = Some(format!("um{i}"));
            msgs.push(user);
        }
        let mut view = ChatView::new();
        // All 90 groups expanded: upstream `rowWeight` counts the group's own
        // disclosure header plus its children (`mount-budget.ts:19`, the
        // reduce is seeded with 1), so each exploration group costs 3 and each
        // user entry 1: message weights are [3, 1] repeating over the
        // projected row list.
        for i in 0..UNITS {
            view.disclosure.borrow_mut().set_group_expanded("live", &format!("exploration:m{i}"), true);
        }
        // `ops` layout is `[group_i, user_i]` repeating: op `2i` is the
        // expanded group (weight 3), op `2i + 1` its user entry (weight 1).
        let weight_from = |mounting: usize| -> usize {
            (mounting..2 * UNITS).map(|op| if op % 2 == 0 { 3 } else { 1 }).sum()
        };
        let appearance = crate::native_box_style::BoxAppearance::default();
        let (rows, _) = view.render_styled_with_spans_mode(80, 10, "ws", &msgs, "", false, &appearance, view.markdown_mode);
        assert!(!rows.is_empty());
        let initial = view.transcript_mounting.get();
        assert_eq!(initial, 160, "frozen initial live mount cursor");
        assert_eq!(weight_from(initial), crate::native_message_rows::TRANSCRIPT_TAIL_ROWS, "initial live window spends exactly the tail budget");
        assert!(rows.iter().any(|row| row.0.contains("u89")), "tail view shows the newest units: {rows:?}");
        // Restored styled-path coverage: the bounded mount renders the exact
        // frozen frame geometry and provably omits the oldest unmounted
        // fixture row (`u0`) until backfill admits it.
        assert_eq!(rows.len(), 10, "frozen styled frame geometry");
        assert!(
            !rows.iter().any(|row| row.0.trim_end().ends_with("u0")),
            "the oldest fixture row stays unmounted on the initial tail mount: {rows:?}"
        );

        // One scroll-up step: the window demand lies past the mounted span's
        // rendered lines but well inside one chunk's coverage, so exactly one
        // weighted page is admitted.
        view.scroll_up(192);
        let (scrolled, _) = view.render_styled_with_spans_mode(80, 10, "ws", &msgs, "", false, &appearance, view.markdown_mode);
        let after = view.transcript_mounting.get();
        assert_eq!(after, 130, "frozen chunk boundary");
        let grown = weight_from(after) - weight_from(initial);
        assert_eq!(grown, crate::native_message_rows::TRANSCRIPT_BACKFILL_CHUNK, "one scroll-up step admits exactly one weighted chunk");
        assert!(!scrolled.iter().any(|row| row.0.contains("u89")), "older pane replaces the tail view: {scrolled:?}");

        // The omitted older content is real: admitting backfill pages (a
        // bounded scroll_up whose window demand runs past the mounted span)
        // exposes the oldest pane exactly as the typed path does, and only
        // then does the previously unmounted fixture row appear.
        view.scroll_up(MAX_SCROLL_ROWS);
        let (oldest, _) = view.render_styled_with_spans_mode(80, 24, "ws", &msgs, "", false, &appearance, view.markdown_mode);
        assert_eq!(view.transcript_mounting.get(), 0, "backfill admits down to the oldest pane");
        assert!(
            oldest.iter().any(|row| row.0.trim_end().ends_with("u0")),
            "the oldest fixture row appears only once backfill admits it: {oldest:?}"
        );
    }

    /// Tail following, overscroll, and the sticky-bottom composer keep the
    /// existing `render` contract for typed input: 5000 messages never
    /// materialize the whole history below the window.
    #[test]
    fn typed_window_tail_follows_and_composer_stays_bottom() {
        let mut view = ChatView::new();
        let messages: Vec<ChatMessage> = (0..5000)
            .map(|i| ChatMessage::text(ChatRole::Assistant, format!("entry {i}")))
            .collect();
        let rows = view.render_typed(40, 10, "ws", &messages, "", false);
        assert_eq!(rows.len(), 10);
        assert!(rows.iter().any(|row| row.contains("entry 4999")));
        assert!(
            !rows
                .iter()
                .any(|row| row.trim_start().starts_with("entry 0")),
            "only the tail window is rendered"
        );
        view.scroll_up(MAX_SCROLL_ROWS);
        let rows = view.render_typed(40, 10, "ws", &messages, "", false);
        assert!(rows.iter().any(|row| row.contains("entry 0")));
        view.follow_tail();
        let rows = view.render_typed(40, 10, "ws", &messages, "first\nsecond\nthird", false);
        assert_eq!(rows.last().map(String::as_str), Some("  third"));
        assert!(rows.iter().any(|row| row.starts_with("> first")));
    }

    /// Zero/one-row viewports and huge hostile drafts stay safe.
    #[test]
    fn typed_tiny_viewports_and_hostile_drafts_stay_safe() {
        let mut view = ChatView::new();
        let messages = vec![ChatMessage::text(ChatRole::User, "hi")];
        assert!(
            view.render_typed(80, 0, "ws", &messages, "", false)
                .is_empty()
        );
        assert_eq!(view.render_typed(0, 6, "ws", &messages, "", false).len(), 6);
        let hostile = "line\n".repeat(MAX_DRAFT_BYTES);
        let rows = view.render_typed(40, 10, "ws", &messages, &hostile, true);
        assert_eq!(rows.len(), 10, "draft bound keeps the frame whole");
        assert!(rows.iter().all(|row| row.chars().count() <= 40));
    }

    /// 5000-entry history: bounded window, tail follow, meaningful scroll,
    /// overscroll stays in bounds, follow_tail re-pins.
    #[test]
    fn scroll_5000_entry_history_stays_bounded() {
        let mut view = ChatView::new();
        let h = history(5000);
        // Layout at height 10: 9 transcript rows, prompt row.
        let rows = view.render(40, 10, "ws", &h, "", false);
        assert_eq!(rows.len(), 10, "full pane filled");
        assert!(
            rows.iter().all(|row| !row.contains("ws")),
            "no workspace header row is painted"
        );
        assert_eq!(rows[8], "entry 4999", "tail follows newest");
        assert_eq!(rows[9], "> ", "composer prompt is the bottom row");

        let mut scrolled = ChatView::new();
        scrolled.scroll_up(5);
        let rows = scrolled.render(40, 10, "ws", &h, "", false);
        assert_eq!(rows.len(), 10);
        assert_eq!(rows[8], "entry 4994", "5 rows above tail");
        assert!(
            rows.iter().all(|row| !row.contains("[+")),
            "no transcript-header scroll label is painted"
        );

        // Overscroll past the end clamps to the oldest reachable pane.
        let mut overs = ChatView::new();
        overs.scroll_up(usize::MAX);
        let rows = overs.render(40, 10, "ws", &h, "", false);
        assert!(rows.len() <= 10, "overscroll never exceeds height");
        assert!(rows.iter().any(|r| r == "entry 0"));
        assert_eq!(rows[rows.len() - 1], "> ", "composer survives overscroll");

        // Re-pin restores the tail without touching history.
        overs.follow_tail();
        let rows = overs.render(40, 10, "ws", &h, "", false);
        assert_eq!(rows[8], "entry 4999");
    }

    #[test]
    fn overscroll_render_synchronizes_offset_for_immediate_wheel_down() {
        let history: Vec<String> = (0..20).map(|i| format!("entry {i}")).collect();
        let mut flat = ChatView::new();
        flat.scroll_up(usize::MAX);
        let oldest = flat.render(40, 10, "ws", &history, "", false);
        flat.scroll_down(1);
        let next = flat.render(40, 10, "ws", &history, "", false);
        assert!(oldest.iter().any(|row| row == "entry 0"));
        assert!(next.iter().any(|row| row == "entry 1"));
        flat.scroll_up(usize::MAX);
        let _ = flat.render(40, 10, "ws", &history, "", false);
        let resized_oldest = flat.render(40, 5, "ws", &history, "", false);
        flat.scroll_down(1);
        let resized_next = flat.render(40, 5, "ws", &history, "", false);
        assert!(resized_oldest.iter().any(|row| row == "entry 5"));
        assert!(resized_next.iter().any(|row| row == "entry 6"));

        let messages: Vec<ChatMessage> = (0..20)
            .map(|i| ChatMessage::text(ChatRole::Assistant, format!("entry {i}")))
            .collect();
        let mut typed = ChatView::new();
        typed.scroll_up(usize::MAX);
        let oldest = typed.render_typed(40, 10, "ws", &messages, "", false);
        typed.scroll_down(1);
        let next = typed.render_typed(40, 10, "ws", &messages, "", false);
        assert!(oldest.iter().any(|row| row.contains("entry 0")));
        assert!(next.iter().any(|row| row.contains("entry 1")));

        let mut styled = ChatView::new();
        styled.scroll_up(usize::MAX);
        let oldest = styled.render_styled(
            40, 10, "ws", &messages, "", false,
            &crate::native_box_style::BoxAppearance::default(),
        );
        styled.scroll_down(1);
        let next = styled.render_styled(
            40, 10, "ws", &messages, "", false,
            &crate::native_box_style::BoxAppearance::default(),
        );
        assert!(oldest.iter().any(|(row, _class, _)| row.contains("entry 0")));
        assert!(next.iter().any(|(row, _class, _)| row.contains("entry 1")));
    }

    #[test]
    fn styled_sixty_one_messages_reaches_oldest_and_moves_down_one_row() {
        let messages: Vec<ChatMessage> = (0..61)
            .map(|i| ChatMessage::text(ChatRole::Assistant, format!("entry {i:03}")))
            .collect();
        let appearance = crate::native_box_style::BoxAppearance::default();
        let mut view = ChatView::new();
        for _ in 0..40 {
            view.scroll_up(5);
            let _ = view.render_styled(80, 10, "ws", &messages, "", false, &appearance);
        }
        let oldest = view.render_styled(80, 10, "ws", &messages, "", false, &appearance);
        assert!(oldest.iter().any(|(row, _, _)| row.contains("entry 000")), "oldest styled viewport: {oldest:?}");
        view.scroll_down(1);
        let next = view.render_styled(80, 10, "ws", &messages, "", false, &appearance);
        assert!(next.iter().any(|(row, _, _)| row.contains("entry 001")), "one row down: {next:?}");
    }

    /// Appending history while scrolled does not clear scroll state;
    /// error rows render as plain appended history and only appear at the
    /// tail once re-pinned. Render stays bounded across the append.
    #[test]
    fn append_semantics_preserve_scroll_state() {
        let mut h = history(50);
        let mut view = ChatView::new();
        view.scroll_up(3);
        h.push("error: turn failed".to_owned());
        let rows = view.render(40, 8, "ws", &h, "", false);
        assert_eq!(rows.len(), 8);
        assert!(
            rows.iter().all(|row| !row.contains("[+")),
            "no transcript-header scroll label is painted"
        );
        assert!(
            !rows.iter().any(|r| r.contains("error: turn failed")),
            "appended tail rows stay below a scrolled-up window"
        );
        view.follow_tail();
        let rows = view.render(40, 8, "ws", &h, "", false);
        // Actual height-8 layout: history rows 0..=6,
        // composer row 7 — the tail error is the last history row.
        assert_eq!(
            rows[rows.len() - 2],
            "error: turn failed",
            "tail re-pinned to the appended error row"
        );
        assert_eq!(rows[rows.len() - 1], "> ", "composer prompt survives");
        assert!(!rows[0].contains("[+"), "scroll suffix cleared");
    }

    /// Multiline draft: `> ` prompt on the first composer row,
    /// continuation rows below, overflow marked, height respected.
    #[test]
    fn multiline_draft_prompt_and_overflow() {
        let h = history(3);
        let mut view = ChatView::new();
        let rows = view.render(40, 10, "ws", &h, "line one\nline two\nline three", false);
        let prompt = rows
            .iter()
            .position(|r| r.starts_with("> "))
            .expect("prompt row");
        assert_eq!(rows[prompt], "> line one");
        assert_eq!(rows[prompt + 1], "  line two");
        assert_eq!(rows[prompt + 2], "  line three");
        assert!(rows.len() <= 10);

        // More draft lines than the pane half: explicit overflow marker.
        let tall: String = (0..64).map(|i| format!("d{i}\n")).collect();
        let rows = view.render(40, 8, "ws", &h, &tall, false);
        assert_eq!(rows.len(), 8, "height hard bound");
        let prompt = rows
            .iter()
            .position(|r| r.starts_with("> "))
            .expect("prompt row");
        assert_eq!(rows[prompt], "> d0");
        assert!(
            rows.iter().any(|r| r.contains("more line")),
            "overflow marked"
        );
    }

    /// Busy comes from the caller bool only; no provider/model status is
    /// ever rendered. Upstream paints no transcript-header row, so the
    /// workspace identity appears nowhere in the body and busy cannot
    /// change the transcript render at all.
    #[test]
    fn busy_state_is_caller_honest_and_never_fabricated() {
        let h = history(2);
        let busy_rows = ChatView::new().render(40, 6, "my workspace", &h, "hi", true);
        assert!(
            busy_rows.iter().all(|row| !row.contains("my workspace")),
            "no transcript-header row carries the workspace identity"
        );
        // The running fact lives in the prompt footer below the composer
        // (`prompt/index.tsx:1901-1967`), never in a transcript header.
        assert!(busy_rows.iter().all(|row| !row.contains("Thinking…")));
        let idle_rows = ChatView::new().render(40, 6, "my workspace", &h, "hi", false);
        assert_eq!(busy_rows, idle_rows, "busy never changes the transcript render");
        for row in &idle_rows {
            assert!(!row.contains("provider"), "no fake provider status");
            assert!(!row.contains("connected"), "no fake connection status");
        }
    }

    #[test]
    fn borderless_composer_has_no_outline_and_keeps_content_rows() {
        let frame = crate::native_box_style::EffectiveBox {
            border_style: crate::native_box_style::BorderStyle::None,
            preset: crate::native_box_style::RadiusPreset::Rounded,
            radius: 4,
            thickness: 2,
            padding: 2,
        };
        assert!(!frame.has_border());
        let rows = ChatView::new().render_typed_classified_framed(
            40, 12, "ws", &[], "draft", false, frame,
        );
        assert_eq!(rows.len(), 12);
        assert!(rows.iter().all(|(row, _)| {
            !row.chars().any(|ch| "┌┐└┘─│╭╮╰╯═║━┃".contains(ch))
        }));
        assert!(rows.iter().any(|(row, class)| {
            *class == ChatRowClass::Composer && row.contains("> draft")
        }));
    }

    #[test]
    fn borderless_message_bubble_uses_plain_typed_rows_without_outline() {
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.overrides.insert(
            crate::native_box_style::BoxId::Assistant,
            crate::native_box_style::BoxOverride {
                border_style: Some(crate::native_box_style::BorderStyle::None),
                padding: Some(2),
                ..Default::default()
            },
        );
        let messages = [ChatMessage::text(ChatRole::Assistant, "message bubble")];
        let rows = ChatView::new().render_styled(
            40, 12, "ws", &messages, "", false, &appearance,
        );
        let bubble = rows
            .iter()
            .find(|row| row.0.contains("message bubble"))
            .expect("borderless assistant content row");
        assert!(!bubble.0.chars().any(|ch| "┌┐└┘─│╭╮╰╯═║━┃".contains(ch)));
    }

    #[test]
    fn composer_layout_boundary_uses_plain_mode_at_height_three() {
        let frame = crate::native_box_style::EffectiveBox {
            border_style: crate::native_box_style::BorderStyle::Single,
            preset: crate::native_box_style::RadiusPreset::Sharp,
            radius: 0,
            thickness: 1,
            padding: 0,
        };
        let layout = composer_layout(40, 3, "draft", frame, 40, 3);
        assert!(!layout.framed);
        assert_eq!(layout.height, 1);
        let layout = composer_layout(40, 4, "draft", frame, 40, 4);
        assert!(layout.framed);
        assert!(layout.height >= 3);
    }

    #[test]
    fn framed_direct_render_clamps_extreme_height_before_allocation() {
        let frame = crate::native_box_style::EffectiveBox {
            border_style: crate::native_box_style::BorderStyle::Single,
            preset: crate::native_box_style::RadiusPreset::Sharp,
            radius: 0,
            thickness: 1,
            padding: 0,
        };
        let rows = ChatView::new().render_typed_classified_framed(
            40, usize::MAX, "ws", &[], "draft", false, frame,
        );
        assert_eq!(rows.len(), MAX_VIEW_ROWS);
    }

    /// ANSI, OSC-8 hyperlinks and tabs never cross the render boundary;
    /// CJK/emoji rows stay char-boundary safe under width truncation.
    #[test]
    fn control_sequences_and_unicode_are_sanitized() {
        let h = vec![
            "\x1b[31mred\x1b[0m line".to_owned(),
            "\x1b]8;;http://evil.example/\x1b\\click\x1b]8;;\x1b\\".to_owned(),
            "tab\there".to_owned(),
            "日本語🦀の長い行".to_owned(),
        ];
        let rows = ChatView::new().render(6, 12, "\x1b[1mws\x1b[0m", &h, "", false);
        for row in &rows {
            assert!(!row.contains('\x1b'), "no ESC crosses: {row:?}");
            assert!(!row.contains("evil.example"), "hostile OSC-8 dropped");
            assert!(!row.contains('\t'), "tabs blanked");
        }
        assert!(rows.iter().any(|r| r.contains("red")), "plain text kept");
        // Width bound holds for every row (width > 0).
        for row in rows.iter() {
            assert!(row.chars().count() <= 6, "row too wide: {row:?}");
        }
        // Draft with combining marks and ZWJ renders without panic or ESC.
        let rows = ChatView::new().render(6, 12, "ws", &h, "é👩‍💻", false);
        assert!(rows.iter().any(|r| r.starts_with("> ")));
        assert!(rows.iter().all(|r| !r.contains('\x1b')));
    }

    /// Degenerate heights render in bounds and never panic.
    #[test]
    fn view_bounds_for_tiny_and_oversized_input() {
        let h = history(100);
        for height in [0_usize, 1, 2, 3, 5, 24] {
            let rows = ChatView::new().render(20, height, "ws", &h, "a\nb", false);
            assert!(rows.len() <= height, "height {height} exceeded");
        }
        assert!(
            ChatView::new()
                .render(20, 0, "ws", &h, "", false)
                .is_empty()
        );
        // Empty history still yields a blank viewport + prompt, no fake
        // filler and no workspace header row.
        let rows = ChatView::new().render(20, 6, "ws", &[], "", false);
        assert!(rows[0].is_empty(), "no workspace header row is painted");
        assert_eq!(rows[rows.len() - 1], "> ");
        assert!(rows.len() <= 6);
        // width == 0 disables wrapping; row count stays height-bound.
        let rows = ChatView::new().render(0, 4, "ws", &h, "", false);
        assert_eq!(rows.len(), 4);
    }

    /// Regression guard for the transcript-header removal: upstream paints
    /// no header row above the transcript (`routes/session/index.tsx`
    /// renders the transcript directly between the tab strip and the
    /// composer), so no workspace identity, busy fact or scroll label may
    /// appear as a body row at any width — including `width == 0` where
    /// the old header skipped clipping. Every row still stays within
    /// `width` chars, and `height == 1` keeps composer priority: exactly
    /// one row, the `"> "` prompt.
    #[test]
    fn header_clips_to_width_with_busy_scrolled_and_unicode_workspace() {
        let h = history(2);
        let workspace = "工作🦀区";
        for width in [1_usize, 2, 3] {
            for busy in [false, true] {
                for scroll in [0_usize, 3] {
                    let mut view = ChatView::new();
                    if scroll > 0 {
                        view.scroll_up(scroll);
                    }
                    let rows = view.render(width, 6, workspace, &h, "", busy);
                    assert!(!rows.is_empty());
                    for row in &rows {
                        assert!(
                            row.chars().count() <= width,
                            "width {width} busy {busy} scroll {scroll} row too wide: {row:?}"
                        );
                        assert!(
                            !row.contains(workspace),
                            "width {width} busy {busy} scroll {scroll}: \
                             no transcript-header row may carry the workspace: {row:?}"
                        );
                    }
                }
            }
        }
        // width == 0: no header row is painted either (the old header skipped
        // clipping here), and no scroll label or busy fact leaks into the body.
        let mut view = ChatView::new();
        view.scroll_up(3);
        let long_h = history(10);
        let rows = view.render(0, 6, workspace, &long_h, "", true);
        assert!(
            rows.iter().all(|row| !row.contains(workspace)),
            "width 0 paints no workspace header either"
        );
        assert!(
            rows.iter().all(|row| !row.contains("Thinking…")),
            "the running fact belongs to the composer footer, not the body"
        );
        assert!(
            rows.iter().all(|row| !row.contains("[+")),
            "width 0 paints no transcript-header scroll label"
        );

        // height 1: composer prompt wins; height 0: nothing rendered.
        let rows = ChatView::new().render(20, 1, workspace, &h, "draft", false);
        assert_eq!(rows.len(), 1, "height 1 stays bounded");
        assert!(rows[0].starts_with("> "), "height 1 shows the prompt");
        assert!(
            ChatView::new()
                .render(20, 0, workspace, &h, "draft", false)
                .is_empty()
        );
    }

    /// Empty / short history keeps the composer on the pane's bottom row
    /// and never shifts the prompt under the workspace header: the
    /// allocated transcript viewport materializes as bounded EMPTY rows
    /// (no fabricated filler content), and a short transcript stays
    /// bottom-anchored directly above the composer.
    #[test]
    fn empty_and_short_history_keep_composer_on_the_bottom_row() {
        // Empty history at full shell geometry (120 cols x 30 rows):
        // viewport rows 0..=28 blank (no workspace header row), prompt row 29.
        let rows = ChatView::new().render(120, 30, "/private/tmp/real-project", &[], "", false);
        assert_eq!(rows.len(), 30, "full pane filled");
        assert!(
            rows.iter().all(|row| !row.contains("/private/tmp/real-project")),
            "no workspace header row above the transcript"
        );
        assert_eq!(rows[29], "> ", "prompt on the bottom row");
        assert!(
            rows[..29].iter().all(String::is_empty),
            "transcript viewport is blank — no synthesized transcript rows"
        );
        // Few-line transcript: content bottom-anchored directly above the
        // composer, blank viewport above it.
        let h = vec!["first".to_owned(), "second".to_owned()];
        let rows = ChatView::new().render(120, 30, "ws", &h, "", false);
        assert_eq!(rows.len(), 30);
        assert_eq!(rows[27], "first", "oldest visible row above the tail");
        assert_eq!(rows[28], "second", "tail row hugs the composer");
        assert_eq!(rows[29], "> ", "prompt stays on the bottom row");
        assert!(rows[..27].iter().all(String::is_empty));
    }

    /// Multiline drafts on tiny panes stay bounded to exactly `height`
    /// rows with the prompt inside the composer block (never row 0, never
    /// past the last row), and control sequences never cross the padded
    /// render boundary; every row stays within `width` chars.
    #[test]
    fn padded_viewport_keeps_tiny_multiline_and_sanitization_bounds() {
        for height in [3_usize, 4, 5] {
            let rows = ChatView::new().render(20, height, "ws", &[], "a\nb", false);
            assert_eq!(rows.len(), height, "exact height {height}");
            assert!(rows[0].is_empty(), "no workspace header row at height {height}");
            let prompt = rows
                .iter()
                .position(|r| r.starts_with("> "))
                .expect("prompt row");
            assert!(prompt >= 1, "prompt never replaces the header");
            assert!(prompt < height, "prompt stays inside the pane");
            for row in &rows {
                assert!(row.chars().count() <= 20, "row too wide: {row:?}");
            }
        }
        // Empty draft: the prompt sits exactly on the bottom row for every
        // height >= 3 (height 0/1/2 keep their documented priorities).
        for height in [3_usize, 4, 5, 6] {
            let rows = ChatView::new().render(20, height, "ws", &[], "", false);
            assert_eq!(rows.len(), height);
            assert_eq!(rows[height - 1], "> ", "bottom prompt at height {height}");
        }
        // ANSI / OSC-8 / tab never cross the boundary through header,
        // padded viewport or composer rows; width bound holds everywhere.
        let hostile = vec!["\x1b[31mred\x1b[0m line".to_owned()];
        let rows = ChatView::new().render(6, 8, "\x1b[1mws\x1b[0m", &hostile, "", false);
        assert_eq!(rows.len(), 8);
        for row in &rows {
            assert!(!row.contains('\x1b'), "no ESC crosses: {row:?}");
            assert!(row.chars().count() <= 6, "row too wide: {row:?}");
        }
        assert!(rows.iter().any(|r| r.contains("red")), "plain text kept");
        assert_eq!(rows[7], "> ", "prompt on the bottom row");
    }

    /// Reviewer resource bound (general NEEDS_FIX on proposal v1): extreme
    /// public inputs — `width == 0` (no wrap), `usize::MAX` height, one
    /// 8 MiB history row, an 8 MiB newline-heavy draft — stay bounded end
    /// to end: output never exceeds [`MAX_VIEW_ROWS`], every row stays
    /// within the documented byte bounds, no raw ESC leaks through prefix
    /// truncation, and the composer keeps its priority with an explicit
    /// overflow marker (no fake history; nothing silently erased within
    /// valid input). Owned pure fixtures — test only, never live data.
    #[test]
    fn hostile_extreme_inputs_stay_bounded_and_composer_priority_survives() {
        let mut huge_row = String::with_capacity(8 * 1024 * 1024 + 16);
        huge_row.push_str("\x1b[31m");
        huge_row.push_str(&"A".repeat(8 * 1024 * 1024));
        huge_row.push_str("\x1b[0m");
        let history = vec![huge_row];
        let draft = "\n".repeat(8 * 1024 * 1024);
        let max_row_bytes = MAX_INPUT_ROW_BYTES + 64;
        let rows = ChatView::new().render(0, usize::MAX, "ws", &history, &draft, false);
        assert!(
            rows.len() <= MAX_VIEW_ROWS,
            "height clamped: {} rows",
            rows.len()
        );
        assert!(rows.len() >= 2, "transcript + composer survive");
        for row in &rows {
            assert!(
                row.len() <= max_row_bytes,
                "row over byte bound: {} bytes",
                row.len()
            );
            assert!(!row.contains('\x1b'), "no raw ESC leaks: {row:?}");
        }
        assert!(
            rows.iter().any(|r| r.starts_with("> ")),
            "composer prompt retained"
        );
        assert!(
            rows.iter().any(|r| r.contains("more line")),
            "draft overflow explicit, never silently erased"
        );
        // height 1 keeps composer priority under the same extreme draft.
        let rows = ChatView::new().render(0, 1, "ws", &history, &draft, false);
        assert_eq!(rows.len(), 1, "height-1 bounded");
        assert!(rows[0].starts_with("> "), "height-1 composer priority");

        // Valid ordinary input at the exact caps renders fully: the bounds
        // are inclusive — they never truncate within valid input.
        let valid = "v".repeat(MAX_DRAFT_BYTES);
        let rows = ChatView::new().render(0, 30, "ws", &[], &valid, false);
        assert_eq!(rows.len(), 30);
        assert_eq!(
            rows[rows.len() - 1],
            format!("> {valid}"),
            "32 KiB draft retained verbatim at width 0"
        );
        let big_ws = "w".repeat(MAX_INPUT_ROW_BYTES);
        let rows = ChatView::new().render(0, 6, &big_ws, &[], "", false);
        assert!(
            rows.iter().all(|row| !row.contains('w')),
            "no workspace header row is painted, even at the input cap"
        );

        // UTF-8 boundary adjust (<= 3 bytes) never splits a scalar.
        let uni = format!("{}{}", "x".repeat(MAX_INPUT_ROW_BYTES - 1), "🦀");
        let clipped = clip_utf8_prefix_bytes(&uni, MAX_INPUT_ROW_BYTES);
        assert!(clipped.len() <= MAX_INPUT_ROW_BYTES);
        assert!(clipped.is_char_boundary(clipped.len()));
        assert!(clipped.ends_with('x'), "multi-byte scalar backed off whole");
    }

    /// Reviewer row-work bound (v2 NEEDS_FIX): the composer input is a
    /// bounded COLLECTION, not a full line materialization — the exact
    /// line count comes from one allocation-free pass over the already
    /// 32 KiB-capped prefix, and at most `composer budget + 1` line
    /// slices are ever collected (the +1 is the overflow-sentinel
    /// witness). The `+N more` figure stays the REAL total, never the
    /// truncated vector length. Calls the production helper directly;
    /// owned pure fixtures, test only.
    #[test]
    fn newline_heavy_draft_collects_only_composer_budget_rows() {
        // 32768 newlines = 32769 exact lines, all inside the byte cap.
        let draft = "\n".repeat(MAX_DRAFT_BYTES);
        let budget = 128; // composer budget at the MAX_VIEW_ROWS cap
        let bounded = bounded_composer_rows(&draft, budget + 1);
        assert_eq!(
            bounded.total_lines,
            MAX_DRAFT_BYTES + 1,
            "exact line count, allocation-free pass"
        );
        assert_eq!(
            bounded.rows.len(),
            budget + 1,
            "collect bounded to budget+1 with sentinel witness"
        );
        assert!(bounded.rows.len() <= budget + 1);

        // Production render path at normal geometry: composer_h = 15 for
        // height 30 — 14 kept draft rows + the exact overflow marker.
        let rows = ChatView::new().render(40, 30, "ws", &[], &draft, false);
        assert_eq!(rows.len(), 30, "exact pane height preserved");
        assert!(
            rows.iter().any(|r| r.starts_with("> ")),
            "prompt row retained"
        );
        assert_eq!(
            rows[rows.len() - 1],
            format!("  ... (+{} more lines)", MAX_DRAFT_BYTES + 1 - (30 / 2),),
            "overflow reports the REAL total, not the bounded vec length"
        );

        // Inclusive single-line boundary unchanged: height 1 prompt keeps
        // the full 32 KiB first (only) line.
        let single = "v".repeat(MAX_DRAFT_BYTES);
        let rows = ChatView::new().render(0, 1, "ws", &[], &single, false);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0],
            format!("> {single}"),
            "height-1 prompt priority with exact 32 KiB line"
        );
    }

    // Composer delegation — `native_prompt_pane` owns the block.

    #[test]
    fn session_composer_layout_is_the_prompt_pane_geometry() {
        let appearance = crate::native_box_style::BoxAppearance::default();
        for height in [0usize, 3, 4, 5, 6, 20] {
            for width in [0usize, 5, 6, 39, 40, 80] {
                for draft in ["", "one\ntwo\nthree"] {
                    let layout = session_composer_layout(
                        width, height, draft, &appearance,
                        u16::try_from(width).unwrap_or(u16::MAX),
                        u16::try_from(height).unwrap_or(u16::MAX));
                    let pane = ChatView::new().prompt_pane(PromptPaneInput::composer(
                        &appearance,
                        width,
                        height,
                        draft,
                        u16::try_from(width).unwrap_or(u16::MAX),
                        PromptMode::Normal,
                        false,
                        PromptMetadataInput::default(),
                    ));
                    assert_eq!(layout.height, pane.height(), "{width}x{height}");
                    assert_eq!(layout.rail, pane.style() == PromptPaneStyle::Rail);
                    assert_eq!(layout.framed, pane.style() == PromptPaneStyle::Framed);
                    assert_eq!(pane.rows().len(), pane.height());
                }
            }
        }
    }

    #[test]
    fn default_session_composer_is_a_rail_and_explicit_outline_is_framed() {
        let appearance = crate::native_box_style::BoxAppearance::default();
        let rail = session_composer_layout(80, 20, "draft", &appearance, 80, 20);
        assert!(rail.rail && !rail.framed);
        assert_eq!(rail.height, 5);

        let mut outline = crate::native_box_style::BoxAppearance::default();
        outline.frame_mode = crate::native_box_style::FrameMode::Outline;
        let framed = session_composer_layout(80, 20, "draft", &outline, 80, 20);
        assert!(framed.framed && !framed.rail);
        assert_eq!(framed.height, 3);

        // The framed-only projection never selects the rail presentation.
        let frame = appearance.effective(crate::native_box_style::BoxId::ChatComposer);
        let projected = composer_layout(80, 20, "draft", frame, 80, 20);
        assert!(!projected.rail && projected.framed);
    }

    #[test]
    fn live_prompt_background_reaches_the_lip_row_transparently() {
        // CP-02: a transparent live `promptBg` (alpha 0) must reach the
        // composer lip row through the real render path, substituting spaces
        // (`index.tsx:1879,1890-1895`) rather than the opaque half-blocks.
        let appearance = crate::native_box_style::BoxAppearance::default();
        let opaque = ChatView::new().render_styled(40, 12, "ws", &[], "draft", false, &appearance);
        assert!(
            opaque.iter().any(|(text, _, _)| text.contains('\u{2580}')),
            "default surface paints the half-block lip"
        );
        let mut view = ChatView::new();
        view.set_prompt_background(Some([0, 0, 0, 0]));
        let transparent = view.render_styled(40, 12, "ws", &[], "draft", false, &appearance);
        assert!(
            !transparent.iter().any(|(text, _, _)| text.contains('\u{2580}') || text.contains('\u{2579}')),
            "transparent surface substitutes spaces for the lip"
        );
        // The main rail still renders; only the lip row changes.
        assert!(transparent.iter().any(|(text, _, _)| text.contains('\u{2503}')));
    }

    #[test]
    fn rail_render_rows_are_the_prompt_pane_rows() {
        let mut view = ChatView::new();
        let appearance = crate::native_box_style::BoxAppearance::default();
        let draft = "hello";
        let pane = view.prompt_pane(PromptPaneInput::composer(
            &appearance,
            60,
            20,
            draft,
            60,
            PromptMode::Normal,
            false,
            PromptMetadataInput::default(),
        ));
        let rows = view.render_styled(60, 20, "ws", &[], draft, false, &appearance);
        assert_eq!(rows.len(), 20);
        let origin = rows.len() - pane.height();
        let painted: Vec<&str> = rows[origin..].iter().map(|(text, _, _)| text.as_str()).collect();
        let composed: Vec<&str> = pane.rows().iter().map(|row| row.text.as_str()).collect();
        assert_eq!(painted, composed);
        assert_eq!(rows[origin].1, ChatRowClass::Composer);
        let metadata = pane.metadata_row().expect("rail metadata row");
        assert_eq!(rows[origin + metadata].1, ChatRowClass::Metadata);
        // Everything above the block is blank (no workspace header row).
        assert!(rows[..origin]
            .iter()
            .all(|(text, class, _)| *class == ChatRowClass::Blank && text.is_empty()));
    }

    #[test]
    fn prompt_pane_cursor_is_relative_to_the_block_origin() {
        let mut view = ChatView::new();
        view.set_prompt_cursor(3);
        let appearance = crate::native_box_style::BoxAppearance::default();
        let pane = view.prompt_pane(PromptPaneInput::composer(
            &appearance,
            60,
            18,
            "hello",
            60,
            PromptMode::Normal,
            false,
            PromptMetadataInput::default(),
        ));
        let rows = view.render_styled(60, 18, "ws", &[], "hello", false, &appearance);
        let origin = rows.len() - pane.height();
        let (column, row) = pane.cursor_cell().expect("valid insertion offset");
        assert_eq!(rows[origin + row].0.chars().nth(column), Some('l'));

        // The view clamps an out-of-range offset to the tail, matching
        // `prompt_cursor` and therefore the rendered window.
        let mut tail = PromptPaneInput::composer(
            &appearance,
            60,
            18,
            "hello",
            60,
            PromptMode::Normal,
            false,
            PromptMetadataInput::default(),
        );
        tail.cursor = 99;
        assert_eq!(ChatView::new().prompt_pane(tail).cursor_cell(), Some((3 + 5, 1)));
    }

    #[test]
    fn prompt_pane_cursor_stays_inside_a_scrolled_block() {
        let view = ChatView::new();
        let appearance = crate::native_box_style::BoxAppearance::default();
        let draft = "line\n".repeat(12);
        let pane = view.prompt_pane(PromptPaneInput::composer(
            &appearance,
            80,
            20,
            &draft,
            80,
            PromptMode::Normal,
            false,
            PromptMetadataInput::default(),
        ));
        let (_, row) = pane.cursor_cell().expect("tail caret");
        assert!(row < pane.height(), "caret row {row} outside {}", pane.height());
        assert_eq!(pane.row(row).unwrap().kind, PromptPaneRowKind::Editor);
    }

    #[test]
    fn explicit_outline_render_uses_the_pane_editor_rows() {
        let view = ChatView::new();
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.frame_mode = crate::native_box_style::FrameMode::Outline;
        let frame = appearance.effective(crate::native_box_style::BoxId::ChatComposer);
        let pane = view.prompt_pane(PromptPaneInput {
            width: 40,
            height: 12,
            draft: "draft",
            cursor: "draft".len(),
            mode: PromptMode::Normal,
            terminal_width: 40,
            terminal_height: 12,
            busy: false,
            interrupt_armed: false,
            placeholder: None,
            metadata: PromptMetadataInput::default(),
            frame,
            allow_rail: false,
            background: [0x14, 0x14, 0x14, 0xff],
        });
        let rows = view.render_styled(40, 12, "ws", &[], "draft", false, &appearance);
        assert_eq!(rows.len(), 12);
        let origin = rows.len() - pane.height();
        assert_eq!(rows[origin].0.chars().next(), Some('┌'));
        assert!(rows[origin + 1].0.contains("> draft"));
        assert_eq!(rows.last().unwrap().0.chars().next(), Some('└'));
        assert!(rows[origin..]
            .iter()
            .all(|(_, class, _)| *class == ChatRowClass::Composer));
    }

    /// CP-04 (second lie): the chat renderer keys the rail inset on the
    /// recorded TERMINAL width, never the pane width it must fall back to.
    /// Upstream `component/prompt/index.tsx:1691-1692`
    /// (`dimensions().width < 44 ? 1 : 2`). RED before `03c0d7dd`, which
    /// plumbed `ChatView::set_terminal_width`; GREEN after.
    #[test]
    fn rail_inset_follows_the_recorded_terminal_width_not_the_pane() {
        let appearance = crate::native_box_style::BoxAppearance::default();
        let editor_row = |rows: &[StyledChatRow]| {
            rows.iter()
                .find(|(text, _, _)| text.contains("hello"))
                .map(|(text, _, _)| text.clone())
                .expect("rail editor row")
        };
        // No recorded terminal: direct unit APIs fall back to the 80-column
        // pane (>= 44), so the editor row carries the two-cell inset.
        let mut view = ChatView::new();
        let fallback = view.render_styled(80, 20, "ws", &[], "hello", false, &appearance);
        assert!(
            editor_row(&fallback).starts_with("\u{2503}  hello"),
            "pane-width fallback keeps inset 2: {:?}",
            editor_row(&fallback)
        );
        // Recorded 43-column terminal: the inset flips to 1 even though the
        // composer pane is still 80 columns wide.
        view.set_terminal_width(43);
        let narrow = view.render_styled(80, 20, "ws", &[], "hello", false, &appearance);
        assert!(
            editor_row(&narrow).starts_with("\u{2503} hello"),
            "43-column terminal flips the inset to 1: {:?}",
            editor_row(&narrow)
        );
        // Strict boundary `< 44`: 44 keeps inset 2.
        view.set_terminal_width(44);
        let at_44 = view.render_styled(80, 20, "ws", &[], "hello", false, &appearance);
        assert!(
            editor_row(&at_44).starts_with("\u{2503}  hello"),
            "44 keeps inset 2: {:?}",
            editor_row(&at_44)
        );
    }
}

/// Assistant completion footer consumer slice (upstream `AssistantFooter`,
/// `packages/tui/src/routes/session/index.tsx:2055-2071`): footer rows are
/// appended after the message parts only when real execution facts exist, the
/// legacy metadata row is suppressed in that case, and all old semantic
/// assertions above remain pinned unchanged for fact-less messages.
#[cfg(test)]
mod footer_v3_consumer_tests {
    use super::*;
    use crate::native_assistant_facts::AssistantFacts;

    fn assistant_with_facts(facts: AssistantFacts) -> ChatMessage {
        ChatMessage::text(ChatRole::Assistant, "body").with_assistant_facts(facts)
    }

    #[test]
    fn interruption_footer_appends_after_parts() {
        let facts = AssistantFacts::from_error(Some("cancelled".to_owned()), "turn cancelled".to_owned());
        let message = assistant_with_facts(facts);
        let rows = typed_message_rows(80, &message, false);
        assert_eq!(rows.len(), 2, "prose row then footer row");
        assert!(rows[0].0.contains("body"));
        assert_eq!(rows[1].0, " · interrupted");
        assert_eq!(rows[1].1, ChatRowClass::AssistantFooter);
    }

    #[test]
    fn footer_rows_share_the_message_prefix_like_prose() {
        let facts = AssistantFacts::from_error(Some("cancelled".to_owned()), "turn cancelled".to_owned());
        let message = assistant_with_facts(facts);
        // Rail-card path passes Some("") and adds its own three-column inset
        // to every returned row; footer rows must therefore come back
        // unprefixed exactly like prose rows.
        let rows = typed_message_rows_with_prefix(80, &message, false, Some(""));
        assert_eq!(rows.last().unwrap().0, " · interrupted");
    }

    #[test]
    fn legacy_metadata_row_suppressed_when_facts_present() {
        // With facts present the footer IS the metadata line (upstream
        // AssistantFooter), so the legacy `agent: … model: …` row must not
        // double it. Without facts the legacy row stays untouched.
        let facts = AssistantFacts::from_error(Some("cancelled".to_owned()), "turn cancelled".to_owned());
        let mut message = assistant_with_facts(facts);
        message.agent = Some("build".to_owned());
        message.model = Some("provider/model-1".to_owned());
        let rows = typed_message_rows(80, &message, false);
        assert!(
            !rows.iter().any(|(text, class)| *class == ChatRowClass::Metadata),
            "no legacy metadata row when facts render the footer"
        );
        assert!(rows.iter().any(|(text, _)| text == "Build · provider/model-1 · interrupted"));

        let mut legacy = ChatMessage::text(ChatRole::Assistant, "body");
        legacy.agent = Some("build".to_owned());
        legacy.model = Some("provider/model-1".to_owned());
        let rows = typed_message_rows(80, &legacy, false);
        assert!(rows.iter().any(|(text, class)| {
            *class == ChatRowClass::Metadata && text.contains("agent: build")
        }));
    }

    #[test]
    fn generic_error_footer_rows_keep_class_order() {
        let facts = AssistantFacts::from_error(Some("provider_stream_failed".to_owned()), "provider stream failed".to_owned());
        let mut message = assistant_with_facts(facts);
        message.agent = Some("build".to_owned());
        let rows = typed_message_rows(80, &message, false);
        let classes: Vec<ChatRowClass> = rows.iter().map(|(_, class)| *class).collect();
        assert_eq!(
            classes,
            vec![
                ChatRowClass::AssistantCard,
                ChatRowClass::FooterError,
                ChatRowClass::Blank,
                ChatRowClass::AssistantFooter
            ],
            "prose, error notice, gap, metadata line"
        );
        assert!(rows[1].0.trim_start().starts_with("Error: provider stream failed"));
        assert_eq!(rows[3].0.trim_start(), "Build");
    }

    #[test]
    fn generic_error_without_metadata_fact_renders_notice_after_prose_only() {
        // With no real agent/model/interrupt fact the metadata line is empty:
        // upstream's `marginTop` gap belongs to that line, so the rows are
        // just the prose and the error notice.
        let facts = AssistantFacts::from_error(Some("provider_stream_failed".to_owned()), "provider stream failed".to_owned());
        let message = assistant_with_facts(facts);
        let rows = typed_message_rows(80, &message, false);
        let classes: Vec<ChatRowClass> = rows.iter().map(|(_, class)| *class).collect();
        assert_eq!(classes, vec![ChatRowClass::AssistantCard, ChatRowClass::FooterError]);
    }

    #[test]
    fn cancellation_wording_without_typed_code_keeps_error_rows() {
        // Consumer-level pin of the typed-transport rule: an error whose text
        // merely contains cancellation wording (and carries no typed code)
        // renders the generic error rows — never the interrupted suffix.
        let facts = AssistantFacts::from_error(None, "turn cancelled".to_owned());
        let message = assistant_with_facts(facts);
        let rows = typed_message_rows(80, &message, false);
        assert!(
            rows.iter().any(|(text, class)| {
                *class == ChatRowClass::FooterError && text.trim_start().starts_with("Error: turn cancelled")
            }),
            "error notice present: {rows:?}"
        );
        assert!(
            !rows.iter().any(|(text, _)| text.contains("interrupted")),
            "no interrupted suffix without the typed code"
        );
    }

    #[test]
    fn completed_turn_without_renderable_facts_is_byte_identical_to_no_facts() {
        // Real facts exist (usage/stop_reason) but none render: the typed rows
        // must be exactly the fact-less rows — no raw token count, no
        // placeholder footer, no empty rows.
        let facts = AssistantFacts::from_message_frame(&serde_json::json!({
            "usage": {"output_tokens": 20, "reasoning_tokens": 5},
            "stop_reason": "completed"
        }));
        let message = assistant_with_facts(facts);
        let plain = ChatMessage::text(ChatRole::Assistant, "body");
        assert_eq!(
            typed_message_rows(80, &message, false),
            typed_message_rows(80, &plain, false)
        );
    }

    #[test]
    fn non_assistant_message_with_facts_renders_no_footer() {
        let facts = AssistantFacts::from_error(Some("cancelled".to_owned()), "turn cancelled".to_owned());
        let mut message = assistant_with_facts(facts);
        message.role = ChatRole::User;
        let rows = typed_message_rows(80, &message, false);
        assert!(
            !rows.iter().any(|(_, class)| matches!(class, ChatRowClass::AssistantFooter | ChatRowClass::FooterError))
        );
    }

    #[test]
    fn footer_rows_respect_the_message_row_budget() {
        let facts = AssistantFacts::from_error(Some("provider_stream_failed".to_owned()), "provider stream failed".to_owned());
        let mut message = assistant_with_facts(facts);
        message.agent = Some("build".to_owned());
        message.parts = (0..MAX_PARTS_PER_MESSAGE)
            .map(|i| ChatPart::Text(format!("line {i}")))
            .collect();
        let rows = typed_message_rows(80, &message, false);
        assert!(rows.len() <= MAX_MESSAGE_ROWS, "row cap respected: {}", rows.len());
    }

    // ── flow / fence routing ─────────────────────────────────────────

    #[test]
    fn flow_block_layout_drives_headings_lists_quotes_rules_and_tables() {
        use crate::markdown_runs::MarkdownMode;
        let text = "# Title\n\n- one\n- two\n\n> quoted\n\n---\n\n| a | b |\n| - | - |\n| 1 | 2 |";
        let mut rows = Vec::new();
        let spans = push_block_markdown(
            &mut rows, 40, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        let texts: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(texts.contains(&"Title"), "{texts:?}");
        assert!(texts.contains(&"- one") && texts.contains(&"- two"), "{texts:?}");
        assert!(texts.iter().any(|row| row.starts_with("│ quoted")), "{texts:?}");
        assert!(
            texts.iter().any(|row| !row.is_empty() && row.chars().all(|ch| ch == '─')),
            "{texts:?}"
        );
        assert!(texts.iter().any(|row| row.contains('┌')), "{texts:?}");
        // Heading style comes from the flow's role, not from re-parsing text.
        let title = texts.iter().position(|row| *row == "Title").unwrap();
        let title_spans = spans.iter().find(|(index, _)| *index == title).map(|(_, spans)| spans);
        assert!(
            title_spans.is_some_and(|spans| spans.iter().any(|span| span.flags & crate::markdown_runs::BOLD != 0)),
            "heading carries its bold run: {title_spans:?}"
        );
        // Blocks are separated by the source's blank lines, exactly once.
        assert_eq!(texts[1], "", "one blank row between heading and list: {texts:?}");
    }

    /// F18: both GFM marker kinds carry `markup.list` through the real
    /// `ChatRunSpan` producer that the painter consumes. Upstream maps every
    /// `markup.list` marker to `markdown.listItem`
    /// (`packages/theme/src/tui/syntax.ts:61`), so ordered markers share the
    /// unordered marker's run flag/token and are not a separate
    /// `markdown.listEnumeration` consumer.
    #[test]
    fn f18_ordered_and_unordered_list_markers_emit_list_run_spans() {
        use crate::markdown_runs::{MarkdownMode, LIST};
        let text = "- one\n- two\n\n1. first\n2. second";
        let mut rows = Vec::new();
        let spans = push_block_markdown(
            &mut rows, 40, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        // The marker run covers the marker glyphs plus the separating space
        // (`render_list`: `"{marker} "`).
        for (marker, marker_cells) in [("- one", 2usize), ("- two", 2), ("1. first", 3), ("2. second", 3)]
        {
            let row = rows
                .iter()
                .position(|(row, _)| row.as_str() == marker)
                .unwrap_or_else(|| panic!("{marker} painted: {rows:?}"));
            let row_spans = spans
                .iter()
                .find(|(index, _)| *index == row)
                .map(|(_, spans)| spans)
                .unwrap_or_else(|| panic!("{marker} carries style spans"));
            let marker_span = row_spans
                .iter()
                .find(|span| usize::from(span.start) == 0 && span.flags & LIST != 0)
                .unwrap_or_else(|| panic!("{marker} marker run: {row_spans:?}"));
            assert_eq!(
                usize::from(marker_span.end), marker_cells,
                "marker width for {marker}"
            );
            assert_eq!(
                marker_span.flags, LIST,
                "marker carries only the list role flag for {marker}"
            );
        }
    }

    #[test]
    fn mermaid_fence_fails_closed_to_the_plain_code_block() {
        use crate::markdown_runs::MarkdownMode;
        // MD-008 supersession: a parseable flowchart now paints live
        // (see `md_008_live_mermaid_fence_paints_flowchart_over_code_block`,
        // upstream `packages/merman/src/markdown.ts:283-287`), so the
        // fail-closed Mermaid case is a fence that still cannot produce a
        // canvas (header only): delimiters and source survive.
        let text = "```mermaid\ngraph TD\n```";
        let mut rows = Vec::new();
        push_block_markdown(
            &mut rows, 60, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        assert!(
            rows.first().is_some_and(|(row, _)| row.starts_with("```")),
            "fence delimiter preserved for {text:?}: {rows:?}"
        );
        assert!(
            rows.last().is_some_and(|(row, _)| row == "```"),
            "closing delimiter preserved for {text:?}: {rows:?}"
        );
        assert!(rows.iter().all(|(_, class)| *class == ChatRowClass::AssistantCard));
    }

    /// MD-009: a `latex`/`math`/`tex` fence now renders the laid-out formula
    /// through the live flow instead of falling through to the plain code
    /// block. Upstream replaces the whole code block with the formula
    /// viewport and never shows the fence markers
    /// (`packages/latex/src/markdown.ts:37-98`; `markdown.test.ts` asserts the
    /// captured frame does not contain the source).
    #[test]
    fn md009_math_fence_paints_formula_rows_on_the_live_path() {
        use crate::markdown_runs::{MarkdownMode, STRIKE};
        for text in [
            "```math\n\\frac{m}{n}\n```",
            "```latex\n\\frac{m}{n}\n```",
            "```tex\n\\frac{m}{n}\n```",
        ] {
            let mut rows = Vec::new();
            let spans = push_block_markdown(
                &mut rows, 60, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
            );
            // The renderer replaces the code block: no fence markers, no
            // source leakage.
            assert!(
                !rows.iter().any(|(row, _)| row.contains("```")),
                "fence markers replaced by the formula for {text:?}: {rows:?}"
            );
            assert!(
                !rows.iter().any(|(row, _)| row.contains("\\frac")),
                "source replaced by the formula for {text:?}: {rows:?}"
            );
            let texts: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
            assert!(texts.iter().any(|row| row.contains('m')), "numerator for {text:?}: {texts:?}");
            assert!(texts.iter().any(|row| row.contains('n')), "denominator for {text:?}: {texts:?}");
            assert!(texts.iter().any(|row| row.contains('─')), "fraction rule for {text:?}: {texts:?}");
            // The box-drawing rule glyph is a subdued char -> muted run.
            let rule_row = rows.iter().position(|(row, _)| row.contains('─')).unwrap();
            let rule_spans = spans
                .iter()
                .find(|(offset, _)| *offset == rule_row)
                .map(|(_, spans)| spans)
                .expect("rule row carries painted spans");
            assert!(
                rule_spans.iter().any(|span| span.flags & STRIKE != 0),
                "the fraction rule is subdued for {text:?}: {rule_spans:?}"
            );
            assert!(rows.iter().all(|(_, class)| *class == ChatRowClass::AssistantCard));
        }
    }

    /// MD-007: the live flow binds the real syntax-handler registry, so a
    /// `rust` fence resolves `fence_handler` and its code rows paint with the
    /// bounded tokenizer's SYN_* spans (keyword/number/comment affect painted
    /// cells), while the fence delimiters survive.
    #[test]
    fn md_007_handled_fence_registers_and_token_spans_reach_painted_rows() {
        use crate::markdown_runs::{SYN_COMMENT, SYN_KEYWORD, SYN_MASK, SYN_NUMBER};
        use crate::markdown_runs::MarkdownMode;
        let text = "```rust\nlet n = 42; // total\n```";
        let mut rows = Vec::new();
        let spans = push_block_markdown(
            &mut rows, 60, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        assert_eq!(rows[0].0, "```rust", "opening delimiter preserved: {rows:?}");
        assert_eq!(rows.last().map(|(row, _)| row.as_str()), Some("```"), "{rows:?}");
        let code_row = rows.iter().position(|(row, _)| row.contains("let n = 42")).unwrap();
        let row_spans = spans
            .iter()
            .find(|(offset, _)| *offset == code_row)
            .map(|(_, row_spans)| row_spans)
            .expect("code row carries painted spans");
        assert!(
            row_spans.iter().any(|span| span.flags & SYN_KEYWORD != 0),
            "`let` is a keyword: {row_spans:?}"
        );
        assert!(
            row_spans.iter().any(|span| span.flags & SYN_NUMBER != 0),
            "`42` is a number: {row_spans:?}"
        );
        assert!(
            row_spans.iter().any(|span| span.flags & SYN_COMMENT != 0),
            "`// total` is a comment: {row_spans:?}"
        );
        // Every flag on the row is a token or the base code flag; nothing else.
        for span in row_spans {
            let masked = span.flags & SYN_MASK;
            assert!(
                masked == 0 || (masked & (masked - 1)) == 0,
                "one SYN_* bit per token span: {row_spans:?}"
            );
        }
    }

    /// MD-007: a fence whose language has no registered handler (including the
    /// dedicated `mermaid` renderer language, and an unknown
    /// language) keeps the fail-closed plain code block: delimiters and source
    /// preserved, and no SYN_* syntax spans on the code rows. (`latex`/`math`
    /// are handled by the MD-009 math renderer and no longer fall closed.)
    #[test]
    fn md_007_unhandled_fence_keeps_plain_code_block_without_syntax_flags() {
        use crate::markdown_runs::{CODE, CODE_BLOCK, SYN_MASK, MarkdownMode};
        for text in [
            "```mermaid\ngraph TD\n```",
            "```no-such-lang\nlet n = 42;\n```",
        ] {
            let mut rows = Vec::new();
            let spans = push_block_markdown(
                &mut rows, 60, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
            );
            assert!(rows.first().is_some_and(|(row, _)| row.starts_with("```")), "{rows:?}");
            assert!(rows.last().is_some_and(|(row, _)| row == "```"), "{rows:?}");
            for (offset, row_spans) in &spans {
                let row_text = &rows[*offset].0;
                if !row_text.contains("```") && !row_text.trim().is_empty() {
                    for span in row_spans {
                        assert_eq!(
                            span.flags & SYN_MASK, 0,
                            "unhandled fence paints no syntax tokens ({text:?}, row {row_text:?}): {row_spans:?}"
                        );
                        assert_eq!(
                            span.flags & !(CODE | CODE_BLOCK),
                            0,
                            "only the base code span: {row_spans:?}"
                        );
                    }
                }
            }
        }
    }

    /// MD-008: the live `push_block_markdown` Mermaid path registers the real
    /// cell painter, so a rendered flowchart replaces its code block exactly
    /// like upstream (`packages/merman/src/markdown.ts:66-75,283-287`): no
    /// fence delimiters, no source leak, painted node labels instead.
    #[test]
    fn md_008_live_mermaid_fence_paints_flowchart_over_code_block() {
        use crate::markdown_runs::MarkdownMode;
        let text = "```mermaid\nflowchart TD\nA[Start] --> B{Ok?}\nB --> C[End]\n```";
        let mut rows = Vec::new();
        push_block_markdown(
            &mut rows, 80, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        let painted: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(
            !painted.iter().any(|row| row.contains("```")),
            "fence delimiters leaked: {painted:?}"
        );
        assert!(
            !painted.iter().any(|row| row.contains("flowchart TD")),
            "diagram header leaked: {painted:?}"
        );
        assert!(
            !painted.iter().any(|row| row.contains("-->")),
            "raw source edge leaked: {painted:?}"
        );
        // `marginTop: 1` (`markdown.ts:74`), then the painted diagram.
        assert_eq!(painted.first(), Some(&""), "marginTop blank row first: {painted:?}");
        // Three levels of node boxes (2 rows each) with rails in between.
        assert_eq!(rows.len(), 1 + 2 * 3 + 2, "margin + boxes + rails: {painted:?}");
        for label in ["Start", "Ok?", "End"] {
            assert!(
                painted.iter().any(|row| row.contains(label)),
                "node label {label:?} painted: {painted:?}"
            );
        }
        assert!(
            rows.iter().all(|(row, class)| {
                *class == ChatRowClass::AssistantCard && row.chars().count() <= 80
            }),
            "diagram rows respect width and class: {rows:?}"
        );
    }

    #[test]
    fn unified_diff_fence_paints_gutter_rows_and_other_diffs_fail_closed() {
        use crate::markdown_runs::MarkdownMode;
        let text = "```diff\n@@ -1,2 +1,2 @@\n-old\n+new\n ctx\n```";
        let mut rows = Vec::new();
        push_block_markdown(
            &mut rows, 80, text, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        assert!(
            rows.iter().any(|(row, class)| *class == ChatRowClass::DiffRemoved && row.contains("-old")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|(row, class)| *class == ChatRowClass::DiffAdded && row.contains("+new")),
            "{rows:?}"
        );
        // DIFF-002: an unchanged line carries the `diff.delta` role, not the
        // generic metadata class (`packages/theme/src/tui/syntax.ts:81`).
        assert!(
            rows.iter().any(|(row, class)| *class == ChatRowClass::DiffContext && row.contains("ctx")),
            "{rows:?}"
        );
        // DIFF-002: upstream paints the hunk-header band only for hunks after
        // the first (`patch-diff.tsx:79` `<Show when={index() > 0}>`), so a
        // single-hunk diff paints no `@@` row at all. It must not leave an
        // empty placeholder row behind either: upstream renders NO element for
        // the first hunk, so the first-hunk `@@` line contributes zero height.
        assert!(
            !rows.iter().any(|(_, class)| *class == ChatRowClass::DiffHunkHeader),
            "{rows:?}"
        );
        assert_eq!(
            rows.len(),
            3,
            "a single-hunk diff is exactly the +/-/context rows; no phantom header row: {rows:?}"
        );
        assert!(
            !rows.iter().any(|(row, _)| row.is_empty()),
            "no empty placeholder row may survive: {rows:?}"
        );
        // The diff surface replaces the fence rows; it never paints them.
        assert!(!rows.iter().any(|(row, _)| row.contains("```")), "{rows:?}");
        // Gutter line numbers are composed into the row text.
        let removed = rows.iter().find(|(_, class)| *class == ChatRowClass::DiffRemoved).unwrap();
        assert!(removed.0.trim_start().starts_with('1'), "{}", removed.0);

        // A second hunk DOES paint exactly one header band, labelled with that
        // hunk's own `@@ … @@` ranges.
        let multi = "```diff\n@@ -1,2 +1,2 @@\n-old\n+new\n@@ -10,2 +10,2 @@\n-x\n+y\n```";
        let mut mrows = Vec::new();
        push_block_markdown(
            &mut mrows, 80, multi, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        let headers: Vec<_> = mrows
            .iter()
            .filter(|(_, class)| *class == ChatRowClass::DiffHunkHeader)
            .collect();
        assert_eq!(headers.len(), 1, "{mrows:?}");
        assert!(headers[0].0.contains("@@ -10,2 +10,2 @@"), "{mrows:?}");

        // A `diff` fence without a hunk header fails closed to the code block.
        let plain = "```diff\nnot a patch\n```";
        let mut rows = Vec::new();
        push_block_markdown(
            &mut rows, 80, plain, "", ChatRowClass::AssistantCard, MarkdownMode::Rendered,
        );
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows[0].0.starts_with("```diff"), "{rows:?}");
        assert_eq!(rows[1].0, "not a patch");
    }

    #[test]
    fn flow_rows_wrap_on_cell_boundaries_without_splitting_clusters() {
        use crate::native_markdown_flow::{FlowRow, RowSpan};
        let row = FlowRow {
            block: 0,
            spans: vec![RowSpan::new("日本語abc", crate::native_markdown_flow::MarkdownRole::Text)],
        };
        let chunks = wrap_flow_row(&row, 4);
        assert!(chunks.iter().all(|chunk| row_cells(&chunk.text) <= 4), "{chunks:?}");
        assert_eq!(
            chunks.iter().map(|chunk| chunk.text.as_str()).collect::<Vec<_>>().join(""),
            "日本語abc"
        );
        // Wide clusters are never split across rows, but narrow clusters pack
        // greedily onto the remainder of a row that starts with a wide one.
        assert_eq!(chunks[0].text, "日本");
        assert_eq!(chunks[1].text, "語ab");
        assert_eq!(chunks[2].text, "c");
    }

    // ── MSG-007: message action menu ─────────────────────────────────

    #[test]
    fn message_action_options_match_upstream_titles_and_descriptions() {
        assert_eq!(
            MessageAction::ALL.map(MessageAction::title),
            ["Jump to", "Revert", "Copy", "Fork"]
        );
        assert_eq!(
            MessageAction::ALL.map(MessageAction::description),
            [
                "view message in session",
                "undo messages and file changes",
                "message text to clipboard",
                "create a new session",
            ]
        );
    }

    #[test]
    fn message_actions_restore_the_prompt_copy_raw_text_and_fork_by_captured_id() {
        let user = ChatMessage::text(ChatRole::User, "hello");
        let mut menu = MessageActionMenu::new();
        menu.open("ses_1", "msg_1", Some(&user));

        assert_eq!(
            menu.select(MessageAction::Revert).effects,
            vec![
                MessageActionEffect::RestorePrompt {
                    message_id: "msg_1".to_owned(),
                    text: "hello".to_owned(),
                },
                MessageActionEffect::StageRevert { message_id: "msg_1".to_owned() },
                MessageActionEffect::CloseMenu,
            ]
        );

        let copy = menu.select(MessageAction::Copy);
        assert_eq!(
            copy.effects,
            vec![MessageActionEffect::CopyToClipboard {
                text: "hello".to_owned(),
                truncated: false,
            }]
        );
        // Upstream closes only after the clipboard write resolves.
        assert!(!copy.closes_menu());

        assert_eq!(
            menu.select(MessageAction::Fork).effects,
            vec![
                MessageActionEffect::ForkSession { message_id: "msg_1".to_owned() },
                MessageActionEffect::CloseMenu,
            ]
        );

        assert_eq!(
            menu.select(MessageAction::JumpTo).effects,
            vec![
                MessageActionEffect::JumpToMessage { message_id: "msg_1".to_owned() },
                MessageActionEffect::CloseMenu,
            ]
        );
        assert!(menu.select(MessageAction::JumpTo).closes_menu());
    }

    #[test]
    fn message_action_menu_resync_never_retargets_and_never_panics() {
        let user = ChatMessage::text(ChatRole::User, "hello");
        let assistant = ChatMessage::text(ChatRole::Assistant, "reply");
        let mut menu = MessageActionMenu::new();
        menu.open("ses_1", "msg_1", Some(&user));

        // The message is dropped from the projection: the snapshot clears but
        // the captured identity stays (index.tsx:2414-2415).
        menu.resync(&[("msg_2".to_owned(), assistant.clone())]);
        assert_eq!(menu.message_id(), Some("msg_1"));
        assert!(menu.snapshot().is_none());
        assert!(menu.select(MessageAction::Copy).effects.is_empty());
        assert!(menu.select(MessageAction::Fork).effects.is_empty());
        assert_eq!(
            menu.select(MessageAction::Revert).effects,
            vec![
                MessageActionEffect::StageRevert { message_id: "msg_1".to_owned() },
                MessageActionEffect::CloseMenu,
            ]
        );

        // A resync that still carries the id refreshes the snapshot in place.
        menu.resync(&[("msg_1".to_owned(), assistant.clone())]);
        assert_eq!(menu.snapshot(), Some(&assistant));
        assert!(menu.select(MessageAction::Fork).effects.is_empty(), "assistant is not forkable");
        assert!(menu.select(MessageAction::Revert).effects
            .iter()
            .all(|effect| !matches!(effect, MessageActionEffect::RestorePrompt { .. })));

        // Assistant copy joins its text parts with a newline.
        let mut multi = ChatMessage::text(ChatRole::Assistant, "one");
        multi.parts.push(ChatPart::Text("two".to_owned()));
        multi.parts.push(ChatPart::Thinking("hidden".to_owned()));
        menu.resync(&[("msg_1".to_owned(), multi)]);
        assert_eq!(
            menu.select(MessageAction::Copy).effects,
            vec![MessageActionEffect::CopyToClipboard {
                text: "one\ntwo".to_owned(),
                truncated: false,
            }]
        );

        // Resync while closed is inert.
        let mut closed = MessageActionMenu::new();
        closed.resync(&[("msg_1".to_owned(), user)]);
        assert!(!closed.is_open());
        assert!(closed.select(MessageAction::Revert).effects.is_empty());
    }

    #[test]
    fn message_action_copy_is_bounded_and_reports_truncation() {
        let long = "a".repeat(MessageActionMenu::MAX_COPY_BYTES + 16);
        let message = ChatMessage::text(ChatRole::User, long);
        let mut menu = MessageActionMenu::new();
        menu.open("ses", "msg", Some(&message));
        let MessageActionOutcome { effects } = menu.select(MessageAction::Copy);
        let [MessageActionEffect::CopyToClipboard { text, truncated }] = effects.as_slice() else {
            panic!("expected one copy effect: {effects:?}");
        };
        assert!(truncated);
        assert_eq!(text.len(), MessageActionMenu::MAX_COPY_BYTES);
    }

    // ── MSG-009: queue dock, pending steer, revert card, notices ─────

    #[test]
    fn queue_dock_renders_the_upstream_rail_and_flattened_next_prompt() {
        let dock = QueueDock::new([
            QueuedPrompt { id: "a".to_owned(), text: "first\nline".to_owned() },
            QueuedPrompt { id: "b".to_owned(), text: "second".to_owned() },
        ]);
        assert_eq!(dock.summary().as_deref(), Some("2 queued · first line"));
        let rows = dock.render_rows(40);
        assert_eq!(rows.len(), 4, "{rows:?}");
        assert_eq!(rows[0], ("┃".to_owned(), ChatRowClass::QueueDock));
        assert_eq!(rows[1].0, "┃  2 queued · first line");
        assert_eq!(rows[2].0, "┃");
        // One row of bottom margin (index.tsx:2492).
        assert_eq!(rows[3].0, "");
        assert_eq!(rows[3].1, ChatRowClass::Separator);
        // No prompts, no dock (index.tsx:1591).
        assert!(QueueDock::default().render_rows(40).is_empty());
        // The prompt count is capped.
        let many = QueueDock::new((0..QueueDock::MAX_PROMPTS + 8).map(|index| QueuedPrompt {
            id: index.to_string(),
            text: format!("prompt {index}"),
        }));
        assert_eq!(many.len(), QueueDock::MAX_PROMPTS);
    }

    #[test]
    fn revert_card_matches_upstream_padding_file_budget_and_redo_hint() {
        let mut card = RevertCard::new(
            2,
            [
                RevertFileChange {
                    file: "src/a.rs".to_owned(),
                    status: RevertFileStatus::Added,
                    additions: 3,
                    deletions: 0,
                },
                RevertFileChange {
                    file: "src/b.rs".to_owned(),
                    status: RevertFileStatus::Deleted,
                    additions: 0,
                    deletions: 4,
                },
            ],
        );
        card.redo_key = "ctrl+r".to_owned();
        let rows = card.render_rows(40);
        assert_eq!(rows.len(), 9, "{rows:?}");
        assert_eq!(rows[0].0, "", "margin top");
        assert_eq!(rows[1].0, "┃", "padding top");
        assert_eq!(rows[2].0, "┃  2 messages reverted");
        assert_eq!(rows[3].0, "┃", "files padding top");
        assert_eq!(rows[4].0, "┃  A src/a.rs +3");
        assert_eq!(rows[5].0, "┃  D src/b.rs -4");
        assert_eq!(rows[6].0, "┃", "files padding bottom");
        assert_eq!(rows[7].0, "┃  ctrl+r or /redo to restore");
        assert_eq!(rows[8].0, "┃", "padding bottom");
        assert!(rows.iter().all(|(_, class)| *class == ChatRowClass::RevertCard || *class == ChatRowClass::Blank));

        assert_eq!(
            RevertCard::new(1, Vec::<RevertFileChange>::new()).render_rows(40)[2].0,
            "┃  1 message reverted"
        );
        // Without a redo binding the hint still reads as upstream renders it.
        assert_eq!(
            RevertCard::new(1, Vec::<RevertFileChange>::new()).render_rows(40)[3].0,
            "┃  or /redo to restore"
        );

        // The path budget is `width - 5 - additions - deletions`, min 2
        // (index.tsx:2309-2317).
        let narrow = RevertCard::new(
            1,
            [RevertFileChange {
                file: "a/very/long/file/name.rs".to_owned(),
                status: RevertFileStatus::Modified,
                additions: 120,
                deletions: 7,
            }],
        );
        let rows = narrow.render_rows(20);
        let file_row = rows.iter().find(|(row, _)| row.contains('M')).unwrap();
        assert!(row_cells(&file_row.0) <= 20, "{file_row:?}");
        assert!(file_row.0.contains('…'), "path is ellipsized: {file_row:?}");
    }

    #[test]
    fn transcript_notices_match_upstream_switch_labels_and_compaction_divider() {
        let location = TranscriptNotice::LocationSwitched { directory: "/tmp/project".to_owned() };
        assert_eq!(location.row(40), ("   ↳ Moved to /tmp/project".to_owned(), ChatRowClass::NoticeInfo));

        let switched = TranscriptNotice::AgentSwitched {
            agent: "build".to_owned(),
            previous: Some("plan".to_owned()),
        };
        assert_eq!(switched.row(40).0, "   Switched agent from Plan to Build");
        assert_eq!(switched.row(40).1, ChatRowClass::SwitchNotice);
        let same = TranscriptNotice::AgentSwitched {
            agent: "build".to_owned(),
            previous: Some("build".to_owned()),
        };
        assert_eq!(same.row(40).0, "   Switched agent to Build");
        let none = TranscriptNotice::AgentSwitched { agent: "build".to_owned(), previous: None };
        assert_eq!(none.row(40).0, "   Switched agent to Build");

        // `switchLabel` (util/model.ts:11-25).
        let model = ModelRef::new("anthropic", "claude");
        assert_eq!(model_switch_label(&model, None, None), "Switched model to anthropic/claude");
        assert_eq!(model_switch_label(&model, None, Some("Claude")), "Switched model to Claude");
        let variant = ModelRef::new("anthropic", "claude").with_variant("high");
        assert_eq!(model_switch_label(&variant, Some(&model), None), "Switched variant to high");
        assert_eq!(
            model_switch_label(&variant, None, Some("Claude")),
            "Switched model to Claude (high)"
        );
        assert_eq!(variant.format_ref(), "anthropic/claude/high");
        let default_variant = ModelRef::new("anthropic", "claude").with_variant("default");
        assert_eq!(model_switch_label(&default_variant, None, Some("Claude")), "Switched model to Claude");

        // The divider spans the full width and keeps the 23-cell label block
        // (index.tsx:2239-2252).
        let divider = TranscriptNotice::CompactionQueued.row(40);
        assert_eq!(divider.1, ChatRowClass::CompactionQueued);
        assert_eq!(row_cells(&divider.0), 40);
        assert!(divider.0.contains("  ◇ Compaction queued  "), "{divider:?}");
        assert!(divider.0.starts_with('─') && divider.0.ends_with('─'), "{divider:?}");
        // Narrower than the label: no dashes, clipped label.
        assert_eq!(row_cells(&TranscriptNotice::CompactionQueued.row(10).0), 10);
    }

    #[test]
    fn child_completion_notices_pick_state_colors_and_truncate_the_suffix() {
        let completed = ChildCompletionNotice {
            source: ChildCompletionSource::Subagent,
            agent: Some("explore".to_owned()),
            state: ChildCompletionState::from_state(Some("completed")),
            description: "scanned the tree".to_owned(),
            child_id: Some("ses_child".to_owned()),
        };
        assert_eq!(completed.heading(), "↳ Explore finished");
        assert_eq!(
            completed.row(80),
            ("   ↳ Explore finished · scanned the tree".to_owned(), ChatRowClass::NoticeInfo)
        );
        // Suffix budget is `width - 3 - heading` (index.tsx:2127).
        let (narrow, _) = completed.row(24);
        assert_eq!(row_cells(&narrow), 24, "{narrow:?}");
        assert!(narrow.ends_with('…'), "{narrow:?}");

        let failed = ChildCompletionNotice {
            state: ChildCompletionState::from_state(Some("error")),
            ..completed.clone()
        };
        assert_eq!(failed.heading(), "! Explore failed");
        assert_eq!(failed.row(80).1, ChatRowClass::NoticeError);

        let cancelled = ChildCompletionNotice {
            state: ChildCompletionState::from_state(Some("cancelled")),
            ..completed.clone()
        };
        assert_eq!(cancelled.heading(), "! Explore cancelled");
        assert_eq!(cancelled.row(80).1, ChatRowClass::NoticeWarning);

        // Shell completions use "Shell", collapse whitespace and keep the raw
        // state as the status (index.tsx:2112-2125).
        let shell = ChildCompletionNotice {
            source: ChildCompletionSource::Shell,
            agent: None,
            state: ChildCompletionState::from_state(Some("running")),
            description: "  npm   test \n ok ".to_owned(),
            child_id: None,
        };
        assert_eq!(shell.heading(), "! Shell running");
        assert_eq!(shell.row(80).0, "   ! Shell running · npm test ok");

        // A missing state renders `finished` but keeps the `!` marker: the
        // heading icon is `state === "completed" ? "↳" : "!"`, so an absent
        // state is not completed (`index.tsx:2123-2127`).
        let missing = ChildCompletionNotice {
            state: ChildCompletionState::from_state(None),
            ..completed
        };
        assert_eq!(missing.heading(), "! Explore finished");
    }

    #[test]
    fn message_click_opens_pending_steer_only_for_steer_delivery() {
        let user = ChatMessage::text(ChatRole::User, "steer me");
        let steer = menu_for_message(Some(PendingDelivery::Steer), "ses", "msg", Some(&user));
        let SessionMessageMenu::PendingSteer(mut pending) = steer else {
            panic!("steer delivery opens Pending steer");
        };
        assert_eq!(pending.message_id(), Some("msg"));
        assert_eq!(
            pending.select(PendingAction::MoveToQueue),
            Some(PendingSteerEffect::MoveToQueue { message_id: "msg".to_owned() })
        );
        assert_eq!(
            pending.select(PendingAction::Delete),
            Some(PendingSteerEffect::Cancel { message_id: "msg".to_owned() })
        );
        let rows = pending.render_rows(24);
        assert_eq!(rows.len(), 2);
        // The first row is highlighted (`DialogSelect` selection store seeded
        // at 0, `ui/dialog-select.tsx:151`).
        assert_eq!(rows[0].0, "> Move to queue");
        assert_eq!(rows[1].0, "  Delete");
        assert_eq!(PendingAction::ALL.map(PendingAction::title), ["Move to queue", "Delete"]);
        // The menu stays open until the caller's mutation succeeds.
        assert!(pending.is_open());
        pending.close();
        assert!(pending.select(PendingAction::Delete).is_none());

        // Queue delivery (and no delivery) opens the message actions menu.
        for delivery in [Some(PendingDelivery::Queue), None] {
            let menu = menu_for_message(delivery, "ses", "msg", Some(&user));
            let SessionMessageMenu::Actions(mut actions) = menu else {
                panic!("queue delivery opens Message Actions");
            };
            assert_eq!(actions.message_id(), Some("msg"));
            assert_eq!(actions.session_id(), Some("ses"));
            assert_eq!(actions.render_rows(80).len(), 4);
            actions.close();
            assert!(actions.render_rows(80).is_empty());
        }
    }

    #[test]
    fn message_menu_cursor_moves_with_wrap_and_resolves_the_highlight() {
        let user = ChatMessage::text(ChatRole::User, "hello");
        let mut menu = MessageActionMenu::new();
        menu.open("ses_1", "msg_1", Some(&user));
        // DialogSelect seeds selection at 0 (`ui/dialog-select.tsx:151`).
        assert_eq!(menu.selected_index(), 0);
        assert_eq!(menu.selected_action(), MessageAction::JumpTo);
        // Down moves to the second option; Up wraps back to the top.
        menu.move_selection(true);
        assert_eq!(menu.selected_index(), 1);
        assert_eq!(menu.selected_action(), MessageAction::Revert);
        assert_eq!(
            menu.select_selected().effects,
            vec![
                MessageActionEffect::RestorePrompt {
                    message_id: "msg_1".to_owned(),
                    text: "hello".to_owned(),
                },
                MessageActionEffect::StageRevert { message_id: "msg_1".to_owned() },
                MessageActionEffect::CloseMenu,
            ]
        );
        menu.move_selection(false);
        assert_eq!(menu.selected_index(), 0);
        menu.move_selection(false);
        assert_eq!(menu.selected_index(), 3, "Up from the top wraps to the last option");
        assert_eq!(menu.selected_action(), MessageAction::Fork);
        // The highlighted row is marked in the render (`DialogSelect` hover row).
        let rows = menu.render_rows(80);
        assert_eq!(rows[0].0, "  Jump to  view message in session");
        assert!(rows[3].0.starts_with("> Fork"));

        let mut pending = PendingSteerMenu::new();
        pending.open("msg_2");
        assert_eq!(pending.selected_action(), PendingAction::MoveToQueue);
        pending.move_selection(true);
        assert_eq!(
            pending.select_selected(),
            Some(PendingSteerEffect::Cancel { message_id: "msg_2".to_owned() })
        );
        pending.move_selection(true);
        assert_eq!(pending.selected_index(), 0, "Down from the last option wraps");
    }

    #[test]
    fn transcript_surfaces_render_in_screen_order_and_stay_bounded() {
        let mut surfaces = TranscriptSurfaces::new();
        assert!(surfaces.is_empty());
        surfaces.revert = Some(RevertCard::new(1, Vec::<RevertFileChange>::new()));
        surfaces.push_child_notice(ChildCompletionNotice {
            source: ChildCompletionSource::Shell,
            agent: None,
            state: ChildCompletionState::Completed,
            description: "done".to_owned(),
            child_id: None,
        });
        surfaces.push_notice(TranscriptNotice::LocationSwitched { directory: "/w".to_owned() });
        surfaces.queue.push(QueuedPrompt { id: "q".to_owned(), text: "next".to_owned() });
        let rows = surfaces.render_rows(40);
        let revert = rows.iter().position(|(row, _)| row.contains("reverted")).unwrap();
        let child = rows.iter().position(|(row, _)| row.contains("Shell finished")).unwrap();
        let notice = rows.iter().position(|(row, _)| row.contains("Moved to")).unwrap();
        let dock = rows.iter().position(|(row, _)| row.contains("1 queued")).unwrap();
        assert!(revert < child && child < notice && notice < dock, "{rows:?}");
        assert!(!surfaces.is_empty());

        // Notices are bounded.
        for _ in 0..MAX_SURFACE_NOTICES + 8 {
            surfaces.push_notice(TranscriptNotice::CompactionQueued);
        }
        assert_eq!(surfaces.notices.len(), MAX_SURFACE_NOTICES);
        assert!(surfaces.render_rows(40).len() <= MAX_VIEW_ROWS);
    }
}

/// TOOL-011: the execute-dialog opener seam. The render records a stable
/// per-message `ToolState` part index for every painted execute row
/// (`index.tsx:3400-3414` `openDetails`), and
/// [`execute_dialog_from_part`] resolves that index back to the live
/// `DialogExecute` model.
#[cfg(test)]
mod tool011_tests {
    use super::*;

    fn tool_state(name: &str, args: &str, output: &str) -> ChatPart {
        ChatPart::ToolState {
            name: name.to_owned(),
            id: format!("call-{name}"),
            status: "completed".to_owned(),
            args: args.to_owned(),
            output: output.to_owned(),
            is_error: false,
            metadata: String::new(),
        }
    }

    /// Parts: Text, bash (ToolState 0), execute (ToolState 1), read
    /// (ToolState 2). Only the execute part resolves a dialog.
    fn message() -> ChatMessage {
        ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![
                ChatPart::Text("hi".to_owned()),
                tool_state("bash", "{}", ""),
                tool_state("execute", r#"{"code":"print(1)"}"#, "1"),
                tool_state("read", "{}", ""),
            ],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: Some("m1".to_owned()),
            files: Vec::new(),
            skills: Vec::new(),
        }
    }

    #[test]
    fn tool011_execute_dialog_from_part_resolves_execute_and_rejects_others() {
        let message = message();
        let model = execute_dialog_from_part(&message, 1).expect("execute part resolves");
        assert_eq!(model.code, "print(1)");
        assert_eq!(model.status, "Completed");
        // Non-execute parts and out-of-range indices never open a dialog.
        assert!(execute_dialog_from_part(&message, 0).is_none());
        assert!(execute_dialog_from_part(&message, 2).is_none());
        assert!(execute_dialog_from_part(&message, 9).is_none());
    }

    #[test]
    fn tool011_owner_map_records_execute_rows_only() {
        let view = ChatView::new();
        let messages = vec![message()];
        let appearance = crate::native_box_style::BoxAppearance::default();
        let _ = view.render_styled(80, 24, "ws", &messages, "", false, &appearance);
        let owners = view.tool_owners();
        let recorded: std::collections::BTreeSet<usize> =
            owners.iter().flatten().copied().collect();
        assert_eq!(
            recorded,
            [1usize].into_iter().collect::<std::collections::BTreeSet<_>>(),
            "only the execute part index is recorded: {owners:?}"
        );
        assert!(owners.iter().any(|owner| *owner == Some(1)));
    }

    #[test]
    fn tool011_owner_at_returns_none_for_non_execute_rows() {
        let view = ChatView::new();
        let messages = vec![message()];
        let appearance = crate::native_box_style::BoxAppearance::default();
        let _ = view.render_styled(80, 24, "ws", &messages, "", false, &appearance);
        // Every recorded row resolves to the execute index; a row with no
        // owner resolves `None`.
        for (row, owner) in view.tool_owners().iter().enumerate() {
            assert_eq!(view.tool_owner_at(row), *owner);
        }
        assert_eq!(view.tool_owner_at(usize::MAX), None);
    }

    #[test]
    fn media001_live_tool_gallery_lists_inline_image_names() {
        // MEDIA-001 tool gallery: a live `ToolState` part whose real `metadata`
        // carries an inline image `content` array paints the `[images]` gallery
        // rows (upstream `routes/session/index.tsx:2656-2726`). This fails
        // before the wiring: the render arm never consulted `metadata` for a
        // tool gallery, so no `[images]` row appeared.
        let metadata = serde_json::json!({
            "content": [
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,AAAA"},
                {"type": "text", "text": "ignored"},
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,BBBB"},
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,CCCC"}
            ]
        })
        .to_string();
        let messages = vec![ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::ToolState {
                name: "read".to_owned(),
                id: "c1".to_owned(),
                status: "completed".to_owned(),
                args: "{}".to_owned(),
                output: "ok".to_owned(),
                is_error: false,
                metadata,
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        }];
        let view = ChatView::new();
        let appearance = crate::native_box_style::BoxAppearance::default();
        let rows = view.render_styled(90, 40, "ws", &messages, "", false, &appearance);
        let painted = rows
            .iter()
            .map(|row| row.0.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(painted.contains("[images]"), "tool gallery header painted: {painted}");
        // Three image contents, three visible cells, no overflow (limit is 3).
        assert!(painted.contains("[Image 1]"), "first cell: {painted}");
        assert!(painted.contains("[Image 3]"), "third cell: {painted}");
        assert!(!painted.contains("more"), "no overflow for exactly three: {painted}");
    }

    #[test]
    fn media001_tool_gallery_overflow_and_no_metadata() {
        // Four image contents: three visible cells plus a `+1 more` overflow.
        let metadata = serde_json::json!({
            "content": [
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,A"},
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,B"},
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,C"},
                {"type": "file", "mime": "image/png", "uri": "data:image/png;base64,D"}
            ]
        })
        .to_string();
        let gallery = crate::native_image_preview::inline_tool_images_from_metadata(&metadata);
        assert_eq!(gallery.len(), 4, "only the four file image contents are cells");
        let tool_message = |metadata: String| ChatMessage {
            role: ChatRole::Assistant,
            parts: vec![ChatPart::ToolState {
                name: "read".to_owned(),
                id: "c1".to_owned(),
                status: "completed".to_owned(),
                args: "{}".to_owned(),
                output: "ok".to_owned(),
                is_error: false,
                metadata,
            }],
            agent: None,
            model: None,
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        };
        // The overflow PAINTING path: drive the four-image ToolState through
        // the production `NativeView::render_typed` frame (the same live path
        // the other `media001_*` tests use) and assert the painted bytes. Four
        // images exceed `GALLERY_VISIBLE_LIMIT` (3), so the arm paints three
        // `[Image k]` cells plus the exact `+1 more` overflow suffix. This
        // fails before the fix: the test never rendered the four-image case, so
        // the overflow paint path could regress while this test stayed green.
        let mut view = crate::native_view::NativeView::new(90, 40);
        view.set_session_route(true);
        let rendered = view.render_typed("", &[tool_message(metadata)], false, &[]);
        let painted = rendered.join("\n");
        assert!(painted.contains("[images]"), "tool gallery header painted: {painted}");
        assert!(painted.contains("[Image 1]"), "first visible cell: {painted}");
        assert!(painted.contains("[Image 2]"), "second visible cell: {painted}");
        assert!(painted.contains("[Image 3]"), "third visible cell: {painted}");
        assert!(
            painted.contains("+1 more"),
            "exact overflow bytes painted for 4 images (>3 visible): {painted}"
        );
        // A tool part with no metadata paints no gallery rows through the same
        // production path.
        let mut bare = crate::native_view::NativeView::new(90, 40);
        bare.set_session_route(true);
        let bare_rendered = bare.render_typed("", &[tool_message(String::new())], false, &[]);
        let bare_painted = bare_rendered.join("\n");
        assert!(!bare_painted.contains("[images]"), "no gallery without metadata: {bare_painted}");
    }

    // ── MD-008 / MD-009: owned renderer state across frames ──────────

    fn paint_scoped(text: &str, width: usize, scope: &str, part: usize) -> Vec<(String, ChatRowClass)> {
        let mut rows = Vec::new();
        push_block_markdown_scoped(
            &mut rows,
            width,
            text,
            "",
            ChatRowClass::AssistantCard,
            crate::markdown_runs::MarkdownMode::Rendered,
            scope,
            part,
        );
        rows
    }

    /// MD-008: one renderer per composite key across frames, so a later
    /// syntax failure recovers the last-good diagram instead of a sibling's.
    #[test]
    fn md_008_renderer_state_survives_across_frames() {
        clear_renderer_state();
        let full = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n```";
        let broken = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n??\n```";
        let first = paint_scoped(full, 60, "msg-A", 0);
        assert!(first.iter().any(|(row, _)| row.contains("Start")), "{first:?}");
        let second = paint_scoped(broken, 60, "msg-A", 0);
        assert!(
            !second.iter().any(|(row, _)| row.contains("```")),
            "last-good frame must replace the failing fence: {second:?}"
        );
        assert!(second.iter().any(|(row, _)| row.contains("Start")), "retained: {second:?}");
        assert_eq!(MERMAID_RENDERERS.with(|map| map.borrow().len()), 1);
    }

    /// MD-008: two same-position fences in different message scopes must not
    /// share one renderer/viewport.
    #[test]
    fn md_008_block_keys_are_unique_across_parts() {
        clear_renderer_state();
        let full = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n```";
        let _ = paint_scoped(full, 60, "msg-A", 0);
        let _ = paint_scoped(full, 60, "msg-B", 0);
        let key_a = RendererKey::new("msg-A", 0, 0);
        let key_b = RendererKey::new("msg-B", 0, 0);
        assert_ne!(key_a, key_b);
        mermaid_pointer_down(&key_a, crate::native_mermaid::MouseButton::Left, 40);
        mermaid_pointer_drag(&key_a, 10);
        let scrolled_a = DIAGRAM_VIEWPORTS
            .with(|map| map.borrow().get(&key_a).map_or(0, |v| v.scroll_x()));
        let scrolled_b = DIAGRAM_VIEWPORTS
            .with(|map| map.borrow().get(&key_b).map_or(0, |v| v.scroll_x()));
        assert_eq!(scrolled_a, 30);
        assert_eq!(scrolled_b, 0, "a drag on one message must not move another's viewport");
    }

    /// MD-008: the scroll window is the row width minus the transcript prefix,
    /// so a non-empty prefix no longer hides the rightmost diagram columns.
    #[test]
    fn md_008_scroll_window_accounts_for_transcript_prefix() {
        clear_renderer_state();
        let text = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n```";
        let mut rows = Vec::new();
        push_block_markdown_scoped(
            &mut rows, 40, text, "AB", ChatRowClass::AssistantCard,
            crate::markdown_runs::MarkdownMode::Rendered, "prefixed", 0,
        );
        assert!(rows.iter().all(|(row, _)| row.starts_with("AB")), "{rows:?}");
        assert!(rows.iter().all(|(row, _)| row_cells(row) <= 40), "{rows:?}");
        let key = RendererKey::new("prefixed", 0, 0);
        mermaid_pointer_down(&key, crate::native_mermaid::MouseButton::Left, 30);
        mermaid_pointer_drag(&key, 0);
        let mut moved = Vec::new();
        push_block_markdown_scoped(
            &mut moved, 40, text, "AB", ChatRowClass::AssistantCard,
            crate::markdown_runs::MarkdownMode::Rendered, "prefixed", 0,
        );
        assert_ne!(rows, moved, "a wide drag must change the painted window");
        assert!(moved.iter().all(|(row, _)| row.starts_with("AB") && row_cells(row) <= 40));
    }

    /// MD-009: one math renderer per key across frames keeps its cache and
    /// last-good layout.
    #[test]
    fn md_009_math_renderer_state_survives_across_frames() {
        clear_renderer_state();
        let text = "```math\n\\frac{m}{n}\n```";
        for _ in 0..2 {
            let rows = paint_scoped(text, 60, "math-msg", 0);
            assert!(rows.iter().any(|(row, _)| row.contains('m')), "{rows:?}");
        }
        let key = RendererKey::new("math-msg", 0, 0);
        assert_eq!(MATH_RENDERERS.with(|map| map.borrow().len()), 1);
        assert!(
            MATH_RENDERERS.with(|map| map.borrow().get(&key).unwrap().last_good_source(0).is_some()),
            "last-good formula must be owned across frames"
        );
    }

    /// MD-009: a long formula paints only the `scroll_x` window of its
    /// `MathScrollBox`, and wheel handling filters vertical events while the
    /// horizontal scroll bar stays hidden.
    #[test]
    fn md_009_scroll_box_window_and_shift_wheel() {
        use crate::native_math::ScrollDirection as MathScrollDirection;
        clear_renderer_state();
        // Non-periodic so the unscrolled and scrolled windows differ.
        let formula = "a+b+c+d+e+f+g+h+i+j+k+l+m+n+o+p+q+r+s+t+u+v+w+x+y+z";
        let text = format!("```math\n{formula}\n```");
        let rows = paint_scoped(&text, 24, "math-long", 0);
        let key = RendererKey::new("math-long", 0, 0);
        let max_scroll = MATH_SCROLL_BOXES
            .with(|map| map.borrow().get(&key).unwrap().max_scroll_x());
        assert!(max_scroll > 0, "the canvas must be wider than the row window");
        assert!(
            !math_mouse_scroll(&key, MathScrollDirection::Down, false),
            "plain vertical wheel passes through"
        );
        assert_eq!(
            MATH_SCROLL_BOXES.with(|map| map.borrow().get(&key).unwrap().scroll_x()),
            0
        );
        assert!(math_mouse_scroll(&key, MathScrollDirection::Down, true), "shift+down consumed");
        assert!(
            MATH_SCROLL_BOXES.with(|map| map.borrow().get(&key).unwrap().scroll_x()) > 0
        );
        assert!(
            !MATH_SCROLL_BOXES
                .with(|map| map.borrow().get(&key).unwrap().horizontal_scroll_bar_visible())
        );
        let moved = paint_scoped(&text, 24, "math-long", 0);
        assert_ne!(rows, moved, "painted formula window must follow scroll_x");
        assert!(moved.iter().all(|(row, _)| row_cells(row) <= 24));
    }

    /// MD-009: the painted formula row is sliced by *cell* columns so a wide
    /// glyph is never cut in half at the window edge.
    #[test]
    fn md009_cell_slice_windows_by_cells() {
        assert_eq!(cell_slice("abcdefghijklmnop", 4, 5), "efghi");
        assert_eq!(cell_slice("abcdefghijklmnop", 0, 4), "abcd");
        assert_eq!(cell_slice("abcdefghijklmnop", 14, 8), "op");
        assert_eq!(cell_slice("abcdefghijklmnop", 4, 0), "");
        // A wide glyph occupies two columns and is kept only when its whole
        // cell fits inside the window.
        assert_eq!(cell_slice("ab界cd", 2, 1), "");
        assert_eq!(cell_slice("ab界cd", 2, 2), "界");
    }

    /// MD-009: scroll state is owned per block key, so a wheel on one math
    /// block cannot move a sibling block's window.
    #[test]
    fn md009_math_scroll_state_is_per_block_id() {
        use crate::native_math::ScrollDirection as MathScrollDirection;
        clear_renderer_state();
        let formula = format!("{}z", "a+".repeat(30));
        let text = format!("```math\n{formula}\n```");
        let _ = paint_scoped(&text, 24, "math-A", 0);
        let _ = paint_scoped(&text, 24, "math-B", 0);
        let key_a = RendererKey::new("math-A", 0, 0);
        let key_b = RendererKey::new("math-B", 0, 0);
        assert!(math_mouse_scroll(&key_a, MathScrollDirection::Right, false));
        let scrolled_a = MATH_SCROLL_BOXES
            .with(|map| map.borrow().get(&key_a).unwrap().scroll_x());
        let scrolled_b = MATH_SCROLL_BOXES
            .with(|map| map.borrow().get(&key_b).unwrap().scroll_x());
        assert!(scrolled_a > 0);
        assert_eq!(scrolled_b, 0, "a wheel on one math block must not move another");
    }

    /// MD-008 (live path): a streaming assistant message is rebuilt from
    /// `ChatMessage::text` with `message_id: None` on every delta, so the
    /// fence-anchored scope must keep ONE renderer across frames and retain
    /// the last-good diagram when a delta carries partial syntax.
    #[test]
    fn md_008_live_streaming_scope_stable_and_last_good_retained() {
        clear_renderer_state();
        let full = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n";
        let broken = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n??\n```";
        for text in [full, broken] {
            let message = ChatMessage::text(ChatRole::Assistant, text);
            let rows = typed_message_rows_with_prefix(60, &message, false, Some(""));
            assert!(
                !rows.iter().any(|(row, _)| row.contains("```")),
                "rendered diagram must replace the fence: {rows:?}"
            );
            assert!(
                rows.iter().any(|(row, _)| row.contains("Start")),
                "last-good diagram retained across deltas: {rows:?}"
            );
        }
        let scope = message_scope(&ChatMessage::text(ChatRole::Assistant, "```mermaid\nx"));
        assert!(scope.starts_with("anon:"), "anonymous fallback: {scope}");
        assert_eq!(
            MERMAID_RENDERERS.with(|map| map.borrow().len()),
            1,
            "exactly one owned renderer across streaming frames"
        );
    }

    /// MD-009 (live path): the same stable anonymous scope keeps ONE math
    /// renderer across streaming deltas so its cache/last-good persist.
    #[test]
    fn md_009_live_streaming_scope_keeps_one_math_renderer() {
        clear_renderer_state();
        for text in ["```math\n\\frac{m}{n}\n", "```math\n\\frac{m}{p}\n```"] {
            let message = ChatMessage::text(ChatRole::Assistant, text);
            let rows = typed_message_rows_with_prefix(60, &message, false, Some(""));
            assert!(rows.iter().any(|(row, _)| row.contains('m')), "formula absent: {rows:?}");
        }
        assert_eq!(
            MATH_RENDERERS.with(|map| map.borrow().len()),
            1,
            "exactly one owned math renderer across streaming frames"
        );
    }

    /// MD-008/009: owned renderer/scroll state is bounded; the
    /// least-recently-rendered key is evicted past the cap.
    #[test]
    fn md_008_009_renderer_state_is_bounded() {
        clear_renderer_state();
        let fenced = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n```";
        for i in 0..(MAX_RENDERER_KEYS + 8) {
            let _ = paint_scoped(fenced, 60, &format!("bounded-{i}"), 0);
        }
        assert!(
            MERMAID_RENDERERS.with(|map| map.borrow().len()) <= MAX_RENDERER_KEYS,
            "mermaid renderer state must be bounded"
        );
        assert!(
            RENDERER_LRU.with(|map| map.borrow().len()) <= MAX_RENDERER_KEYS,
            "recency index must be bounded"
        );
    }

    /// MD-008: the five non-flowchart kinds are detected from a `mermaid`
    /// fence body and rendered through the live path, not only by calling
    /// `CellDiagramPainter` directly. Each owns a renderer/viewport keyed by
    /// its composite block key.
    #[test]
    fn md_008_non_flow_kinds_route_through_owned_renderers() {
        let cases = [
            ("gantt\ntitle demo\nsection work\nbuild : done", "█"),
            ("sequenceDiagram\nA->>B: hi", "─▶"),
            ("stateDiagram-v2\n[*] --> S", "┌"),
            ("gitGraph\ncommit", "●"),
            ("timeline\ntitle t\n2024 : event", "──●"),
        ];
        let case_count = cases.len();
        clear_renderer_state();
        for (i, (source, glyph)) in cases.into_iter().enumerate() {
            let text = format!("```mermaid\n{source}\n```");
            let scope = format!("nonflow-live-{i}");
            let rows = paint_scoped(&text, 60, &scope, 0);
            assert!(
                rows.iter().any(|(row, _)| row.contains(glyph)),
                "structural glyph {glyph:?} missing for {scope}: {rows:?}"
            );
            assert!(
                !rows.iter().any(|(row, _)| row.contains("```")),
                "fence must be replaced for {scope}: {rows:?}"
            );
            let key = RendererKey::new(&scope, 0, 0);
            assert!(
                DIAGRAM_VIEWPORTS.with(|map| map.borrow().contains_key(&key)),
                "horizontal viewport must be owned for {scope}"
            );
        }
        assert_eq!(
            MERMAID_RENDERERS.with(|map| map.borrow().len()),
            case_count,
            "one renderer per non-flow block key"
        );
    }

    /// MD-008: horizontal wheel ticks routed through the single production
    /// seam move only the addressed diagram viewport; vertical ticks pass
    /// through to the transcript.
    #[test]
    fn md_008_routed_wheel_scrolls_addressed_diagram_only() {
        clear_renderer_state();
        let text = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n```";
        let _ = paint_scoped(text, 20, "wheel-A", 0);
        let _ = paint_scoped(text, 20, "wheel-B", 0);
        let key_a = RendererKey::new("wheel-A", 0, 0);
        let key_b = RendererKey::new("wheel-B", 0, 0);
        assert!(
            !route_renderer_wheel(&key_a, RendererKind::Mermaid, RendererWheel::Down, false),
            "vertical wheel must pass through"
        );
        assert_eq!(
            DIAGRAM_VIEWPORTS.with(|m| m.borrow().get(&key_a).map_or(0, |v| v.scroll_x())),
            0
        );
        assert!(route_renderer_wheel(
            &key_a,
            RendererKind::Mermaid,
            RendererWheel::Right,
            false
        ));
        let scrolled_a =
            DIAGRAM_VIEWPORTS.with(|m| m.borrow().get(&key_a).map_or(0, |v| v.scroll_x()));
        let scrolled_b =
            DIAGRAM_VIEWPORTS.with(|m| m.borrow().get(&key_b).map_or(0, |v| v.scroll_x()));
        assert!(scrolled_a > 0, "a right wheel must advance the addressed window");
        assert_eq!(scrolled_b, 0, "a wheel on one diagram must not move another");
    }

    /// MD-009: the unified wheel seam applies shift-modified vertical ticks to
    /// the math scroll box, and the repaint follows the retained offset.
    #[test]
    fn md_009_routed_shift_wheel_scrolls_math_window() {
        clear_renderer_state();
        let formula = "a+b+c+d+e+f+g+h+i+j+k+l+m+n+o+p+q+r+s+t+u+v+w+x+y+z";
        let text = format!("```math\n{formula}\n```");
        let rows = paint_scoped(&text, 24, "math-route", 0);
        let key = RendererKey::new("math-route", 0, 0);
        assert!(!route_renderer_wheel(&key, RendererKind::Math, RendererWheel::Down, false));
        assert_eq!(
            MATH_SCROLL_BOXES.with(|m| m.borrow().get(&key).map_or(0, |v| v.scroll_x())),
            0
        );
        assert!(route_renderer_wheel(&key, RendererKind::Math, RendererWheel::Down, true));
        assert!(
            MATH_SCROLL_BOXES.with(|m| m.borrow().get(&key).map_or(0, |v| v.scroll_x())) > 0
        );
        let moved = paint_scoped(&text, 24, "math-route", 0);
        assert_ne!(rows, moved, "the painted window must follow the routed scroll offset");
    }

    /// MD-008/009: pointer routing reaches only the diagram viewer; a math key
    /// has no pointer hit region and is a no-op.
    #[test]
    fn md_008_009_routed_pointer_is_kind_specific() {
        use crate::native_mermaid::MouseButton;
        clear_renderer_state();
        let text = "```mermaid\nflowchart TD\nA[Start] --> B[End]\n```";
        let _ = paint_scoped(text, 20, "ptr-msg", 0);
        let diagram_key = RendererKey::new("ptr-msg", 0, 0);
        let math_key = RendererKey::new("absent-math", 0, 0);
        assert!(route_renderer_pointer(
            &diagram_key,
            RendererKind::Mermaid,
            RendererPointerEvent::Down { button: MouseButton::Left, x: 40 }
        ));
        assert!(route_renderer_pointer(
            &diagram_key,
            RendererKind::Mermaid,
            RendererPointerEvent::Drag { x: 10 }
        ));
        assert_eq!(
            DIAGRAM_VIEWPORTS.with(|m| m.borrow().get(&diagram_key).map_or(0, |v| v.scroll_x())),
            30,
            "a routed left drag advances the retained window"
        );
        assert!(route_renderer_pointer(
            &diagram_key,
            RendererKind::Mermaid,
            RendererPointerEvent::Up { button: MouseButton::Left }
        ));
        assert!(
            !route_renderer_pointer(
                &math_key,
                RendererKind::Math,
                RendererPointerEvent::Down { button: MouseButton::Left, x: 5 }
            ),
            "math fences have no pointer hit region"
        );
    }

    /// MD-009: a streaming delta that extends a valid formula with unsupported
    /// syntax repaints the identical retained frame instead of falling back.
    #[test]
    fn md_009_streaming_partial_syntax_keeps_last_good() {
        clear_renderer_state();
        let good = "```math\n\\frac{m}{n}\n";
        let partial = "```math\n\\frac{m}{n}\\badcommand\n";
        let rows = paint_scoped(good, 60, "math-stream", 0);
        assert!(rows.iter().any(|(r, _)| r.contains('m')), "initial formula: {rows:?}");
        let retained = paint_scoped(partial, 60, "math-stream", 0);
        assert_eq!(
            retained, rows,
            "a failing streaming delta must repaint the identical last-good frame"
        );
    }
}

/// TOOL-002/003/004 disclosure behavior: per-(message, part) expanded state,
/// the non-execute tool-row click owner map, and the expanded Generic body.
#[cfg(test)]
mod tool002_disclosure_tests {
    use super::*;

    /// TOOL-002: a non-execute tool row carries a per-(message, part) click
    /// owner, and toggling through the shared disclosure entry point
    /// (`NativeView::chat_toggle_group_at` -> `toggle_group_at`) reveals the
    /// expanded Generic body (input values + output) on the styled path.
    #[test]
    fn tool002_non_execute_tool_disclosure_expands_and_collapses() {
        let mut msg = ChatMessage::text(ChatRole::Assistant, "");
        msg.message_id = Some("m1".into());
        msg.parts = vec![ChatPart::ToolState {
            name: "mcp__fixture".to_owned(),
            id: "c1".to_owned(),
            status: "completed".to_owned(),
            args: r#"{"uri":"db://x","nested":{"deep":true}}"#.to_owned(),
            output: "tool output".to_owned(),
            is_error: false,
            metadata: String::new(),
        }];
        let mut view = ChatView::new();
        // Parts-alone: no group header can collapse the tool row away.
        view.set_transcript_options(
            crate::native_message_rows::Verbosity::Medium,
            crate::native_message_rows::Grouping::None,
            crate::native_message_rows::ThinkingMode::Hide,
        );
        let appearance = crate::native_box_style::BoxAppearance::default();

        let collapsed = view.render_styled(80, 40, "ws", &[msg.clone()], "", false, &appearance);
        assert!(
            !collapsed.iter().any(|row| row.0.contains("output: tool output")),
            "collapsed row hides the expanded body: {collapsed:?}"
        );

        let owner_row = view
            .non_execute_tool_owners()
            .into_iter()
            .position(|owner| owner.is_some())
            .expect("a non-execute tool row carries a disclosure owner");
        assert_eq!(view.tool_owner_at(owner_row), None, "not an execute row");

        assert_eq!(view.toggle_group_at(owner_row), Some(true));
        let expanded = view.render_styled(80, 40, "ws", &[msg.clone()], "", false, &appearance);
        assert!(expanded.iter().any(|row| row.0.contains("uri: db://x")), "{expanded:?}");
        assert!(expanded.iter().any(|row| row.0.contains("output: tool output")), "{expanded:?}");
        assert!(expanded.iter().any(|row| row.0.contains("\"deep\"")), "{expanded:?}");

        assert_eq!(view.toggle_group_at(owner_row), Some(false));
        let again = view.render_styled(80, 40, "ws", &[msg], "", false, &appearance);
        assert!(
            !again.iter().any(|row| row.0.contains("output: tool output")),
            "toggling back collapses the body: {again:?}"
        );
    }

    /// TOOL-002: expanded disclosure state is keyed by `(message id, part
    /// index)` — expanding one tool part never expands a sibling part or a
    /// part of another message, and a second toggle collapses it again.
    #[test]
    fn tool002_expanded_state_is_keyed_per_message_and_part() {
        let view = ChatView::new();
        assert!(!view.is_tool_expanded("m1", 0));
        assert!(view.toggle_tool_expanded("m1", 0));
        assert!(view.is_tool_expanded("m1", 0));
        assert!(!view.is_tool_expanded("m2", 0), "other message unaffected");
        assert!(!view.is_tool_expanded("m1", 1), "other part unaffected");
        assert!(!view.toggle_tool_expanded("m1", 0));
        assert!(!view.is_tool_expanded("m1", 0));
    }

    /// TOOL-002 (regression for the count/scrollbar wiring defect): opening a
    /// disclosure APPENDS rows, so the content-height count used by the
    /// scrollbar and history anchor MUST grow by exactly the expanded body
    /// rows and agree with the frame that paints them.
    #[test]
    fn tool002_content_height_count_tracks_expanded_disclosure_rows() {
        let mut msg = ChatMessage::text(ChatRole::Assistant, "");
        msg.message_id = Some("m1".into());
        let args = r#"{"uri":"db://x","nested":{"deep":true}}"#;
        msg.parts = vec![ChatPart::ToolState {
            name: "mcp__fixture".to_owned(),
            id: "c1".to_owned(),
            status: "completed".to_owned(),
            args: args.to_owned(),
            output: "tool output".to_owned(),
            is_error: false,
            metadata: String::new(),
        }];
        let mut view = ChatView::new();
        view.set_transcript_options(
            crate::native_message_rows::Verbosity::Medium,
            crate::native_message_rows::Grouping::None,
            crate::native_message_rows::ThinkingMode::Hide,
        );
        let appearance = crate::native_box_style::BoxAppearance::default();

        let collapsed_count = view.styled_message_rows(80, &[msg.clone()], &appearance);
        assert!(view.toggle_tool_expanded("m1", 0));
        let expanded_count = view.styled_message_rows(80, &[msg], &appearance);

        let body = crate::tui_entry::native_turn::native_tool_rows::expanded_tool_rows(
            80,
            "mcp__fixture",
            "completed",
            args,
            "tool output",
            false,
        );
        assert!(expanded_count > collapsed_count, "count must see the disclosure");
        assert_eq!(
            expanded_count - collapsed_count,
            body.len(),
            "count growth must equal the painted disclosure body rows"
        );
    }
}
