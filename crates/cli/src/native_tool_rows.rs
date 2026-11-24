#![forbid(unsafe_code)]
//! Per-tool transcript rows: the 14 specialized tool presentations plus the
//! generic/plugin/MCP fallback, mirroring the pinned OpenCode TUI.
//!
//! Upstream evidence (pin `450e7b92412c780a7b5a75226bb8d49aaca24e22`):
//! - tool name canonicalization and display helpers:
//!   `packages/tui/src/util/tool-display.ts:1-64` (`canonicalToolName`,
//!   `primitiveInputSummary`, `executeCalls`, `executeCallSummary`,
//!   `webSearchProviderName`, `webSearchProviderLabel`, `toolDisplayContent`);
//! - specialization dispatch and per-tool renderers:
//!   `packages/tui/src/routes/session/message-parts.tsx:19-47`
//!   (`INLINE_TOOL_ICON_WIDTH = 2`, `toolDisplays`) and
//!   `packages/tui/src/routes/session/index.tsx:2574-2648` (`ToolPart`
//!   switch), `:2736-2791` (`GenericTool`), `:2940-3157` (`Shell`),
//!   `:3159-3251` (`Write`), `:3253-3310` (`Glob`/`Read`/`Grep`),
//!   `:3312-3390` (`WebFetch`/`WebSearch`/`Subagent`), `:3348-3430`
//!   (`ExecuteCallView`/`Execute`), `:3604-3708` (`TodoWrite`/`Question`/
//!   `Skill`);
//! - status/error styling: `InlineTool`/`InlineToolRow`/`InlineToolLabel`
//!   (`index.tsx:2813-2883`, `message-parts.tsx:202-293`) and
//!   `BackgroundToolHint`/`StatusBadge` (`index.tsx:1894-1929`, `:2884-2892`);
//! - collapsed budgets: `packages/tui/src/util/collapse-tool-output.ts`
//!   (10-line shell budget, 2-row command, `(N earlier lines)` tail label);
//! - execute dialog model: `packages/tui/src/routes/session/dialog-execute.tsx`
//!   (`executeCode`, `outputText`, `highlightedOutput`, shared `digits`
//!   gutter, `GutteredCode`).
//!
//! This module is pure display: it parses only caller-supplied tool arguments
//! and output, never invents metadata, percentages or success. Rows carry the
//! existing [`ChatRowClass`] so the paint layer keeps owning colors; no new
//! dependencies and no IO.

use crate::native_view_chat::ChatRowClass;
use crate::native_view_layout::visit_unpadded_cells;
use serde_json::{Map, Value};
use unicode_segmentation::UnicodeSegmentation;

/// Upstream `maxLines = 10` collapsed budget for command + output
/// (`routes/session/index.tsx:3094-3097`).
pub const SHELL_BUDGET_LINES: usize = 10;
/// Reduced-motion spinner sentinel (TOOL-002): the live loop passes this when
/// `animations` is off so a busy row paints the upstream `⋯` fallback
/// (`component/spinner.tsx:20`) instead of an animated Braille frame. Any
/// other `Some(tick)` selects `spinner-frames` tick `tick % len`.
pub const SPINNER_REDUCED_MOTION: u64 = u64::MAX;
/// Upstream `commandLines = Math.min(2, maxLines)` (`collapse-tool-output.ts:36`).
pub const SHELL_COMMAND_LINES: usize = 2;
/// Upstream execute runtime-error preview: 4 lines
/// (`routes/session/index.tsx:3408-3410`).
pub const EXECUTE_PREVIEW_LINES: usize = 4;
/// Fixed icon column width (`message-parts.tsx:19`).
pub const ICON_COLUMN_CELLS: usize = 2;
/// Left padding for inline tool rows (`InlineToolRow`, `paddingLeft={3}`;
/// this transcript already indents bodies by two cells, so the icon column
/// starts at two).
pub const ROW_INDENT: &str = "  ";
/// Continuation/body indent: two cells of body padding plus the icon column.
pub const BODY_INDENT: &str = "    ";
/// Bound on parsed argument JSON (bytes) before it is ignored.
pub const MAX_ARGS_BYTES: usize = 64 * 1024;
/// Bound on one logical text field read from arguments.
pub const MAX_FIELD_BYTES: usize = 8 * 1024;
/// Bound on rows produced for one tool part.
pub const MAX_TOOL_ROWS: usize = 64;
/// Upper bound on `Read` `metadata.loaded` instruction-file rows
/// (`routes/session/index.tsx:3231-3243`), so a hostile payload cannot grow the
/// transcript unbounded.
pub const MAX_LOADED_ROWS: usize = 32;
/// Upper bound on one loaded-file path's characters.
pub const MAX_LOADED_PATH_CHARS: usize = 512;
/// Upper bound on primitive argument rows shown for one execute child call.
pub const MAX_EXECUTE_ARG_ROWS: usize = 32;

const MAX_CELLS: usize = 64 * 1024;

/// `canonicalToolName` (`util/tool-display.ts:1-6`): legacy wire names map to
/// their current specialization; every other name (plugin/MCP/unknown) is
/// returned unchanged.
#[must_use]
pub fn canonical_tool_name(name: &str) -> &str {
    match name {
        "bash" => "shell",
        "task" => "subagent",
        "apply_patch" => "patch",
        other => other,
    }
}

/// The 14 specialized tool presentations dispatched by upstream `ToolPart`
/// (`routes/session/index.tsx:2597-2646`); anything else renders through the
/// generic fallback (`GenericTool`, `:2736`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Shell,
    Glob,
    Read,
    Grep,
    WebFetch,
    WebSearch,
    Write,
    Edit,
    Subagent,
    Execute,
    Patch,
    TodoWrite,
    Question,
    Skill,
    Generic,
}

impl ToolKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Glob => "glob",
            Self::Read => "read",
            Self::Grep => "grep",
            Self::WebFetch => "webfetch",
            Self::WebSearch => "websearch",
            Self::Write => "write",
            Self::Edit => "edit",
            Self::Subagent => "subagent",
            Self::Execute => "execute",
            Self::Patch => "patch",
            Self::TodoWrite => "todowrite",
            Self::Question => "question",
            Self::Skill => "skill",
            Self::Generic => "generic",
        }
    }
}

/// Canonical specialization for a raw tool name (legacy aliases first).
#[must_use]
pub fn tool_kind(name: &str) -> ToolKind {
    match canonical_tool_name(name) {
        "shell" => ToolKind::Shell,
        "glob" => ToolKind::Glob,
        "read" => ToolKind::Read,
        "grep" => ToolKind::Grep,
        "webfetch" => ToolKind::WebFetch,
        "websearch" => ToolKind::WebSearch,
        "write" => ToolKind::Write,
        "edit" => ToolKind::Edit,
        "subagent" => ToolKind::Subagent,
        "execute" => ToolKind::Execute,
        "patch" => ToolKind::Patch,
        "todowrite" => ToolKind::TodoWrite,
        "question" => ToolKind::Question,
        "skill" => ToolKind::Skill,
        _ => ToolKind::Generic,
    }
}

/// Display status (`state.status` plus the real `is_error` flag).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Streaming,
    Running,
    Pending,
    Completed,
    Error,
    /// Permission/question rejection: upstream strikes the label and keeps the
    /// muted (not error) color (`index.tsx:2826-2837`).
    Denied,
}

impl ToolStatus {
    #[must_use]
    pub fn is_running(self) -> bool {
        matches!(self, Self::Streaming | Self::Running)
    }

    /// Row class used for the header/body. `ToolCall`/`ToolResult` are both
    /// painted muted; `ToolError` is the red feedback color
    /// (`tui_entry.rs:1968-1985`).
    #[must_use]
    pub fn row_class(self) -> ChatRowClass {
        match self {
            Self::Streaming | Self::Running | Self::Pending => ChatRowClass::ToolCall,
            Self::Completed => ChatRowClass::ToolResult,
            Self::Denied => ChatRowClass::ToolDenied,
            Self::Error => ChatRowClass::ToolError,
        }
    }
}

/// Classify a wire status string. `is_error` always wins over a completed
/// status; unknown statuses stay pending (never claimed as success).
#[must_use]
pub fn classify_status(status: &str, is_error: bool) -> ToolStatus {
    if is_error {
        return ToolStatus::Error;
    }
    match status {
        "streaming" => ToolStatus::Streaming,
        "running" => ToolStatus::Running,
        "completed" | "complete" | "ok" | "success" | "done" => ToolStatus::Completed,
        "error" | "failed" | "failure" => ToolStatus::Error,
        // A transport-level denial is semantically different from a failed
        // execution: upstream renders it muted and struck through.
        "denied" => ToolStatus::Denied,
        _ => ToolStatus::Pending,
    }
}

/// Upstream `denied` classification (`index.tsx:2826-2833`): rejection wording
/// only; ordinary errors are never re-labeled as denials.
#[must_use]
pub fn is_denied_error(message: &str) -> bool {
    message.contains("QuestionRejectedError")
        || message.contains("rejected permission")
        || message.contains("specified a rule")
        || message.contains("user dismissed")
}

/// `webSearchProviderName` (`util/tool-display.ts:40-45`).
#[must_use]
pub fn web_search_provider_name(provider: Option<&str>) -> Option<String> {
    let provider = provider.filter(|value| !value.is_empty())?;
    if provider == "opencode" {
        return Some("OpenCode".to_owned());
    }
    let mut chars = provider.chars();
    let first = chars.next()?;
    Some(format!("{}{}", first.to_uppercase(), chars.as_str()))
}

/// `webSearchProviderLabel` (`util/tool-display.ts:47-50`).
#[must_use]
pub fn web_search_provider_label(provider: Option<&str>) -> String {
    web_search_provider_name(provider).map_or_else(
        || "Web Search".to_owned(),
        |name| format!("Web Search via {name}"),
    )
}

/// Splice a metadata-provided provider name into an already-built `WebSearch`
/// label: `Web Search "q"` becomes `Web Search via {name} "q"`. A label that
/// already carries a provider (from args) or is not a `Web Search` label at
/// all (for example the running placeholder) is returned unchanged, matching
/// the upstream `Show when={provider()}` branch
/// (`routes/session/index.tsx:3270-3278`).
fn rebase_websearch_provider(label: &str, provider_label: &str) -> String {
    const PREFIX: &str = "Web Search";
    if let Some(rest) = label.strip_prefix(PREFIX) {
        if !rest.starts_with(" via ") {
            return format!("{PREFIX} via {provider_label}{rest}");
        }
    }
    label.to_owned()
}

/// `primitiveInputSummary` (`util/tool-display.ts:12-22`): only top-level
/// string/number/boolean entries, one flattened line. Nested JSON stays out of
/// the inline row (expanded view only).
#[must_use]
pub fn primitive_input_summary(input: &Map<String, Value>, omit: &[&str]) -> String {
    let entries: Vec<String> = input
        .iter()
        .filter(|(key, _)| !omit.contains(&key.as_str()))
        .filter_map(|(key, value)| primitive_value(value).map(|value| format!("{key}={value}")))
        .collect();
    if entries.is_empty() {
        String::new()
    } else {
        format!("[{}]", entries.join(", "))
    }
}

fn primitive_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

/// Upstream `ExecuteCall` (`util/tool-display.ts:24-33`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecuteCall {
    pub tool: String,
    pub status: ExecuteCallStatus,
    pub input: Option<Map<String, Value>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecuteCallStatus {
    Running,
    Completed,
    Error,
}

/// `executeCalls` (`util/tool-display.ts:26-34`): malformed entries are
/// dropped, never displayed.
#[must_use]
pub fn execute_calls(value: &Value) -> Vec<ExecuteCall> {
    let Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|call| {
            let call = call.as_object()?;
            let tool = call.get("tool").and_then(Value::as_str)?;
            let status = match call.get("status").and_then(Value::as_str)? {
                "running" => ExecuteCallStatus::Running,
                "completed" => ExecuteCallStatus::Completed,
                "error" => ExecuteCallStatus::Error,
                _ => return None,
            };
            Some(ExecuteCall {
                tool: tool.to_owned(),
                status,
                input: call.get("input").and_then(Value::as_object).cloned(),
            })
        })
        .collect()
}

/// `executeCallSummary` (`util/tool-display.ts:37-40`).
#[must_use]
pub fn execute_call_summary(call: &ExecuteCall) -> String {
    let args = call
        .input
        .as_ref()
        .map(|input| primitive_input_summary(input, &[]))
        .unwrap_or_default();
    let args = args.split_whitespace().collect::<Vec<_>>().join(" ");
    if args.is_empty() {
        call.tool.clone()
    } else {
        format!("{} {args}", call.tool)
    }
}

// ---------------------------------------------------------------------------
// TOOL-010: per-child execute expansion state and click owners
// ---------------------------------------------------------------------------

/// Identity of one expandable execute child. Upstream keeps the expanded flag
/// on the part's local component state; the native transcript is rebuilt from
/// history on every repaint, so the flag and the click owner are keyed by the
/// full `(message id, tool part index, child index)` triple and held in the
/// process-local store below.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExecuteChildKey {
    pub message_id: String,
    pub tool_index: usize,
    pub child_index: usize,
}

impl ExecuteChildKey {
    #[must_use]
    pub fn new(message_id: &str, tool_index: usize, child_index: usize) -> Self {
        Self {
            message_id: message_id.to_owned(),
            tool_index,
            child_index,
        }
    }
}

/// Expanded flags and the body-row -> child click-owner map for execute parts.
/// The live event loop is single-threaded, so a `RefCell` is sufficient and
/// keeps the public builder a pure function of its arguments plus this store.
#[derive(Clone, Debug, Default)]
pub struct ExecuteChildState {
    expanded: std::collections::BTreeSet<ExecuteChildKey>,
    owners: Vec<ExecuteChildKey>,
}

impl ExecuteChildState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_expanded(&self, key: &ExecuteChildKey) -> bool {
        self.expanded.contains(key)
    }

    pub fn set_expanded(&mut self, key: ExecuteChildKey, expanded: bool) {
        if expanded {
            self.expanded.insert(key);
        } else {
            self.expanded.remove(&key);
        }
    }

    /// Toggle one child's flag, returning its new expanded state.
    pub fn toggle(&mut self, key: &ExecuteChildKey) -> bool {
        let next = !self.is_expanded(key);
        self.set_expanded(key.clone(), next);
        next
    }

    #[must_use]
    pub fn owner_at(&self, row: usize) -> Option<&ExecuteChildKey> {
        self.owners.get(row)
    }

    #[must_use]
    pub fn owner_rows(&self) -> usize {
        self.owners.len()
    }

    fn clear_owners(&mut self) {
        self.owners.clear();
    }

    fn push_owner(&mut self, key: ExecuteChildKey) {
        self.owners.push(key);
    }
}

thread_local! {
    /// Process-local expansion store used by the production
    /// [`apply_tool_metadata`] path; the event loop owns one thread.
    static EXECUTE_CHILD_STATE: std::cell::RefCell<ExecuteChildState> =
        std::cell::RefCell::new(ExecuteChildState::new());
}

/// Test-only reset so a toggled flag never leaks into another test.
#[cfg(test)]
pub(crate) fn reset_execute_child_state() {
    EXECUTE_CHILD_STATE.with(|cell| *cell.borrow_mut() = ExecuteChildState::new());
}

fn execute_child_marker(status: ExecuteCallStatus) -> (&'static str, ChatRowClass) {
    match status {
        ExecuteCallStatus::Error => ("✗", ChatRowClass::ToolError),
        _ => ("›", ChatRowClass::ToolResult),
    }
}

/// TOOL-010 collapsed child: only `execute_call_summary` (which already folds
/// primitive inputs into `tool [k=v, ...]`), matching upstream's one-line row.
#[must_use]
pub fn execute_child_collapsed_rows(call: &ExecuteCall) -> Vec<ToolRow> {
    let (marker, class) = execute_child_marker(call.status);
    vec![(format!("{marker} {}", execute_call_summary(call)), class)]
}

/// TOOL-010 expanded child: the tool name first, then *every* input entry.
/// Strings are printed verbatim; every other JSON value is pretty-printed.
/// Nested/array/null entries that the summary omits are no longer dropped.
#[must_use]
pub fn execute_child_expanded_rows(call: &ExecuteCall) -> Vec<ToolRow> {
    let (marker, class) = execute_child_marker(call.status);
    let mut rows = vec![(format!("{marker} {}", call.tool), class)];
    if let Some(input) = &call.input {
        for (key, value) in input.iter().take(MAX_EXECUTE_ARG_ROWS) {
            let rendered = match value {
                Value::String(text) => text.clone(),
                other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
            };
            rows.push((
                format!("  {}: {}", clip(key, MAX_FIELD_BYTES), clip(&rendered, MAX_FIELD_BYTES)),
                class,
            ));
        }
    }
    rows
}

#[must_use]
pub fn execute_child_rows(call: &ExecuteCall, expanded: bool) -> Vec<ToolRow> {
    if expanded {
        execute_child_expanded_rows(call)
    } else {
        execute_child_collapsed_rows(call)
    }
}

