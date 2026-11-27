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
//! existing [`ChatRowClass`] so the paint layer keeps owning colors, and there
//! are no new dependencies. Row rendering itself never does IO. The one
//! exception is a one-time, bounded, non-panicking read of the CLI's model
//! catalogue to seed [`default_model_catalog`] (TOOL-008): a subagent model
//! reference resolves to its catalog display name when the model is known and
//! keeps the raw `provider/model` reference otherwise, mirroring upstream
//! `subagentModelLabel(value, models)` at the selected OpenCode pin.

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

/// TOOL-010: stable identity of one execute child row. Expansion is a view
/// decision, keyed by the owning message id, the per-message `ToolState` part
/// index and the child's index in `metadata.toolCalls`, so a re-render or a
/// second execute part with the same children never shares an expand flag
/// (`routes/session/index.tsx:3400-3427`, `execute-metadata` fixture).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExecuteChildKey {
    pub message_id: String,
    pub tool_index: usize,
    pub child_index: usize,
}

impl ExecuteChildKey {
    #[must_use]
    pub fn new(message_id: impl Into<String>, tool_index: usize, child_index: usize) -> Self {
        Self { message_id: message_id.into(), tool_index, child_index }
    }
}

/// TOOL-010: the identity a click on an execute child row routes to. Children
/// are `metadata.toolCalls` entries, never child sessions ("Children are
/// metadata, not child sessions"), so every child resolves to its enclosing
/// execute tool — the row that opens `DialogExecute`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecuteOwner {
    pub message_id: String,
    pub tool_index: usize,
}

/// TOOL-010: per-view execute-child UI state. `expanded` carries the children
/// whose structured arguments are revealed; `click_owner` maps every child row
/// back to the enclosing execute tool so a click opens details, never a child
/// session. Both are bounded by the caller's rendering budget.
#[derive(Clone, Debug, Default)]
pub struct ExecuteUiState {
    pub expanded: std::collections::HashSet<ExecuteChildKey>,
    pub click_owner: std::collections::HashMap<ExecuteChildKey, ExecuteOwner>,
}

impl ExecuteUiState {
    #[must_use]
    pub fn is_expanded(&self, key: &ExecuteChildKey) -> bool {
        self.expanded.contains(key)
    }

    /// Flip one child's expand flag without touching any other child.
    pub fn toggle(&mut self, key: &ExecuteChildKey) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.clone());
        }
    }

    /// Bind a child row to its enclosing execute tool.
    pub fn set_owner(&mut self, key: ExecuteChildKey, owner: ExecuteOwner) {
        self.click_owner.insert(key, owner);
    }

    #[must_use]
    pub fn owner(&self, key: &ExecuteChildKey) -> Option<&ExecuteOwner> {
        self.click_owner.get(key)
    }
}

/// TOOL-010: render the `toolCalls` children of one execute part.
///
/// A collapsed child paints **only** [`execute_call_summary`]; an expanded
/// child prepends its tool name and prints every input entry — a string is
/// printed verbatim, every other JSON value through
/// `serde_json::to_string_pretty`. Expanding also binds each child row's click
/// owner to the enclosing execute tool (`message_id`, `tool_index`).
#[must_use]
pub fn execute_child_rows(
    calls: &[ExecuteCall],
    message_id: &str,
    tool_index: usize,
    state: &mut ExecuteUiState,
) -> Vec<ToolRow> {
    let mut rows = Vec::new();
    for (child_index, call) in calls.iter().enumerate() {
        if rows.len() >= MAX_TOOL_ROWS {
            break;
        }
        let key = ExecuteChildKey::new(message_id, tool_index, child_index);
        // Every child — expanded or collapsed — is owned by the root execute
        // tool, never by a child session.
        state.set_owner(
            key.clone(),
            ExecuteOwner { message_id: message_id.to_owned(), tool_index },
        );
        let class = if call.status == ExecuteCallStatus::Error {
            ChatRowClass::ToolError
        } else {
            ChatRowClass::ToolResult
        };
        let marker = if call.status == ExecuteCallStatus::Error { "✗" } else { "›" };
        if !state.is_expanded(&key) {
            rows.push((format!("{marker} {}", execute_call_summary(call)), class));
            continue;
        }
        // Expanded: prepend the tool name, then every input entry in order.
        rows.push((format!("{marker} {}", clip(&call.tool, MAX_FIELD_BYTES)), class));
        if let Some(input) = &call.input {
            for (name, value) in input.iter().take(MAX_EXECUTE_ARG_ROWS) {
                rows.extend(expanded_input_rows(name, value, class));
                if rows.len() >= MAX_TOOL_ROWS {
                    break;
                }
            }
        }
    }
    rows.truncate(MAX_TOOL_ROWS);
    rows
}

/// One expanded argument entry. Strings are verbatim (no JSON quotes);
/// numbers, booleans, arrays and objects use `to_string_pretty`, whose
/// continuation lines are indented so a multi-line value stays readable.
fn expanded_input_rows(name: &str, value: &Value, class: ChatRowClass) -> Vec<ToolRow> {
    let name = clip(name, MAX_FIELD_BYTES);
    let rendered = match value {
        Value::String(text) => clip(text, MAX_FIELD_BYTES),
        other => clip(
            &serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
            MAX_FIELD_BYTES * 2,
        ),
    };
    let mut lines = rendered.split('\n');
    let mut out = Vec::new();
    if let Some(first) = lines.next() {
        out.push((format!("  {name}: {first}"), class));
    }
    for line in lines {
        out.push((format!("      {line}"), class));
    }
    out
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
    tool_state_rows_spin_with_models(
        width,
        name,
        status,
        args_json,
        output,
        is_error,
        spin,
        &[],
    )
}

/// [`tool_state_rows_spin`] with the model catalogue threaded through
/// (TOOL-008). A subagent model reference resolves to its catalog display name
/// when `models` contains it and keeps the raw `provider/model` fallback
/// otherwise. An empty `models` slice is the no-catalogue path and is exactly
/// equivalent to [`tool_state_rows_spin`].
#[must_use]
pub fn tool_state_rows_spin_with_models(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
    spin: Option<u64>,
    models: &[ModelLabel],
) -> Vec<ToolRow> {
    rows(
        width,
        &tool_display_with_models(width, name, status, args_json, output, is_error, models),
        spin,
    )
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
    tool_result_rows_with_models(width, name, output, is_error, &[])
}