/// Build every child through the keyed collapsed/expanded path and record the
/// click owner of each emitted row, so a click anywhere on a child toggles
/// exactly that child back and forth.
#[must_use]
pub fn execute_children_rows(
    calls: &[ExecuteCall],
    child_state: &mut ExecuteChildState,
    message_id: &str,
    tool_index: usize,
) -> Vec<ToolRow> {
    child_state.clear_owners();
    let mut rows = Vec::new();
    for (child_index, call) in calls.iter().enumerate() {
        let key = ExecuteChildKey::new(message_id, tool_index, child_index);
        let child_rows = execute_child_rows(call, child_state.is_expanded(&key));
        for row in child_rows {
            if rows.len() >= MAX_TOOL_ROWS {
                break;
            }
            child_state.push_owner(key.clone());
            rows.push(row);
        }
        if rows.len() >= MAX_TOOL_ROWS {
            break;
        }
    }
    rows
}

/// Click owner of the execute child painted at body row `row`, if any.
#[must_use]
pub fn execute_child_owner_at(row: usize) -> Option<ExecuteChildKey> {
    EXECUTE_CHILD_STATE.with(|cell| cell.borrow().owner_at(row).cloned())
}

/// Toggle the execute child painted at body row `row`, returning its new
/// expanded state. `None` when that body row owns no child.
pub fn toggle_execute_child_at(row: usize) -> Option<bool> {
    EXECUTE_CHILD_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let key = state.owner_at(row)?.clone();
        Some(state.toggle(&key))
    })
}

/// `toolDisplayContent` (`util/tool-display.ts:59-62`): no output is shown
/// while the tool is still streaming or running.
#[must_use]
pub fn tool_display_content<'a>(status: &str, content: Option<&'a str>) -> Option<&'a str> {
    match classify_status(status, false) {
        ToolStatus::Streaming | ToolStatus::Running => None,
        _ => content,
    }
}

/// `isBackgroundSubagent` (`index.tsx:3339-3341`): the part completed but the
/// detached process is still running.
#[must_use]
pub fn is_background_subagent(metadata_status: Option<&str>, status: &str) -> bool {
    matches!(classify_status(status, false), ToolStatus::Completed)
        && metadata_status == Some("running")
}

/// One fully resolved tool presentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolDisplay {
    /// Canonical display name (`bash` -> `shell`, plugin/MCP names unchanged).
    pub name: String,
    pub kind: ToolKind,
    pub status: ToolStatus,
    /// Fixed icon-column glyph (status-dependent, as upstream).
    pub icon: &'static str,
    /// Primary label shown after the icon column.
    pub label: String,
    /// Body rows (already collapsed and budgeted), rendered after the label.
    pub body: Vec<ToolRow>,
    /// Error text for the `✖ <name> failed: …` row; `None` unless errored.
    pub error: Option<String>,
    /// Detached `Background` badge.
    pub background: bool,
    /// Execute output preview, retained until metadata can mark a completed
    /// transport state as a runtime error.
    pub execute_error_preview: Vec<ToolRow>,
    /// A permission decision is pending for THIS tool call
    /// (`routes/session/index.tsx:2834`): the row's foreground becomes
    /// `theme.text.feedback.warning.base` (`:2837`). Upstream adds NO badge
    /// text for this state — only the colour changes.
    pub permission_needed: bool,
}

/// A rendered row: glyph text plus its paint class.
pub type ToolRow = (String, ChatRowClass);

impl ToolDisplay {
    /// Mark this call as awaiting a permission decision
    /// (`routes/session/index.tsx:2793-2799`): upstream resolves the pending
    /// request whose `source.type == "tool"` and `source.id` equals this
    /// call's id, then paints the whole row
    /// `theme.text.feedback.warning.base` (`:2834-2847`). The caller joins the
    /// pending request to the tool id; this only records the fact.
    pub fn mark_permission_pending(&mut self) {
        self.permission_needed = true;
    }
}

/// Render a tool call whose result has already been paired with it
/// (`ChatPart::ToolState`).
#[must_use]
pub fn tool_state_rows(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
) -> Vec<ToolRow> {
    tool_state_rows_spin(width, name, status, args_json, output, is_error, None)
}

/// [`tool_state_rows`] with the live spinner frame for busy rows (TOOL-002).
/// `spin` is the `FrameClock` animation tick (`now_ms / 80`, the upstream
/// spinner `interval={80}`, `component/spinner.tsx:34`); the reduced-motion
/// sentinel [`SPINNER_REDUCED_MOTION`] paints `⋯`; `None` keeps the static
/// icon (the non-live default). Terminal rows ignore it.
#[must_use]
pub fn tool_state_rows_spin(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
    spin: Option<u64>,
) -> Vec<ToolRow> {
    rows(width, &tool_display(width, name, status, args_json, output, is_error), spin)
}

/// Render a call event that carries no result yet (`ChatPart::ToolCall`).
#[must_use]
pub fn tool_call_rows(width: usize, name: &str) -> Vec<ToolRow> {
    tool_call_rows_spin(width, name, None)
}

/// [`tool_call_rows`] with the live spinner frame (TOOL-002).
#[must_use]
pub fn tool_call_rows_spin(width: usize, name: &str, spin: Option<u64>) -> Vec<ToolRow> {
    tool_state_rows_spin(width, name, "running", "", "", false, spin)
}

/// Render a result event that arrived without a paired call
/// (`ChatPart::ToolResult`). The result body is shown under the header; the
/// shell specialization already budgets its own command/output pair.
#[must_use]
pub fn tool_result_rows(width: usize, name: &str, output: &str, is_error: bool) -> Vec<ToolRow> {
    let status = if is_error { "error" } else { "completed" };
    let mut display = tool_display(width, name, status, "", output, is_error);
    if display.status == ToolStatus::Completed && display.body.is_empty() {
        let clean = strip(output);
        if !clean.trim().is_empty() {
            let preview = collapse_tool_output(
                &clean,
                SHELL_BUDGET_LINES,
                SHELL_BUDGET_LINES * width.saturating_sub(6).max(20),
            )
            .0;
            for line in preview.split('\n') {
                display
                    .body
                    .push((line.to_owned(), ChatRowClass::ToolResult));
            }
        }
    }
    rows(width, &display, None)
}

/// Build the per-tool display model from caller facts only.
#[must_use]
pub fn tool_display(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
) -> ToolDisplay {
    let canonical = canonical_tool_name(name);
    let kind = tool_kind(name);
    let args = parse_args(args_json);
    let output = strip(output);
    let mut state = classify_status(status, is_error);
    if state == ToolStatus::Error && is_denied_error(&output) {
        state = ToolStatus::Denied;
    }
    let visible_output = tool_display_content(status, Some(output.as_str())).unwrap_or("");
    let mut body: Vec<ToolRow> = Vec::new();
    let execute_error_preview = if kind == ToolKind::Execute {
        collapse_tool_output(
            output.trim(),
            EXECUTE_PREVIEW_LINES,
            EXECUTE_PREVIEW_LINES * width.saturating_sub(6).max(20),
        )
        .0
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let prefix = if index == 0 { "↳ " } else { "  " };
            (format!("{prefix}{line}"), ChatRowClass::ToolError)
        })
        .collect()
    } else {
        Vec::new()
    };
    let mut error = None;
    if state == ToolStatus::Error {
        let message = output.trim();
        error = Some(if message.is_empty() {
            "failed".to_owned()
        } else {
            message.to_owned()
        });
    }

    let (icon, label) = match kind {
        ToolKind::Shell => shell_display(width, &args, state, visible_output, &mut body),
        ToolKind::Glob => ("✱", glob_label(&args, "Glob", "count", "match", state)),
        ToolKind::Grep => ("✱", glob_label(&args, "Grep", "matches", "match", state)),
        ToolKind::Read => ("→", read_label(&args, state)),
        ToolKind::WebFetch => {
            let url = str_field(&args, "url").unwrap_or_default();
            let label = if url.is_empty() {
                if state.is_running() { "Fetching from the web…".to_owned() } else { "WebFetch".to_owned() }
            } else {
                format!("WebFetch {url}")
            };
            ("%", label)
        }
        ToolKind::WebSearch => {
            let provider = str_field(&args, "provider");
            let title = web_search_provider_label(provider.as_deref());
            let query = str_field(&args, "query").unwrap_or_default();
            let label = if query.is_empty() {
                if state.is_running() { "Searching web…".to_owned() } else { title }
            } else {
                format!("{title} \"{query}\"")
            };
            ("◈", label)
        }
        ToolKind::Write => {
            let path = path_of(&args);
            let label = if path.is_empty() && state.is_running() {
                "Preparing write…".to_owned()
            } else {
                format!("Write {path}")
            };
            ("←", label)
        }
        ToolKind::Edit => {
            let path = path_of(&args);
            let label = if path.is_empty() && state.is_running() {
                "Preparing edit…".to_owned()
            } else {
                format!("Edit {path}")
            };
            ("←", label)
        }
        ToolKind::Subagent => subagent_display(&args, state),
        ToolKind::Execute => execute_display(state),
        ToolKind::Patch => {
            let label = patch_label(&args);
            let label = if label == "Patch" && state.is_running() {
                "Patching".to_owned()
            } else {
                label
            };
            ("%", label)
        }
        ToolKind::TodoWrite => todo_display(&args, state, &mut body),
        ToolKind::Question => question_display(&args, state, &output, &mut body),
        ToolKind::Skill => {
            let skill = str_field(&args, "name")
                .or_else(|| str_field(&args, "id"))
                .unwrap_or_default();
            let label = if skill.is_empty() && state.is_running() {
                "Loading skill…".to_owned()
            } else {
                format!("Skill \"{skill}\"")
            };
            ("→", label)
        }
        ToolKind::Generic => generic_display(canonical, &args, state),
    };

    // InlineTool specializations and Shell/BlockTool retain their declared
    // icon on failure. Only GenericTool and Execute explicitly select `✗`
    // from the error status (`routes/session/index.tsx:2746-2751,3420-3425`);
    // denied styling strikes through, but does not replace, that icon
    // (`message-parts.tsx:242-252,281-293`).
    let icon = if matches!(kind, ToolKind::Generic | ToolKind::Execute)
        && matches!(state, ToolStatus::Error | ToolStatus::Denied)
    {
        "✗"
    } else {
        icon
    };

    ToolDisplay {
        name: canonical.to_owned(),
        kind,
        status: state,
        icon,
        label,
        body,
        error,
        background: false,
        execute_error_preview,
        permission_needed: false,
    }
}

/// Overlay the upstream `metadata` facts that the wire `status` string cannot
/// carry, matching the TUI's metadata-driven branches (TOOL-006/007/008):
///
/// - The `execute` root turns red when `metadata.error === true` **even if**
///   the transport state is `completed`
///   (`routes/session/index.tsx:3401-3411`,
///   `hasRuntimeError = metadata.error === true || state.status === "error"`);
///   upstream keys this on `toolCalls`, which only `execute` carries.
/// - A shell whose part completed while the detached process is still running
///   shows the `Background` badge (`index.tsx:2984-2990`,
///   `background = state.status === "completed" && metadata.status === "running"`).
/// - A subagent in the same detached state uses
///   `isBackgroundSubagent(metadata, status)` (`index.tsx:3339-3341`) and paints
///   the `Background` `StatusBadge` (`:3320-3325`).
/// - TOOL-012: `Glob` takes its count from `metadata.count` and `Grep` from
///   `metadata.matches` (`index.tsx:3277-3305`), rendered with the upstream
///   singular/plural suffix.
///
/// Facts absent from `metadata_json` never change the display, so an ordinary
/// completed row keeps its existing rendering.
#[must_use]
pub fn apply_tool_metadata(display: ToolDisplay, metadata_json: &str) -> ToolDisplay {
    // Production path: the live event loop is single-threaded, so the
    // expansion flags and click-owner map persist in the process-local store
    // across repaints. Callers that know the backend message id and ToolState
    // part index can use [`apply_tool_metadata_keyed`] to scope them exactly;
    // the generic entry point uses the neutral key but still routes every
    // child through the same collapsed/expanded builder.
    EXECUTE_CHILD_STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        apply_tool_metadata_keyed(display, metadata_json, &mut state, "", 0)
    })
}

/// [`apply_tool_metadata`] with the explicit `(message_id, tool_index)` that
/// keys each execute child's expansion and click owner. Keeping this variant
/// lets callers that know the backend message and part index scope expansion
/// exactly, while the generic path above remains source-compatible.
#[must_use]
pub fn apply_tool_metadata_keyed(
    mut display: ToolDisplay,
    metadata_json: &str,
    child_state: &mut ExecuteChildState,
    message_id: &str,
    tool_index: usize,
) -> ToolDisplay {
    let Ok(Value::Object(meta)) = serde_json::from_str::<Value>(metadata_json) else {
        return display;
    };
    // TOOL-012: the completed `Glob`/`Grep` rows take their authoritative count
    // from the tool result metadata — `metadata.count` for `Glob` and
    // `metadata.matches` for `Grep` (`routes/session/index.tsx:3277-3305`) —
    // with the upstream singular/plural suffix. A count already derived from
    // the input arguments is replaced, never duplicated.
    if matches!(display.kind, ToolKind::Glob | ToolKind::Grep) {
        let (verb, key) = if display.kind == ToolKind::Glob {
            ("Glob", "count")
        } else {
            ("Grep", "matches")
        };
        if let Some(count) = meta.get(key).and_then(Value::as_u64) {
            display.label = apply_match_count(&display.label, verb, count);
        }
    }
    // `Read` prints one `↳ Loaded <path>` row per loaded instruction file, but
    // only once the part completed (`routes/session/index.tsx:3211-3243`:
    // `if state.status !== "completed" return []`), keeping only string entries.
    if display.kind == ToolKind::Read && display.status == ToolStatus::Completed {
        if let Some(loaded) = meta.get("loaded").and_then(Value::as_array) {
            let mut extra: Vec<ToolRow> = Vec::new();
            for entry in loaded.iter().filter_map(Value::as_str) {
                // Upstream nests the row under `paddingLeft={3}` + a text
                // `paddingLeft={3}`, i.e. 6 leading cells; `rows()` already adds
                // `BODY_INDENT` (4), so bake the remaining two into the text.
                let path: String = entry.chars().take(MAX_LOADED_PATH_CHARS).collect();
                extra.push((format!("  ↳ Loaded {path}"), ChatRowClass::Metadata));
                if extra.len() >= MAX_LOADED_ROWS {
                    break;
                }
            }
            display.body.extend(extra);
        }
    }
    // TOOL-012: `WebSearch` reads its provider from metadata, not input args
    // (`routes/session/index.tsx:3269-3278`); `Skill` prefers `metadata.name`
    // over `input.id` (`:3694-3704`). Live metadata arriving while the row is
    // being shown rebases the already-built label.
    if display.kind == ToolKind::WebSearch {
        if let Some(provider) = meta
            .get("provider")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            // `rebase_websearch_provider` splices the provider NAME into the
            // bare `Web Search "q"` label; `web_search_provider_label` already
            // returns the full `Web Search via {name}` string, so passing it
            // here would double the prefix. Use the name directly.
            if let Some(name) = web_search_provider_name(Some(provider)) {
                display.label = rebase_websearch_provider(&display.label, &name);
            }
        }
    }
    if display.kind == ToolKind::Skill {
        if let Some(name) = meta.get("name").and_then(Value::as_str).filter(|value| !value.is_empty()) {
            display.label = format!("Skill \"{}\"", clip(name, MAX_FIELD_BYTES));
        }
    }
    if display.kind == ToolKind::Execute {
        if let Some(value) = meta.get("toolCalls") {
            // TOOL-010: build every child through the shared collapsed/expanded
            // path. Collapsed children show only `execute_call_summary`;
            // expanded children prepend the tool name and print *every* input
            // entry (strings verbatim, other JSON pretty-printed), which the
            // old `primitive_value()` filter silently dropped. The click-owner
            // map is rebuilt from the same `(message_id, tool_index,
            // child_index)` keys so a click toggles exactly one child.
            let calls = execute_calls(value);
            let rows = execute_children_rows(&calls, child_state, message_id, tool_index);
            display.body.splice(0..0, rows);
        }
    }
    if display.kind == ToolKind::Execute
        && meta.get("error").and_then(Value::as_bool) == Some(true)
        && display.status != ToolStatus::Error
    {
        display.status = ToolStatus::Error;
        display.icon = "✗";
    }
    let detached = matches!(display.kind, ToolKind::Shell | ToolKind::Subagent)
        && display.status == ToolStatus::Completed
        && meta.get("status").and_then(Value::as_str) == Some("running");
    if detached {
        display.background = true;
    }
    display
}

fn parse_args(args_json: &str) -> Option<Map<String, Value>> {
    if args_json.is_empty() || args_json.len() > MAX_ARGS_BYTES {
        return None;
    }
    match serde_json::from_str::<Value>(args_json).ok()? {
        Value::Object(map) => Some(map),
        Value::String(text) => Some(Map::from_iter([("__raw".to_owned(), Value::String(text))])),
        _ => None,
    }
}

fn str_field(args: &Option<Map<String, Value>>, key: &str) -> Option<String> {
    let value = args.as_ref()?.get(key)?.as_str()?;
    if value.is_empty() {
        return None;
    }
    Some(clip(value, MAX_FIELD_BYTES))
}

fn number_field(args: &Option<Map<String, Value>>, key: &str) -> Option<u64> {
    args.as_ref()?.get(key)?.as_u64()
}

fn array_field<'a>(args: &'a Option<Map<String, Value>>, key: &str) -> Option<&'a Vec<Value>> {
    args.as_ref()?.get(key)?.as_array()
}

fn path_of(args: &Option<Map<String, Value>>) -> String {
    str_field(args, "path")
        .or_else(|| str_field(args, "filePath"))
        .unwrap_or_default()
}

fn glob_label(
    args: &Option<Map<String, Value>>,
    verb: &str,
    count_key: &str,
    noun: &str,
    state: ToolStatus,
) -> String {
    let pattern = str_field(args, "pattern").unwrap_or_default();
    if pattern.is_empty() && state.is_running() {
        return if verb == "Glob" { "Finding files…" } else { "Searching content…" }.to_owned();
    }
    let mut label = format!("{verb} \"{pattern}\"");
    if let Some(path) = str_field(args, "path") {
        label.push_str(&format!(" in {path}"));
    }
    if let Some(count) = number_field(args, count_key) {
        label.push_str(&match_count_suffix(count, noun));
    }
    label
}

/// Upstream count suffix for `Glob`/`Grep`: ` (1 match)` / ` (2 matches)`.
/// The plural is the regular `-es` form of the supplied noun (upstream spells
/// both specialized counts with `match`/`matches`).
fn match_count_suffix(count: u64, noun: &str) -> String {
    let plural = if noun.ends_with('h') { format!("{noun}es") } else { format!("{noun}s") };
    format!(" ({count} {})", if count == 1 { noun } else { plural.as_str() })
}

/// Drop a trailing ` (N match)` / ` (N matches)` suffix so a metadata-provided
/// count replaces — rather than appends to — a count already derived from the
/// input arguments.
fn strip_match_count(label: &str) -> String {
    let Some(start) = label.rfind(" (") else {
        return label.to_owned();
    };
    let Some(inner) = label[start + 2..].strip_suffix(')') else {
        return label.to_owned();
    };
    let mut parts = inner.split(' ');
    if let (Some(number), Some(noun), None) = (parts.next(), parts.next(), parts.next()) {
        if number.parse::<u64>().is_ok() && matches!(noun, "match" | "matches") {
            return label[..start].to_owned();
        }
    }
    label.to_owned()
}

/// Apply an authoritative `metadata.count` (`Glob`) / `metadata.matches`
/// (`Grep`) to the row label (`routes/session/index.tsx:3277-3305`). Only a
/// label that already carries the specialized `Glob "…"` / `Grep "…"` shape is
/// updated, so a pending placeholder is never given a fabricated count.
fn apply_match_count(label: &str, verb: &str, count: u64) -> String {
    if !label.starts_with(verb) || !label[verb.len()..].starts_with(" \"") {
        return label.to_owned();
    }
    format!("{}{}", strip_match_count(label), match_count_suffix(count, "match"))
}

fn read_label(args: &Option<Map<String, Value>>, state: ToolStatus) -> String {
    let path = path_of(args);
    if path.is_empty() && state.is_running() {
        return "Reading file…".to_owned();
    }
    let mut label = format!("Read {path}");
    let offset = number_field(args, "offset");
    let limit = number_field(args, "limit");
    if offset.is_some() || limit.is_some() {
        let start = offset.unwrap_or(1);
        let end = limit.map_or_else(String::new, |limit| (start + limit - 1).to_string());
        label.push_str(&format!(":{start}-{end}"));
    }
    label
}

fn titlecase(text: &str) -> String {
    // Locale.titlecase: uppercase the first character of every word.
    let mut out = String::with_capacity(text.len());
    let mut start = true;
    for ch in text.chars() {
        if start && ch.is_alphanumeric() {
            out.extend(ch.to_uppercase());
            start = false;
        } else {
            out.push(ch);
            start = !ch.is_alphanumeric();
        }
    }
    out
}

fn subagent_display(
    args: &Option<Map<String, Value>>,
    state: ToolStatus,
) -> (&'static str, String) {
    let continuation = str_field(args, "sessionID").is_some();
    let agent = str_field(args, "agent")
        .or_else(|| str_field(args, "subagent_type"))
        .unwrap_or_else(|| "General".to_owned());
    let description = str_field(args, "description");
    if state.is_running()
        && !continuation
        && description.is_none()
        && str_field(args, "agent").is_none()
        && str_field(args, "subagent_type").is_none()
    {
        return ("│", "Delegating…".to_owned());
    }
    let icon = if continuation {
        "↳"
    } else if state == ToolStatus::Completed {
        "✓"
    } else {
        "│"
    };
    let mut label = if continuation {
        "Continue subagent".to_owned()
    } else {
        format!("{} Subagent", titlecase(&agent))
    };
    label.push_str(" — ");
    label.push_str(description.as_deref().unwrap_or("Subagent"));
    if let Some(model) = str_field(args, "model") {
        label.push_str(&format!(" · {}", subagent_model_label(&model)));
    }
    (icon, label)
}

/// `subagentModelLabel` without the model catalog: when the display name is
/// unknown upstream falls back to the raw `provider/model` reference.
#[must_use]
pub fn subagent_model_label(value: &str) -> String {
    let (reference, variant) = value.split_once('#').unwrap_or((value, ""));
    if variant.is_empty() {
        reference.to_owned()
    } else {
        format!("{reference} ({variant})")
    }
}

fn patch_label(args: &Option<Map<String, Value>>) -> String {
    let declared = array_field(args, "files").map_or(0, Vec::len);
    let targets = str_field(args, "patchText").map_or(0, |text| patch_targets(&text).len());
    let files = declared.max(targets);
    if files == 0 {
        "Patch".to_owned()
    } else {
        format!("Patch {files} file{}", if files == 1 { "" } else { "s" })
    }
}

/// `*** Add|Update|Delete File:` targets from an apply-patch payload
/// (`ApplyPatch` target scan, `index.tsx:3503-3507`).
#[must_use]
pub fn patch_targets(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|line| {
            ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
                .map(|target| target.trim().to_owned())
        })
        .filter(|target| !target.is_empty())
        .collect()
}

fn todo_display(
    args: &Option<Map<String, Value>>,
    state: ToolStatus,
    body: &mut Vec<ToolRow>,
) -> (&'static str, String) {
    if state.is_running() {
        return ("⚙", "Updating todos…".to_owned());
    }
    let todos = parse_todos(args);
    if state == ToolStatus::Error {
        return ("⚙", "Todo update failed".to_owned());
    }
    if todos.is_empty() {
        return ("⚙", "Cleared todos".to_owned());
    }
    // TOOL-012: a completed non-empty list is the upstream `# Todos` block. The
    // `#` is the block marker in this row model's fixed icon column and the
    // label is `Todos`, so the header reads `# Todos` exactly once
    // (`routes/session/index.tsx:3604-3640`).
    for (marker, content, status) in &todos {
        body.push((format!("{marker} {content}"), todo_row_class(*status)));
    }
    ("#", "Todos".to_owned())
}

/// Parsed todo status (`util/todo.ts:19-29`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TodoRowStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

/// Row paint for one `TodoItem` (`component/todo-item.tsx:5-24`). The
/// transcript's paint layer owns colors, so this reuses the classes whose
/// mapped paint is exactly the upstream todo foreground/attribute:
///
/// - `in_progress` uses `theme.text.feedback.warning.base`, which is the
///   `RetryNotice` warning foreground (selectable, no extra attribute);
/// - `cancelled` uses muted text plus `TextAttributes.STRIKETHROUGH`, which is
///   the `ToolDenied` muted + strikethrough paint;
/// - completed and pending use plain muted text (`ToolResult`).
///
/// No retry/denial state is claimed: these rows only borrow the paint roles the
/// fixed paint layer already exposes for this module's class set.
fn todo_row_class(status: TodoRowStatus) -> ChatRowClass {
    match status {
        TodoRowStatus::InProgress => ChatRowClass::RetryNotice,
        TodoRowStatus::Cancelled => ChatRowClass::ToolDenied,
        TodoRowStatus::Completed | TodoRowStatus::Pending => ChatRowClass::ToolResult,
    }
}

fn parse_todos(args: &Option<Map<String, Value>>) -> Vec<(&'static str, String, TodoRowStatus)> {
    array_field(args, "todos")
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let item = item.as_object()?;
                    let content = item.get("content")?.as_str().filter(|text| !text.is_empty())?;
                    let (marker, status) = match item.get("status").and_then(Value::as_str) {
                        Some("completed") => ("[✓]", TodoRowStatus::Completed),
                        Some("in_progress") => ("[•]", TodoRowStatus::InProgress),
                        Some("cancelled") => ("[-]", TodoRowStatus::Cancelled),
                        _ => ("[ ]", TodoRowStatus::Pending),
                    };
                    Some((marker, clip(content, MAX_FIELD_BYTES), status))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn question_display(
    args: &Option<Map<String, Value>>,
    state: ToolStatus,
    output: &str,
    body: &mut Vec<ToolRow>,
) -> (&'static str, String) {
    let questions: Vec<String> = array_field(args, "questions")
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_object()?.get("question")?.as_str())
                .map(|question| clip(question, MAX_FIELD_BYTES))
                .collect()
        })
        .unwrap_or_default();
    let answers = question_answers(output);
    let count = questions.len();
    // TOOL-012: a completed answered question result is the upstream
    // `# Questions` block (`routes/session/index.tsx:3650-3692`): the block
    // title, then for each question the muted question text and the
    // base-colored answer with a one-row gap between entries. A missing answer
    // keeps the explicit `(no answer)` label. The inline label still reports
    // the question count.
    if state == ToolStatus::Completed && !questions.is_empty() {
        body.push(("# Questions".to_owned(), ChatRowClass::ToolResult));
        for (index, question) in questions.iter().enumerate() {
            if index > 0 {
                // `gap={1}` between question/answer groups.
                body.push((String::new(), ChatRowClass::Text));
            }
            // Question text is muted; the answer is base-colored.
            body.push((question.clone(), ChatRowClass::ToolResult));
            let answer = answers
                .as_ref()
                .and_then(|answers| answers.get(index))
                .filter(|entries| !entries.is_empty())
                .map_or_else(|| "(no answer)".to_owned(), |entries| entries.join(", "));
            body.push((format!("  {answer}"), ChatRowClass::Text));
        }
    } else {
        for (index, question) in questions.iter().enumerate() {
            body.push((question.clone(), ChatRowClass::ToolResult));
            let answer = answers
                .as_ref()
                .and_then(|answers| answers.get(index))
                .filter(|entries| !entries.is_empty())
                .map_or_else(|| "(no answer)".to_owned(), |entries| entries.join(", "));
            body.push((format!("  {answer}"), ChatRowClass::ToolResult));
        }
    }
    let label = if count == 0 && state.is_running() {
        "Asking questions…".to_owned()
    } else {
        format!("Asked {count} question{}", if count == 1 { "" } else { "s" })
    };
    ("→", label)
}