/// [`tool_result_rows`] with the model catalogue threaded through so every
/// tool-row entry point consults the same catalogue (TOOL-008). An unpaired
/// result carries no `args`/model, so there is no subagent label to resolve;
/// the parameter exists so this path stays consistent with the call/state
/// paths, and an empty slice keeps the raw-reference fallback.
#[must_use]
pub fn tool_result_rows_with_models(
    width: usize,
    name: &str,
    output: &str,
    is_error: bool,
    models: &[ModelLabel],
) -> Vec<ToolRow> {
    let status = if is_error { "error" } else { "completed" };
    let mut display = tool_display_with_models(width, name, status, "", output, is_error, models);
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

/// TOOL-002/004: the expanded disclosure body for a NON-execute tool row.
///
/// Upstream tool rows collapse to a one-line header; clicking a non-execute
/// row reveals this body (`packages/tui/src/routes/session/index.tsx:2757-2772`,
/// the tool-row disclosure). The content follows the row's terminal state:
///
/// - permission/denied rows show the FULL permission/denial message (muted,
///   never the red `✖ <name> failed:` row);
/// - failed rows show the FULL, **untruncated** error message (the inline
///   preview is bounded via [`EXECUTE_PREVIEW_LINES`], the expanded body is not);
/// - completed Generic rows render every top-level input value — strings
///   verbatim, all other JSON values through `serde_json::to_string_pretty`
///   (the upstream `JSON.stringify(value, null, 2)`) — followed by an `output:`
///   row when the tool result is non-empty. Nested JSON is confined to this
///   expanded body (TOOL-004); the collapsed label keeps only the flattened
///   primitive summary ([`primitive_input_summary`]).
///
/// Every emitted row uses [`BODY_INDENT`] (the blank icon column). Execute rows
/// are not passed here by the live view — a click on those opens `DialogExecute`
/// instead — but the model is a pure function of caller facts for any name.
#[must_use]
pub fn expanded_tool_rows(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
) -> Vec<ToolRow> {
    let mut rows: Vec<ToolRow> = Vec::new();
    let args = parse_args(args_json);
    let clean_output = strip(output);
    let mut state = classify_status(status, is_error);
    if state == ToolStatus::Error && is_denied_error(&clean_output) {
        state = ToolStatus::Denied;
    }

    // Permission/denied body: the full message, muted + strikethrough painted
    // by `ToolDenied`, never a red `✖ <name> failed:` row.
    if state == ToolStatus::Denied {
        let message = clean_output.trim();
        if !message.is_empty() {
            push_wrapped(
                &mut rows,
                width,
                message,
                BODY_INDENT,
                BODY_INDENT,
                ChatRowClass::ToolDenied,
            );
        }
        rows.truncate(MAX_TOOL_ROWS);
        return rows;
    }

    // Failed row: the full error message, not a bounded preview.
    if state == ToolStatus::Error {
        let message = clean_output.trim();
        let message = if message.is_empty() { "failed" } else { message };
        let line = format!("✖ {} failed: {}", clip(name, MAX_FIELD_BYTES), message);
        push_wrapped(
            &mut rows,
            width,
            &line,
            BODY_INDENT,
            BODY_INDENT,
            ChatRowClass::ToolError,
        );
        rows.truncate(MAX_TOOL_ROWS);
        return rows;
    }

    // Generic (plugin/MCP/unknown) completed rows: every input value, with the
    // output appended when present. Specialized tools already show their body
    // inline and add no further expanded details.
    if tool_kind(name) == ToolKind::Generic {
        if let Some(map) = &args {
            for (key, value) in map {
                let key = clip(key, MAX_FIELD_BYTES);
                let rendered = match value {
                    Value::String(text) => clip(text, MAX_FIELD_BYTES),
                    _ => serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
                };
                let line = format!("{key}: {rendered}");
                push_wrapped(
                    &mut rows,
                    width,
                    &line,
                    BODY_INDENT,
                    BODY_INDENT,
                    ChatRowClass::ToolResult,
                );
                if rows.len() >= MAX_TOOL_ROWS {
                    break;
                }
            }
        }
        if rows.len() < MAX_TOOL_ROWS {
            let output_text = clean_output.trim();
            if !output_text.is_empty() {
                let line = format!("output: {output_text}");
                push_wrapped(
                    &mut rows,
                    width,
                    &line,
                    BODY_INDENT,
                    BODY_INDENT,
                    ChatRowClass::ToolResult,
                );
            }
        }
    }
    rows.truncate(MAX_TOOL_ROWS);
    rows
}

/// Build the per-tool display model from caller facts only. Without a model
/// catalogue a subagent model reference keeps the raw `provider/model` fallback.
#[must_use]
pub fn tool_display(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
) -> ToolDisplay {
    tool_display_with_models(width, name, status, args_json, output, is_error, &[])
}

/// [`tool_display`] with the live model catalogue threaded through so a
/// subagent model reference resolves to its catalog display name (TOOL-008).
#[must_use]
pub fn tool_display_with_models(
    width: usize,
    name: &str,
    status: &str,
    args_json: &str,
    output: &str,
    is_error: bool,
    models: &[ModelLabel],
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
        ToolKind::Subagent => subagent_display(&args, state, models),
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
pub fn apply_tool_metadata(mut display: ToolDisplay, metadata_json: &str) -> ToolDisplay {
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
            let rows: Vec<ToolRow> = execute_calls(value)
                .iter()
                .map(|call| {
                    let (marker, class) = match call.status {
                        ExecuteCallStatus::Error => ("✗", ChatRowClass::ToolError),
                        _ => ("›", ChatRowClass::ToolResult),
                    };
                    let mut rows = vec![(
                        format!("{marker} {}", execute_call_summary(call)),
                        class,
                    )];
                    if let Some(input) = &call.input {
                        rows.extend(
                            input
                                .iter()
                                .filter_map(|(key, value)| {
                                    primitive_value(value).map(|value| {
                                        (
                                            format!("  {}: {}", clip(key, MAX_FIELD_BYTES), clip(&value, MAX_FIELD_BYTES)),
                                            class,
                                        )
                                    })
                                })
                                .take(MAX_EXECUTE_ARG_ROWS),
                        );
                    }
                    rows
                })
                .flatten()
                .take(MAX_TOOL_ROWS)
                .collect();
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
    models: &[ModelLabel],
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
        label.push_str(&format!(" · {}", subagent_model_label(&model, models)));
    }
    (icon, label)
}

/// One model-catalogue row used to resolve a subagent `provider/model`
/// reference to its display name, mirroring upstream `subagentModelLabel(value,
/// models)` (`packages/tui/src` at pin
/// `450e7b92412c780a7b5a75226bb8d49aaca24e22`). `reference` is the fully
/// qualified `providerID/id` (the form `native_setup::Model::qualified()` and
/// the daemon's `/api/models` emit); `name` is the display label painted when
/// the reference is known. Only those two strings are carried so every render
/// layer can build a catalogue without depending on the CLI's private model
/// types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelLabel {
    pub reference: String,
    pub name: String,
}