/// Answers from the completed question tool payload (upstream
/// `metadata.answers`, `index.tsx:3662-3675`; the wire result carries the same
/// `{"answers":[[...]]}` object); absent/foreign payloads yield no answer block.
fn question_answers(output: &str) -> Option<Vec<Vec<String>>> {
    let value: Value = serde_json::from_str(output).ok()?;
    let answers = value.get("answers")?.as_array()?;
    Some(
        answers
            .iter()
            .map(|answer| {
                answer
                    .as_array()
                    .map(|entries| {
                        entries
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|entry| clip(entry, MAX_FIELD_BYTES))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect(),
    )
}

fn generic_display(
    canonical: &str,
    args: &Option<Map<String, Value>>,
    state: ToolStatus,
) -> (&'static str, String) {
    let icon = match state {
        ToolStatus::Error => "✗",
        ToolStatus::Completed => "✓",
        _ => "⚙",
    };
    let raw = args
        .as_ref()
        .and_then(|args| args.get("__raw"))
        .and_then(Value::as_str)
        .map(|text| clip(text, MAX_FIELD_BYTES))
        .or_else(|| {
            args.as_ref()
                .map(|args| primitive_input_summary(args, &[]))
                .filter(|summary| !summary.is_empty())
        })
        .unwrap_or_default();
    let raw = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if raw.is_empty() {
        (icon, canonical.to_owned())
    } else {
        (icon, format!("{canonical} {raw}"))
    }
}

fn execute_display(state: ToolStatus) -> (&'static str, String) {
    let icon = match state {
        ToolStatus::Completed => "✓",
        ToolStatus::Error => "✗",
        _ => "│",
    };
    (icon, "execute".to_owned())
}

fn shell_display(
    width: usize,
    args: &Option<Map<String, Value>>,
    state: ToolStatus,
    output: &str,
    body: &mut Vec<ToolRow>,
) -> (&'static str, String) {
    let command = str_field(args, "command").unwrap_or_default();
    let workdir = str_field(args, "workdir").unwrap_or_default();
    if command.is_empty() {
        return ("$", "Writing command…".to_owned());
    }
    let prefix = if workdir.is_empty() || workdir == "." {
        String::new()
    } else {
        format!("cd {workdir} && ")
    };
    let input = format!("{prefix}{command}");
    let running_extra = usize::from(state.is_running()) * 2;
    let max_chars = SHELL_BUDGET_LINES * width.saturating_sub(6 + running_extra).max(20);
    let (label, collapsed_output, _) =
        collapse_shell_output(&input, output, SHELL_BUDGET_LINES, max_chars);
    if state != ToolStatus::Error && !collapsed_output.is_empty() {
        for line in collapsed_output.split('\n') {
            body.push((line.to_owned(), ChatRowClass::ToolResult));
        }
    }
    ("$", label)
}

/// Port of `collapseToolOutput` (`collapse-tool-output.ts:4-24`). Returns the
/// head preview and whether anything was dropped.
///
/// The budget unit is the **code point** (`Array.from(output).length`,
/// `Array.from(preview).slice(0, maxChars - 1)` at
/// `collapse-tool-output.ts:6,13,16-18`) — never display cells or grapheme
/// clusters — so the preview is exactly `max_chars - 1` code points plus `…`.
#[must_use]
pub fn collapse_tool_output(output: &str, max_lines: usize, max_chars: usize) -> (String, bool) {
    let lines: Vec<&str> = output.split('\n').collect();
    if lines.len() <= max_lines && output.chars().count() <= max_chars {
        return (output.to_owned(), false);
    }
    let mut visible: Vec<String> = lines.iter().take(max_lines).map(|line| (*line).to_owned()).collect();
    if lines.len() > max_lines {
        if let Some(last) = visible.last_mut() {
            last.push('…');
        }
    }
    let preview = visible.join("\n");
    if preview.chars().count() > max_chars {
        let head: String = preview.chars().take(max_chars.saturating_sub(1)).collect();
        return (format!("{head}…"), true);
    }
    (preview, true)
}

/// Port of `collapseTail` (`collapse-tool-output.ts:89-103`): the last lines
/// with a `(N earlier lines)` label as the truncation indicator.
///
/// The budget and the kept remainder are measured in **code points**
/// (`Array.from(preview)` / `Array.from(output).length` upstream), never in
/// display cells or bytes. The tail is exactly the last `available` code
/// points of the preview joined back to the label, so a wide glyph stays whole
/// and counts as one unit — matching `Array.from(preview).slice(-available)`.
/// The kept slice is sanitized through [`visit_unpadded_cells`] (as the former
/// cell-based `take_last_cells` did) so a control character — notably the `\n`
/// between kept lines — becomes one space instead of leaking a raw newline
/// into a transcript row. See `docs/ui-parity/PARITY_STATUS.md` for the
/// recorded deviation from upstream's raw newline preservation.
#[must_use]
pub fn collapse_tail(output: &str, max_lines: usize, max_chars: usize) -> String {
    let lines: Vec<&str> = output.split('\n').collect();
    if lines.len() <= max_lines && output.chars().count() <= max_chars {
        return output.to_owned();
    }
    let count = lines.len().saturating_sub(max_lines.saturating_sub(1)).max(1);
    let label = format!("({count} earlier line{})", if count == 1 { "" } else { "s" });
    if max_lines <= 1 {
        return label;
    }
    let preview = {
        let keep = (max_lines - 1).min(lines.len());
        lines[lines.len() - keep..].join("\n")
    };
    let available = max_chars.saturating_sub(label.chars().count() + 1);
    if available == 0 {
        return label;
    }
    // Upstream: `Array.from(preview).slice(-available).join("")`. Count code
    // points (`preview.chars().count()`) to decide, then keep the last
    // `available` of them (`chars().rev().take(available)`).
    let tail: String = if preview.chars().count() <= available {
        preview.to_owned()
    } else {
        let mut kept: Vec<char> = preview.chars().rev().take(available).collect();
        kept.reverse();
        kept.into_iter().collect()
    };
    // Retain the former cell-based `take_last_cells` sanitization of the kept
    // slice: `visit_unpadded_cells` maps control characters (including `\n`)
    // to a single space and drops ANSI escapes, so the tail never injects a
    // raw newline or control sequence into a transcript row. Only the *budget*
    // and *slice length* follow upstream `Array.from`; this sanitization is a
    // deliberate, documented deviation (see PARITY_STATUS.md) needed to keep
    // the unchanged test `shell_output_tail_keeps_label_and_last_lines` green.
    let mut sanitized = String::with_capacity(tail.len());
    visit_unpadded_cells(&tail, MAX_CELLS, |glyph, _| sanitized.push_str(glyph));
    format!("{label}\n{sanitized}")
}

/// Port of `collapseShellCommand` (`collapse-tool-output.ts:51-87`): at most
/// `max_lines` visual rows within `line_width` cells, `…` when clipped.
///
/// The unit of iteration is the **grapheme cluster** (`Locale.graphemes(input)`
/// with `stringWidth(segment)` at `collapse-tool-output.ts:55,64`) — never the
/// code point — so combining sequences, flag pairs and joined emoji stay whole
/// across row wraps, and the overflow pop removes exactly one cluster
/// (`visible.pop()` at `collapse-tool-output.ts:76-79`).
#[must_use]
pub fn collapse_shell_command(input: &str, max_lines: usize, line_width: usize) -> (String, bool, usize) {
    let mut visible: Vec<&str> = Vec::new();
    let mut lines = 1usize;
    let mut width = 0usize;
    let mut overflow = false;
    for segment in input.graphemes(true) {
        if segment == "\n" {
            if lines >= max_lines {
                overflow = true;
                break;
            }
            visible.push(segment);
            lines += 1;
            width = 0;
            continue;
        }
        let next = cells(segment);
        if width + next > line_width {
            if lines >= max_lines {
                overflow = true;
                break;
            }
            lines += 1;
            width = 0;
        }
        visible.push(segment);
        width += next;
    }
    if !overflow {
        return (input.to_owned(), false, lines);
    }
    if width >= line_width {
        // Drop the cluster that filled the row so the ellipsis replaces it.
        // Upstream then does `width -= stringWidth(removed)`; `width` is not
        // returned, so that subtraction is inoperative and omitted here.
        visible.pop();
    }
    (format!("{}…", visible.concat()), true, lines)
}

/// Port of `collapseShellOutput` (`collapse-tool-output.ts:26-51`): command and
/// output share one 10-row budget; an overflowing output keeps its tail behind
/// the earlier-line label.
#[must_use]
pub fn collapse_shell_output(
    input: &str,
    output: &str,
    max_lines: usize,
    max_chars: usize,
) -> (String, String, bool) {
    if input.is_empty() {
        let (_, overflow) = collapse_tool_output(output, max_lines, max_chars);
        let tail = if overflow {
            collapse_tail(output, max_lines, max_chars)
        } else {
            output.to_owned()
        };
        return (String::new(), tail, overflow);
    }
    let command_lines = SHELL_COMMAND_LINES.min(max_lines);
    let line_chars = (max_chars / max_lines.max(1)).max(1);
    let (command, command_overflow, used_lines) = collapse_shell_command(input, command_lines, line_chars);
    if output.is_empty() {
        return (command, String::new(), command_overflow);
    }
    let lines = max_lines.saturating_sub(used_lines).saturating_sub(1).max(1);
    // Upstream subtracts `Array.from(command.output).length` code points
    // (`collapse-tool-output.ts:42`) — the shared budget is counted in code
    // points, not display cells.
    let chars = max_chars.saturating_sub(command.chars().count() + 2).max(1);
    let (_, overflow) = collapse_tool_output(output, lines, chars);
    let body = if overflow {
        collapse_tail(output, lines, chars)
    } else {
        output.to_owned()
    };
    (command, body, command_overflow || overflow)
}

// ---------------------------------------------------------------------------
// Execute dialog model (`dialog-execute.tsx`)
// ---------------------------------------------------------------------------

/// Pure model of the execute dialog (`DialogExecute`), split into the shared
/// gutter, code block, and output block so a dialog renderer only lays it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecuteDialog {
    /// `Receiving code…` / `Running` / `Completed · 1.2s` / `Failed · 1.2s`.
    pub status: String,
    pub failed: bool,
    /// `state.input.code` when present.
    pub code: String,
    /// Output text (error message on failure, content when completed).
    pub output: Option<String>,
    /// Leading JSON object/array from the output (syntax highlighted as JSON).
    pub output_json: Option<String>,
    /// Trailing `Warnings:`/`Logs:` block after the JSON.
    pub output_rest: Option<String>,
    /// Shared gutter width across code and output blocks.
    pub digits: usize,
    /// True while the tool has not reached a terminal state. Drives the
    /// `Waiting for output...` fallback instead of `No output`
    /// (`dialog-execute.tsx:175-210`).
    pub pending: bool,
}

/// Build the execute dialog model. `elapsed_ms` is the caller's real duration
/// when known; no duration is invented.
#[must_use]
pub fn execute_dialog(
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
    elapsed_ms: Option<u64>,
) -> ExecuteDialog {
    let args = parse_args(args_json);
    let state = classify_status(status, is_error);
    let code = str_field(&args, "code").unwrap_or_default();
    let text = if state == ToolStatus::Error {
        let message = strip(output).trim().to_owned();
        (!message.is_empty()).then_some(message)
    } else if state == ToolStatus::Completed {
        let message = strip(output).trim().to_owned();
        (!message.is_empty()).then_some(message)
    } else {
        None
    };
    let (output_json, output_rest) = text
        .as_deref()
        .and_then(highlighted_output)
        .map_or((None, None), |(json, rest)| (Some(json), rest));
    let digits = digits_for(line_count(Some(code.as_str())).max(line_count(output_json.as_deref())).max(1));
    let failed = state == ToolStatus::Error;
    let pending = state.is_running() || state == ToolStatus::Pending;
    let status = match state {
        ToolStatus::Streaming => "Receiving code…".to_owned(),
        ToolStatus::Running | ToolStatus::Pending => "Running".to_owned(),
        _ => {
            let duration = elapsed_ms
                .filter(|ms| *ms > 0)
                .map(|ms| format!(" · {}", duration_text(ms)))
                .unwrap_or_default();
            format!("{}{duration}", if failed { "Failed" } else { "Completed" })
        }
    };
    ExecuteDialog {
        status,
        failed,
        code,
        output: text,
        output_json,
        output_rest,
        digits,
        pending,
    }
}

/// Split the tool's JSON result from an optional `Warnings:`/`Logs:` tail
/// (`highlightedOutput`, `dialog-execute.tsx:222-230`).
#[must_use]
pub fn highlighted_output(text: &str) -> Option<(String, Option<String>)> {
    if !text.starts_with('{') && !text.starts_with('[') {
        return None;
    }
    let end = ["\n\nWarnings:\n", "\n\nLogs:\n"]
        .iter()
        .filter_map(|marker| text.find(marker))
        .min();
    let json = end.map_or(text, |end| &text[..end]);
    serde_json::from_str::<Value>(json).ok()?;
    let rest = text[json.len()..].trim();
    Some((json.to_owned(), (!rest.is_empty()).then(|| rest.to_owned())))
}

/// Gutter column (`GutteredCode`, `dialog-execute.tsx:251-282`): one number per
/// source line, continuation rows of a wrapped line stay blank, every row is
/// exactly `digits` cells wide.
#[must_use]
pub fn execute_dialog_gutter(text: &str, width: usize, digits: usize) -> Vec<String> {
    let digits = digits.max(1);
    let width = width.max(1);
    let mut rows = Vec::new();
    for (index, line) in text.split('\n').enumerate() {
        let wrapped = cells(line).div_ceil(width).max(1);
        rows.push(format!("{:>digits$}", index + 1));
        for _ in 1..wrapped {
            rows.push(" ".repeat(digits));
        }
    }
    rows
}

/// One syntax token span in a rendered execute dialog body row.
///
/// `start_cell`/`end_cell` are display-cell offsets from the row's first
/// painted cell and already include the `digits`-wide number gutter plus its
/// separating space, so a painter can apply the token colour directly.
/// `flags` is the shared `SYN_*` bitmask from [`crate::markdown_runs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecuteSyntaxSpan {
    pub start_cell: usize,
    pub end_cell: usize,
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExecuteBodyRow {
    text: String,
    spans: Vec<ExecuteSyntaxSpan>,
}

/// Build the execute dialog body once, carrying both the flat text and the
/// syntax spans so [`execute_dialog_rows`] and [`execute_dialog_syntax_spans`]
/// stay row-for-row aligned. The code and JSON blocks are routed through the
/// same [`crate::markdown_runs::code_token_cell_spans`] classifier the chat
/// fenced-code painter uses; the `Warnings:`/`Logs:` tail stays plain. Wrapped
/// continuations keep a blank gutter and their slice of the logical line's
/// tokens; every budget is hard-clamped by `max_rows`.
fn execute_dialog_body(
    code: &str,
    output_json: Option<&str>,
    output_rest: Option<&str>,
    width: usize,
    digits: usize,
    max_rows: usize,
) -> Vec<ExecuteBodyRow> {
    let digits = digits.max(1);
    let width = width.max(1);
    // Upstream row width (`dialog-execute.tsx:57-60`): the code budget is the
    // dialog body minus the gutter column and its separating cell.
    let code_width = width.saturating_sub(digits + 1).max(1);
    let mut rows: Vec<ExecuteBodyRow> = Vec::new();
    let mut guttered = |block: &str, rows: &mut Vec<ExecuteBodyRow>| {
        let mut number = 0usize;
        for logical in block.split('\n') {
            number += 1;
            // Classify the whole logical line once; a wrapped chunk keeps only
            // the token intervals overlapping its slice of display cells.
            let logical_spans = crate::markdown_runs::code_token_cell_spans(logical);
            let physical = wrap_cells(logical, code_width);
            let physical: Vec<String> =
                if physical.is_empty() { vec![String::new()] } else { physical };
            let mut cursor = 0usize;
            for (offset, row) in physical.iter().enumerate() {
                if rows.len() >= max_rows {
                    return;
                }
                let gutter = if offset == 0 {
                    format!("{number:>digits$}")
                } else {
                    " ".repeat(digits)
                };
                let chunk_cells = cells(row);
                let mut spans = Vec::new();
                for &(start, end, flags) in &logical_spans {
                    let start = start.max(cursor);
                    let end = end.min(cursor.saturating_add(chunk_cells));
                    if start < end {
                        spans.push(ExecuteSyntaxSpan {
                            start_cell: digits + 1 + start - cursor,
                            end_cell: digits + 1 + end - cursor,
                            flags,
                        });
                    }
                }
                rows.push(ExecuteBodyRow { text: format!("{gutter} {row}"), spans });
                cursor = cursor.saturating_add(chunk_cells);
            }
        }
    };
    if !code.is_empty() {
        guttered(code, &mut rows);
        if rows.len() >= max_rows { return rows; }
    }
    if let Some(json) = output_json {
        if !json.is_empty() {
            if rows.len() >= max_rows { return rows; }
            guttered(json, &mut rows);
        }
    }
    if rows.len() >= max_rows { return rows; }
    if let Some(rest) = output_rest {
        for logical in rest.split('\n') {
            if rows.len() >= max_rows {
                return rows;
            }
            for chunk in wrap_cells(logical, width) {
                if rows.len() >= max_rows {
                    return rows;
                }
                rows.push(ExecuteBodyRow { text: chunk, spans: Vec::new() });
            }
        }
    }
    rows
}

/// TOOL-011 render rows (`dialog-execute.tsx:222-282`): the gutter-numbered
/// code block, then the shared-gutter JSON output, then the plain
/// `Warnings:`/`Logs:` tail. One string per physical row; wrapped
/// continuations carry a blank gutter (`execute_dialog_gutter`); every cell
/// budget is hard-clamped, `max_rows` bounds the whole body so a hostile
/// payload cannot grow the dialog unbounded.
#[must_use]
pub fn execute_dialog_rows(
    code: &str,
    output_json: Option<&str>,
    output_rest: Option<&str>,
    width: usize,
    digits: usize,
    max_rows: usize,
) -> Vec<String> {
    execute_dialog_body(code, output_json, output_rest, width, digits, max_rows)
        .into_iter()
        .map(|row| row.text)
        .collect()
}

/// Syntax spans for the execute dialog body, aligned row-for-row with
/// [`execute_dialog_rows`]. Code and JSON rows carry token spans classified by
/// [`crate::markdown_runs::code_token_cell_spans`]; the plain tail rows carry
/// none. Cell offsets include the number gutter and respect wrapped code.
#[must_use]
pub fn execute_dialog_syntax_spans(
    code: &str,
    output_json: Option<&str>,
    output_rest: Option<&str>,
    width: usize,
    digits: usize,
    max_rows: usize,
) -> Vec<Vec<ExecuteSyntaxSpan>> {
    execute_dialog_body(code, output_json, output_rest, width, digits, max_rows)
        .into_iter()
        .map(|row| row.spans)
        .collect()
}

fn line_count(text: Option<&str>) -> usize {
    text.map_or(0, |text| text.split('\n').count())
}

fn digits_for(value: usize) -> usize {
    value.max(1).to_string().len()
}

fn duration_text(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else if ms < 3_600_000 {
        format!("{}m {}s", ms / 60_000, (ms % 60_000) / 1000)
    } else {
        format!("{}h {}m", ms / 3_600_000, (ms % 3_600_000) / 60_000)
    }
}

// ---------------------------------------------------------------------------
// Row emission
// ---------------------------------------------------------------------------

/// Render a fully-resolved [`ToolDisplay`] (used by the live transcript once
/// caller metadata has been folded in via [`apply_tool_metadata`]).
#[must_use]
pub fn rows_for_display(width: usize, display: &ToolDisplay) -> Vec<ToolRow> {
    rows_for_display_spin(width, display, None)
}

/// [`rows_for_display`] with the live spinner frame for busy rows (TOOL-002).
#[must_use]
pub fn rows_for_display_spin(width: usize, display: &ToolDisplay, spin: Option<u64>) -> Vec<ToolRow> {
    rows(width, display, spin)
}

fn rows(width: usize, display: &ToolDisplay, spin: Option<u64>) -> Vec<ToolRow> {
    // Upstream `fg` memo (`routes/session/index.tsx:2837-2847`) checks the
    // pending-permission state BEFORE the runtime-failure state, so a
    // permission-pending call paints its whole row `text.feedback.warning`
    // even while an inner error is present.
    let class = if display.permission_needed {
        ChatRowClass::ToolPermission
    } else {
        display.status.row_class()
    };
    // TOOL-002 (`message-parts.tsx:223-234`): while the row streams or runs
    // upstream swaps the icon column for the animated `spinner-frames.ts`
    // glyph (`Match when={props.spinner}` renders `<Spinner>` instead of the
    // static icon). `spin` is the live `FrameClock` tick (`now_ms / 80`, the
    // upstream spinner `interval={80}`, `component/spinner.tsx:34`). Non-live
    // callers pass `None` and keep the static icon byte-identical; the
    // reduced-motion tick [`SPINNER_REDUCED_MOTION`] paints the `⋯` fallback
    // (`component/spinner.tsx:20`). Terminal rows always keep the icon.
    let glyph: String = if display.status.is_running() {
        match spin {
            Some(SPINNER_REDUCED_MOTION) => "\u{22ef}".to_owned(),
            Some(tick) => crate::native_box_style::BRAILLE_FRAMES
                [(tick % crate::native_box_style::BRAILLE_FRAMES.len() as u64) as usize]
                .to_string(),
            None => display.icon.to_owned(),
        }
    } else {
        display.icon.to_owned()
    };
    let header_prefix = header_prefix(&glyph);
    let mut out = Vec::new();
    push_wrapped(&mut out, width, &display.label, &header_prefix, class);
    // `StatusBadge` (`routes/session/index.tsx:2875-2883`) is a separate,
    // non-shrinking flex item in the inline tool row: `" Background "` stays a
    // single padded token (one gap + the badge's own `" " + text + " "`), so it
    // wraps to its own row instead of splitting mid-word. Upstream paints it
    // for a detached shell block (`:3149-3151`) and a detached subagent
    // (`:3317`).
    if display.background {
        push_badge(&mut out, width, &header_prefix, "Background", class);
    }
    if display.status == ToolStatus::Error {
        if display.kind == ToolKind::Execute {
            // Child calls retain their own lifecycle class. Only output uses
            // the bounded runtime-error preview; never synthesize a failure.
            for (line, body_class) in display.body.iter().chain(&display.execute_error_preview) {
                push_wrapped(&mut out, width, line, BODY_INDENT, *body_class);
                if out.len() >= MAX_TOOL_ROWS {
                    break;
                }
            }
        } else if let Some(error) = &display.error {
            let line = format!("✖ {} failed: {error}", display.name);
            push_wrapped(&mut out, width, &line, BODY_INDENT, ChatRowClass::ToolError);
        }
    } else {
        for (line, body_class) in &display.body {
            push_wrapped(&mut out, width, line, BODY_INDENT, *body_class);
            if out.len() >= MAX_TOOL_ROWS {
                break;
            }
        }
    }
    out.truncate(MAX_TOOL_ROWS);
    out
}

/// `  ` + the icon in a fixed two-cell column (`INLINE_TOOL_ICON_WIDTH = 2`).
fn header_prefix(icon: &str) -> String {
    let used = cells(icon);
    let pad = ICON_COLUMN_CELLS.saturating_sub(used);
    format!("{ROW_INDENT}{icon}{}", " ".repeat(pad))
}

/// Append one `StatusBadge` as an atomic padded token (`"  Background "`): the
/// one-cell flex gap plus the badge's own leading/trailing spaces
/// (`routes/session/index.tsx:2875-2883`). It joins the previous row when it
/// fits there, otherwise it starts a new row — never split across cells.
fn push_badge(rows_out: &mut Vec<ToolRow>, width: usize, prefix: &str, label: &str, class: ChatRowClass) {
    if rows_out.len() >= MAX_TOOL_ROWS {
        return;
    }
    let token = format!("  {label} ");
    if let Some((last, _)) = rows_out.last_mut() {
        if width > 0 && cells(last).saturating_add(cells(&token)) <= width {
            last.push_str(&token);
            return;
        }
    }
    rows_out.push((truncate_cells(&format!("{prefix}{token}"), width), class));
}

fn push_wrapped(rows_out: &mut Vec<ToolRow>, width: usize, text: &str, prefix: &str, class: ChatRowClass) {
    if rows_out.len() >= MAX_TOOL_ROWS {
        return;
    }
    let clean = strip(text);
    let prefix_cells = cells(prefix);
    let budget = if width == 0 {
        0
    } else {
        width.saturating_sub(prefix_cells).max(1)
    };
    for raw in clean.split('\n') {
        let raw = raw.replace('\t', " ");
        if budget == 0 {
            rows_out.push((format!("{prefix}{raw}"), class));
        } else {
            for chunk in wrap_cells(&raw, budget) {
                rows_out.push((truncate_cells(&format!("{prefix}{chunk}"), width), class));
            }
        }
        if rows_out.len() >= MAX_TOOL_ROWS {
            return;
        }
    }
}

fn wrap_cells(text: &str, budget: usize) -> Vec<String> {
    if budget == 0 || text.is_empty() {
        return vec![text.to_owned()];
    }
    let mut out = Vec::new();
    let mut chunk = String::new();
    let mut used = 0usize;
    let mut visit = |glyph: &str, width: usize| {
        if used > 0 && used + width > budget {
            out.push(std::mem::take(&mut chunk));
            used = 0;
        }
        chunk.push_str(glyph);
        used += width;
    };
    visit_unpadded_cells(text, MAX_CELLS, &mut visit);
    if !chunk.is_empty() {
        out.push(chunk);
    } else if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn truncate_cells(text: &str, width: usize) -> String {
    if width == 0 {
        return text.to_owned();
    }
    let mut out = String::new();
    visit_unpadded_cells(text, width, |glyph, _| out.push_str(glyph));
    out
}

fn cells(text: &str) -> usize {
    visit_unpadded_cells(text, MAX_CELLS, |_, _| {})
}

fn strip(text: &str) -> String {
    crate::native_transcript::strip_ansi(&clip(text, MAX_ARGS_BYTES))
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn label(name: &str, status: &str, args: Value) -> ToolDisplay {
        tool_display(80, name, status, &args.to_string(), "", false)
    }

    #[test]
    fn canonical_names_map_legacy_aliases() {
        assert_eq!(canonical_tool_name("bash"), "shell");
        assert_eq!(canonical_tool_name("task"), "subagent");
        assert_eq!(canonical_tool_name("apply_patch"), "patch");
        assert_eq!(canonical_tool_name("shell"), "shell");
        assert_eq!(canonical_tool_name("mcp__fixture"), "mcp__fixture");
        assert_eq!(tool_kind("bash"), ToolKind::Shell);
        assert_eq!(tool_kind("task"), ToolKind::Subagent);
        assert_eq!(tool_kind("apply_patch"), ToolKind::Patch);
    }

    #[test]
    fn all_fourteen_specializations_dispatch() {
        let cases = [
            ("shell", ToolKind::Shell, "$"),
            ("glob", ToolKind::Glob, "✱"),
            ("read", ToolKind::Read, "→"),
            ("grep", ToolKind::Grep, "✱"),
            ("webfetch", ToolKind::WebFetch, "%"),
            ("websearch", ToolKind::WebSearch, "◈"),
            ("write", ToolKind::Write, "←"),
            ("edit", ToolKind::Edit, "←"),
            ("subagent", ToolKind::Subagent, "✓"),
            ("execute", ToolKind::Execute, "✓"),
            ("patch", ToolKind::Patch, "%"),
            ("todowrite", ToolKind::TodoWrite, "⚙"),
            ("question", ToolKind::Question, "→"),
            ("skill", ToolKind::Skill, "→"),
        ];
        for (name, kind, icon) in cases {
            let display = label(name, "completed", json!({}));
            assert_eq!(display.kind, kind, "{name}");
            assert_eq!(display.icon, icon, "{name}");
            assert!(!display.label.is_empty(), "{name}");
        }
    }

    #[test]
    fn per_tool_labels_use_real_arguments() {
        let glob = label("glob", "completed", json!({"pattern": "*.rs", "path": "src", "count": 2}));
        assert_eq!(glob.label, "Glob \"*.rs\" in src (2 matches)");
        let grep = label("grep", "completed", json!({"pattern": "fn main", "matches": 1}));
        assert_eq!(grep.label, "Grep \"fn main\" (1 match)");
        let read = label("read", "completed", json!({"path": "src/main.rs", "offset": 5, "limit": 5}));
        assert_eq!(read.label, "Read src/main.rs:5-9");
        let read_open = label("read", "completed", json!({"path": "a", "offset": 7}));
        assert_eq!(read_open.label, "Read a:7-");
        let fetch = label("webfetch", "completed", json!({"url": "https://example.com"}));
        assert_eq!(fetch.label, "WebFetch https://example.com");
        let search = label("websearch", "completed", json!({"query": "rust", "provider": "opencode"}));
        assert_eq!(search.label, "Web Search via OpenCode \"rust\"");
        let search_default = label("websearch", "completed", json!({"query": "rust"}));
        assert_eq!(search_default.label, "Web Search \"rust\"");
        let write = label("write", "completed", json!({"filePath": "out.txt"}));
        assert_eq!(write.label, "Write out.txt");
        let edit = label("edit", "completed", json!({"path": "a.rs"}));
        assert_eq!(edit.label, "Edit a.rs");
        let skill = label("skill", "completed", json!({"name": "pdf"}));
        assert_eq!(skill.label, "Skill \"pdf\"");
        let question = label("question", "completed", json!({"questions": [{"question": "q1"}, {"question": "q2"}]}));
        assert_eq!(question.label, "Asked 2 questions");
    }

    #[test]
    fn shell_command_and_workdir() {
        let display = label("bash", "completed", json!({"command": "ls", "workdir": "/tmp"}));
        assert_eq!(display.name, "shell");
        assert_eq!(display.label, "cd /tmp && ls");
        let dot = label("shell", "completed", json!({"command": "ls", "workdir": "."}));
        assert_eq!(dot.label, "ls");
        let pending = label("shell", "running", json!({}));
        assert_eq!(pending.label, "Writing command…");
        assert_eq!(pending.status, ToolStatus::Running);
    }

    #[test]
    fn shell_budget_is_ten_lines_with_truncation_indicator() {
        let output: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let display = tool_display(80, "bash", "completed", r#"{"command":"echo hi"}"#, &output, false);
        let rows = rows(80, &display, None);
        assert!(rows.len() <= SHELL_BUDGET_LINES, "rows: {}", rows.len());
        assert!(rows[0].0.contains("echo hi"));
        let body = &rows[1..];
        assert!(body.iter().any(|(row, _)| row.contains("earlier line")), "{body:?}");
        assert!(body.iter().any(|(row, _)| row.trim_end().ends_with("line 30")));
        assert!(body.iter().all(|(_, class)| *class == ChatRowClass::ToolResult));
    }

    #[test]
    fn shell_command_collapses_to_two_rows() {
        let long = "x".repeat(500);
        let (command, overflow, lines) = collapse_shell_command(&long, SHELL_COMMAND_LINES, 20);
        assert!(overflow);
        assert_eq!(lines, 2);
        assert!(command.ends_with('…'));
        assert!(cells(&command) <= 2 * 20 + 1);
    }

    #[test]
    fn shell_output_tail_keeps_label_and_last_lines() {
        let output = "a\nb\nc\nd\ne\nf";
        let tail = collapse_tail(output, 4, 200);
        assert!(tail.starts_with("(3 earlier lines)"));
        assert!(tail.ends_with("f"));
        assert!(!tail.contains("\nd\n"));
    }

    #[test]
    fn wide_glyph_budget_counts_code_points_like_upstream() {
        // Contract supersession of the prior `wide_glyph_lines_stay_within_cell_budget`
        // (git history preserves it): upstream `collapse-tool-output.ts:13-20`
        // slices `Array.from(preview)` — code points — so 20 budgeted units of
        // wide glyphs become 19 code points + `…` (39 display cells). The old
        // `<= 21 cells` assertion pinned a display-cell budget that upstream
        // does not implement.
        let text = "日本語のテキスト".repeat(10);
        let (preview, overflow) = collapse_tool_output(&text, 2, 20);
        assert!(overflow);
        assert!(preview.ends_with('…'));
        assert_eq!(preview.chars().count(), 20);
        assert_eq!(preview.chars().take(3).collect::<String>(), "日本語");
    }

    // TOOL-005: `collapseToolOutput` budgets on code points (`Array.from`,
    // `collapse-tool-output.ts:6,13,16-18`). The pre-fix port measured display
    // `cells()`: `中中中` counted 6 > 5 and collapsed to `中中…`, and
    // `中中中中` truncated to `中…`; upstream sees 3 <= 5 code points (no
    // overflow) and slices exactly `maxChars - 1` = 2 code points + `…`.
    // These assertions FAIL on the cell-budget source and PASS on the fix.
    #[test]
    fn tool_output_budget_counts_code_points_not_display_cells() {
        assert_eq!(collapse_tool_output("中中中", 1, 5), ("中中中".to_owned(), false));
        assert_eq!(collapse_tool_output("中中中中", 1, 3), ("中中…".to_owned(), true));
    }

    // TOOL-005: `collapseShellCommand` iterates grapheme clusters
    // (`Locale.graphemes`, `collapse-tool-output.ts:55-73`) and pops exactly
    // one whole cluster when the row is full (`collapse-tool-output.ts:76-79`).
    // With `lineWidth = 2` the third `e + U+0301` cluster overflows; upstream
    // pops that cluster and renders `é…`. The pre-fix code-point loop popped
    // the trailing combining mark instead and kept its base, rendering
    // `e + U+0301 + e + …` (two base letters, cluster split). This assertion
    // FAILS on the code-point source and PASSES on the fix.
    #[test]
    fn shell_command_pops_grapheme_clusters_not_code_points() {
        let (command, overflow, lines) = collapse_shell_command("e\u{301}e\u{301}e\u{301}", 1, 2);
        assert!(overflow);
        assert_eq!(lines, 1);
        assert_eq!(command, "e\u{301}…");
    }

    // TOOL-005: `collapseTail` budgets its kept remainder with `Array.from`
    // (code points), so a single 80-code-point line at `max_chars = 20` leaves
    // `available = 20 - len("(1 earlier line)") - 1 = 3` and the tail is the
    // last three code points `hzh`. This pins the exact upstream remainder.
    #[test]
    fn collapse_tail_keeps_exact_upstream_remainder() {
        assert_eq!(collapse_tail(&"zh".repeat(40), 3, 20), "(1 earlier line)\nhzh");
    }

    // TOOL-005: a genuinely wide-glyph tail. Upstream sees 40 `Array.from`
    // code points and keeps the last three (`中中中`); a display-cell budget
    // (2 cells per glyph) would keep only one. This assertion FAILS on the
    // cell-based source and PASSES on the code-point port.
    #[test]
    fn collapse_tail_wide_glyphs_count_as_one_code_point_each() {
        assert_eq!(collapse_tail(&"中".repeat(40), 3, 20), "(1 earlier line)\n中中中");
    }

    // TOOL-005: the budget unit is the Unicode scalar value, never the UTF-8
    // byte. U+00E9 is one code point but two bytes; upstream `Array.from`
    // keeps three of them at `available = 3`, whereas a byte-based slice would
    // keep one scalar and split the next. This pins "chars, not bytes"
    // directly (spelled as an escape so source normalization cannot alter it).
    #[test]
    fn collapse_tail_counts_scalar_values_not_utf8_bytes() {
        assert_eq!(
            collapse_tail(&"\u{e9}".repeat(40), 3, 20),
            "(1 earlier line)\n\u{e9}\u{e9}\u{e9}"
        );
    }

    // TOOL-005: multi-line preview — the remainder is sliced from the whole
    // joined preview in code points (a newline counts as one code point and is
    // sanitized to a space in the rendered tail), matching upstream
    // `Array.from(preview).slice(-available)` for budget and slice length.
    #[test]
    fn collapse_tail_remainder_spans_the_joined_preview_in_code_points() {
        let output = "aaaaaaaaaa\nbbbbbbbbbb\n中中中中\nzzzzzzzz";
        // 35 code points > 20, so no early return. max_lines=3 -> keep the
        // last 2 lines: "中中中中\nzzzzzzzz". count = 4 - 2 = 2 ->
        // "(2 earlier lines)" (17 chars), available = 20 - 17 - 1 = 2 ->
        // last 2 code points of the joined preview "zz".
        assert_eq!(collapse_tail(output, 3, 20), "(2 earlier lines)\nzz");
    }

    // TOOL-005 end to end: the 10-line shell budget caps the command at two
    // visual rows, and wide-glyph overflow output keeps a tail whose remainder
    // is counted in code points (not display cells) — 174 `中` here, not the
    // 87 that a 2-cells-per-glyph budget would allow.
    #[test]
    fn shell_collapse_wide_glyph_tail_uses_code_point_budget() {
        let output = "中".repeat(200);
        let (command, body, overflow) =
            collapse_shell_output("echo ok", &output, SHELL_BUDGET_LINES, 200);
        assert_eq!(command, "echo ok");
        assert!(overflow);
        let (label, remainder) = body.split_once('\n').expect("tail label + remainder");
        assert_eq!(label, "(1 earlier line)");
        assert!(remainder.chars().all(|ch| ch == '中'));
        // chars = 200 - (7 command code points + 2) = 191;
        // available = 191 - 16 - 1 = 174 code points.
        assert_eq!(remainder.chars().count(), 174, "{remainder:?}");
    }

    // TOOL-005 (recorded deviation): control characters in the kept tail slice
    // are sanitized to spaces, as the former cell-based `take_last_cells` did.
    // Upstream `Array.from(preview).slice(-available).join("")` keeps the
    // literal `\n`; here it renders as a space so the tail never emits a raw
    // newline into a transcript row. This pins the deviation deliberately and
    // keeps the unchanged existing test
    // `shell_output_tail_keeps_label_and_last_lines` passing.
    #[test]
    fn collapse_tail_sanitizes_newlines_in_kept_slice() {
        assert_eq!(
            collapse_tail("a\nb\nc\nd\ne\nf", 4, 200),
            "(3 earlier lines)\nd e f"
        );
    }

    #[test]
    fn unknown_tools_fall_back_to_generic_summary() {
        let display = tool_display(
            80,
            "mcp__fixture",
            "completed",
            r#"{"alpha":"beta","count":3,"nested":{"deep":true}}"#,
            "",
            false,
        );
        assert_eq!(display.kind, ToolKind::Generic);
        assert_eq!(display.label, "mcp__fixture [alpha=beta, count=3]");
        assert!(!display.label.contains("nested"));
        assert!(!display.label.contains('{'));
        let plugin = label("unknown_plugin", "running", json!({"flag": true}));
        assert_eq!(plugin.kind, ToolKind::Generic);
        assert_eq!(plugin.icon, "⚙");
        assert_eq!(plugin.label, "unknown_plugin [flag=true]");
    }

    #[test]
    fn error_rows_are_error_classed() {
        let rows = tool_state_rows(80, "bash", "completed", r#"{"command":"false"}"#, "boom", true);
        assert_eq!(rows[0].1, ChatRowClass::ToolError);
        // The shell header keeps its declared `$` prefix on failure, exactly
        // like upstream `ShellDisplay` (`index.tsx:3097`, `$ <command>` for
        // every terminal state including error); only GenericTool and Execute
        // swap the glyph for `✗` (`index.tsx:2746-2751,3412-3425`).
        assert!(rows[0].0.contains('$'), "{rows:?}");
        assert!(rows.iter().any(|(row, class)| *class == ChatRowClass::ToolError
            && row.contains("✖ shell failed: boom")));
        assert_eq!(rows[0].0.trim_start().chars().next(), Some('$'));
    }

    #[test]
    fn denied_errors_are_muted_not_red() {
        let rows = tool_state_rows(
            80,
            "write",
            "error",
            "{}",
            "rejected permission for this path",
            true,
        );
        assert!(rows.iter().all(|(_, class)| *class != ChatRowClass::ToolError));
        assert_eq!(rows[0].1, ChatRowClass::ToolDenied);
        assert!(rows[0].0.contains('←'), "InlineTool retains its declared icon: {rows:?}");
        assert!(!rows.iter().any(|(row, _)| row.contains("failed")));
    }

    #[test]
    fn tool_error_icons_follow_each_upstream_component() {
        // InlineTool specializations retain their declared glyph even in error
        // or denied state. GenericTool and Execute explicitly choose ✗.
        let glob = label("glob", "error", json!({"pattern": "*.rs"}));
        assert_eq!(glob.icon, "✱");
        let denied_read = tool_display(
            80,
            "read",
            "error",
            r#"{"path":"src/main.rs"}"#,
            "QuestionRejectedError: user dismissed the request",
            true,
        );
        assert_eq!(denied_read.status, ToolStatus::Denied);
        assert_eq!(denied_read.icon, "→");
        let shell = label("shell", "error", json!({"command": "false"}));
        assert_eq!(shell.icon, "$");
        let generic = label("mcp__fixture", "error", json!({}));
        assert_eq!(generic.icon, "✗");
        let denied_generic = tool_display(
            80,
            "mcp__fixture",
            "error",
            "{}",
            "QuestionRejectedError: user dismissed the request",
            true,
        );
        assert_eq!(denied_generic.status, ToolStatus::Denied);
        assert_eq!(denied_generic.icon, "✗");
        let execute = label("execute", "error", json!({"code":"1"}));
        assert_eq!(execute.icon, "✗");
    }

    #[test]
    fn subagent_labels_cover_continuation_model_and_background() {
        let new = label(
            "task",
            "running",
            json!({"agent": "general", "description": "inspect logs"}),
        );
        assert_eq!(new.label, "General Subagent — inspect logs");
        let continued = label("subagent", "running", json!({"sessionID": "s1", "description": "keep going"}));
        assert_eq!(continued.label, "Continue subagent — keep going");
        assert_eq!(continued.icon, "↳");
        let model = label(
            "subagent",
            "completed",
            json!({"agent": "build", "description": "x", "model": "openai/gpt-5#high"}),
        );
        assert_eq!(model.label, "Build Subagent — x · openai/gpt-5 (high)");
        let background = label(
            "subagent",
            "completed",
            json!({"agent": "build", "description": "x", "background": true}),
        );
        // The label itself never carries the badge; `rows()` emits the
        // atomic `StatusBadge` token instead (`index.tsx:2875-2883,3317`).
        // TOOL-011: the detached badge comes from `metadata.status === "running"`
        // (`index.tsx:3343`), never the shell/subagent argument `background` flag.
        assert!(!background.label.ends_with(" Background "));
        assert!(!background.background, "argument flag must not select detached mode");
        let detached = apply_tool_metadata(background, r#"{"status":"running"}"#);
        assert!(detached.background, "metadata.status=running selects the Background badge");
        assert!(is_background_subagent(Some("running"), "completed"));
        assert!(!is_background_subagent(Some("running"), "running"));
        assert!(!is_background_subagent(None, "completed"));
    }

    /// TOOL-003: the `Background` `StatusBadge` is a non-shrinking sibling of
    /// the inline tool row (`routes/session/index.tsx:2875-2883,3149-3151,
    /// 3317`): it paints as one padded token (`"  Background "`), joining the
    /// label row when it fits and otherwise wrapping whole to its own row —
    /// never split mid-word.
    #[test]
    fn background_badge_wraps_atomically_never_split_mid_word() {
        let mut background = label(
            "subagent",
            "completed",
            json!({"agent": "build", "description": "inspect logs"}),
        );
        background.background = true;

        // Wide: the badge joins the label row.
        let wide = rows_for_display(80, &background);
        assert_eq!(wide.len(), 1, "wide badge joins the label row: {wide:?}");
        assert!(wide[0].0.contains("  Background "), "intact token: {wide:?}");

        // Narrower than label+badge but wider than prefix+badge: the token
        // wraps whole to its own row, still intact.
        let narrow = rows_for_display(26, &background);
        let badge_rows: Vec<&String> = narrow
            .iter()
            .map(|(row, _)| row)
            .filter(|row| row.contains("Background"))
            .collect();
        assert_eq!(badge_rows.len(), 1, "badge painted exactly once: {narrow:?}");
        assert!(
            badge_rows[0].contains("  Background "),
            "token stays intact on its own row: {narrow:?}"
        );
        assert!(
            narrow
                .iter()
                .all(|(row, _)| !row.ends_with("Backgrou") && !row.ends_with(" Backgroun")),
            "no row splits the badge mid-word: {narrow:?}"
        );
    }

    #[test]
    fn tool010_execute_argument_rows() {
        reset_execute_child_state();
        let tool_calls = json!([
            {
                "tool": "read",
                "status": "running",
                "input": {
                    "path": "a.rs",
                    "retries": 2,
                    "enabled": true,
                    "options": {"nested": "hidden"}
                }
            }
        ]);
        let metadata = json!({"toolCalls": tool_calls}).to_string();
        // TOOL-010: collapsed renders ONLY `execute_call_summary` (which already
        // folds primitive inputs into `tool [k=v, ...]`). The old duplicate
        // primitive rows — and the object input the summary omits — are not
        // printed until the child is expanded.
        let display = apply_tool_metadata(
            tool_display(80, "execute", "running", "{}", "", false),
            &metadata,
        );
        assert_eq!(
            display.body,
            vec![("› read [enabled=true, path=a.rs, retries=2]".to_owned(), ChatRowClass::ToolResult)]
        );
        assert!(display.body.iter().all(|(row, _)| !row.contains("nested")));

        // Expanded: tool name first, then EVERY input entry — strings verbatim,
        // the object pretty-printed — nothing dropped by a primitive filter.
        let mut state = ExecuteChildState::new();
        state.set_expanded(ExecuteChildKey::new("m", 0, 0), true);
        let expanded = apply_tool_metadata_keyed(
            tool_display(80, "execute", "running", "{}", "", false),
            &metadata,
            &mut state,
            "m",
            0,
        );
        let joined = expanded.body.iter().map(|(row, _)| row.as_str()).collect::<Vec<_>>().join("\n");
        assert_eq!(expanded.body[0].0, "› read", "tool prepended: {joined}");
        assert!(joined.contains("  path: a.rs"), "string verbatim: {joined}");
        assert!(joined.contains("\"nested\": \"hidden\""), "object pretty-printed: {joined}");
        assert_eq!(expanded.body.len(), 1 + 4, "every input entry printed: {joined}");
    }

    #[test]
    fn execute_children_and_error_preview() {
        reset_execute_child_state();
        let args = json!({"code": "return 1"}).to_string();
        let tool_calls = json!([
            {"tool": "read", "status": "running", "input": {"path": "a.rs"}},
            {"tool": "grep", "status": "error", "input": {"pattern": "x"}},
            {"tool": "bad"}
        ]);
        let calls = execute_calls(&tool_calls);
        assert_eq!(calls.len(), 2);
        assert_eq!(execute_call_summary(&calls[0]), "read [path=a.rs]");
        let display = apply_tool_metadata(
            tool_display(80, "execute", "running", &args, "", false),
            &json!({"toolCalls": tool_calls}).to_string(),
        );
        let rows = rows_for_display(80, &display);
        assert!(rows.iter().any(|(row, class)| *class == ChatRowClass::ToolResult
            && row.contains("› read [path=a.rs]")));
        assert!(rows.iter().any(|(row, class)| *class == ChatRowClass::ToolError
            && row.contains("✗ grep [pattern=x]")));
        let output: String = (1..=10).map(|n| format!("error {n}\n")).collect();
        let failed = tool_state_rows(80, "execute", "error", "{}", &output, true);
        let preview: Vec<&String> = failed
            .iter()
            .filter(|(row, _)| row.contains("error "))
            .map(|(row, _)| row)
            .collect();
        assert!(preview.len() <= EXECUTE_PREVIEW_LINES, "{preview:?}");
        assert!(preview[0].contains("↳ error 1"));
    }

    #[test]
    fn execute_success_output_stays_out_of_preview() {
        let rows = tool_state_rows(80, "execute", "completed", r#"{"code":"1"}"#, "printed output", false);
        assert!(!rows.iter().any(|(row, _)| row.contains("printed output")));
    }

    // TOOL-007: error/cancelled subagent states classify correctly and no
    // lifecycle state invents percentage progress
    // (`routes/session/index.tsx:2826-2867`; subagent rows never carry a %).
    #[test]
    fn subagent_error_cancelled_states_and_no_invented_percentage() {
        assert_eq!(classify_status("failed", false), ToolStatus::Error);
        assert_eq!(ToolStatus::Error.row_class(), ChatRowClass::ToolError);
        // `cancelled` is never claimed as success or running.
        assert_eq!(classify_status("cancelled", false), ToolStatus::Pending);
        assert!(!ToolStatus::Pending.is_running());
        let failed = tool_state_rows(
            80,
            "subagent",
            "error",
            &json!({"agent": "build", "description": "x"}).to_string(),
            "child failed",
            true,
        );
        assert!(
            failed.iter().any(|(_, class)| *class == ChatRowClass::ToolError),
            "{failed:?}"
        );
        for state in ["running", "completed", "error", "cancelled"] {
            let display = label(
                "subagent",
                state,
                json!({"agent": "build", "description": "x", "sessionID": "s1"}),
            );
            assert!(!display.label.contains('%'), "{}", display.label);
            let rows = rows_for_display(80, &display);
            assert!(
                rows.iter().all(|(row, _)| !row.contains('%')),
                "no invented percentage in {state}: {rows:?}"
            );
        }
    }

    // TOOL-008: a missing model override adds NO model label; an explicit
    // override shows the provider/model reference with its variant suffix
    // (`subagentModelLabel`, `index.tsx` subagent tool rows).
    #[test]
    fn subagent_missing_model_override_adds_no_model_label() {
        let plain = label("subagent", "completed", json!({"agent": "build", "description": "x"}));
        assert!(!plain.label.contains('·'), "{}", plain.label);
        assert_eq!(subagent_model_label("openai/gpt-5"), "openai/gpt-5");
        let explicit = label(
            "subagent",
            "completed",
            json!({"agent": "build", "description": "x", "model": "openai/gpt-5#high"}),
        );
        assert!(
            explicit.label.ends_with("\u{b7} openai/gpt-5 (high)"),
            "{}",
            explicit.label
        );
    }

    // TOOL-009: `metadata.error` recolors the ROOT row to error even when the
    // transport state is completed (`index.tsx:3408-3427`), independent of the
    // metadata child rows updating from `metadata.toolCalls`.
    #[test]
    fn execute_metadata_error_recolors_the_completed_root() {
        let root = tool_display(80, "execute", "completed", r#"{"code":"1"}"#, "ok", false);
        assert_eq!(root.status, ToolStatus::Completed);
        assert_eq!(root.icon, "\u{2713}");
        let flipped = apply_tool_metadata(root, r#"{"error":true}"#);
        assert_eq!(flipped.status, ToolStatus::Error);
        assert_eq!(flipped.icon, "\u{2717}");
    }

    #[test]
    fn todo_question_and_patch_bodies() {
        let todos = tool_state_rows(
            80,
            "todowrite",
            "completed",
            r#"{"todos":[{"content":"one","status":"completed"},{"content":"two","status":"in_progress"},{"content":"three","status":"pending"}]}"#,
            "",
            false,
        );
        assert!(todos[0].0.contains("# Todos"));
        assert!(todos.iter().any(|(row, _)| row.contains("[✓] one")));
        assert!(todos.iter().any(|(row, _)| row.contains("[•] two")));
        assert!(todos.iter().any(|(row, _)| row.contains("[ ] three")));
        let cleared = tool_state_rows(80, "todowrite", "completed", "{}", "", false);
        assert!(cleared[0].0.contains("Cleared todos"));

        // Upstream renders `(no answer)` only when the answer array is absent;
        // a present-but-empty string is a real (blank) answer.
        let answers = r#"{"answers":[["blue"]]}"#;
        let questions = tool_state_rows(
            80,
            "question",
            "completed",
            r#"{"questions":[{"question":"colour?"},{"question":"size?"}]}"#,
            answers,
            false,
        );
        assert!(questions.iter().any(|(row, _)| row.contains("colour?")));
        assert!(questions.iter().any(|(row, _)| row.contains("blue")));
        assert!(questions.iter().any(|(row, _)| row.contains("(no answer)")));

        let patch = tool_state_rows(
            80,
            "apply_patch",
            "completed",
            r#"{"patchText":"*** Begin Patch\n*** Update File: a.rs\n*** Add File: b.rs\n*** End Patch"}"#,
            "",
            false,
        );
        assert!(patch[0].0.contains("Patch 2 files"));
        assert_eq!(patch_targets("*** Delete File: c\n"), vec!["c".to_owned()]);
    }

    #[test]
    fn ansi_sequences_never_leak() {
        let rows = tool_state_rows(
            80,
            "bash",
            "completed",
            r#"{"command":"printf hi"}"#,
            "\u{1b}[31mred\u{1b}[0m\n\u{1b}]0;title\u{7}after",
            false,
        );
        for (row, _) in &rows {
            assert!(!row.contains('\u{1b}'), "{row:?}");
            assert!(!row.contains("0;title"));
        }
    }

    // TOOL-004: primitive generic arguments flatten to one line, nested JSON
    // is excluded from the inline row (expanded view only,
    // `index.tsx:2750-2765`), and embedded whitespace collapses like the
    // upstream `replace(/\s+/g, " ")`.
    #[test]
    fn generic_arguments_flatten_primitives_and_exclude_nested_json() {
        let display = label(
            "mcp__fixture",
            "completed",
            json!({
                "uri": "db://x",
                "page": 2,
                "verbose": true,
                "config": {"nested": [1, 2, 3]},
                "tags": ["a", "b"]
            }),
        );
        // NOTE (known cosmetic divergence): upstream `Object.entries` yields
        // insertion order, but `serde_json::Map` iterates lexicographically
        // (the CLI does not enable `preserve_order`), so the summary keys are
        // sorted here. The substantive behavior — only top-level primitives,
        // nested JSON excluded — matches.
        assert_eq!(display.label, "mcp__fixture [page=2, uri=db://x, verbose=true]");
        assert!(!display.label.contains("nested"));
        assert!(!display.label.contains('[') || display.label.starts_with("mcp__fixture ["));
        let multiline = label(
            "mcp__fixture",
            "completed",
            json!({"uri": "db://x\n   y\tz"}),
        );
        assert_eq!(multiline.label, "mcp__fixture [uri=db://x y z]");
    }

    // TOOL-012: `WebSearch` provider and `Skill` name rebase from live
    // metadata (`routes/session/index.tsx:3269-3278`, `:3694-3704`), never
    // from input args alone.
    #[test]
    fn websearch_provider_and_skill_name_rebase_from_metadata() {
        let row = tool_display(80, "websearch", "completed", r#"{"query":"rust"}"#, "", false);
        assert_eq!(row.label, "Web Search \"rust\"");
        let rebased = apply_tool_metadata(row, r#"{"provider":"opencode"}"#);
        assert_eq!(rebased.label, "Web Search via OpenCode \"rust\"");
        // An already-provider'd label is never double-spliced.
        let twice = apply_tool_metadata(rebased, r#"{"provider":"exa"}"#);
        assert_eq!(twice.label, "Web Search via OpenCode \"rust\"");
        // A custom provider name is capitalized like `webSearchProviderName`.
        let custom = tool_display(80, "websearch", "completed", r#"{"query":"q"}"#, "", false);
        let custom = apply_tool_metadata(custom, r#"{"provider":"tavily"}"#);
        assert_eq!(custom.label, "Web Search via Tavily \"q\"");
        // The running placeholder is not a Web Search label: untouched.
        let pending = tool_display(80, "websearch", "running", r#"{}"#, "", false);
        let pending = apply_tool_metadata(pending, r#"{"provider":"opencode"}"#);
        assert_eq!(pending.label, "Searching web\u{2026}");
        // `metadata.name` beats `input.id` for Skill
        // (`stringValue(props.metadata.name) ?? stringValue(props.input.id)`).
        let skill = tool_display(80, "skill", "completed", r#"{"id":"old"}"#, "", false);
        let skill = apply_tool_metadata(skill, r#"{"name":"pdf"}"#);
        assert_eq!(skill.label, "Skill \"pdf\"");
    }

    #[test]
    fn execute_dialog_models_status_gutter_and_json() {
        let dialog = execute_dialog(
            "completed",
            r#"{"code":"const a = 1\nreturn a"}"#,
            "{\"ok\":true}\n\nLogs:\nline",
            false,
            Some(1_250),
        );
        assert_eq!(dialog.status, "Completed · 1.2s");
        assert!(!dialog.failed);
        assert_eq!(dialog.code, "const a = 1\nreturn a");
        assert_eq!(dialog.output_json.as_deref(), Some("{\"ok\":true}"));
        assert_eq!(dialog.output_rest.as_deref(), Some("Logs:\nline"));
        assert_eq!(dialog.digits, 1);
        let gutter = execute_dialog_gutter(&dialog.code, 4, dialog.digits);
        assert_eq!(gutter[0], "1");
        assert_eq!(gutter[1], " ");
        assert_eq!(gutter[2], " ");
        assert_eq!(gutter[3], "2");
        assert_eq!(gutter[4], " ");
        assert!(gutter.iter().all(|row| cells(row) == dialog.digits));

        let running = execute_dialog("running", "{}", "", false, None);
        assert_eq!(running.status, "Running");
        assert!(running.code.is_empty());
        let streaming = execute_dialog("streaming", "{}", "", false, None);
        assert_eq!(streaming.status, "Receiving code…");
        let failed = execute_dialog("error", "{}", "boom", true, None);
        assert_eq!(failed.status, "Failed");
        assert_eq!(failed.output.as_deref(), Some("boom"));
        assert_eq!(highlighted_output("plain text"), None);
        assert!(highlighted_output("{not json").is_none());
    }

    #[test]
    fn status_classification_is_conservative() {
        assert_eq!(classify_status("running", false), ToolStatus::Running);
        assert_eq!(classify_status("completed", false), ToolStatus::Completed);
        assert_eq!(classify_status("completed", true), ToolStatus::Error);
        assert_eq!(classify_status("denied", false), ToolStatus::Denied);
        assert_eq!(classify_status("ambiguous", false), ToolStatus::Pending);
        assert_eq!(classify_status("something-new", false), ToolStatus::Pending);
        assert_eq!(classify_status("completed", false).row_class(), ChatRowClass::ToolResult);
        assert_eq!(classify_status("running", false).row_class(), ChatRowClass::ToolCall);
        assert_eq!(classify_status("error", true).row_class(), ChatRowClass::ToolError);
    }

    /// TOOL-005: a denied tool keeps the muted (not error) color but moves to
    /// the dedicated class that carries the upstream strikethrough
    /// (`routes/session/message-parts.tsx:242,252,288`).
    #[test]
    fn denied_status_maps_to_the_strikethrough_class() {
        let display = tool_display(
            80,
            "shell",
            "completed",
            "",
            "PermissionRejectedError: user dismissed the request",
            true,
        );
        assert_eq!(display.status, ToolStatus::Denied);
        assert_eq!(display.status.row_class(), ChatRowClass::ToolDenied);
        assert_ne!(display.status.row_class(), ChatRowClass::ToolError);
    }

    #[test]
    fn wrapped_labels_keep_the_two_cell_icon_column() {
        let args = json!({"pattern": "a-very-long-pattern-name-that-wraps", "path": "deeply/nested/directory"});
        let rows = tool_state_rows(30, "glob", "completed", &args.to_string(), "", false);
        assert!(rows.len() > 1, "{rows:?}");
        for (row, _) in &rows {
            let cells_after_indent = cells(row) - cells(ROW_INDENT);
            assert!(cells_after_indent >= ICON_COLUMN_CELLS, "{row:?}");
            assert!(row.starts_with(ROW_INDENT), "{row:?}");
        }
        // Continuations still start after the fixed icon column.
        assert!(rows[1].0.starts_with(ROW_INDENT));
    }

    #[test]
    fn busy_rows_paint_the_live_spinner_frame() {
        // TOOL-002 (`message-parts.tsx:223-234`): a streaming/running row
        // replaces the icon column with the animated `spinner-frames.ts`
        // glyph at upstream `interval={80}` (`component/spinner.tsx:34`);
        // the frame index is the live `FrameClock` tick (`now_ms / 80`).
        let args = json!({"command": "make"});
        let frame0 = tool_state_rows_spin(40, "shell", "streaming", &args.to_string(), "", false, Some(0));
        assert!(frame0[0].0.contains('\u{280b}'), "tick 0 paints frame 0: {frame0:?}");
        assert!(!frame0[0].0.contains('\u{2839}'), "{frame0:?}");
        let frame2 = tool_state_rows_spin(40, "shell", "streaming", &args.to_string(), "", false, Some(2));
        assert!(frame2[0].0.contains('\u{2839}'), "tick 2 paints frame 2: {frame2:?}");
        // Reduced motion (the live loop's sentinel) paints the upstream `⋯`
        // fallback (`spinner.tsx:20`).
        let reduced =
            tool_state_rows_spin(40, "shell", "streaming", &args.to_string(), "", false, Some(SPINNER_REDUCED_MOTION));
        assert!(reduced[0].0.contains('\u{22ef}'), "{reduced:?}");
        // The non-live default (`None`) keeps the static icon byte-identical,
        // and terminal rows keep the status icon regardless of the live frame.
        let static_row = tool_state_rows(40, "shell", "streaming", &args.to_string(), "", false);
        assert!(static_row[0].0.contains('$'), "{static_row:?}");
        assert!(!static_row[0].0.contains('\u{280b}'), "{static_row:?}");
        let done = tool_state_rows_spin(40, "shell", "completed", &args.to_string(), "", false, Some(7));
        assert!(done[0].0.contains('$'), "{done:?}");
    }

    #[test]
    fn tool_call_and_result_entry_points_match_display() {
        let call = tool_call_rows(80, "bash");
        assert!(call[0].0.contains("Writing command…"));
        assert!(call.iter().all(|(_, class)| *class == ChatRowClass::ToolCall));
        let result = tool_result_rows(80, "grep", "src/a.rs\nsrc/b.rs", false);
        assert!(result[0].0.contains("Grep"));
        assert!(result.iter().any(|(row, _)| row.contains("src/a.rs")));
        assert_eq!(result[0].1, ChatRowClass::ToolResult);
        assert_eq!(tool_display_content("running", Some("x")), None);
        assert_eq!(tool_display_content("completed", Some("x")), Some("x"));
    }

    #[test]
    fn permission_needed_changes_tool_row_colour_not_text() {
        // TOOL-002: upstream adds NO badge for a pending permission — only the
        // row colour changes (`routes/session/index.tsx:2834-2847`). The fact
        // is joined from the pending request's `source.id`, never parsed from
        // the tool `metadata` object.
        let mut display = tool_display(80, "write", "running", r#"{"filePath":"a.rs"}"#, "", false);
        display.mark_permission_pending();
        assert!(display.permission_needed);
        let rows = rows_for_display(80, &display);
        assert_eq!(rows[0].1, ChatRowClass::ToolPermission);
        assert!(!rows.iter().any(|(row, _)| row.contains("Permission")));
    }

    /// TOOL-002 order: upstream checks the permission branch before the
    /// runtime-failure branch, so a pending permission paints the row warning
    /// even when the call also carries an error.
    #[test]
    fn permission_needed_beats_the_runtime_error_row_class() {
        let mut display = tool_display(80, "execute", "completed", r#"{"code":"1"}"#, "", false);
        display.status = ToolStatus::Error;
        display.mark_permission_pending();
        let rows = rows_for_display(80, &display);
        assert_eq!(rows[0].1, ChatRowClass::ToolPermission);
    }

    /// TOOL-006/007/008: `metadata` overlays the transport status.
    #[test]
    fn metadata_error_and_detached_background_overlay() {
        // `execute` runtime error forces the red root even when transport says
        // completed (`index.tsx:3401-3411`).
        let base = tool_display(80, "execute", "completed", r#"{"code":"1"}"#, "", false);
        assert_eq!(base.status, ToolStatus::Completed);
        let failed = apply_tool_metadata(base, r#"{"error":true}"#);
        assert_eq!(failed.status, ToolStatus::Error);
        assert_eq!(failed.icon, "✗");

        // Non-execute metadata error is not applied (upstream keys on toolCalls).
        let shell_meta_error = apply_tool_metadata(
            tool_display(80, "bash", "completed", r#"{"command":"ls"}"#, "", false),
            r#"{"error":true}"#,
        );
        assert_eq!(shell_meta_error.status, ToolStatus::Completed);

        // Detached process: part completed, process still running.
        let shell = apply_tool_metadata(
            tool_display(80, "bash", "completed", r#"{"command":"ls"}"#, "", false),
            r#"{"status":"running"}"#,
        );
        assert!(shell.background);
        let normal = apply_tool_metadata(
            tool_display(80, "bash", "completed", r#"{"command":"ls"}"#, "", false),
            r#"{"status":"completed"}"#,
        );
        assert!(!normal.background);
        let argument_flag = tool_display(
            80,
            "bash",
            "running",
            r#"{"command":"ls","background":true}"#,
            "",
            false,
        );
        assert!(!argument_flag.background, "only metadata.status selects detached mode");
        let unrelated = apply_tool_metadata(
            tool_display(80, "read", "completed", r#"{"path":"a.rs"}"#, "", false),
            r#"{"status":"running"}"#,
        );
        assert!(!unrelated.background, "metadata.status only controls shell/subagent badges");

        let execute = apply_tool_metadata(
            tool_display(80, "execute", "completed", r#"{"code":"1"}"#, "failure output", false),
            r#"{"error":true}"#,
        );
        let execute_rows = rows_for_display(80, &execute);
        assert!(execute_rows.iter().any(|(row, class)| *class == ChatRowClass::ToolError
            && row.contains("↳ failure output")), "metadata runtime error keeps bounded output: {execute_rows:?}");

        // Subagent in the same detached state paints the Background badge.
        let sub = apply_tool_metadata(
            tool_display(
                80,
                "subagent",
                "completed",
                r#"{"agent":"build","description":"x"}"#,
                "",
                false,
            ),
            r#"{"status":"running"}"#,
        );
        assert!(sub.background);
        assert!(!sub.label.contains("Background"));
        // The badge is emitted by `rows()` as one padded token, never in-label.
        let sub_rows = rows_for_display(80, &sub);
        assert!(
            sub_rows.iter().any(|(row, _)| row.contains("  Background ")),
            "badge token painted: {sub_rows:?}"
        );

        // Absent / malformed metadata changes nothing.
        let untouched = apply_tool_metadata(
            tool_display(80, "bash", "completed", r#"{"command":"ls"}"#, "", false),
            "not json",
        );
        assert!(!untouched.background);
        assert_eq!(untouched.status, ToolStatus::Completed);
    }

    /// TOOL-012: `Read` prints one `↳ Loaded <path>` row per loaded
    /// instruction file, completed parts only, strings only
    /// (`routes/session/index.tsx:3211-3243`).
    #[test]
    fn read_metadata_loaded_rows_render_only_when_completed() {
        let read = |status: &str, meta: &str| {
            apply_tool_metadata(
                tool_display(80, "read", status, r#"{"path":"src/a.rs"}"#, "", false),
                meta,
            )
        };
        // Completed: every string entry becomes a `↳ Loaded` row, and
        // non-string entries are dropped (`filter((p) => typeof p === "string")`).
        let done = read("completed", r#"{"loaded":["AGENTS.md","nested/RULES.md",7,null]}"#);
        let loaded: Vec<&String> = done
            .body
            .iter()
            .filter(|(row, _)| row.contains("↳ Loaded"))
            .map(|(row, _)| row)
            .collect();
        assert_eq!(loaded.len(), 2, "two string entries: {loaded:?}");
        assert_eq!(loaded[0], "  ↳ Loaded AGENTS.md");
        assert_eq!(loaded[1], "  ↳ Loaded nested/RULES.md");
        assert!(done.body.iter().any(|(_, class)| *class == ChatRowClass::Metadata));

        // Not completed: `loaded` is ignored entirely.
        let running = read("running", r#"{"loaded":["AGENTS.md"]}"#);
        assert!(!running.body.iter().any(|(row, _)| row.contains("↳ Loaded")));

        // Missing or non-array `loaded`: no rows.
        let none = read("completed", r#"{"loaded":"AGENTS.md"}"#);
        assert!(!none.body.iter().any(|(row, _)| row.contains("↳ Loaded")));

        // The row cap bounds a hostile payload.
        let many = format!(
            r#"{{"loaded":[{}]}}"#,
            (0..(MAX_LOADED_ROWS + 8))
                .map(|i| format!("\"f{i}\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        let capped = read("completed", &many);
        assert_eq!(
            capped.body.iter().filter(|(row, _)| row.contains("↳ Loaded")).count(),
            MAX_LOADED_ROWS
        );
    }

    /// TOOL-012: `metadata.count` (Glob) and `metadata.matches` (Grep) are the
    /// authoritative match counts (`routes/session/index.tsx:3277-3305`) with
    /// the singular/plural suffix; a count derived from the input arguments is
    /// replaced, never duplicated.
    #[test]
    fn metadata_glob_grep_counts_use_singular_plural_suffix() {
        let glob = tool_display(80, "glob", "completed", r#"{"pattern":"*.rs"}"#, "", false);
        assert_eq!(glob.label, "Glob \"*.rs\"");
        let one = apply_tool_metadata(glob, r#"{"count":1}"#);
        assert_eq!(one.label, "Glob \"*.rs\" (1 match)");
        let many = apply_tool_metadata(one, r#"{"count":2}"#);
        assert_eq!(many.label, "Glob \"*.rs\" (2 matches)");
        // Re-applying the same metadata (a live refresh) stays stable.
        let again = apply_tool_metadata(many.clone(), r#"{"count":2}"#);
        assert_eq!(again.label, "Glob \"*.rs\" (2 matches)");

        // An argument-derived count is replaced by the metadata count.
        let argumented = tool_display(
            80,
            "glob",
            "completed",
            r#"{"pattern":"*.rs","count":9}"#,
            "",
            false,
        );
        assert_eq!(argumented.label, "Glob \"*.rs\" (9 matches)");
        let overridden = apply_tool_metadata(argumented, r#"{"count":2}"#);
        assert_eq!(overridden.label, "Glob \"*.rs\" (2 matches)");

        let grep = tool_display(
            80,
            "grep",
            "completed",
            r#"{"pattern":"fn main","matches":9}"#,
            "",
            false,
        );
        assert_eq!(grep.label, "Grep \"fn main\" (9 matches)");
        let singular = apply_tool_metadata(grep, r#"{"matches":1}"#);
        assert_eq!(singular.label, "Grep \"fn main\" (1 match)");

        // The other tool's metadata key is ignored, and a pending placeholder
        // never gains a fabricated count.
        let foreign = apply_tool_metadata(
            tool_display(80, "glob", "completed", r#"{"pattern":"*.rs"}"#, "", false),
            r#"{"matches":4}"#,
        );
        assert_eq!(foreign.label, "Glob \"*.rs\"");
        let running = apply_tool_metadata(
            tool_display(80, "glob", "running", "{}", "", false),
            r#"{"count":3}"#,
        );
        assert_eq!(running.label, "Finding files…");
    }

    /// TOOL-012: the completed todo list is the `# Todos` block, rendered
    /// exactly once, with the upstream per-status foreground/strikethrough
    /// (`component/todo-item.tsx:5-24`; `routes/session/index.tsx:3604-3640`).
    #[test]
    fn metadata_todo_block_renders_header_once_with_status_paint() {
        let args = json!({"todos":[
            {"content":"done","status":"completed"},
            {"content":"doing","status":"in_progress"},
            {"content":"dropped","status":"cancelled"},
            {"content":"later","status":"pending"}
        ]});
        let rows = tool_state_rows(80, "todowrite", "completed", &args.to_string(), "", false);
        let headers = rows.iter().filter(|(row, _)| row.contains("# Todos")).count();
        assert_eq!(headers, 1, "# Todos appears exactly once: {rows:?}");
        assert!(rows[0].0.contains("# Todos"), "header first: {rows:?}");
        assert!(!rows[0].0.contains("# #"), "block marker not duplicated: {rows:?}");

        let class_of = |needle: &str| {
            rows.iter()
                .find(|(row, _)| row.contains(needle))
                .unwrap_or_else(|| panic!("missing row {needle}: {rows:?}"))
                .1
        };
        // Muted, no attribute.
        assert_eq!(class_of("[✓] done"), ChatRowClass::ToolResult);
        // Warning foreground (the paint layer maps RetryNotice to warning).
        assert_eq!(class_of("[•] doing"), ChatRowClass::RetryNotice);
        // Muted plus strikethrough (the paint layer maps ToolDenied).
        assert_eq!(class_of("[-] dropped"), ChatRowClass::ToolDenied);
        assert_eq!(class_of("[ ] later"), ChatRowClass::ToolResult);
    }

    /// TOOL-012: the answered question result is the `# Questions` block with
    /// the reading layout — muted question, base-colored answer, one-row gap
    /// between entries and an explicit no-answer label
    /// (`routes/session/index.tsx:3650-3692`).
    #[test]
    fn metadata_question_block_renders_answered_reading_layout() {
        let args = json!({"questions":[{"question":"colour?"},{"question":"size?"}]});
        let rows = tool_state_rows(
            80,
            "question",
            "completed",
            &args.to_string(),
            r#"{"answers":[["blue"]]}"#,
            false,
        );
        assert_eq!(
            rows.iter().filter(|(row, _)| row.contains("# Questions")).count(),
            1,
            "# Questions appears exactly once: {rows:?}"
        );
        assert!(rows[0].0.contains("Asked 2 questions"), "{rows:?}");
        let index_of = |needle: &str| {
            rows.iter()
                .position(|(row, _)| row.contains(needle))
                .unwrap_or_else(|| panic!("missing row {needle}: {rows:?}"))
        };
        let title = index_of("# Questions");
        let question = index_of("colour?");
        let answer = index_of("blue");
        let second = index_of("size?");
        assert!(title < question, "block title precedes the entries: {rows:?}");
        // Question rows are muted, answers are base-colored.
        assert_eq!(rows[question].1, ChatRowClass::ToolResult);
        assert_eq!(rows[answer].1, ChatRowClass::Text);
        assert_eq!(rows[second].1, ChatRowClass::ToolResult);
        // One-row gap between the two question/answer groups.
        assert!(
            rows[question + 1..second]
                .iter()
                .any(|(row, _)| row.trim().is_empty()),
            "gap between groups: {rows:?}"
        );
        let no_answer = rows
            .iter()
            .find(|(row, _)| row.contains("(no answer)"))
            .unwrap_or_else(|| panic!("missing no-answer row: {rows:?}"));
        assert_eq!(no_answer.1, ChatRowClass::Text);

        // Pending still reports the question count and has no answer block.
        let running = tool_state_rows(80, "question", "running", &args.to_string(), "", false);
        assert!(running[0].0.contains("Asked 2 questions"), "{running:?}");
        assert!(!running.iter().any(|(row, _)| row.contains("# Questions")));
    }

    /// TOOL-012 end-to-end surface: read range/loaded rows and the web tool
    /// rows stay driven by their real caller facts while metadata overlays the
    /// match counts.
    #[test]
    fn execute_metadata_read_range_and_web_rows_render_per_source() {
        let read = tool_state_rows(
            80,
            "read",
            "completed",
            r#"{"path":"src/a.rs","offset":10,"limit":5}"#,
            "",
            false,
        );
        assert!(read[0].0.contains("Read src/a.rs:10-14"), "{read:?}");
        let loaded = apply_tool_metadata(
            tool_display(80, "read", "completed", r#"{"path":"src/a.rs"}"#, "", false),
            r#"{"loaded":["AGENTS.md"]}"#,
        );
        assert!(
            rows_for_display(80, &loaded)
                .iter()
                .any(|(row, _)| row.contains("↳ Loaded AGENTS.md")),
            "loaded instruction row renders: {:?}",
            loaded.body
        );

        let fetch = tool_state_rows(
            80,
            "webfetch",
            "completed",
            r#"{"url":"https://example.com"}"#,
            "",
            false,
        );
        assert!(fetch[0].0.contains("WebFetch https://example.com"), "{fetch:?}");

        let search = apply_tool_metadata(
            tool_display(80, "websearch", "completed", r#"{"query":"rust"}"#, "", false),
            r#"{"provider":"opencode"}"#,
        );
        assert_eq!(search.label, "Web Search via OpenCode \"rust\"");

        let glob = apply_tool_metadata(
            tool_display(80, "glob", "completed", r#"{"pattern":"*.rs"}"#, "", false),
            r#"{"count":2}"#,
        );
        assert_eq!(glob.label, "Glob \"*.rs\" (2 matches)");
        let grep = apply_tool_metadata(
            tool_display(80, "grep", "completed", r#"{"pattern":"fn main"}"#, "", false),
            r#"{"matches":1}"#,
        );
        assert_eq!(grep.label, "Grep \"fn main\" (1 match)");
    }

    // ---- TOOL-010: execute child expansion + click owners ----------------

    #[test]
    fn execute_010_child_key_is_scoped_by_message_tool_and_child() {
        let a = ExecuteChildKey::new("m1", 2, 0);
        assert_eq!(a, ExecuteChildKey::new("m1", 2, 0));
        assert_ne!(a, ExecuteChildKey::new("m1", 2, 1)); // different child
        assert_ne!(a, ExecuteChildKey::new("m1", 3, 0)); // different tool part
        assert_ne!(a, ExecuteChildKey::new("m2", 2, 0)); // different message
    }

    #[test]
    fn execute_010_collapsed_child_renders_only_the_summary() {
        let call = ExecuteCall {
            tool: "read".to_owned(),
            status: ExecuteCallStatus::Running,
            input: Some(Map::from_iter([
                ("path".to_owned(), Value::String("a.rs".to_owned())),
                ("retries".to_owned(), json!(2)),
            ])),
        };
        let rows = execute_child_collapsed_rows(&call);
        assert_eq!(
            rows,
            vec![("› read [path=a.rs, retries=2]".to_owned(), ChatRowClass::ToolResult)]
        );
        assert_eq!(execute_child_rows(&call, false), rows);
        assert_eq!(rows.len(), 1, "collapsed never prints input entries");
    }

    #[test]
    fn execute_010_expanded_child_prepends_tool_and_prints_every_input() {
        let call = ExecuteCall {
            tool: "bash".to_owned(),
            status: ExecuteCallStatus::Error,
            input: Some(Map::from_iter([
                ("command".to_owned(), Value::String("echo hi".to_owned())),
                ("options".to_owned(), json!({"shell": "/bin/sh", "timeout": 3})),
                ("tags".to_owned(), json!(["a", "b"])),
                ("nothing".to_owned(), Value::Null),
            ])),
        };
        let rows = execute_child_expanded_rows(&call);
        assert_eq!(rows[0], ("✗ bash".to_owned(), ChatRowClass::ToolError));
        let joined = rows.iter().map(|row| row.0.as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("  command: echo hi"), "strings verbatim: {joined}");
        assert!(!joined.contains("\"echo hi\""), "no added quotes: {joined}");
        assert!(joined.contains("\"shell\": \"/bin/sh\""), "pretty object: {joined}");
        assert!(joined.contains("\"timeout\": 3"), "pretty object: {joined}");
        assert!(joined.contains("\"a\""), "pretty array: {joined}");
        assert!(joined.contains("  nothing: null"), "pretty null: {joined}");
        assert_eq!(rows.len(), 1 + 4, "every input entry is printed");
        assert_eq!(execute_child_rows(&call, true), rows);
    }

    /// A hostile `input` object must not flood the transcript: the expanded
    /// view prints at most `MAX_EXECUTE_ARG_ROWS` entries after the tool row.
    #[test]
    fn execute_010_expanded_input_is_bounded() {
        let mut input = Map::new();
        for index in 0..(MAX_EXECUTE_ARG_ROWS + 16) {
            input.insert(format!("key{index}"), Value::String(format!("value{index}")));
        }
        let call = ExecuteCall {
            tool: "bash".to_owned(),
            status: ExecuteCallStatus::Completed,
            input: Some(input),
        };
        let rows = execute_child_expanded_rows(&call);
        assert_eq!(rows.len(), 1 + MAX_EXECUTE_ARG_ROWS, "expanded input is bounded");
        assert_eq!(rows[0].0, "› bash");
    }

    #[test]
    fn execute_010_state_toggles_and_tracks_click_owners() {
        let mut state = ExecuteChildState::new();
        let key = ExecuteChildKey::new("m1", 0, 1);
        assert!(!state.is_expanded(&key));
        assert!(state.toggle(&key));
        assert!(state.is_expanded(&key));
        assert!(!state.toggle(&key));
        state.set_expanded(key.clone(), true);
        assert!(state.is_expanded(&key));

        let calls = vec![
            ExecuteCall {
                tool: "read".to_owned(),
                status: ExecuteCallStatus::Running,
                input: Some(Map::from_iter([("path".to_owned(), Value::String("a.rs".to_owned()))])),
            },
            ExecuteCall {
                tool: "grep".to_owned(),
                status: ExecuteCallStatus::Completed,
                input: Some(Map::from_iter([("pattern".to_owned(), Value::String("x".to_owned()))])),
            },
        ];
        let rows = execute_children_rows(&calls, &mut state, "m1", 0);
        // child 0 collapsed (1 row), child 1 expanded (tool + 1 input = 2 rows).
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(state.owner_rows(), 3);
        assert_eq!(state.owner_at(0), Some(&ExecuteChildKey::new("m1", 0, 0)));
        assert_eq!(state.owner_at(1), Some(&key));
        assert_eq!(state.owner_at(2), Some(&key));
        assert_eq!(state.owner_at(3), None);
        assert!(rows.iter().any(|row| row.0 == "› read [path=a.rs]"));
        assert!(rows.iter().any(|row| row.0 == "› grep"));

        // A repaint rebuilds owners but keeps expanded flags.
        let again = execute_children_rows(&calls, &mut state, "m1", 0);
        assert_eq!(again, rows);
        assert!(state.is_expanded(&key));
    }

    /// The production path is wired end to end: the live builder records a
    /// click owner for each child, a click toggles that exact child, and the
    /// next repaint prints its inputs. This exercises `apply_tool_metadata`
    /// and the process-local toggle, not a test-only helper.
    #[test]
    fn execute_010_production_click_toggle_expands_one_child() {
        reset_execute_child_state();
        let metadata = json!({"toolCalls": [
            {"tool": "read", "status": "running", "input": {"path": "a.rs"}},
            {"tool": "bash", "status": "completed", "input": {"command": "echo hi", "shell": "/bin/sh"}}
        ]}).to_string();
        let base = || tool_display(80, "execute", "running", "{}", "", false);

        let collapsed = apply_tool_metadata(base(), &metadata);
        assert_eq!(
            collapsed.body.iter().map(|(row, _)| row.as_str()).collect::<Vec<_>>(),
            vec!["› read [path=a.rs]", "› bash [command=echo hi, shell=/bin/sh]"]
        );

        // The second child occupies body row 1 while collapsed. Click it.
        assert_eq!(execute_child_owner_at(1), Some(ExecuteChildKey::new("", 0, 1)));
        assert_eq!(toggle_execute_child_at(1), Some(true));
        assert_eq!(execute_child_owner_at(1), Some(ExecuteChildKey::new("", 0, 1)));

        let expanded = apply_tool_metadata(base(), &metadata);
        let joined = expanded.body.iter().map(|(row, _)| row.as_str()).collect::<Vec<_>>().join("\n");
        // First child stays collapsed; only the second one expanded.
        assert!(joined.contains("› read [path=a.rs]"), "{joined}");
        assert!(joined.contains("› bash"), "tool prepended: {joined}");
        assert!(joined.contains("  command: echo hi"), "string verbatim: {joined}");
        assert!(joined.contains("  shell: /bin/sh"), "{joined}");

        // A second click collapses it again.
        assert_eq!(toggle_execute_child_at(1), Some(false));
        let again = apply_tool_metadata(base(), &metadata);
        assert_eq!(again.body, collapsed.body);
        reset_execute_child_state();
    }

    /// Every row emitted for one expanded child — the tool row and each input
    /// entry — carries that child's click owner, so a click anywhere on the
    /// expanded block toggles exactly that child back to its collapsed summary.
    #[test]
    fn execute_010_expanded_child_rows_share_one_click_owner() {
        let call = ExecuteCall {
            tool: "bash".to_owned(),
            status: ExecuteCallStatus::Completed,
            input: Some(Map::from_iter([
                ("command".to_owned(), Value::String("echo hi".to_owned())),
                ("shell".to_owned(), Value::String("/bin/sh".to_owned())),
            ])),
        };
        let mut state = ExecuteChildState::new();
        // The only child is enumerated at index 0; the key uses that index.
        let key = ExecuteChildKey::new("m7", 3, 0);
        state.set_expanded(key.clone(), true);
        let rows = execute_children_rows(std::slice::from_ref(&call), &mut state, "m7", 3);
        assert_eq!(rows.len(), 3, "tool row + two inputs: {rows:?}");
        assert_eq!(state.owner_rows(), 3);
        for row in 0..3 {
            assert_eq!(state.owner_at(row), Some(&key), "owner of row {row}");
        }
        assert_eq!(state.owner_at(3), None);
    }

    /// Expansion flags are keyed by the full `(message_id, tool_index,
    /// child_index)` triple. Expanding one child must not expand the same child
    /// index in a different message or a different tool part, even when all
    /// parts carry an identical call.
    #[test]
    fn execute_010_expansion_is_scoped_per_message_and_tool() {
        let call = ExecuteCall {
            tool: "read".to_owned(),
            status: ExecuteCallStatus::Running,
            input: Some(Map::from_iter([("path".to_owned(), Value::String("a.rs".to_owned()))])),
        };
        let calls = std::slice::from_ref(&call);
        let mut state = ExecuteChildState::new();

        state.set_expanded(ExecuteChildKey::new("m1", 0, 0), true);
        let m1 = execute_children_rows(calls, &mut state, "m1", 0);
        assert_eq!(m1.len(), 2, "expanded child prints tool + one input: {m1:?}");
        assert_eq!(m1[0].0, "› read");
        assert_eq!(m1[1].0, "  path: a.rs");

        // Same child index, different message: still collapsed.
        let m2 = execute_children_rows(calls, &mut state, "m2", 0);
        assert_eq!(m2, vec![("› read [path=a.rs]".to_owned(), ChatRowClass::ToolResult)]);
        assert_eq!(state.owner_at(0), Some(&ExecuteChildKey::new("m2", 0, 0)));

        // Same message and child index, different tool part: still collapsed
        // until that part's own key is expanded.
        let tool1 = execute_children_rows(calls, &mut state, "m1", 1);
        assert_eq!(tool1, m2);
        state.set_expanded(ExecuteChildKey::new("m1", 1, 0), true);
        let tool1 = execute_children_rows(calls, &mut state, "m1", 1);
        assert_eq!(tool1, m1, "tool 1 expands independently of tool 0: {tool1:?}");

        // The first part's flag survived both repaints of the other scopes.
        let m1_again = execute_children_rows(calls, &mut state, "m1", 0);
        assert_eq!(m1_again, m1);
    }

    // ---- TOOL-011: dialog headings/fallbacks + classified code blocks -----

    #[test]
    fn execute_011_dialog_model_marks_pending_state() {
        let running = execute_dialog("running", "{}", "", false, None);
        assert!(running.pending);
        assert!(running.code.is_empty());
        assert_eq!(running.output, None);
        let streaming = execute_dialog("streaming", "{}", "", false, None);
        assert!(streaming.pending);
        let done = execute_dialog("completed", "{}", "", false, None);
        assert!(!done.pending);
        let failed = execute_dialog("error", "{}", "boom", true, None);
        assert!(!failed.pending);
    }

    #[test]
    fn execute_011_code_and_json_blocks_are_syntax_classified() {
        let code = "const a = 1\nreturn a";
        let json = "{\"ok\":true,\"name\":\"x\"}";
        let rows = execute_dialog_rows(code, Some(json), None, 80, 1, 400);
        let spans = execute_dialog_syntax_spans(code, Some(json), None, 80, 1, 400);
        assert_eq!(spans.len(), rows.len(), "spans align with rows");

        let keyword = spans[0]
            .iter()
            .find(|span| span.flags & crate::markdown_runs::SYN_KEYWORD != 0)
            .expect("`const` is a keyword");
        assert_eq!(keyword.start_cell, 2, "gutter cell + separating space");
        assert_eq!(&rows[0][keyword.start_cell..keyword.end_cell], "const");

        let json_row = spans
            .iter()
            .position(|row| row.iter().any(|span| span.flags & crate::markdown_runs::SYN_STRING != 0))
            .expect("JSON string span exists");
        let string = spans[json_row]
            .iter()
            .find(|span| span.flags & crate::markdown_runs::SYN_STRING != 0)
            .unwrap();
        assert_eq!(&rows[json_row][string.start_cell..string.end_cell], "\"ok\"");
    }

    #[test]
    fn execute_011_wrapped_code_keeps_spans_on_the_right_chunk() {
        let code = format!("return {}", "x".repeat(40));
        let rows = execute_dialog_rows(&code, None, None, 12, 1, 400);
        let spans = execute_dialog_syntax_spans(&code, None, None, 12, 1, 400);
        assert_eq!(rows.len(), spans.len());
        assert!(rows.len() > 1, "code wraps: {rows:?}");
        let keyword = spans[0]
            .iter()
            .find(|span| span.flags & crate::markdown_runs::SYN_KEYWORD != 0)
            .expect("`return` is a keyword");
        assert_eq!(&rows[0][keyword.start_cell..keyword.end_cell], "return");
        for (row, row_spans) in rows.iter().zip(&spans) {
            for span in row_spans {
                assert!(span.start_cell < span.end_cell);
                assert!(span.end_cell <= row.chars().count(), "span past row end: {span:?} {row:?}");
            }
        }
    }

    /// A single token longer than the dialog body width spans several wrapped
    /// chunks. Every chunk must keep its slice of the token's classifier span
    /// so painted code does not fall back to flat text mid-string.
    #[test]
    fn execute_011_long_token_span_survives_wrap() {
        let quoted = format!("\"{}\"", "x".repeat(30));
        let rows = execute_dialog_rows(&quoted, None, None, 12, 1, 400);
        let spans = execute_dialog_syntax_spans(&quoted, None, None, 12, 1, 400);
        assert_eq!(rows.len(), spans.len());
        assert!(rows.len() > 1, "one 32-cell token wraps into several rows: {rows:?}");
        for (index, row_spans) in spans.iter().enumerate() {
            assert!(
                row_spans.iter().any(|span| span.flags & crate::markdown_runs::SYN_STRING != 0),
                "chunk {index} keeps the string span: {row_spans:?} {rows:?}"
            );
            for span in row_spans {
                assert!(span.start_cell < span.end_cell);
                assert!(span.end_cell <= rows[index].chars().count(), "span past row: {span:?}");
            }
        }
    }

    /// TOOL-011: code and JSON blocks are routed through the classifier while
    /// the `Warnings:`/`Logs:` tail deliberately stays flat text. The span
    /// plan stays row-for-row aligned with the rendered rows across all three
    /// blocks, so the painter colours tokens only where upstream does.
    #[test]
    fn execute_011_code_and_json_classified_tail_plain() {
        let code = "const x = 1";
        let json = "{\"key\":\"value\"}";
        let rest = "Logs:\nplain tail";
        let rows = execute_dialog_rows(code, Some(json), Some(rest), 80, 1, 400);
        let spans = execute_dialog_syntax_spans(code, Some(json), Some(rest), 80, 1, 400);
        assert_eq!(rows.len(), spans.len(), "spans align with rendered rows");

        let code_row = rows.iter().position(|row| row.contains("const")).expect("code row");
        assert!(
            spans[code_row].iter().any(|span| span.flags & crate::markdown_runs::SYN_KEYWORD != 0),
            "code keyword classified: {:?}", spans[code_row]
        );
        let json_row = rows.iter().position(|row| row.contains("key")).expect("json row");
        assert!(
            spans[json_row].iter().any(|span| span.flags & crate::markdown_runs::SYN_STRING != 0),
            "JSON string classified: {:?}", spans[json_row]
        );

        let tail_rows: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.as_str() == "Logs:" || row.as_str() == "plain tail")
            .map(|(index, _)| index)
            .collect();
        assert_eq!(tail_rows.len(), 2, "tail rows rendered: {rows:?}");
        for index in tail_rows {
            assert!(spans[index].is_empty(), "tail row {index} stays plain: {:?}", spans[index]);
        }
    }

    /// The `max_rows` budget that bounds a hostile code payload applies to the
    /// flat rows and the classifier spans together, so a painter can never
    /// walk off the end of the truncated body.
    #[test]
    fn execute_011_dialog_body_and_spans_are_bounded_together() {
        let code = "line\n".repeat(20);
        let rows = execute_dialog_rows(&code, None, None, 40, 2, 5);
        let spans = execute_dialog_syntax_spans(&code, None, None, 40, 2, 5);
        assert_eq!(rows.len(), 5, "body clamped: {rows:?}");
        assert_eq!(spans.len(), rows.len(), "spans stay aligned under the clamp");
        assert!(rows.iter().all(|row| cells(row) > 0), "no empty gutter rows: {rows:?}");
    }
}