// Bounds mirrored from the live `/api/models` parser (`native_setup::catalogue`)
// so a corrupt/hostile body cannot seed unbounded names into a view: 8 MiB
// body, 5000 entries, 256-byte fields, control characters rejected.
const MAX_CATALOG_BYTES: usize = 8 * 1024 * 1024;
const MAX_CATALOG_MODELS: usize = 5000;
const MAX_CATALOG_FIELD_BYTES: usize = 256;

/// A usable provider id: non-empty, ASCII alphanumeric/`-`/`_`, at most 128
/// bytes (`native_setup::catalogue`). Rejecting other shapes keeps identity
/// identical to the live parser.
fn catalog_provider_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A usable model id or display name (`native_setup::catalogue`): non-empty,
/// at most 256 UTF-8 bytes and free of control characters.
fn catalog_field(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_CATALOG_FIELD_BYTES
        && !value.chars().any(char::is_control)
}

impl ModelLabel {
    /// Parse a live `/api/models` body (`{"models":[{provider_id,
    /// id|model_id, name}, ...]}`) with the same bounds/validation the producer
    /// uses. A malformed body yields no labels, so the raw-reference fallback
    /// applies and no name is invented. When `name` is absent it defaults to
    /// the model id, exactly like `native_setup::catalogue`, so a known live
    /// model without a display name still resolves to a name instead of
    /// silently falling back to its raw reference.
    #[must_use]
    pub fn from_models_json(body: &str) -> Vec<Self> {
        if body.len() > MAX_CATALOG_BYTES {
            return Vec::new();
        }
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(body) else {
            return Vec::new();
        };
        let Some(Value::Array(entries)) = root.get("models") else {
            return Vec::new();
        };
        if entries.len() > MAX_CATALOG_MODELS {
            return Vec::new();
        }
        let mut out = Vec::new();
        for entry in entries.iter().take(MAX_CATALOG_MODELS) {
            let Some(entry) = entry.as_object() else {
                continue;
            };
            let provider = entry
                .get("provider_id")
                .and_then(Value::as_str)
                .unwrap_or("openai");
            if !catalog_provider_id(provider) {
                continue;
            }
            let Some(id) = entry
                .get("model_id")
                .and_then(Value::as_str)
                .or_else(|| entry.get("id").and_then(Value::as_str))
            else {
                continue;
            };
            // The live producer defaults a missing name to the id; mirror it.
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(id);
            if !catalog_field(id) || !catalog_field(name) {
                continue;
            }
            let reference = format!("{provider}/{id}");
            if out.iter().any(|row: &Self| row.reference == reference) {
                continue;
            }
            out.push(Self {
                reference,
                name: name.to_owned(),
            });
        }
        out
    }
}

/// CLI data directory, mirroring `tui_entry::resolve_cli_data_dir` (kept local
/// so this display module has no dependency on that private helper).
fn cli_data_dir() -> Option<std::path::PathBuf> {
    if let Some(home) = std::env::var_os("OPENCODE_RK_HOME") {
        return Some(std::path::PathBuf::from(home));
    }
    if let Some(home) = std::env::var_os("HOME") {
        return Some(std::path::PathBuf::from(home).join(".local/share/opencode-rk"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return Some(std::path::PathBuf::from(home).join(".opencode-rk"));
    }
    None
}

/// Immutable production model catalogue (TOOL-008). Built once from the SAME
/// producer the CLI uses — `opencode_rk_catalog::Catalog::from_cache_or_bundled`
/// — so a synced, valid cache resolves its real models while a missing or
/// corrupt cache falls back to the bundled floor. Every fresh
/// [`crate::native_view_chat::ChatView`] seeds its per-view catalogue from this
/// snapshot, so a shipped subagent row resolves a known model to its display
/// name without any caller wiring. There is no process-global *mutable*
/// catalogue: a view may override its own copy with a caller-supplied catalogue
/// (e.g. the live `/api/models` list) through
/// [`crate::native_view_chat::ChatView::set_model_catalog`].
static DEFAULT_MODEL_CATALOG: std::sync::OnceLock<Vec<ModelLabel>> = std::sync::OnceLock::new();

/// The default subagent catalogue used to seed every fresh `ChatView`. Parses
/// the cache-or-bundled catalog through the real catalog producer with a
/// bounded cache read. Each provider's models are enumerated with the same
/// bounded `Catalog::search` (`limit: 500`, clamped by the producer) the CLI
/// itself uses for its `?limit=500` model fetch; per-provider counts in
/// models.dev stay well below that cap. `ModelSummary` carries the raw provider
/// and model ids (the same `providerID/id` form a subagent reference uses), so
/// lookups key on those ids rather than a resolved display id. A missing or
/// empty catalogue is honest: with no known models the raw-reference fallback
/// applies — no name is ever invented.
#[must_use]
pub fn default_model_catalog() -> &'static [ModelLabel] {
    DEFAULT_MODEL_CATALOG.get_or_init(|| {
        let cached = cli_data_dir().and_then(|dir| {
            crate::native_ui_preferences::read_bounded(
                &dir.join("catalog/models.dev.api.json"),
                MAX_CATALOG_BYTES,
                "models.dev provider catalog",
            )
            .ok()
            .flatten()
        });
        let catalog = opencode_rk_catalog::Catalog::from_cache_or_bundled(
            cached.as_deref().map(str::as_bytes),
        )
        .unwrap_or_default();
        let mut out: Vec<ModelLabel> = Vec::new();
        for provider in catalog.providers() {
            if out.len() >= MAX_CATALOG_MODELS {
                break;
            }
            // `Catalog::search` compares the raw provider map key, which is the
            // id the daemon emits and the form `ProviderSummary::id` carries
            // for virtually every provider; use that id directly.
            let models = catalog
                .search(&opencode_rk_catalog::CatalogQuery {
                    provider: Some(provider.id.as_str().to_owned()),
                    limit: 500,
                    ..opencode_rk_catalog::CatalogQuery::default()
                })
                .unwrap_or_default();
            for model in models {
                if out.len() >= MAX_CATALOG_MODELS {
                    break;
                }
                let reference = format!(
                    "{}/{}",
                    model.provider_id.as_str(),
                    model.model_id.as_str()
                );
                if out.iter().any(|row: &ModelLabel| row.reference == reference) {
                    continue;
                }
                out.push(ModelLabel {
                    reference,
                    name: model.name,
                });
            }
        }
        out
    })
}

/// Upstream `subagentModelLabel(value, models)`: resolve the `provider/model`
/// reference against `models` and show the catalog *name* when the model is
/// known, falling back to the raw `provider/model` reference when it is not. A
/// `#variant` suffix is preserved in either case. An empty catalogue is the
/// pre-TOOL-008 path and keeps the raw-reference fallback exactly.
#[must_use]
pub fn subagent_model_label(value: &str, models: &[ModelLabel]) -> String {
    let (reference, variant) = value.split_once('#').unwrap_or((value, ""));
    let base = models
        .iter()
        .find(|entry| entry.reference == reference)
        .map_or_else(|| reference.to_owned(), |entry| entry.name.clone());
    if variant.is_empty() {
        base
    } else {
        format!("{base} ({variant})")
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

/// TOOL-011: one painted execute-dialog body row plus the syntax token spans
/// for its code cells. `spans` carries `(start_cell, end_cell, syn_flag)`
/// cell intervals relative to `text` (gutter included), already split across
/// wrapped chunks, so a painter can apply the token color without ever
/// splitting a display cluster or renumbering a continuation row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecuteStyledRow {
    pub text: String,
    pub spans: Vec<(usize, usize, u32)>,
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
    execute_dialog_rows_styled(code, output_json, output_rest, width, digits, max_rows)
        .into_iter()
        .map(|row| row.text)
        .collect()
}

/// TOOL-011: [`execute_dialog_rows`] with the TypeScript capture set applied
/// to the code block and the JSON capture set applied to the output block.
/// The gutter and wrapping are byte-identical to the plain renderer; only the
/// per-cell `spans` are added.
#[must_use]
pub fn execute_dialog_rows_styled(
    code: &str,
    output_json: Option<&str>,
    output_rest: Option<&str>,
    width: usize,
    digits: usize,
    max_rows: usize,
) -> Vec<ExecuteStyledRow> {
    let digits = digits.max(1);
    let width = width.max(1);
    // Upstream row width (`dialog-execute.tsx:57-60`): the code budget is the
    // dialog body minus the gutter column and its separating cell.
    let code_width = width.saturating_sub(digits + 1).max(1);
    let mut rows = Vec::new();
    let guttered =
        |block: &str, classify: fn(&str) -> Vec<(usize, usize, u32)>, rows: &mut Vec<ExecuteStyledRow>| {
            let mut number = 0usize;
            for logical in block.split('\n') {
                number += 1;
                let tokens = classify(logical);
                let physical = wrap_cells_with_offsets(logical, code_width);
                let physical: Vec<(String, usize)> =
                    if physical.is_empty() { vec![(String::new(), 0)] } else { physical };
                for (offset, (row, start_cell)) in physical.iter().enumerate() {
                    if rows.len() >= max_rows {
                        return;
                    }
                    let gutter = if offset == 0 {
                        format!("{number:>digits$}")
                    } else {
                        " ".repeat(digits)
                    };
                    // The gutter plus its single separating space are painted
                    // before the code cell, so token spans start after them.
                    let shift = cells(&gutter).saturating_add(1);
                    let spans = token_spans_for_chunk(&tokens, *start_cell, cells(row), shift);
                    rows.push(ExecuteStyledRow {
                        text: format!("{gutter} {row}"),
                        spans,
                    });
                }
            }
        };
    if !code.is_empty() {
        // TOOL-011: the execute dialog uses the wider TypeScript capture set,
        // isolated from the base fenced-code classifier so ordinary markdown
        // is unaffected.
        guttered(code, crate::markdown_runs::typescript_token_cell_spans, &mut rows);
        if rows.len() >= max_rows { return rows; }
    }
    if let Some(json) = output_json {
        if !json.is_empty() {
            if rows.len() >= max_rows { return rows; }
            guttered(json, crate::markdown_runs::json_token_cell_spans, &mut rows);
        }
    }
    if rows.len() >= max_rows { return rows; }
    if let Some(rest) = output_rest {
        for logical in rest.split('\n') {
            if rows.len() >= max_rows {
                return rows;
            }
            for (chunk, _) in wrap_cells_with_offsets(logical, width) {
                if rows.len() >= max_rows {
                    return rows;
                }
                rows.push(ExecuteStyledRow { text: chunk, spans: Vec::new() });
            }
        }
    }
    rows
}

/// Intersect the logical-line token spans with one wrapped physical chunk and
/// shift them past the painted gutter. A token that straddles a wrap becomes
/// two adjacent spans, one per physical row; a token outside the chunk is
/// dropped, never stretched across the boundary.
fn token_spans_for_chunk(
    tokens: &[(usize, usize, u32)],
    chunk_start: usize,
    chunk_cells: usize,
    shift: usize,
) -> Vec<(usize, usize, u32)> {
    let chunk_end = chunk_start.saturating_add(chunk_cells);
    let mut out = Vec::new();
    for &(start, end, flags) in tokens {
        let from = start.max(chunk_start);
        let to = end.min(chunk_end);
        if from < to {
            out.push((from - chunk_start + shift, to - chunk_start + shift, flags));
        }
    }
    out
}

/// [`wrap_cells`] that also reports the cell offset of each chunk inside the
/// unwrapped logical line, so token spans can be mapped onto wrapped rows.
fn wrap_cells_with_offsets(text: &str, budget: usize) -> Vec<(String, usize)> {
    if budget == 0 || text.is_empty() {
        return vec![(text.to_owned(), 0)];
    }
    let mut out = Vec::new();
    let mut chunk = String::new();
    let mut used = 0usize;
    // Cumulative display cells consumed before the current chunk in the
    // unwrapped logical line — the offset token spans are measured against.
    let mut offset = 0usize;
    let mut visit = |glyph: &str, width: usize| {
        if used > 0 && used + width > budget {
            out.push((std::mem::take(&mut chunk), offset));
            offset += used;
            used = 0;
        }
        chunk.push_str(glyph);
        used += width;
    };
    visit_unpadded_cells(text, MAX_CELLS, &mut visit);
    if !chunk.is_empty() {
        out.push((chunk, offset));
    } else if out.is_empty() {
        out.push((String::new(), 0));
    }
    out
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
    // TOOL-003: the icon is a FIXED two-cell column that belongs only to the
    // first label row. Wrapped continuation chunks start after a blank icon
    // column (`BODY_INDENT` = four spaces), so a status glyph is never repeated
    // on a continuation row.
    push_wrapped(
        &mut out,
        width,
        &display.label,
        &header_prefix,
        BODY_INDENT,
        class,
    );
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
                push_wrapped(&mut out, width, line, BODY_INDENT, BODY_INDENT, *body_class);
                if out.len() >= MAX_TOOL_ROWS {
                    break;
                }
            }
        } else if let Some(error) = &display.error {
            let line = format!("✖ {} failed: {error}", display.name);
            push_wrapped(
                &mut out,
                width,
                &line,
                BODY_INDENT,
                BODY_INDENT,
                ChatRowClass::ToolError,
            );
        }
    } else {
        for (line, body_class) in &display.body {
            push_wrapped(&mut out, width, line, BODY_INDENT, BODY_INDENT, *body_class);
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

/// Append `text` as wrapped transcript rows. The FIRST emitted row uses
/// `prefix` (the label's `header_prefix`, which carries the fixed icon column);
/// every subsequent wrapped chunk uses `continuation_prefix` (a blank icon
/// column), so a status glyph is never repeated on a continuation row
/// (TOOL-003). Body rows pass the same `BODY_INDENT` for both, since their icon
/// column is blank on every row.
fn push_wrapped(
    rows_out: &mut Vec<ToolRow>,
    width: usize,
    text: &str,
    prefix: &str,
    continuation_prefix: &str,
    class: ChatRowClass,
) {
    if rows_out.len() >= MAX_TOOL_ROWS {
        return;
    }
    let clean = strip(text);
    let prefix_cells = cells(prefix).max(cells(continuation_prefix));
    let budget = if width == 0 {
        0
    } else {
        width.saturating_sub(prefix_cells).max(1)
    };
    // Only the label path switches from an icon-bearing prefix to a blank one.
    // A wrap boundary that lands exactly on a space must not leak that
    // separator past the blank icon column, or the continuation row would
    // start with five spaces instead of the required `^ {4}`. Body rows keep
    // their own leading whitespace (e.g. pretty-JSON indentation), so they are
    // never trimmed.
    let trim_continuation = prefix != continuation_prefix;
    let mut first = true;
    for raw in clean.split('\n') {
        let raw = raw.replace('\t', " ");
        if budget == 0 {
            let row_prefix = if first { prefix } else { continuation_prefix };
            rows_out.push((format!("{row_prefix}{raw}"), class));
            first = false;
        } else {
            for chunk in wrap_cells(&raw, budget) {
                let row_prefix = if first { prefix } else { continuation_prefix };
                let rendered: &str = if first || !trim_continuation {
                    &chunk
                } else {
                    chunk.trim_start_matches(' ')
                };
                rows_out.push((truncate_cells(&format!("{row_prefix}{rendered}"), width), class));
                first = false;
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
        let display = apply_tool_metadata(
            tool_display(80, "execute", "running", "{}", "", false),
            &json!({"toolCalls": tool_calls}).to_string(),
        );
        assert_eq!(
            display.body,
            vec![
                ("› read [enabled=true, path=a.rs, retries=2]".to_owned(), ChatRowClass::ToolResult),
                ("  enabled: true".to_owned(), ChatRowClass::ToolResult),
                ("  path: a.rs".to_owned(), ChatRowClass::ToolResult),
                ("  retries: 2".to_owned(), ChatRowClass::ToolResult),
            ]
        );
        assert!(display.body.iter().all(|(row, _)| !row.contains("nested")));
    }

    #[test]
    fn execute_children_and_error_preview() {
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

    // TOOL-008: a missing model override adds NO model label. With the live
    // catalogue threaded in, a known model reference resolves to its catalog
    // display name (variant preserved), while an unknown reference keeps the
    // raw `provider/model` fallback (`subagentModelLabel(value, models)`,
    // `index.tsx` subagent tool rows).
    #[test]
    fn subagent_missing_model_override_adds_no_model_label() {
        let plain = label("subagent", "completed", json!({"agent": "build", "description": "x"}));
        assert!(!plain.label.contains('·'), "{}", plain.label);

        // No catalogue (the plain `tool_display` path) keeps the raw-reference
        // fallback, preserving the pre-TOOL-008 contract.
        assert_eq!(subagent_model_label("openai/gpt-5", &[]), "openai/gpt-5");

        let catalog = [ModelLabel {
            reference: "openai/gpt-5".into(),
            name: "GPT-5".into(),
        }];
        let known = tool_display_with_models(
            80,
            "subagent",
            "completed",
            &json!({"agent": "build", "description": "x", "model": "openai/gpt-5#high"}).to_string(),
            "",
            false,
            &catalog,
        );
        assert_eq!(known.label, "Build Subagent — x · GPT-5 (high)");
        let unknown = tool_display_with_models(
            80,
            "subagent",
            "completed",
            &json!({"agent": "build", "description": "x", "model": "9router/unlisted#high"}).to_string(),
            "",
            false,
            &catalog,
        );
        assert_eq!(unknown.label, "Build Subagent — x · 9router/unlisted (high)");
    }

    // TOOL-008: `subagentModelLabel(value, models)` resolves a known reference
    // to its catalog name and keeps the raw reference for an unknown one; a
    // `#variant` suffix survives either case (`packages/tui/src`).
    #[test]
    fn subagent_model_label_resolves_known_and_falls_back_unknown() {
        let catalog = [
            ModelLabel { reference: "openai/gpt-5".into(), name: "GPT-5".into() },
            ModelLabel { reference: "9router/dsv41".into(), name: "DeepSeek V4.1 Free".into() },
        ];
        assert_eq!(subagent_model_label("openai/gpt-5", &catalog), "GPT-5");
        assert_eq!(subagent_model_label("openai/gpt-5#high", &catalog), "GPT-5 (high)");
        assert_eq!(subagent_model_label("9router/dsv41#fast", &catalog), "DeepSeek V4.1 Free (fast)");
        assert_eq!(subagent_model_label("9router/unlisted", &catalog), "9router/unlisted");
        assert_eq!(subagent_model_label("9router/unlisted#high", &catalog), "9router/unlisted (high)");
        // No catalog: exact pre-TOOL-008 fallback with the variant preserved.
        assert_eq!(subagent_model_label("anthropic/claude#thinking", &[]), "anthropic/claude (thinking)");
    }

    // TOOL-008: the live `/api/models` catalogue is parsed with the same
    // bounded validation the producer uses. A missing `name` defaults to the
    // model id (as `native_setup::catalogue` does), malformed bodies invent no
    // names, and custom providers are covered when present in the body.
    #[test]
    fn subagent_model_label_from_live_catalogue() {
        let body = r#"{"models":[
            {"provider_id":"openai","model_id":"gpt-5","name":"GPT-5"},
            {"provider_id":"9router","id":"dsv41","name":"DeepSeek V4.1 Free"},
            {"provider_id":"anthropic","model_id":"claude"}
        ]}"#;
        let catalog = ModelLabel::from_models_json(body);
        assert_eq!(catalog.len(), 3);
        assert_eq!(subagent_model_label("openai/gpt-5", &catalog), "GPT-5");
        assert_eq!(
            subagent_model_label("9router/dsv41#fast", &catalog),
            "DeepSeek V4.1 Free (fast)"
        );
        // Missing name defaults to the model id, never the raw fallback.
        assert_eq!(subagent_model_label("anthropic/claude", &catalog), "claude");
        assert_eq!(subagent_model_label("9router/unlisted", &catalog), "9router/unlisted");
        // A malformed/oversized body must not invent catalogue names.
        assert!(ModelLabel::from_models_json("not json").is_empty());
        assert_eq!(
            subagent_model_label("openai/gpt-5", &ModelLabel::from_models_json("not json")),
            "openai/gpt-5"
        );
    }

    // TOOL-008: the production seed is an immutable, stable snapshot built
    // from the real cache-or-bundled producer. It never asserts a non-empty
    // catalogue (a fresh install with no synced cache legitimately has no
    // known models), and it never invents a name for an unknown reference.
    #[test]
    fn default_catalog_is_stable_and_never_invents_names() {
        let seed = default_model_catalog();
        assert_eq!(default_model_catalog().len(), seed.len());
        for row in seed.iter().take(8) {
            assert_eq!(subagent_model_label(&row.reference, seed), row.name);
        }
        assert_eq!(
            subagent_model_label("tool008-probe/unlisted-model", seed),
            "tool008-probe/unlisted-model"
        );
    }

    // TOOL-008 secondary: every tool-row entry point consults the same
    // catalogue. The spinner and result wrappers have explicit with_models
    // variants so a subagent row resolves its name there too.
    #[test]
    fn subagent_catalogue_reaches_result_and_spinner_row_paths() {
        let catalog = [ModelLabel {
            reference: "openai/gpt-5".into(),
            name: "GPT-5".into(),
        }];
        let args = r#"{"agent":"build","description":"x","model":"openai/gpt-5"}"#;

        let spinner = tool_state_rows_spin_with_models(
            80, "subagent", "completed", args, "", false, None, &catalog,
        );
        assert!(
            spinner.iter().any(|(row, _)| row.contains("GPT-5")),
            "spinner row must resolve the catalog name: {spinner:?}"
        );
        let plain = tool_state_rows_spin(80, "subagent", "completed", args, "", false, None);
        assert!(
            !plain.iter().any(|(row, _)| row.contains("GPT-5")),
            "wrapper without a catalogue must not invent a name: {plain:?}"
        );
        // The unpaired-result overload accepts a catalogue without panicking
        // (it carries no args/model, so it cannot paint a model label).
        let _ = tool_result_rows_with_models(80, "subagent", "", false, &catalog);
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

    // TOOL-004: the collapsed primitive summary stays on one line, while the
    // expanded disclosure body renders EVERY input value (strings verbatim,
    // everything else two-space pretty JSON) and appends `output:` when
    // present. Nested JSON is confined to the expanded body.
    #[test]
    fn generic_arguments_flatten_expanded_body_renders_each_value_and_output() {
        let args = json!({
            "uri": "db://x",
            "page": 2,
            "verbose": true,
            "config": {"nested": [1, 2, 3]},
            "tags": ["a", "b"]
        });
        // Collapsed label: primitives only, nested JSON excluded.
        let collapsed = label("mcp__fixture", "completed", args.clone());
        assert_eq!(collapsed.label, "mcp__fixture [page=2, uri=db://x, verbose=true]");
        assert!(!collapsed.label.contains("nested"), "{:?}", collapsed.label);

        let rows = expanded_tool_rows(
            80,
            "mcp__fixture",
            "completed",
            &args.to_string(),
            "done output",
            false,
        );
        let text: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(text.iter().any(|row| row.contains("uri: db://x")), "{text:?}");
        assert!(text.iter().any(|row| row.contains("page: 2")), "{text:?}");
        assert!(text.iter().any(|row| row.contains("verbose: true")), "{text:?}");
        // Nested JSON is confined to the expanded body and pretty-printed.
        assert!(text.iter().any(|row| row.contains("config: {")), "{text:?}");
        assert!(text.iter().any(|row| row.contains("\"nested\"")), "{text:?}");
        assert!(text.iter().any(|row| row.contains("tags: [")), "{text:?}");
        // Output row present only when the result is non-empty.
        assert!(text.iter().any(|row| row.contains("output: done output")), "{text:?}");
        // Every expanded row uses the blank icon column.
        assert!(rows.iter().all(|(row, _)| row.starts_with(BODY_INDENT)), "{rows:?}");

        let no_output = expanded_tool_rows(
            80,
            "mcp__fixture",
            "completed",
            &args.to_string(),
            "",
            false,
        );
        assert!(!no_output.iter().any(|(row, _)| row.contains("output:")), "{no_output:?}");
    }

    // TOOL-004: a Generic part with no input arguments exposes only its result
    // in the expanded body; with neither arguments nor result it exposes
    // nothing at all. The `output:` row is gated strictly on non-empty output.
    #[test]
    fn generic_arguments_flatten_empty_args_only_output_in_expanded_body() {
        let rows = expanded_tool_rows(80, "mcp__fixture", "completed", "{}", "just output", false);
        let text: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert_eq!(text, vec!["    output: just output"], "{text:?}");
        assert!(
            rows.iter().all(|(_, class)| *class == ChatRowClass::ToolResult),
            "{rows:?}"
        );

        let empty = expanded_tool_rows(80, "mcp__fixture", "completed", "{}", "", false);
        assert!(empty.is_empty(), "{empty:?}");
    }

    // TOOL-004: every primitive JSON value (including `false`, `0` and `null`)
    // renders verbatim in the expanded body, and nested values use the
    // two-space indentation of `serde_json::to_string_pretty`. The body's blank
    // icon column adds four more cells, so a nested member starts at six.
    #[test]
    fn generic_arguments_flatten_renders_false_zero_null_and_nested_pretty() {
        let args = json!({
            "flag": false,
            "zero": 0,
            "nil": null,
            "nested": {"a": 1}
        });
        let rows = expanded_tool_rows(80, "mcp__fixture", "completed", &args.to_string(), "", false);
        let text: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert!(text.iter().any(|row| row.contains("flag: false")), "{text:?}");
        assert!(text.iter().any(|row| row.contains("zero: 0")), "{text:?}");
        assert!(text.iter().any(|row| row.contains("nil: null")), "{text:?}");
        // Body indent (4) + `to_string_pretty` indent (2) preserves the nested
        // member's indentation — it is never flattened onto the header row.
        assert!(text.iter().any(|row| row.starts_with("      \"a\": 1")), "{text:?}");
        assert!(rows.iter().all(|(row, _)| row.starts_with(BODY_INDENT)), "{rows:?}");
    }

    // TOOL-002: a permission/denied row's expanded body carries the full
    // permission/denial message with the muted strikethrough class, never a
    // red `✖ <name> failed:` error row.
    #[test]
    fn denied_expanded_body_shows_full_permission_message() {
        let rows = expanded_tool_rows(
            80,
            "write",
            "error",
            "{}",
            "rejected permission for this path by policy rule specified a rule",
            true,
        );
        assert!(
            rows.iter().all(|(_, class)| *class == ChatRowClass::ToolDenied),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|(row, _)| row.contains("rejected permission for this path")),
            "{rows:?}"
        );
        assert!(rows.iter().all(|(row, _)| !row.contains("failed")), "{rows:?}");

        // An explicit `denied` transport status is classified identically.
        let explicit = expanded_tool_rows(
            80,
            "bash",
            "denied",
            "{}",
            "user dismissed the request",
            false,
        );
        assert!(
            explicit.iter().any(|(row, _)| row.contains("user dismissed the request")),
            "{explicit:?}"
        );
        assert!(explicit.iter().all(|(_, class)| *class == ChatRowClass::ToolDenied));
    }

    // TOOL-002: every line of a multi-line denial stays in the expanded body
    // under the blank icon column, all with the muted strikethrough class.
    #[test]
    fn denied_expanded_multiline_body_keeps_every_line() {
        let message = "rejected permission line one\nline two\nline three";
        let rows = expanded_tool_rows(80, "write", "error", "{}", message, true);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows.iter().all(|(row, _)| row.starts_with(BODY_INDENT)), "{rows:?}");
        assert!(
            rows.iter().all(|(_, class)| *class == ChatRowClass::ToolDenied),
            "{rows:?}"
        );
        assert!(rows.iter().any(|(row, _)| row.contains("line three")), "{rows:?}");
    }

    // TOOL-002: the inline execute preview is bounded to four lines, but a
    // failed row's expanded body keeps the FULL untruncated error message.
    #[test]
    fn execute_failed_row_expanded_body_keeps_full_error() {
        let full = "e1\ne2\ne3\ne4\ne5\nfull detail at the end";
        let inline = tool_state_rows(80, "execute", "error", "{}", full, true);
        assert!(
            !inline.iter().any(|(row, _)| row.contains("full detail at the end")),
            "{inline:?}"
        );

        let expanded = expanded_tool_rows(80, "execute", "error", "{}", full, true);
        assert!(
            expanded.iter().any(|(row, _)| row.contains("full detail at the end")),
            "{expanded:?}"
        );
        assert!(
            expanded.iter().any(|(_, class)| *class == ChatRowClass::ToolError),
            "{expanded:?}"
        );
        assert!(expanded.iter().all(|(row, _)| row.starts_with(BODY_INDENT)), "{expanded:?}");
    }

    // TOOL-003: wrapped label continuations start after the fixed two-cell
    // icon column (`^ {4}`, a blank icon column) and never repeat a status
    // glyph. Only the first row carries the icon.
    #[test]
    fn wrapped_label_continuations_use_blank_icon_column_without_status_glyph() {
        let args = json!({
            "pattern": "a-very-long-pattern-name-that-wraps",
            "path": "deeply/nested/directory"
        });
        let rows = tool_state_rows(30, "glob", "completed", &args.to_string(), "", false);
        assert!(rows.len() > 1, "{rows:?}");
        assert!(rows[0].0.contains('✱'), "first row keeps the status glyph: {:?}", rows[0]);

        let glyphs = ['✱', '✓', '✗', '⚙', '✖', '%', '$', '→', '←', '◈', '│', '↳', '#'];
        for (row, _) in &rows[1..] {
            assert!(row.starts_with("    "), "continuation starts with four spaces: {row:?}");
            assert!(!row.starts_with("     "), "exactly four leading spaces (blank icon): {row:?}");
            for glyph in glyphs {
                assert!(!row.contains(glyph), "no status glyph {glyph} on continuation: {row:?}");
            }
        }
    }

    // TOOL-003: a wrap boundary that falls exactly on a space must still emit
    // a continuation row beginning with exactly four spaces (`^ {4}`). The
    // separator is consumed by the wrap, never painted after the blank icon
    // column as a fifth leading space.
    #[test]
    fn wrapped_label_continuation_is_exactly_four_spaces_at_space_boundary() {
        let mut rows = Vec::new();
        push_wrapped(&mut rows, 10, "aaaaaa bbbb", "  ✱ ", BODY_INDENT, ChatRowClass::ToolResult);
        assert!(rows.len() >= 2, "{rows:?}");
        assert!(rows[0].0.contains("aaaaaa"), "first row keeps the icon: {:?}", rows[0]);
        for (row, _) in &rows[1..] {
            assert!(row.starts_with("    "), "continuation has blank icon column: {row:?}");
            assert!(!row.starts_with("     "), "no leaked separator space: {row:?}");
        }
    }

    /// TOOL-010: a collapsed execute child paints only its summary; no input
    /// entry, nested or primitive, leaks into the inline row.
    #[test]
    fn execute_child_collapsed_renders_only_summary() {
        let calls = execute_calls(&json!([
            {"tool": "read", "status": "running", "input": {"path": "a.rs", "n": 2}},
            {"tool": "grep", "status": "error", "input": {"pattern": "x"}}
        ]));
        let mut state = ExecuteUiState::default();
        let rows = execute_child_rows(&calls, "m1", 3, &mut state);
        assert_eq!(
            rows,
            vec![
                ("› read [n=2, path=a.rs]".to_owned(), ChatRowClass::ToolResult),
                ("✗ grep [pattern=x]".to_owned(), ChatRowClass::ToolError),
            ]
        );
        assert!(state.expanded.is_empty(), "collapsed children add no expand flag");
    }

    /// TOOL-010: an expanded child prepends its tool name and prints every
    /// input entry — strings verbatim, other JSON values pretty-printed —
    /// including nested values that never appear in the collapsed summary.
    #[test]
    fn execute_child_expanded_prints_every_input_entry() {
        let calls = execute_calls(&json!([
            {"tool": "read", "status": "completed", "input": {
                "path": "a.rs",
                "count": 2,
                "enabled": true,
                "options": {"nested": [1, 2]}
            }}
        ]));
        let mut state = ExecuteUiState::default();
        state.toggle(&ExecuteChildKey::new("m1", 0, 0));
        let rows = execute_child_rows(&calls, "m1", 0, &mut state);
        let texts: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
        assert_eq!(texts[0], "› read", "expanded child prepends the tool name");
        assert!(texts.contains(&"  count: 2"), "{texts:?}");
        assert!(texts.contains(&"  enabled: true"), "{texts:?}");
        assert!(texts.contains(&"  path: a.rs"), "{texts:?}");
        assert!(texts.iter().any(|row| row.contains("\"nested\"")), "nested JSON is pretty-printed: {texts:?}");
        assert!(texts.iter().all(|row| !row.contains("\"a.rs\"")), "string is verbatim, not JSON-quoted");
        assert!(rows.iter().all(|(_, class)| *class == ChatRowClass::ToolResult));
    }

    /// TOOL-010: every child row's click owner is the enclosing execute tool —
    /// never a child session — and expand flags are isolated per
    /// (message id, tool index, child index).
    #[test]
    fn execute_child_click_owner_routes_to_root_tool() {
        let calls = execute_calls(&json!([
            {"tool": "read", "status": "running", "input": {}},
            {"tool": "grep", "status": "running", "input": {}}
        ]));
        let mut state = ExecuteUiState::default();
        let _ = execute_child_rows(&calls, "m1", 7, &mut state);
        assert_eq!(state.click_owner.len(), 2);
        for index in 0..2 {
            let key = ExecuteChildKey::new("m1", 7, index);
            assert_eq!(
                state.owner(&key),
                Some(&ExecuteOwner { message_id: "m1".into(), tool_index: 7 }),
                "child {index} resolves to the root execute tool"
            );
        }
        // Expanding one child does not expand another message/tool's child.
        state.toggle(&ExecuteChildKey::new("m1", 7, 0));
        assert!(state.is_expanded(&ExecuteChildKey::new("m1", 7, 0)));
        assert!(!state.is_expanded(&ExecuteChildKey::new("m1", 7, 1)));
        assert!(!state.is_expanded(&ExecuteChildKey::new("m2", 7, 0)));
        assert!(!state.is_expanded(&ExecuteChildKey::new("m1", 8, 0)));
    }

    /// TOOL-011: the TypeScript and JSON capture sets paint token spans past
    /// the shared gutter, wrap without dropping a token, and keep the plain
    /// renderer byte-identical.
    #[test]
    fn execute_dialog_styled_rows_carry_token_spans_and_gutters() {
        use crate::markdown_runs::{SYN_CONSTANT, SYN_KEYWORD, SYN_PROPERTY};
        let rows = execute_dialog_rows_styled(
            "const a = 1",
            Some("{\"ok\":true}"),
            None,
            80,
            1,
            100,
        );
        assert_eq!(rows[0].text, "1 const a = 1");
        assert!(
            rows[0].spans.iter().any(|(start, _, flags)| *flags == SYN_KEYWORD && *start == 2),
            "keyword starts after the one-digit gutter and its space: {:?}",
            rows[0].spans
        );
        assert_eq!(rows[1].text, "1 {\"ok\":true}");
        assert!(rows[1].spans.iter().any(|(_, _, flags)| *flags == SYN_PROPERTY), "{:?}", rows[1]);
        assert!(rows[1].spans.iter().any(|(_, _, flags)| *flags == SYN_CONSTANT), "{:?}", rows[1]);
        assert_eq!(
            execute_dialog_rows("const a = 1", Some("{\"ok\":true}"), None, 80, 1, 100),
            rows.iter().map(|row| row.text.clone()).collect::<Vec<_>>(),
            "plain and styled renderers agree on gutters and wrapping"
        );

        // A token straddling a wrap is split across physical rows and the
        // continuation gutter stays blank.
        let wrapped = execute_dialog_rows_styled("const abcdef", None, None, 6, 1, 100);
        assert_eq!(wrapped.len(), 3, "{wrapped:?}");
        assert!(wrapped[0].spans.iter().any(|(_, _, flags)| *flags == SYN_KEYWORD));
        assert!(wrapped[1].spans.iter().any(|(_, _, flags)| *flags == SYN_KEYWORD));
        assert!(wrapped[1].text.starts_with("  "), "blank continuation gutter: {}", wrapped[1].text);
    }
}
