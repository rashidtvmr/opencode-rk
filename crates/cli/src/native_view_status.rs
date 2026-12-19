#![forbid(unsafe_code)]
//! Right-pane Status + MCP view — SOURCE-PROPOSAL-UNINTEGRATED.
//!
//! Pure, bounded renderer over caller-confirmed daemon snapshots. No IO, no
//! clock, no threads, no backend registry, no new HTTP route, no metrics, no
//! persistence: the caller GETs `GET /api/mcp` (name-keyed status map,
//! `crates/server/src/mcp_http.rs`) plus the read-only native session /
//! provider / model / context snapshot, then feeds confirmed values here.
//!
//! Honesty rules baked into this type:
//! * every field renders either its confirmed value or `Unavailable`;
//!   `connected` is never asserted without a caller-confirmed observation
//!   (`set_connection` is only called after an ACK, `set_connection_unknown`
//!   retracts it, and connection/reconnect snapshots are reconciled by the
//!   caller — this view never self-heals). The model label is three-state:
//!   not observed → `Unavailable`, confirmed no-selection → exact
//!   `model: unset` (canonical native label, `tui_entry.rs:636`), confirmed
//!   selection → `model: <label>`);
//! * `apply_mcp` accepts the typed upstream status union
//!   (`connected | disabled | failed | needs_auth | needs_client_registration`,
//!   pinned `packages/opencode/src/mcp/index.ts` `Status`), rejects anything
//!   else **atomically**: the last good map stays installed, the snapshot is
//!   marked stale, and the bounded reason is returned;
//! * error material is reduced to a bounded stable code — raw error text,
//!   env, command, header or token material can never be rendered because
//!   unknown entry fields are rejected outright;
//! * before the first ACK the MCP section renders `Loading/Unavailable`;
//!   a confirmed fresh `{}` renders `No servers`.
//!
//! Actions are *intents only*: [`McpIntent`] carries no side effect. The
//! caller performs the GET/POST and applies the confirmed response through
//! [`StatusView::apply_mcp`] before any status line changes. `connect` is
//! currently 501 `mcp_connect_unsupported` in this daemon build
//! (`mcp_http.rs`), so it is rendered as unsupported — never a success
//! button.

use crate::native_transcript::strip_ansi;
use crate::native_view_chat::MAX_INPUT_ROW_BYTES;
use opencode_rk_contracts::SessionId;
use serde_json::Value;
use opencode_rk_sessions::{validate_todos, Todo};

// The composed information sidebar lives in its own module (upstream
// `routes/session/sidebar.tsx` + `feature-plugins/sidebar/*`). It is
// registered here rather than in `main.rs` so the whole P07 composition stays
// on this package's owned file set; the canonical path is
// `crate::native_view_status::native_sidebar`. Do not also declare
// `mod native_sidebar;` in `main.rs`: the same file cannot be loaded twice.
//
// This module only projects confirmed facts into that model (`with_sidebar`)
// and paints every row it returns (`render_sidebar_styled`); composition,
// thresholds, disclosure and footer rules live in `native_sidebar`. A child
// session owns no information sidebar at all: the composition root suppresses
// the pane before any projection runs (`native_view.rs` `parent_session`,
// `LAY-09`), so there is no sidebar state for this view to render there.
#[path = "native_sidebar.rs"]
pub mod native_sidebar;

#[cfg(test)]
mod measured_context_regression {
    use super::StatusView;

    #[test]
    fn measured_context_survives_unknown_limit_without_double_counting_subsets() {
        let mut view = StatusView::default();
        view.set_usage(120, 30, Some(40), Some(10), None);
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|row| row == "context: used=150 window=unreported"));
        let sidebar = view.render_sidebar(120, 30).join("\n");
        assert!(sidebar.contains("150 tokens"));
        assert!(!sidebar.contains("0%"));

        view.set_context_window(Some(200_000));
        assert!(view.render(120, 30).iter().any(|row| row == "context: used=150 window=200000"));
        view.set_context_window(None);
        assert!(view.render(120, 30).iter().any(|row| row == "context: used=150 window=unreported"));
        view.clear_usage();
        assert!(view.render(120, 30).iter().any(|row| row == "context: Unavailable"));
    }

    /// P11: the per-frame selected-model notification is display state, not
    /// usage authority. A render frame must never rebind the context
    /// denominator established by the usage-producing model. The measured
    /// total and the producer's exact limit (or its absence) survive any
    /// number of later frames carrying a different selected model.
    #[test]
    fn render_frames_never_clobber_usage_producer_window() {
        let mut view = StatusView::default();
        // Usage arrives from a producer whose catalog limit is 50K.
        view.set_usage(10_000, 0, None, None, Some(50_000));
        assert_eq!(view.usage_status_label().as_deref(), Some("10.0K (20%)"));

        // The render loop calls set_render_context_window every frame with the
        // currently selected model's limit. That notification must be inert:
        // the producer's 50K denominator is never replaced.
        for selected in [Some(200_000), None, Some(1_000_000), Some(8_192)] {
            view.set_render_context_window(selected);
            assert_eq!(
                view.usage_status_label().as_deref(),
                Some("10.0K (20%)"),
                "selected-model render frame must not replace the usage producer window",
            );
        }
        assert!(view
            .render(120, 30)
            .iter()
            .any(|row| row == "context: used=10000 window=50000"));

        // An unknown producer (no exact limit) keeps the measured total with
        // NO fabricated percentage, even when render frames report a limit.
        let mut unknown = StatusView::default();
        unknown.set_usage(250, 250, None, None, None);
        assert_eq!(unknown.usage_status_label().as_deref(), Some("500"));
        for selected in [Some(200_000), Some(8_192), None] {
            unknown.set_render_context_window(selected);
            assert_eq!(
                unknown.usage_status_label().as_deref(),
                Some("500"),
                "selected model must not fabricate a percentage denominator",
            );
        }
        assert!(unknown
            .render(120, 30)
            .iter()
            .any(|row| row == "context: used=500 window=unreported"));
    }
}

/// Maximum MCP entries accepted from one snapshot (daemon registry cap).
pub const MAX_MCP_ENTRIES: usize = 64;
/// Maximum MCP server-name bytes (`MAX_ID_LEN` in `mcp_lifecycle.rs`).
pub const MAX_NAME_BYTES: usize = 128;
/// Maximum error-code bytes (`MAX_ERROR_CODE_LEN` in `mcp_lifecycle.rs`).
pub const MAX_ERROR_CODE_BYTES: usize = 64;
/// Maximum chars rendered for any caller-supplied field value.
pub const MAX_FIELD_CHARS: usize = 128;
/// Hard cap on rows produced by one render.
pub const MAX_ROWS: usize = 256;
pub const MAX_TODOS: usize = 100;
const MAX_TODO_COLLECTION_BYTES: usize = 60 * 1024;
/// Stable code shown when raw error material is not a safe bounded code.
const INTERNAL_CODE: &str = "internal";
/// Honest default while no MCP snapshot has been acknowledged.
const LOADING: &str = "Loading/Unavailable";
/// Honest empty result for a confirmed fresh `{}` map.
const NO_SERVERS: &str = "No servers";
/// Honest default for a field the caller never confirmed.
const UNAVAILABLE: &str = "Unavailable";
/// Whether this daemon build implements `POST /api/mcp/{name}/connect`.
pub const CONNECT_SUPPORTED: bool = false;

/// One parsed, bounded MCP entry from a confirmed status map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpEntry {
    pub name: String,
    pub status: McpStatus,
    /// `Some` only for an authenticated session projection. `None` means
    /// this entry came from the global registry and has no toggle authority.
    pub included: Option<bool>,
}

/// Typed upstream status union (`packages/opencode/src/mcp/index.ts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpStatus {
    /// SIDE-07: the upstream `pending` member
    /// (`packages/schema/src/mcp.ts:72-88`), emitted while a server is still
    /// connecting. Renders the live "Connecting" sidebar row.
    Pending,
    Connected,
    Disabled,
    Failed { error: String },
    NeedsAuth,
    NeedsClientRegistration { error: String },
}

impl McpStatus {
    /// Wire-exact lowercase status word.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            McpStatus::Connected => "connected",
            McpStatus::Disabled => "disabled",
            McpStatus::Failed { .. } => "failed",
            McpStatus::NeedsAuth => "needs_auth",
            McpStatus::NeedsClientRegistration { .. } => "needs_client_registration",
            McpStatus::Pending => "pending",
        }
    }

    /// Bounded safe error code, when this status carries one.
    #[must_use]
    pub fn error_code(&self) -> Option<&str> {
        match self {
            McpStatus::Failed { error } | McpStatus::NeedsClientRegistration { error } => {
                Some(error.as_str())
            }
            _ => None,
        }
    }

    /// SIDE-08: the exact `DialogMcp` status footer word
    /// (`component/dialog-mcp.tsx:24-37`). Upstream's `Status` renders
    /// `Connecting …` while loading/pending, `Connected ✓`, `Failed !`,
    /// `Sign in required →`, and falls back to `Disabled ○` for every other
    /// state — including the opencode-rk-only `needs_client_registration`,
    /// which upstream has no branch for.
    #[must_use]
    pub fn footer_word(&self) -> &'static str {
        match self {
            McpStatus::Connected => "Connected ✓",
            McpStatus::Failed { .. } => "Failed !",
            McpStatus::NeedsAuth => "Sign in required →",
            McpStatus::Pending => "Connecting …",
            McpStatus::Disabled | McpStatus::NeedsClientRegistration { .. } => "Disabled ○",
        }
    }

    /// SIDE-08: the failed server's error text, when this status carries one
    /// (`dialog-mcp.tsx:17-20` `statusError`).
    #[must_use]
    pub fn error_text(&self) -> Option<&str> {
        match self {
            McpStatus::Failed { error } => Some(error.as_str()),
            _ => None,
        }
    }
}

/// Frontend action intent. Carries no effect: the caller performs the HTTP
/// request and applies the confirmed response before status changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpIntent {
    Add { name: String },
    Disconnect { name: String },
    Connect { name: String },
}

/// Observed state of the selected model label. Three states, because
/// "never observed" and "observed to be unset" are different facts: the
/// native product renders `model: unset` when no model is selected
/// (`crates/cli/src/tui_entry.rs:636`, `render_frame(..., "unset", ...)` at
/// `:490/:1145/:1169`, frozen note `crates/cli/tests/native_daemon_flow.rs:861`)
/// while an unobserved label must stay `Unavailable`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ModelSlot {
    /// No confirmed observation (default, or a failed refresh).
    #[default]
    NotObserved,
    /// Confirmed: the caller's parsed state selects no model.
    ConfirmedUnset,
    /// Confirmed: a selected model label (bounded, control-free).
    ConfirmedSelected(String),
}

impl ModelSlot {
    /// Exact rendered label for this state.
    #[must_use]
    fn label(&self) -> &str {
        match self {
            ModelSlot::NotObserved => UNAVAILABLE,
            ModelSlot::ConfirmedUnset => "unset",
            ModelSlot::ConfirmedSelected(label) => label.as_str(),
        }
    }
}

/// Bounded right-pane Status + MCP view. Confirmed data only.
#[derive(Clone, Debug, Default)]
pub struct StatusView {
    /// `None` = never confirmed / retracted (`Unavailable`), never a guess.
    connection: Option<bool>,
    model: ModelSlot,
    provider: Option<String>,
    agent: Option<String>,
    session: Option<String>,
    /// Accepted-binding display title: sanitized bounded text from the
    /// SAME accepted snapshot as `session` (initial auto-resume snapshot
    /// or a successful bind transaction). A bare id observation never
    /// sets it, so it can never be faked from a display row label.
    session_title: Option<String>,
    /// Accepted authenticated binding fact: set ONLY by
    /// [`Self::set_session_binding`]. `(live)` renders from this flag and
    /// means "client bound to the authenticated daemon" — never provider
    /// busy, never SSE connected, never a guess.
    session_live: bool,
    /// Confirmed persisted message count of the SAME accepted
    /// authenticated snapshot tuple as `session`/`session_title`:
    /// `messages.len()` from the authenticated
    /// `GET /api/sessions/{id}/messages?limit=200` snapshot. `None` =
    /// never confirmed / retracted — never transcript rows, provider
    /// deltas, or a fabricated zero.
    session_message_count: Option<usize>,
    /// Measured context tokens used (provider-reported input+output of the
    /// last turn) and the model limit when the caller confirmed one. The
    /// total is shown even when the limit is unknown; the limit is never
    /// fabricated (`None` renders no percentage, never `window=0`).
    context: Option<(u64, Option<u64>)>,
    /// Provider-reported usage of the current turn: `(input, output)`
    /// authoritative totals plus optional cached/reasoning subsets.
    /// `None` subsets mean "provider did not report" — rendered as
    /// `unreported`, never a fabricated zero; an explicit provider zero
    /// stays `Some(0)`.
    usage: Option<(u64,u64,Option<u64>,Option<u64>)>,
    /// Last good MCP map (retained across a rejected snapshot).
    mcp: Vec<McpEntry>,
    /// True once at least one snapshot was accepted (ACK).
    mcp_ack: bool,
    /// Bounded reason the newest snapshot was rejected; last good retained.
    mcp_stale: Option<String>,
    /// Last authenticated persisted todo observation. None is deliberately
    /// different from Some(empty): an unobserved session must not claim no work.
    todos: Option<Vec<Todo>>,
    todos_stale: Option<String>,
    sidebar_offset: usize,
    mcp_open: Option<bool>,
    /// Todo disclosure state (`todo.tsx:7`); at most two rows stay expanded
    /// regardless of a persisted collapse.
    todo_open: Option<bool>,
    /// Confirmed session cost in USD (`context.tsx:14`); the row appears only
    /// for a positive amount.
    sidebar_cost: Option<f64>,
    /// Confirmed five disjoint provider token classes. When absent the
    /// sidebar falls back to the authoritative measured total in `context`
    /// (whose cached/reasoning values are already included in input/output).
    sidebar_classes: Option<native_sidebar::UsageClasses>,
    /// Confirmed usage limit of the selected model (`limit.tsx:12-21`).
    /// `None` = no limit applies to the selected model, so `Limit` is hidden
    /// (never rendered as an invented "unlimited" limit).
    sidebar_limit: Option<native_sidebar::LimitSection>,
    /// Confirmed working directory / VCS branch for the pinned footer
    /// (`footer.tsx:87-92`).
    footer: Option<SidebarFooter>,
    /// Getting-started facts (`footer.tsx:18-23`); `None` = not observed.
    sidebar_onboarding: Option<native_sidebar::Onboarding>,
    /// Sidebar title paints DIM while the rename is pending with animations
    /// off, else BOLD (`routes/session/sidebar.tsx:41-45`). Default `false`
    /// preserves the previous always-BOLD behavior.
    sidebar_title_dim: bool,
    /// Pinned footer hover fact (`footer.tsx:98-109` `onMouseOver`/`onMouseOut`
    /// on the `sidebar.footer.location` box). The path paints base text while
    /// hovered and muted text otherwise; default `false` keeps the resting
    /// muted paint. Only a producer that hit-tests the pinned footer row sets
    /// it via [`Self::set_footer_hovered`].
    footer_hovered: bool,
}

/// Confirmed location facts for the pinned sidebar footer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SidebarFooter {
    directory: String,
    branch: Option<String>,
}

impl SidebarFooter {
    /// The exact pinned label (`native_sidebar::Footer::label`), so the footer
    /// hit test can address the same row the sidebar paints.
    fn label(&self) -> String {
        native_sidebar::footer_label(
            &self.directory,
            self.branch.as_deref(),
            native_sidebar::FOOTER_PATH_MAX_WIDTH,
        )
    }
}

#[cfg(test)]
mod conditional_sidebar_tests {
    use super::StatusView;

    #[test]
    fn sidebar_headings_use_base_text_and_bold_not_primary_action_color() {
        let mut view = StatusView::default();
        let id = opencode_rk_contracts::SessionId::new().to_string();
        view.set_session_binding(Some(id), Some("Confirmed title".into()), Some(0));
        view.set_context(Some(30), Some(200000));
        view.apply_mcp(&serde_json::json!({"fixture": {"status":"connected"}})).unwrap();
        view.apply_todos(&serde_json::json!({"todos":[{"id":"task", "content":"Inspect colors", "status":"pending", "priority":"high"}]})).unwrap();
        let rows = view.render_sidebar_styled(38, 30);
        for label in ["Confirmed title", "Context", "MCP", "Todo"] {
            let line = rows.iter().find(|line| line.text == label).unwrap();
            let style = crate::native_ui_style::style(line.role);
            assert_eq!(style.foreground, crate::native_theme_runtime::Slot::Text, "{label}");
            assert_eq!(style.attributes & 1, 1, "{label} remains bold");
        }
    }

    #[test]
    fn unobserved_sidebar_omits_empty_plugin_sections_and_diagnostic_placeholders() {
        let view = StatusView::default();
        assert!(view.render_sidebar(38, 30).iter().all(|row| row.trim().is_empty()));
    }

    #[test]
    fn confirmed_empty_sidebar_keeps_title_but_omits_uuid_and_empty_todo_section() {
        let mut view = StatusView::default();
        let id = opencode_rk_contracts::SessionId::new().to_string();
        view.set_session_binding(Some(id.clone()), Some("Confirmed title".into()), Some(0));
        view.apply_todos(&serde_json::json!({"todos":[]})).unwrap();
        let text = view.render_sidebar(80, 30).join("\n");
        assert!(text.contains("Confirmed title"));
        assert!(!text.contains(&id));
        for absent in ["Context", "Todo", "MCP", "messages", "Unavailable", "No todos"] {
            assert!(!text.contains(absent), "unexpected sidebar label: {absent}");
        }
    }

    #[test]
    fn measured_sidebar_context_has_only_source_token_and_percent_rows() {
        let mut view = StatusView::default();
        view.set_context(Some(12345), Some(100000));
        let rows = view.render_sidebar(80, 30);
        let visible = rows.iter().map(|row| row.trim()).filter(|row| !row.is_empty()).collect::<Vec<_>>();
        assert_eq!(visible, ["Context", "12,345 tokens", "12% used"]);
    }

    /// Every confirmed contribution reaches the painted rows in upstream
    /// order (`sidebar.tsx:56-78`). Nothing may be constructed in
    /// `with_sidebar` and then dropped by the styled render path.
    #[test]
    fn every_confirmed_section_reaches_the_styled_sidebar_rows() {
        use super::native_sidebar;
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(opencode_rk_contracts::SessionId::new().to_string()),
            Some("All sections".into()),
            Some(2),
        );
        view.set_context(Some(1500), Some(20_000));
        view.set_cost(Some(1.25));
        view.set_limit(Some(native_sidebar::LimitSection::new(
            3.5,
            native_sidebar::UsageLevel::Plenty,
        )));
        view.apply_mcp(&serde_json::json!({
            "a": {"status":"connected"},
            "b": {"status":"failed","error":"timeout"},
            "c": {"status":"disabled"}
        }))
        .unwrap();
        view.apply_todos(&serde_json::json!({"todos":[
            {"id":"t1","content":"Ship sidebar","status":"pending","priority":"high"}
        ]}))
        .unwrap();
        view.set_working_directory(Some("/projects/oc2".into()), Some("main".into()));
        view.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let styled = view.render_sidebar_styled(38, 60);
        let rows: Vec<&str> = styled.iter().map(|line| line.text.trim_end()).collect();
        let index = |predicate: &dyn Fn(&str) -> bool| {
            rows.iter()
                .position(|row| predicate(row))
                .unwrap_or_else(|| panic!("missing row in {rows:?}"))
        };
        let title = index(&|row| row == "All sections");
        let context = index(&|row| row == "Context");
        let tokens = index(&|row| row == "1,500 tokens");
        let percent = index(&|row| row == "8% used");
        let cost = index(&|row| row == "$1.25 spent");
        let limit = index(&|row| row == "Limit");
        let remaining = index(&|row| row == "$3.50 remaining");
        let mcp = index(&|row| row == "▼ MCP");
        let first = index(&|row| row.starts_with("• a ") && row.ends_with("Connected"));
        let second = index(&|row| row.starts_with("• b ") && row.ends_with("Error"));
        let third = index(&|row| row.starts_with("• c ") && row.ends_with("Disabled"));
        let todo = index(&|row| row == "Todo");
        let todo_row = index(&|row| row == "[ ] Ship sidebar");
        let onboarding = index(&|row| row.contains("Getting started"));
        let connect = index(&|row| row.contains("Connect provider"));
        let footer = index(&|row| row == "/projects/oc2:main");
        assert!(
            title < context
                && context < tokens
                && tokens < percent
                && percent < cost
                && cost < limit
                && limit < remaining
                && remaining < mcp
                && mcp < first
                && first < second
                && second < third
                && third < todo
                && todo < todo_row
                && todo_row < onboarding
                && onboarding < connect
                && connect < footer,
            "upstream composition order: {rows:?}"
        );
        // The plain string API is the same row set, not a second projection.
        let plain_rows = view.render_sidebar(38, 60);
        let plain: Vec<&str> = plain_rows
            .iter()
            .map(|row| row.trim_end())
            .collect::<Vec<_>>();
        assert_eq!(plain, rows);
    }

    /// SIDE-01: the sidebar title paints DIM while the rename is pending with
    /// animations off, else BOLD (`routes/session/sidebar.tsx:41-45`), reusing
    /// the shared `title_attributes` predicate (`native_tabs.rs:1733`).
    #[test]
    fn sidebar_title_dims_while_pending_with_animations_off() {
        use super::MAX_ROWS;
        use super::native_sidebar;
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(opencode_rk_contracts::SessionId::new().to_string()),
            Some("Titled".into()),
            Some(0),
        );
        let title_attr = |view: &StatusView| {
            let rows = view.render_sidebar_styled(
                native_sidebar::SESSION_SIDEBAR_WIDTH,
                MAX_ROWS,
            );
            let index = rows
                .iter()
                .position(|line| line.text.trim_end() == "Titled")
                .expect("title row painted");
            view.sidebar_span_styles_at(native_sidebar::SESSION_SIDEBAR_WIDTH, MAX_ROWS)
                .into_iter()
                .find(|(row, span)| *row == index && span.cells >= "Titled".len())
                .expect("title span painted")
                .1
                .attributes
        };
        // Default: BOLD (no pending fact).
        assert_eq!(title_attr(&view), crate::native_ui_style::ATTR_BOLD);
        // Pending with animations on: still BOLD.
        view.set_title_state(true, true);
        assert_eq!(title_attr(&view), crate::native_ui_style::ATTR_BOLD);
        // Pending with animations off: DIM.
        view.set_title_state(true, false);
        assert_eq!(title_attr(&view), crate::native_ui_style::ATTR_DIM);
        // Not pending: BOLD again even with animations off.
        view.set_title_state(false, false);
        assert_eq!(title_attr(&view), crate::native_ui_style::ATTR_BOLD);
    }

    /// A very tall pane bounds the composed height, not the composed row
    /// list: the pinned footer (`sidebar.tsx:74-76`) must never be cut off by
    /// the [`MAX_ROWS`] cap after a long body.
    #[test]
    fn oversized_height_keeps_pinned_footer_within_the_row_cap() {
        use super::MAX_ROWS;
        use super::native_sidebar;
        let mut view = StatusView::default();
        view.set_working_directory(Some("/w".into()), Some("main".into()));
        view.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let todos = (0..100)
            .map(|index| {
                serde_json::json!({
                    "id": format!("t{index}"),
                    "content": "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron",
                    "status": "pending",
                    "priority": "low"
                })
            })
            .collect::<Vec<_>>();
        view.apply_todos(&serde_json::json!({ "todos": todos }))
            .unwrap();
        let rows = view.render_sidebar(38, 400);
        assert!(rows.len() <= MAX_ROWS, "row cap holds: {}", rows.len());
        assert!(
            rows.len() > MAX_ROWS / 2,
            "the body really is longer than the cap: {}",
            rows.len()
        );
        assert_eq!(
            rows.last().map(String::as_str),
            Some("/w:main"),
            "pinned footer path survives the cap"
        );
        assert!(
            rows.iter().any(|row| row.contains("Getting started")),
            "pinned onboarding survives the cap"
        );
    }

    /// Getting-started is a footer sibling of the location row, so it still
    /// reaches the painted rows when no working directory was observed
    /// (`footer.tsx:94-112`).
    #[test]
    fn onboarding_reaches_output_without_a_working_directory() {
        use super::native_sidebar;
        let mut view = StatusView::default();
        view.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let rows = view.render_sidebar(38, 30);
        assert!(rows.iter().any(|row| row.contains("Getting started")));
        assert!(rows.iter().any(|row| row.trim_end().ends_with("/connect")));
        // Dismissed or connected providers still hide the box.
        view.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: true,
            integrations_known: true,
            connected_provider: false,
        }));
        assert!(!view.render_sidebar(38, 30).join("\n").contains("Getting started"));
    }

    /// SIDE-12: the dismiss input (the `footer.tsx:38-50` `✕` mouse-up) reaches
    /// the view as an explicit fact and hides the box on the next frame while
    /// reporting whether a box was actually showing (so the caller persists
    /// only a real dismissal).
    #[test]
    fn dismiss_input_hides_the_onboarding_box() {
        use super::native_sidebar;
        let mut view = StatusView::default();
        view.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        assert!(view.render_sidebar(38, 30).join("\n").contains("Getting started"));
        assert!(view.dismiss_onboarding(), "a showing box reports the dismissal");
        assert!(!view.render_sidebar(38, 30).join("\n").contains("Getting started"));
        // A second press is a no-op: nothing was showing to dismiss.
        assert!(!view.dismiss_onboarding());
        assert!(!view.dismiss_onboarding());
    }

    /// SIDE-12: the published dismiss row lets a pointer `(x, y)` resolve to
    /// the getting-started `✕` before calling `dismiss_onboarding`, mirroring
    /// the `mcp_sidebar_row_hit` seam; it is `None` whenever the box is hidden.
    #[test]
    fn onboarding_dismiss_row_is_published_only_while_the_box_shows() {
        use super::native_sidebar;
        let mut view = StatusView::default();
        view.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let row = view
            .onboarding_dismiss_row(38, 30)
            .expect("a showing box publishes its dismiss row");
        // The published index addresses the same row `render_sidebar` paints.
        let painted = view.render_sidebar(38, 30);
        assert!(painted[row].contains("Getting started"));
        // Dismissing hides the box and retracts the published row.
        assert!(view.dismiss_onboarding());
        assert!(view.onboarding_dismiss_row(38, 30).is_none());
        // A too-short pane also withholds the row (height gate).
        let mut short = StatusView::default();
        short.set_onboarding(Some(native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        assert!(short.onboarding_dismiss_row(38, 21).is_none());
    }

    /// SIDE-14: the pinned footer path paints base text (`Role::Item`) while
    /// the producer reports a hover over the `sidebar.footer.location` row and
    /// muted text (`Role::Description`) otherwise (`footer.tsx:107`,
    /// `working-directory-actions.tsx:14/61-63`). Hover is paint-only: the
    /// visible label never changes.
    #[test]
    fn footer_hover_switches_the_pinned_path_between_base_and_muted_text() {
        use super::native_sidebar;
        use crate::native_ui_style::Role;
        let mut view = StatusView::default();
        view.set_working_directory(Some("/projects/oc2".into()), Some("main".into()));
        let roles = |view: &StatusView| -> Vec<Role> {
            view.render_sidebar_styled(38, 30)
                .into_iter()
                .filter(|line| line.text.starts_with("/projects/oc2:main"))
                .map(|line| line.role)
                .collect()
        };
        assert_eq!(
            roles(&view),
            [Role::Description],
            "resting footer path is muted"
        );
        view.set_footer_hovered(true);
        assert_eq!(
            roles(&view),
            [Role::Item],
            "hovered footer path uses base text"
        );
        // The label is byte-identical under hover: only the role changed.
        assert!(view
            .render_sidebar(38, 30)
            .iter()
            .any(|row| row.starts_with("/projects/oc2:main")));
        view.set_footer_hovered(false);
        assert_eq!(
            roles(&view),
            [Role::Description],
            "leaving the row restores muted text"
        );
    }

    /// SIDE-14: the pinned footer row is addressable by index and its menu is
    /// the exact upstream three-entry shape (`working-directory-actions.tsx:24-54`),
    /// gated on a known directory and a live move route.
    #[test]
    fn footer_row_and_menu_address_the_pinned_location() {
        use super::native_sidebar::{FooterAction, FOOTER_MENU_TITLE};
        let mut view = StatusView::default();
        assert!(view.footer_row(38, 30).is_none(), "no directory, no footer row");
        assert!(view.footer_directory().is_none());
        assert!(view.footer_menu(false, true).is_none(), "no directory, no menu");

        view.set_working_directory(Some("/projects/oc2".into()), Some("main".into()));
        let row = view.footer_row(38, 30).expect("pinned footer row");
        let rows = view.render_sidebar_styled(38, 30);
        assert_eq!(rows[row].text.trim_end(), "/projects/oc2:main");
        assert_eq!(view.footer_directory(), Some("/projects/oc2"));
        assert_eq!(FOOTER_MENU_TITLE, "Working directory");

        let menu = view.footer_menu(false, false).expect("menu without move");
        assert_eq!(
            menu.iter().map(|item| item.action).collect::<Vec<_>>(),
            [FooterAction::CopyPath, FooterAction::OpenFolder]
        );
        assert_eq!(menu[0].description, "/projects/oc2");
        let with_move = view.footer_menu(false, true).expect("menu with move");
        assert_eq!(with_move.len(), 3);
        assert_eq!(with_move[2].action, FooterAction::Workspaces);
        assert!(
            view.footer_menu(true, true).is_none(),
            "an active text selection suppresses the menu"
        );
    }
}

struct SidebarRow {
    line: crate::native_ui_style::Line,
    mcp_index: Option<usize>,
    mcp_toggle: bool,
    todo_toggle: bool,
    /// Per-cell overrides produced by `native_sidebar` (MCP dot/name/status,
    /// muted collapsed summaries, faint+struck-through cancelled todos),
    /// already clamped to the fitted row text.
    spans: Vec<crate::native_ui_style::LineSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpSidebarHit<'a> {
    Toggle,
    Server { name: &'a str, included: bool },
}

impl StatusView {
    /// Sanitized, authenticated presentation facts shared by the composer
    /// and session sidebar. Reading these never establishes a new observation.
    pub fn model_label(&self) -> &str {
        self.model.label()
    }

    pub fn session_title(&self) -> Option<&str> {
        self.session_title.as_deref()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// Last confirmed provider usage label, absent until measured.
    pub fn context_usage_label(&self) -> Option<String> {
        let (used, window) = self.context?;
        Some(match window {
            Some(window) => format!("Context Usage {used}/{window}"),
            None => format!("Context Usage {used} tokens"),
        })
    }

    /// Upstream `formatContextUsage` (`util/session.ts:63-66`): the grouped
    /// token total, plus `" (percent%)"` when the model context limit is
    /// known. This is the live right-footer usage row (`footer.tsx:38-46`);
    /// `None` until a matching provider usage observation exists. With no
    /// confirmed limit the bare compact number is shown, never a fabricated
    /// percentage.
    #[must_use]
    pub fn usage_status_label(&self) -> Option<String> {
        let (used, window) = self.context?;
        // CP-17: an all-five-classes-zero observation is *no assistant usage*,
        // not a measured `0`. Upstream `contextUsage`
        // (`packages/tui/src/util/session.ts:44-63`) returns `undefined` for
        // `tokens <= 0` and the right-footer `formatContextUsage` row is gated
        // on that observation (`component/prompt/footer.tsx:38-46`), so no
        // usage row is painted. Keep a single blank cell so the `/context` hit
        // region stays geometrically stable (the measured-zero hitbox is an
        // existing semantic contract), but render no visible usage text at
        // all — never the fabricated `0` row.
        if self.usage.is_some_and(|(input, output, cached, reasoning)| {
            native_sidebar::classes_from_wire(input, output, cached, reasoning).total() == 0
        }) {
            return Some(" ".to_owned());
        }
        // Upstream `formatContextUsage` (`util/session.ts:63-66`) renders the
        // footer token count through `Locale.number` (`util/locale.ts:19-27`),
        // i.e. compact `1.0K`/`1.2M` units rather than grouped thousands. The
        // grouped `format_thousands` remains correct for the sidebar context
        // row, which uses `.toLocaleString()` (`sidebar/context.tsx:29`).
        let value = crate::native_progress::locale_number(used);
        Some(match window {
            Some(window) => {
                let percent = crate::native_sidebar::percent_used(used, window);
                format!("{value} ({percent}%)")
            }
            None => value,
        })
    }

    /// Confirmed session cost in USD for the footer status list
    /// (`footer.tsx:38-46`, `session.cost`); `None` for zero/absent/invalid.
    #[must_use]
    pub fn cost(&self) -> Option<f64> {
        self.sidebar_cost
    }

    /// Upstream session sidebar content, separate from the diagnostic Status
    /// page. Session identity comes only from the accepted binding; the MCP
    /// section is omitted for an empty registry (sidebar/mcp.tsx:30).
    pub fn render_sidebar(&self, width: usize, height: usize) -> Vec<String> {
        self.render_sidebar_styled(width, height).into_iter().map(|line| line.text).collect()
    }

    /// Styled sidebar rows. Headings are `SidebarHeading` (base text, bold)
    /// exactly as `sidebar.tsx` paints them; the diagnostic `Status` page keeps
    /// `Role::Heading` (primary accent) for its own headings.
    pub fn render_sidebar_styled(&self, width: usize, height: usize) -> Vec<crate::native_ui_style::Line> {
        self.sidebar_rows(width, height)
            .into_iter()
            .map(|row| row.line)
            .collect()
    }

    /// Per-span paint plan for the composed information sidebar, as
    /// `(row index, span)` pairs (SIDE-07/SIDE-10).
    ///
    /// This is the integration accessor: the row index addresses the same rows
    /// [`Self::render_sidebar_styled`] returns and each
    /// [`crate::native_ui_style::LineSpan`] overrides the theme slot/attributes
    /// of exactly its cells (dot colour, bold server name, muted status text,
    /// muted collapsed summary, faint+struck-through cancelled todo). A row
    /// without an entry is painted with its `Line::role`, as before.
    ///
    /// The frame is pinned: `content_width(SESSION_SIDEBAR_WIDTH)` (38 cells,
    /// the width `native_view.rs` renders with) and the full body height, so the
    /// header and body row indices are stable. A caller that paints a shorter
    /// frame — where the body tail is clipped and the pinned footer rows sit
    /// higher — must use [`Self::sidebar_span_styles_at`] with its real height
    /// to stay row-aligned.
    pub fn sidebar_span_styles(&self) -> Vec<(usize, crate::native_ui_style::LineSpan)> {
        self.sidebar_span_styles_at(
            native_sidebar::content_width(native_sidebar::SESSION_SIDEBAR_WIDTH),
            MAX_ROWS,
        )
    }

    /// [`Self::sidebar_span_styles`] for an explicit painted frame; pass the
    /// exact `width`/`height` given to [`Self::render_sidebar_styled`].
    pub fn sidebar_span_styles_at(
        &self,
        width: usize,
        height: usize,
    ) -> Vec<(usize, crate::native_ui_style::LineSpan)> {
        self.sidebar_rows(width, height)
            .into_iter()
            .enumerate()
            .flat_map(|(index, row)| row.spans.into_iter().map(move |span| (index, span)))
            .collect()
    }

    pub fn toggle_mcp_sidebar(&mut self) -> bool {
        if self.mcp.len() <= native_sidebar::COLLAPSE_THRESHOLD { return false; }
        self.mcp_open = Some(!self.mcp_sidebar_open());
        self.sidebar_offset = 0;
        true
    }

    #[must_use]
    pub fn mcp_sidebar_open(&self) -> bool {
        // Persisted disclosure only. Upstream renders rows at <=2 servers
        // regardless of this flag (`mcp.tsx:49`), and keeps the collapsed
        // heading summary whenever the flag is false (`mcp.tsx:41-46`), so
        // this value must not be forced back to `true` by the list length.
        self.mcp_open.unwrap_or(true)
    }

    /// SIDE-09: seed the MCP sidebar disclosure from the persisted plugin store
    /// (`sidebar/mcp.tsx:6/25-31` `storage.store("view", { initial: { open:
    /// true } })`). Call this BEFORE the first [`Self::apply_mcp`] so a
    /// persisted collapse survives the first acknowledgement; `None` leaves
    /// the disclosure unresolved and the view keeps the upstream default
    /// `open: true`. The `Some` value is the persisted `open` fact, not a
    /// recomputed default, so a persisted collapsed heading renders exactly as
    /// upstream does.
    pub fn set_mcp_sidebar_open(&mut self, open: Option<bool>) {
        self.mcp_open = open;
    }

    /// Toggle the Todo disclosure. At most two todos always stay expanded, so
    /// a collapse persisted from a longer list cannot hide them (`SIDE-11`).
    pub fn toggle_todo_sidebar(&mut self) -> bool {
        if self.todos.as_deref().map_or(0, |todos| todos.len()) <= native_sidebar::COLLAPSE_THRESHOLD {
            return false;
        }
        self.todo_open = Some(!self.todo_sidebar_open());
        self.sidebar_offset = 0;
        true
    }

    #[must_use]
    pub fn todo_sidebar_open(&self) -> bool {
        self.todos.as_deref().map_or(0, |todos| todos.len()) <= native_sidebar::COLLAPSE_THRESHOLD
            || self.todo_open.unwrap_or(true)
    }

    /// Seed the persisted Todo disclosure before the first `apply_todos` ACK.
    /// `None` preserves the upstream `initial: { open: true }` default; the
    /// raw flag is retained across refreshes and <=2-row forced expansion.
    pub fn set_todo_sidebar_open(&mut self, open: Option<bool>) {
        self.todo_open = open;
    }

    /// Scroll only the (unpinned) body; the title and footer stay pinned
    /// (`sidebar.tsx:32-76`). The offset is clamped to the real body overflow.
    pub fn scroll_sidebar(&mut self, lines: isize, height: usize) {
        if height == 0 { return; }
        // Same frame the renderer composes, so the offset can always reach
        // the last painted body row (see `sidebar_rows`).
        let height = height.min(MAX_ROWS);
        let width = native_sidebar::content_width(native_sidebar::SESSION_SIDEBAR_WIDTH);
        let maximum = self.with_sidebar(|sidebar| sidebar.scroll_limit(width, height));
        self.sidebar_offset = self.sidebar_offset.min(maximum)
            .saturating_add_signed(lines).min(maximum);
    }

    /// Scrollbar facts for the body region of the same frame
    /// [`Self::render_sidebar_styled`] returns: `(body_top_row, viewport_rows,
    /// total_body_rows, offset)`. `None` when the body fits or the pane has no
    /// height, so a bar is never invented without real overflow.
    #[must_use]
    pub fn sidebar_scroll_facts(
        &self,
        width: usize,
        height: usize,
    ) -> Option<(u16, u16, usize, usize)> {
        if width == 0 || height == 0 {
            return None;
        }
        let height = height.min(MAX_ROWS);
        self.with_sidebar(|sidebar| {
            let (top, viewport, total) = sidebar.body_viewport(width, height);
            let maximum = total.saturating_sub(viewport);
            (viewport > 0 && maximum > 0).then(|| {
                let offset = self.sidebar_offset.min(maximum);
                (
                    u16::try_from(top).unwrap_or(u16::MAX),
                    u16::try_from(viewport).unwrap_or(u16::MAX),
                    total,
                    offset,
                )
            })
        })
    }

    /// Build the upstream sidebar model over the confirmed facts and hand it to
    /// `render`. Locals live for the whole closure so the model can borrow the
    /// MCP/todo projections without cloning their payloads.
    fn with_sidebar<R>(&self, render: impl FnOnce(&native_sidebar::Sidebar<'_>) -> R) -> R {
        let mcp_items: Vec<native_sidebar::McpItem<'_>> = self
            .mcp
            .iter()
            .map(|entry| native_sidebar::McpItem {
                name: entry.name.as_str(),
                status: match &entry.status {
                    McpStatus::Connected => native_sidebar::McpDisplayStatus::Connected,
                    McpStatus::Disabled => native_sidebar::McpDisplayStatus::Disabled,
                    McpStatus::Failed { .. } => native_sidebar::McpDisplayStatus::Failed,
                    McpStatus::NeedsAuth => native_sidebar::McpDisplayStatus::NeedsAuth,
                    McpStatus::Pending => native_sidebar::McpDisplayStatus::Pending,
                    McpStatus::NeedsClientRegistration { .. } => {
                        native_sidebar::McpDisplayStatus::NeedsClientRegistration
                    }
                },
                included: entry.included,
            })
            .collect();
        let todo_rows: Vec<native_sidebar::TodoRow<'_>> = self
            .todos
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|todo| native_sidebar::TodoRow {
                content: todo.content.as_str(),
                status: todo.status.clone(),
            })
            .collect();
        let window = self.context.and_then(|(_, window)| window);
        let context = match self.sidebar_classes {
            Some(classes) => native_sidebar::ContextSection::from_classes(classes, window, self.sidebar_cost),
            None => native_sidebar::ContextSection::new(
                self.context.map(|(used, _)| used),
                window,
                self.sidebar_cost,
            ),
        };
        let sidebar = native_sidebar::Sidebar {
            title: self.session_title.as_deref(),
            title_dim: self.sidebar_title_dim,
            context,
            limit: self.sidebar_limit,
            mcp: (!mcp_items.is_empty()).then(|| native_sidebar::McpSection {
                items: &mcp_items,
                open: self.mcp_sidebar_open(),
            }),
            todo: (!todo_rows.is_empty()).then(|| native_sidebar::TodoSection {
                rows: &todo_rows,
                open: self.todo_sidebar_open(),
            }),
            footer: self.footer.as_ref().map(|footer| native_sidebar::Footer {
                directory: footer.directory.as_str(),
                branch: footer.branch.as_deref(),
                hovered: self.footer_hovered,
            }),
            onboarding: self.sidebar_onboarding,
        };
        render(&sidebar)
    }

    /// Painted sidebar rows in upstream composition order, bounded by
    /// `width`/`height`/`MAX_ROWS` and by the current body scroll offset.
    fn sidebar_rows(&self, width: usize, height: usize) -> Vec<SidebarRow> {
        if width == 0 || height == 0 { return Vec::new(); }
        // Cap the composed height, not the composed rows: truncating the tail
        // of a taller frame would drop the pinned footer rows that
        // `sidebar.tsx:74-76` keeps at the bottom of the pane.
        let height = height.min(MAX_ROWS);
        let mut rows: Vec<SidebarRow> = self.with_sidebar(|sidebar| {
            sidebar
                .render(width, height, self.sidebar_offset)
                .into_iter()
                .map(|row| {
                    let text = fit(&row.text, width);
                    // Truncation drops cells, so the span plan is clamped to the
                    // fitted row; an override can never claim an unpainted cell.
                    let spans = crate::native_ui_style::clamp_spans(
                        &row.spans,
                        native_sidebar::cell_width(&text),
                    );
                    SidebarRow {
                        line: crate::native_ui_style::Line {
                            text,
                            role: row.role,
                            detail_from: None,
                        },
                        mcp_index: row.mcp_index,
                        mcp_toggle: row.mcp_toggle,
                        todo_toggle: row.todo_toggle,
                        spans,
                    }
                })
                .collect()
        });
        rows.truncate(MAX_ROWS);
        rows
    }

    /// Caller-confirmed daemon connection observation. Call only after an
    /// ACK; connection/reconnect snapshots are reconciled by the caller.
    pub fn set_connection(&mut self, connected: bool) {
        self.connection = Some(connected);
    }

    /// Retract the connection observation (no fresh snapshot): renders
    /// `Unavailable`, never a stale `connected`.
    pub fn set_connection_unknown(&mut self) {
        self.connection = None;
    }

    /// Record the caller-confirmed selected model label.
    ///
    /// * `Some(valid)` — confirmed selection; renders `model: <label>`.
    /// * `None` — **confirmed unset** (the caller's parsed native state has
    ///   no selected model); renders exactly `model: unset`, matching the
    ///   canonical native behaviour at `tui_entry.rs:636`.
    /// * `Some(invalid)` (blank/control-only) — not an observation; the last
    ///   good state is kept and is never relabelled `unset`.
    ///
    /// For a failed refresh that observed nothing, use
    /// [`Self::set_model_unknown`].
    pub fn set_model(&mut self, model: Option<String>) {
        match model {
            None => self.model = ModelSlot::ConfirmedUnset,
            Some(raw) => {
                let cleaned = display(Some(&raw));
                if cleaned != UNAVAILABLE {
                    self.model = ModelSlot::ConfirmedSelected(cleaned);
                }
            }
        }
    }

    /// Retract the model observation (failed refresh / no snapshot): renders
    /// `Unavailable`. Distinct from [`Self::set_model(None)`], which is a
    /// confirmed "no model selected".
    pub fn set_model_unknown(&mut self) {
        self.model = ModelSlot::NotObserved;
    }

    /// Record a bare session identity (UUID) observation. This is NOT an
    /// accepted authenticated binding: any previously bound title,
    /// confirmed message count and `(live)` fact are retracted so a bare
    /// id can never fake auth metadata — the render falls back to
    /// `session: Unavailable` plus the separate `session id:` identity
    /// row and `messages: Unavailable`.
    pub fn set_session(&mut self, id: Option<String>) {
        self.clear_mcp_inclusion();
        self.todos = None;
        self.todos_stale = None;
        self.session = non_empty(id);
        self.session_title = None;
        self.session_message_count = None;
        self.session_live = false;
    }

    /// Record an ACCEPTED authenticated binding tuple: id, title and the
    /// confirmed persisted `message_count` come from the SAME accepted
    /// snapshot (the startup auto-resume snapshot, or the fresh
    /// listing/snapshot pair of a successful bind transaction).
    /// `(live)` renders only when a CANONICAL session id and a
    /// display-usable title are present — an unusable title keeps the
    /// identity (and the confirmed count: its provenance is the accepted
    /// snapshot, not the display title) but never claims `(live)`, and a
    /// `None`/invalid id clears the whole tuple. A malformed/noncanonical
    /// id fails closed here: this setter is the only path that can set
    /// `(live)` or a confirmed count, and it never projects an
    /// unvalidated string as an authenticated binding (the startup
    /// snapshot's listing id reaches this setter before the row
    /// projection's own parse guard).
    pub fn set_session_binding(
        &mut self,
        id: Option<String>,
        title: Option<String>,
        message_count: Option<usize>,
    ) {
        let session = canonical_session_id(id);
        if self.session != session {
            self.clear_mcp_inclusion();
            self.todos = None;
            self.todos_stale = None;
        }
        self.session = session;
        self.session_title = self
            .session
            .as_deref()
            .and(title.as_deref())
            .and_then(sanitize_session_title);
        // Confirmed count travels with the accepted canonical id (any
        // confirmed value, including a valid empty-history 0); an
        // invalid/bare binding clears it — never a fabricated count.
        self.session_message_count = if self.session.is_some() {
            message_count
        } else {
            None
        };
        self.session_live = self.session.is_some() && self.session_title.is_some();
    }

    /// Retract session-specific MCP inclusion authority when the bound
    /// session changes. The global status observation remains useful, but it
    /// must never authorize toggling the previous session's membership.
    pub fn clear_mcp_inclusion(&mut self) {
        self.sidebar_offset = 0;
        for entry in &mut self.mcp {
            entry.included = None;
        }
    }

    /// Install an authenticated `/todo` response atomically. The envelope and
    /// collection are bounded before deserialization, then the shared storage
    /// validator enforces the exact backend model and ordering.
    pub fn apply_todos(&mut self, value: &Value) -> Result<(), String> {
        let object = value.as_object().ok_or_else(|| "todo response: root must be object".to_owned());
        let object = match object { Ok(value) => value, Err(error) => { self.todos_stale = Some(error.clone()); return Err(error); } };
        if object.len() != 1 || !object.contains_key("todos") {
            let error = "todo response: unknown or missing field".to_owned();
            self.todos_stale = Some(error.clone());
            return Err(error);
        }
        let array = match object["todos"].as_array() {
            Some(array) if array.len() <= MAX_TODOS => array,
            _ => { let error = "todo response: invalid collection".to_owned(); self.todos_stale = Some(error.clone()); return Err(error); }
        };
        // Bound every string before cloning/deserializing or encoding. The
        // backend's collection budget excludes the transport envelope.
        if array.iter().any(|item| {
            let Some(fields) = item.as_object() else { return true; };
            fields.len() != 4 || [("id",128), ("content",4096), ("status",16), ("priority",8)]
                .iter().any(|(key, maximum)| fields.get(*key).and_then(Value::as_str)
                    .is_none_or(|text| text.len() > *maximum))
        }) {
            let error = "todo response: invalid bounded fields".to_owned();
            self.todos_stale = Some(error.clone());
            return Err(error);
        }
        let encoded = serde_json::to_vec(array).map_err(|_| "todo response: invalid JSON".to_owned());
        let encoded = match encoded { Ok(bytes) if bytes.len() <= MAX_TODO_COLLECTION_BYTES => bytes, _ => { let error = "todo response: exceeds byte budget".to_owned(); self.todos_stale = Some(error.clone()); return Err(error); } };
        let _ = encoded;
        let parsed: Result<Vec<Todo>, _> = serde_json::from_value(Value::Array(array.clone()));
        let todos = match parsed {
            Ok(todos) if validate_todos(&todos).is_ok() => todos,
            _ => {
                let error = "todo response: invalid todo".to_owned();
                self.todos_stale = Some(error.clone());
                return Err(error);
            }
        };
        self.todos = Some(todos);
        self.todos_stale = None;
        Ok(())
    }

    pub fn set_todos_error(&mut self, reason: &str) {
        self.todos_stale = Some(display(Some(reason)));
    }

    pub fn todos(&self) -> Option<&[Todo]> { self.todos.as_deref() }

    pub fn mcp_included(&self, name: &str) -> Option<bool> {
        self.mcp.iter().find(|entry| entry.name == name).and_then(|entry| entry.included)
    }

    /// SIDE-08: the parsed MCP entries in wire order. The `DialogMcp` caller
    /// sorts by name (`dialog-mcp.tsx:53-58`).
    #[must_use]
    pub fn mcp_entries(&self) -> &[McpEntry] {
        &self.mcp
    }

    /// Resolve clicks against the rendered sidebar, never a guessed row
    /// layout. Only authenticated session rows have toggle authority.
    pub fn mcp_sidebar_row_hit(&self, width: usize, height: usize, row: usize) -> Option<McpSidebarHit<'_>> {
        if width == 0 || height == 0 { return None; }
        let rows = self.sidebar_rows(width, height);
        let target = rows.get(row)?;
        if target.mcp_toggle && self.mcp.len() > native_sidebar::COLLAPSE_THRESHOLD {
            return Some(McpSidebarHit::Toggle);
        }
        let entry = self.mcp.get(target.mcp_index?)?;
        Some(McpSidebarHit::Server { name: entry.name.as_str(), included: entry.included? })
    }

    pub fn mcp_sidebar_hit(&self, width: usize, height: usize, row: usize) -> Option<(&str, bool)> {
        match self.mcp_sidebar_row_hit(width, height, row)? {
            McpSidebarHit::Server { name, included } => Some((name, included)),
            McpSidebarHit::Toggle => None,
        }
    }

    /// Resolve a painted row to Todo disclosure authority. Both conditions are
    /// mandatory: the composed row carries the typed heading flag and the live
    /// collection is still collapsible (>2). A <=2 list therefore publishes no
    /// authority even if a collapsed flag persists from a longer list.
    pub fn todo_sidebar_row_hit(&self, width: usize, height: usize, row: usize) -> Option<bool> {
        if width == 0 || height == 0 {
            return None;
        }
        let rows = self.sidebar_rows(width, height);
        let target = rows.get(row)?;
        (target.todo_toggle
            && self.todos.as_deref().map_or(0, |todos| todos.len())
                > native_sidebar::COLLAPSE_THRESHOLD)
        .then_some(true)
    }

    /// Optional context setters (confirmed values only, `None` => Unavailable).
    pub fn set_provider(&mut self, provider: Option<String>) {
        self.provider = non_empty(provider);
    }

    pub fn set_agent(&mut self, agent: Option<String>) {
        self.agent = non_empty(agent);
    }

    /// Set the sidebar title's pending/animations facts. The title paints DIM
    /// while a rename is pending with animations off, else BOLD
    /// (`routes/session/sidebar.tsx:41-45`); reuse the tab-title model
    /// (`native_tabs::title_attributes`) so both surfaces share one predicate.
    pub fn set_title_state(&mut self, pending: bool, animations: bool) {
        self.sidebar_title_dim =
            crate::native_tabs::title_attributes(true, pending, animations)
                == crate::native_ui_style::ATTR_DIM;
    }

    pub fn set_context(&mut self, used: Option<u64>, window: Option<u64>) {
        // A confirmed measured total is shown even without a confirmed limit;
        // a missing limit is not a zero window.
        self.context = used.map(|used| (used, window.filter(|window| *window > 0)));
    }

    /// Update only the observed model limit, retaining the provider usage
    /// tuple when it arrived before model selection was reconciled.
    pub fn set_context_window(&mut self, window: Option<u64>) {
        // This API remains the explicit late-confirmation/retraction seam for
        // callers that have confirmed the same usage model. The render loop
        // must use set_render_context_window instead, because its currently
        // selected model is not usage authority and must not replace the
        // denominator established by the usage-producing turn.
        self.context = self
            .usage
            .map(|(input, output, _, _)| {
                (input.saturating_add(output), window.filter(|window| *window > 0))
            });
    }

    /// Render-time selected-model notification. Selection is display state,
    /// not usage authority; it must never infer or replace a usage denominator.
    /// The context row therefore keeps whatever the usage producer established
    /// (its own exact limit, or `unreported` when unknown/absent/zero).
    pub fn set_render_context_window(&mut self, _window: Option<u64>) {}

    pub fn set_usage(&mut self,input:u64,output:u64,cached:Option<u64>,reasoning:Option<u64>,window:Option<u64>) {
        // CP-17: all five provider classes zero means *no assistant usage*,
        // not a measured zero. Upstream `contextUsage`
        // (`packages/tui/src/util/session.ts:44-63`) returns `undefined` for
        // `tokens <= 0` and the right-footer `formatContextUsage` row is gated
        // on that observation (`component/prompt/footer.tsx:38-46`). The
        // measured tuple is retained so the `/context` hit region stays stable,
        // but `usage_status_label` then paints a blank cell (no visible `0`
        // row). Drop any stale five-class projection so the sidebar cannot
        // revive a `0 tokens` row from an earlier binding. A real positive
        // total still paints the label (with or without a known window).
        let absent = native_sidebar::classes_from_wire(input, output, cached, reasoning).total() == 0;
        self.usage=Some((input,output,cached,reasoning));
        // input/output are the authoritative measured totals; cached/reasoning
        // are subsets of input/output (`None` = unreported, never a fabricated
        // zero), so neither enters the total and cache is never double counted.
        // A missing model limit is not a zero window: keep the measured total
        // visible and omit only the percentage until the limit is known.
        self.context=Some((input.saturating_add(output),window.filter(|limit|*limit>0)));
        if absent {
            self.sidebar_classes = None;
        }
    }
    pub fn clear_usage(&mut self) {self.usage=None;self.context=None;}

    /// Confirmed session cost in USD for the sidebar `Context` section
    /// (`context.tsx:14/36-38`). Only a finite positive amount is stored; the
    /// row is hidden for zero, absent or invalid observations.
    pub fn set_cost(&mut self, cost: Option<f64>) {
        self.sidebar_cost = cost.filter(|cost| cost.is_finite() && *cost > 0.0);
    }

    /// Confirmed five disjoint provider token classes (`util/session.ts:52-55`).
    /// Callers whose provider projection reports `input`/`output` as inclusive
    /// totals (the legacy [`Self::set_usage`] contract) must not call this;
    /// leaving it `None` keeps the measured-total arithmetic.
    pub fn set_usage_classes(&mut self, classes: Option<native_sidebar::UsageClasses>) {
        self.sidebar_classes = classes;
    }

    /// Confirmed usage limit of the selected model (`limit.tsx:12-21`).
    /// `None` means no limit applies, so the `Limit` section is hidden — never
    /// rendered as an invented unlimited/quota row.
    pub fn set_limit(&mut self, limit: Option<native_sidebar::LimitSection>) {
        self.sidebar_limit = limit;
    }

    /// Confirmed working directory / VCS branch for the pinned footer
    /// (`footer.tsx:87-92`). A blank/absent directory hides the footer.
    pub fn set_working_directory(&mut self, directory: Option<String>, branch: Option<String>) {
        self.footer = non_empty(directory).map(|directory| SidebarFooter {
            directory,
            branch: non_empty(branch),
        });
    }

    /// Pinned footer hover input (`footer.tsx:98-109`): the
    /// `sidebar.footer.location` box sets hover on `onMouseOver` and clears it
    /// on `onMouseOut`. `Footer::role()` then paints the path base text while
    /// hovered and muted otherwise. Text and truncation are unaffected: hover
    /// is a paint-only fact.
    pub fn set_footer_hovered(&mut self, hovered: bool) {
        self.footer_hovered = hovered;
    }

    /// SIDE-14: the current pinned footer hover fact, so a pointer-move
    /// producer can repaint only on a real transition.
    #[must_use]
    pub fn footer_hovered(&self) -> bool {
        self.footer_hovered
    }

    /// Getting-started facts for the pinned footer (`footer.tsx:18-23`).
    /// `None` means the integration list was never observed, so no onboarding
    /// box is claimed.
    pub fn set_onboarding(&mut self, onboarding: Option<native_sidebar::Onboarding>) {
        self.sidebar_onboarding = onboarding;
    }

    /// SIDE-12: the getting-started dismiss input (`footer.tsx:44-49`, the `✕`
    /// `onMouseUp`). Marks the onboarding fact dismissed and reports whether a
    /// box was actually showing, so a caller persists the exact upstream
    /// `getting-started` key only for a real dismissal. Idempotent: a second
    /// press changes nothing and reports `false`.
    #[must_use]
    pub fn dismiss_onboarding(&mut self) -> bool {
        match self.sidebar_onboarding.as_mut() {
            Some(onboarding) if !onboarding.dismissed => {
                onboarding.dismissed = true;
                true
            }
            _ => false,
        }
    }

    /// SIDE-12: the painted getting-started dismiss row, if the box is
    /// currently showing, as the sidebar row index whose text is the
    /// right-justified `Getting started` line ending in the dismiss glyph
    /// (`footer.tsx:39-52`, `id="sidebar.footer.getting-started.dismiss"`).
    /// `None` when the box is hidden (height gate, dismissed, provider
    /// connected, or integrations unobserved). Row indexes address exactly the
    /// rows [`Self::render_sidebar_styled`] returns, so a caller can hit-test
    /// the published row against a pointer `(x, y)` before calling
    /// [`Self::dismiss_onboarding`].
    #[must_use]
    pub fn onboarding_dismiss_row(&self, width: usize, height: usize) -> Option<usize> {
        self.sidebar_rows(width, height)
            .iter()
            .position(|row| row.line.text.contains("Getting started") && row.line.text.ends_with('\u{2715}'))
    }

    /// SIDE-14: row index of the pinned footer location row
    /// (`footer.tsx:94-112`, `id="sidebar.footer.location"`), or `None` when
    /// no working directory is known. Row indexes address exactly the rows
    /// [`Self::render_sidebar_styled`] returns, so a caller can hit-test the
    /// published row against a pointer `(x, y)`. The pinned location row is
    /// composed last (`native_sidebar::Sidebar::footer_rows`), so the last
    /// matching row wins if a body/header row happens to repeat the path.
    #[must_use]
    pub fn footer_row(&self, width: usize, height: usize) -> Option<usize> {
        let footer = self.footer.as_ref()?;
        let expected = native_sidebar::take_cells(&footer.label(), width);
        if expected.is_empty() {
            return None;
        }
        self.sidebar_rows(width, height)
            .iter()
            .rposition(|row| row.line.text == expected)
    }

    /// SIDE-14: the confirmed working directory the pinned footer shows
    /// (`footer.tsx:87-92`), or `None` when none was observed. The footer menu
    /// (`working-directory-actions.tsx:16-58`) is offered only for a known
    /// directory.
    #[must_use]
    pub fn footer_directory(&self) -> Option<&str> {
        self.footer.as_ref().map(|footer| footer.directory.as_str())
    }

    /// SIDE-14: the pinned footer's working-directory menu
    /// (`working-directory-actions.tsx:16-58`). `None` while a text selection
    /// is active (the footer click must not open the menu) or when the
    /// directory is unknown. `Workspaces` is offered only when the caller can
    /// move the session.
    #[must_use]
    pub fn footer_menu(&self, selection_active: bool, can_move: bool) -> Option<Vec<native_sidebar::FooterMenuItem>> {
        let footer = self.footer.as_ref()?;
        native_sidebar::footer_menu(Some(footer.directory.as_str()), selection_active, can_move)
    }

    /// Confirmed connection observation, if any.
    #[must_use]
    pub fn connection(&self) -> Option<bool> {
        self.connection
    }

    /// Install a confirmed `GET /api/mcp` status map.
    ///
    /// Accepts only the name-keyed typed union produced by
    /// `crates/server/src/mcp_http.rs` / pinned upstream: ≤
    /// [`MAX_MCP_ENTRIES`] entries, non-empty control-free names ≤
    /// [`MAX_NAME_BYTES`], statuses `connected | disabled | failed |
    /// needs_auth | needs_client_registration`, `error` required (string)
    /// for `failed` / `needs_client_registration` and forbidden elsewhere,
    /// no unknown fields. Validation is all-or-nothing: on `Err` the last
    /// good map is kept, marked stale with the bounded reason, and the
    /// reason is returned to the caller.
    pub fn apply_mcp(&mut self, value: &Value) -> Result<(), String> {
        match parse_mcp(value) {
            Ok(entries) => {
                // SIDE-09: the first-ack default is only a fallback for an
                // unresolved disclosure. A value seeded from the persisted
                // `plugin.opencode.sidebar.mcp.view` store (or set by a prior
                // toggle) must not be clobbered back to `true`, or a persisted
                // collapse would be lost on the first snapshot.
                if !self.mcp_ack && self.mcp_open.is_none() {
                    self.mcp_open = Some(true);
                }
                self.mcp = entries;
                self.mcp_ack = true;
                self.mcp_stale = None;
                Ok(())
            }
            Err(reason) => {
                self.mcp_stale = Some(reason.clone());
                Err(reason)
            }
        }
    }

    /// Last good entries (bounded).
    #[must_use]
    pub fn entries(&self) -> &[McpEntry] {
        &self.mcp
    }

    /// Whether any snapshot has been acknowledged.
    #[must_use]
    pub fn mcp_acknowledged(&self) -> bool {
        self.mcp_ack
    }

    /// Bounded stale reason, when the newest snapshot was rejected.
    #[must_use]
    pub fn mcp_stale(&self) -> Option<&str> {
        self.mcp_stale.as_deref()
    }

    /// Intent only: validate and build an add request. The caller performs
    /// `POST /api/mcp` and applies the returned status map via
    /// [`Self::apply_mcp`] before any line changes.
    pub fn intent_add(&self, name: &str) -> Result<McpIntent, String> {
        validate_name(name)?;
        Ok(McpIntent::Add {
            name: name.to_owned(),
        })
    }

    /// Intent only: `POST /api/mcp/{name}/disconnect` for a known entry.
    pub fn intent_disconnect(&self, name: &str) -> Result<McpIntent, String> {
        self.require_known(name)?;
        Ok(McpIntent::Disconnect {
            name: name.to_owned(),
        })
    }

    /// Intent only: `POST /api/mcp/{name}/connect` for a known entry. This
    /// daemon build answers 501 `mcp_connect_unsupported`, so the caller
    /// must render unsupported — never an optimistic success.
    pub fn intent_connect(&self, name: &str) -> Result<McpIntent, String> {
        self.require_known(name)?;
        Ok(McpIntent::Connect {
            name: name.to_owned(),
        })
    }

    /// Pure right-pane render. Both headings (`Status`, `MCP`) are emitted
    /// whenever `height >= 2`, so they are visible at 120x30 with empty
    /// input; rows are bounded by `height`, [`MAX_ROWS`] and `width`.
    #[must_use]
    pub fn render(&self, width: usize, height: usize) -> Vec<String> {
        if width == 0 || height == 0 {
            return Vec::new();
        }
        let mut out: Vec<String> = Vec::new();
        out.push(fit("Status", width));
        if height == 1 {
            return out;
        }
        let status_rows = self.status_rows();
        // Leave >=1 row for the `MCP` heading so both headings survive any
        // height >= 2, then cap the status body at a third of the pane.
        let budget = status_rows
            .len()
            .min((height / 3).max(1))
            .min(height.saturating_sub(2));
        append_rows(&mut out, &status_rows, budget, width);
        out.push(fit("MCP", width));
        let mcp_budget = height.saturating_sub(out.len());
        let mcp_rows = self.mcp_rows();
        append_rows(&mut out, &mcp_rows, mcp_budget, width);
        out.truncate(MAX_ROWS.min(height));
        out
    }

    pub fn render_styled(&self, width: usize, height: usize) -> Vec<crate::native_ui_style::Line> {
        use crate::native_ui_style::{Line, Role};
        if width == 0 || height == 0 { return Vec::new(); }
        let roomy = height >= 10;
        let mut out = Vec::new();
        let mut rows = Vec::new();
        rows.push(("Status".to_owned(), Role::Heading));
        if roomy { rows.push((String::new(), Role::Description)); }
        let status_budget = height.saturating_sub(if roomy { 7 } else { 2 });
        let mut status = Vec::new();
        append_rows(&mut status, &self.status_rows(), status_budget, width);
        rows.extend(status.into_iter().map(|text| (text, Role::Description)));
        if roomy { rows.push((String::new(), Role::Description)); }
        if rows.len() < height { rows.push(("MCP".to_owned(), Role::Heading)); }
        let mut mcp = Vec::new();
        append_rows(&mut mcp, &self.mcp_rows(), height.saturating_sub(rows.len() + if roomy { 2 } else { 0 }), width);
        rows.extend(mcp.into_iter().map(|text| (text, Role::Description)));
        for (text, role) in rows.into_iter().take(height) {
            out.push(Line {text:fit(&text, width),role,detail_from:None});
        }
        if roomy {
            while out.len() + 1 < height { out.push(Line {text:String::new(),role:Role::Description,detail_from:None}); }
            out.push(Line {text:"Esc close · Tab next page".into(),role:Role::Hint,detail_from:None});
        }
        out
    }

    /// Pure detail view for one selected server: confirmed status and safe
    /// error code only; actions shown as caller intents, `connect` as
    /// unsupported while [`CONNECT_SUPPORTED`] is false.
    #[must_use]
    pub fn render_detail(&self, name: &str, width: usize) -> Vec<String> {
        if width == 0 {
            return Vec::new();
        }
        let Some(entry) = self.mcp.iter().find(|e| e.name == name) else {
            return vec![fit(UNAVAILABLE, width)];
        };
        let mut rows = vec![
            format!("MCP: {}", display(Some(entry.name.as_str()))),
            format!("status: {}", entry.status.as_str()),
            format!("error: {}", entry.status.error_code().unwrap_or("none")),
        ];
        if let Some(reason) = &self.mcp_stale {
            rows.push(format!("snapshot: stale ({reason})"));
        }
        if CONNECT_SUPPORTED {
            rows.push("connect: caller action".to_owned());
        } else {
            rows.push("connect: unsupported (501 mcp_connect_unsupported)".to_owned());
        }
        rows.push("disconnect: caller action".to_owned());
        rows.into_iter().map(|r| fit(&r, width)).collect()
    }

    fn status_rows(&self) -> Vec<String> {
        let daemon = match self.connection {
            Some(true) => "daemon: connected".to_owned(),
            Some(false) => "daemon: disconnected".to_owned(),
            None => format!("daemon: {UNAVAILABLE}"),
        };
        vec![
            daemon,
            format!("model: {}", self.model.label()),
            format!("provider: {}", display(self.provider.as_deref())),
            format!("agent: {}", display(self.agent.as_deref())),
            // Title row: the accepted authenticated bound title with the
            // `(live)` marker ONLY while the binding fact holds; otherwise
            // honest Unavailable (never a fabricated default like `Chat`).
            if self.session_live {
                format!("session: {} (live)", display(self.session_title.as_deref()))
            } else {
                format!("session: {UNAVAILABLE}")
            },
            // Identity row: the actual execution UUID, kept separate from
            // the human-visible title (bounded, control-free).
            format!("session id: {}", display(self.session.as_deref())),
            // Message-count row: the confirmed persisted count of the
            // accepted authenticated snapshot only (bounded usize decimal,
            // width-masked by the pane; never transcript rows, provider
            // deltas, or a fabricated zero). Honest `Unavailable` without
            // an accepted binding fact.
            match self.session_message_count {
                Some(count) => format!("messages: {count}"),
                None => format!("messages: {UNAVAILABLE}"),
            },
            match self.context {
                Some((used, Some(window))) => format!("context: used={used} window={window}"),
                Some((used, None)) => format!("context: used={used} window=unreported"),
                None => format!("context: {UNAVAILABLE}"),
            },
        ]
    }

    fn mcp_rows(&self) -> Vec<String> {
        if !self.mcp_ack {
            return vec![format!("  {LOADING}")];
        }
        let mut rows = Vec::new();
        if self.mcp_stale.is_some() {
            rows.push("  snapshot: stale (last good retained)".to_owned());
        }
        if self.mcp.is_empty() {
            rows.push(format!("  {NO_SERVERS}"));
            return rows;
        }
        for entry in &self.mcp {
            let inclusion = match entry.included {
                Some(false) => " (excluded)",
                _ => "",
            };
            let line = match entry.status.error_code() {
                Some(code) => format!(
                    "  {} {}{inclusion} error={}",
                    display(Some(entry.name.as_str())),
                    entry.status.as_str(),
                    code
                ),
                None => format!(
                    "  {} {}{inclusion}",
                    display(Some(entry.name.as_str())),
                    entry.status.as_str()
                ),
            };
            rows.push(line);
            if rows.len() >= MAX_ROWS {
                break;
            }
        }
        rows
    }

    fn require_known(&self, name: &str) -> Result<(), String> {
        validate_name(name)?;
        if !self.mcp.iter().any(|e| e.name == name) {
            return Err("name: unknown mcp server".to_owned());
        }
        Ok(())
    }
}

/// All-or-nothing parse of a name-keyed status map into bounded entries.
fn parse_mcp(value: &Value) -> Result<Vec<McpEntry>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| "root: must be a JSON object".to_owned())?;
    if map.len() > MAX_MCP_ENTRIES {
        return Err(format!("entries: exceeds {MAX_MCP_ENTRIES}"));
    }
    // Try the legacy raw registry first. This is important because `status`
    // and `included` are both legal server names; wrapper detection cannot be
    // based on top-level key presence.
    let mut entries = Vec::with_capacity(map.len());
    let mut raw_ok = true;
    for (name, raw) in map {
        match parse_entry(name, raw) {
            Ok(mut entry) => {
                entry.included = None;
                entries.push(entry);
            }
            Err(_) => {
                raw_ok = false;
                break;
            }
        }
    }
    if raw_ok {
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        return Ok(entries);
    }

    let status = map
        .get("status")
        .ok_or_else(|| "wrapper.status: required object".to_owned())?;
    let included = map
        .get("included")
        .ok_or_else(|| "wrapper.included: required object".to_owned())?;
    if map.keys().any(|key| key != "status" && key != "included") {
        return Err("wrapper: unknown field".to_owned());
    }
    let mut entries = parse_mcp(status)?;
    let included = included
        .as_object()
        .ok_or_else(|| "wrapper.included: must be an object".to_owned())?;
    if included.len() != entries.len()
        || entries.iter().any(|entry| !included.contains_key(&entry.name))
        || included.keys().any(|name| !entries.iter().any(|entry| &entry.name == name))
    {
        return Err("wrapper.included: keys must exactly match status".to_owned());
    }
    for entry in &mut entries {
        entry.included = Some(
            included
                .get(&entry.name)
                .and_then(Value::as_bool)
                .ok_or_else(|| "wrapper.included: values must be boolean".to_owned())?,
        );
    }
    Ok(entries)
}

fn parse_entry(name: &str, raw: &Value) -> Result<McpEntry, String> {
    validate_name(name)?;
    let obj = raw
        .as_object()
        .ok_or_else(|| "entry: must be an object".to_owned())?;
    let status_str = obj
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| "entry.status: required string".to_owned())?;
    let status = match status_str {
        "connected" => {
            allow_fields(obj, &["status"])?;
            McpStatus::Connected
        }
        "disabled" => {
            allow_fields(obj, &["status"])?;
            McpStatus::Disabled
        }
        "needs_auth" => {
            allow_fields(obj, &["status"])?;
            McpStatus::NeedsAuth
        }
        "pending" => {
            allow_fields(obj, &["status"])?;
            McpStatus::Pending
        }
        "failed" => {
            allow_fields(obj, &["status", "error"])?;
            McpStatus::Failed {
                error: safe_code(required_error(obj)?),
            }
        }
        "needs_client_registration" => {
            allow_fields(obj, &["status", "error"])?;
            McpStatus::NeedsClientRegistration {
                error: safe_code(required_error(obj)?),
            }
        }
        // Never echo the unknown value: it is unvalidated input.
        _ => return Err("entry.status: not a typed MCP status".to_owned()),
    };
    Ok(McpEntry {
        name: name.to_owned(),
        status,
        included: None,
    })
}

/// Reject any field outside the typed union (env/command/header/token
/// material can never enter the view).
fn allow_fields(obj: &serde_json::Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err("entry: unknown field".to_owned());
    }
    Ok(())
}

fn required_error(obj: &serde_json::Map<String, Value>) -> Result<&str, String> {
    obj.get("error")
        .and_then(Value::as_str)
        .ok_or_else(|| "entry.error: required string".to_owned())
}

/// Reduce raw error material to a bounded stable code; anything empty,
/// oversized, non `[a-z0-9_.-]`, or secret-shaped degrades to `internal`.
fn safe_code(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let secretish = [
        "sk-",
        "token",
        "secret",
        "password",
        "bearer",
        "authorization",
        "apikey",
        "api-key",
    ];
    if raw.is_empty()
        || raw.len() > MAX_ERROR_CODE_BYTES
        || secretish.iter().any(|needle| lower.contains(needle))
    {
        return INTERNAL_CODE.to_owned();
    }
    if raw
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.'))
    {
        raw.to_owned()
    } else {
        INTERNAL_CODE.to_owned()
    }
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("name: required non-empty".to_owned());
    }
    if name.len() > MAX_NAME_BYTES {
        return Err("name: exceeds maximum length".to_owned());
    }
    if name.chars().any(char::is_control) {
        return Err("name: control characters are not allowed".to_owned());
    }
    Ok(())
}

/// `None`/empty => `Unavailable`; otherwise bounded control-free text.
fn display(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return UNAVAILABLE.to_owned();
    };
    let cleaned_source = strip_ansi(raw);
    let cleaned: String = cleaned_source
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_FIELD_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        UNAVAILABLE.to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}

/// Canonical identity gate for the ACCEPTED-binding setter: the value must
/// be non-empty, parse with the production contracts [`SessionId`] parser
/// (the same one `bind_commit` step 0b and the listing/sessions commit
/// paths use) and round-trip exactly — `parse::<SessionId>()?.to_string()
/// == raw`, i.e. the full lowercase hyphenated UUID spelling. A value that
/// merely parses (uppercase, hyphenless, braced/URN) is still not
/// canonical, so it is rejected too. Anything else is `None`: the
/// projection fails closed instead of claiming an authenticated binding
/// from an unvalidated string.
fn canonical_session_id(id: Option<String>) -> Option<String> {
    let raw = non_empty(id)?;
    let parsed: SessionId = raw.parse().ok()?;
    (parsed.to_string() == raw).then_some(raw)
}

/// Bounded UTF-8 prefix for raw title input: O(bound) work regardless of
/// caller string size and never splits a scalar (a cut through an escape
/// is finished safely by [`strip_ansi`]'s unterminated-sequence handling).
/// The chat module's identical helper is private, so this minimal copy
/// lives here rather than widening any visibility.
fn clip_title_prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Bounded display title for the `session:` status row: raw input is
/// clipped to [`MAX_INPUT_ROW_BYTES`] FIRST (a hostile public-setter title
/// cannot make sanitization allocate its input size), then real ANSI
/// sequences are removed by the shared transcript [`strip_ansi`] — CSI/OSC/
/// DCS and unterminated sequences drop whole, leaving NO printable residue
/// — then control characters are stripped, the text is trimmed and it is
/// truncated at [`MAX_FIELD_CHARS`] with a `…` cut marker when anything was
/// dropped (the row is additionally width-masked by [`fit`]). Returns `None`
/// when nothing displayable remains — a control-sequence-only title (e.g.
/// `ESC[2J`) is unusable, never a guess and never a fabricated default, so
/// it can never claim `(live)`. Source bound verified: the backend rejects
/// session titles over 512 bytes
/// (`crates/server/src/workspace_sessions.rs::MAX_TITLE_BYTES`) and the
/// listing layer re-checks the same bound, so this projection bound is
/// a defensive subset of an already-bounded pipeline.
fn sanitize_session_title(raw: &str) -> Option<String> {
    let bounded = clip_title_prefix(raw, MAX_INPUT_ROW_BYTES);
    let stripped = strip_ansi(bounded);
    let cleaned: String = stripped.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.chars().count() <= MAX_FIELD_CHARS {
        return Some(cleaned.to_owned());
    }
    let mut out: String = cleaned
        .chars()
        .take(MAX_FIELD_CHARS.saturating_sub(1))
        .collect();
    out.push('…');
    Some(out)
}

fn fit(line: &str, width: usize) -> String {
    line.chars().take(width).collect()
}

/// Append up to `budget` rows; a cut list ends with an honest `+N more`.
fn append_rows(out: &mut Vec<String>, rows: &[String], budget: usize, width: usize) {
    if budget == 0 || rows.is_empty() {
        return;
    }
    if rows.len() <= budget {
        for row in rows {
            out.push(fit(row, width));
        }
        return;
    }
    for row in &rows[..budget.saturating_sub(1)] {
        out.push(fit(row, width));
    }
    out.push(fit(&format!("+{} more", rows.len() + 1 - budget), width));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn good_map() -> Value {
        json!({
            "alpha": {"status": "disabled"},
            "beta": {"status": "failed", "error": "not_connected"}
        })
    }

    /// Usage subsets are display-only facts: an unreported subset renders
    /// `unreported` (never a fabricated zero), an explicit provider zero
    /// stays `0`, and the context total is exactly input+output — cached
    /// and reasoning are subsets of those totals and are never
    /// double-counted into the context row.
    #[test]
    fn usage_subsets_unreported_vs_zero_and_never_double_counted() {
        // Reported subsets render verbatim; the context total is
        // input+output only (120+30=150, NOT 120+30+40+10=200).
        let mut view = StatusView::default();
        view.set_usage(120, 30, Some(40), Some(10), Some(200000));
        let rows = view.render_sidebar(120, 30);
        assert!(rows.iter().any(|r| r == "Context"));
        assert!(rows.iter().any(|r| r == "150 tokens"));
        assert!(!rows.iter().any(|r| r.contains("Input") || r.contains("Cached") || r.contains("Reasoning")));
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=150 window=200000"));
        // Unreported subsets: honest `unreported`, never 0; the measured
        // total stays visible (limit unreported), and the same total
        // contract holds with no subset material at all.
        let mut view = StatusView::default();
        view.set_usage(10, 4, None, None, None);
        let rows = view.render_sidebar(120, 30);
        assert!(rows.iter().any(|r| r == "14 tokens"));
        assert!(!rows.iter().any(|r| r.contains("unreported")));
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=14 window=unreported"));
        // Explicit provider zero is a real report, distinct from missing.
        let mut view = StatusView::default();
        view.set_usage(10, 4, Some(0), Some(0), None);
        let rows = view.render_sidebar(120, 30);
        assert!(rows.iter().any(|r| r == "14 tokens"));
        assert!(!rows.iter().any(|r| r.contains("Cached") || r.contains("Reasoning")));
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=14 window=unreported"));
    }

    #[test]
    fn known_usage_with_unknown_context_limit_omits_capacity_placeholder() {
        let mut view = StatusView::default();
        view.set_usage(120, 30, None, None, None);
        let rows = view.render_sidebar(120, 30);
        assert!(rows.iter().any(|row| row == "Context"));
        assert!(rows.iter().any(|row| row == "150 tokens"));
        assert!(!rows.iter().any(|row| row.contains("capacity") || row.contains("Input") || row.contains("Output")));
        assert!(!rows.iter().any(|row| row.contains("window=0") || row.contains("0%")));
    }

    /// Cached tokens are a subset of the provider input total and are never
    /// added into the context total (no double counting), independent of
    /// whether the model limit is known.
    #[test]
    fn measured_usage_with_unknown_limit_is_not_unavailable() {
        let mut view = StatusView::default();
        view.set_usage(120, 30, None, None, None);
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=150 window=unreported"));
        assert!(!rows.iter().any(|r| r == "context: Unavailable"));

        let mut view = StatusView::default();
        view.set_usage(120, 30, Some(40), Some(10), None);
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=150 window=unreported"));
    }

    /// A confirmed limit/usage pair is retained once the model is known.
    #[test]
    fn confirmed_limit_completes_projection() {
        let mut view = StatusView::default();
        view.set_usage(120, 30, None, None, Some(200000));
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=150 window=200000"));
    }

    #[test]
    fn absent_usage_and_context_limit_remains_unreported() {
        let view = StatusView::default();
        let rows = view.render_sidebar(120, 30);
        assert!(!rows.iter().any(|row| row == "Context" || row.contains("unreported")));
        assert!(!rows.iter().any(|row| row.contains("Input 0") || row.contains("Output 0")));
    }

    /// CP-17: all five provider token classes zero is *no assistant usage*,
    /// not a measured zero. `set_usage` must clear to a hidden row: the
    /// right-footer usage label and the sidebar token row paint nothing, even
    /// when a context window or a stale five-class projection was previously
    /// set, while the measured tuple is retained for a stable `/context` hit.
    #[test]
    fn absent_usage_and_context_limit_all_zero_clears_to_hidden_row() {
        let mut view = StatusView::default();
        // A prior binding/live turn carried real usage and five classes.
        view.set_usage(120, 30, Some(40), Some(10), Some(200_000));
        view.set_usage_classes(Some(native_sidebar::classes_from_wire(120, 30, Some(40), Some(10))));
        assert!(view.usage_status_label().as_deref().is_some_and(|label| label.starts_with("150 ")));
        assert!(view.render(120, 30).iter().any(|r| *r == "context: used=150 window=200000"));
        assert!(view.render_sidebar(120, 30).iter().any(|r| r == "Context" || r.contains("150 tokens")));

        // No assistant usage: every class zero (cached/reasoning absent or
        // explicit zero), keep the known window — still no visible usage row.
        view.set_usage(0, 0, None, None, Some(200_000));
        let hidden = view.usage_status_label();
        assert!(hidden.as_deref().is_some_and(|label| label.trim().is_empty()),
            "footer usage cell is blank, not a fabricated zero: {hidden:?}");
        assert!(!hidden.as_deref().is_some_and(|label| label.contains('0') || label.contains("Context")));
        assert!(!view.render_sidebar(120, 30).iter().any(|r| r == "Context" || r.contains("0 tokens")));

        // A real positive total paints the label again.
        view.set_usage(10, 4, None, None, None);
        assert_eq!(view.usage_status_label().as_deref(), Some("14"));
        assert!(view.render_sidebar(120, 30).iter().any(|r| r == "Context"));

        // Explicit provider zeros for all subsets are equally absent.
        view.set_usage(0, 0, Some(0), Some(0), None);
        assert!(view.usage_status_label().as_deref().is_some_and(|label| label.trim().is_empty()));
        assert!(!view.render_sidebar(120, 30).iter().any(|r| r == "Context" || r.contains("0 tokens")));
    }

    /// CP-17 core observable in isolation: a fresh view with all five classes
    /// zero and no known window paints no visible footer usage text (only the
    /// blank, hit-stable cell) and no sidebar token row — never a fabricated
    /// `0` / `0%` row. Upstream `contextUsage` returns `undefined` for
    /// `tokens <= 0`, so no right-footer usage row is gated on.
    #[test]
    fn absent_usage_from_fresh_view_never_paints_zero_row() {
        let mut view = StatusView::default();
        view.set_usage(0, 0, None, None, None);
        let label = view.usage_status_label();
        assert!(
            label.as_deref().is_some_and(|label| label.trim().is_empty()),
            "no visible zero label: {label:?}"
        );
        // The observable is a *hidden* row, never a fabricated `0` / `0%`:
        // the hit-stable cell carries no digit and no percent sign at all.
        assert!(
            !label.as_deref().is_some_and(|s| s.chars().any(|c| c.is_ascii_digit())),
            "footer usage cell contains no zero/digit: {label:?}"
        );
        assert!(
            !label.as_deref().is_some_and(|s| s.contains('%')),
            "footer usage cell contains no fabricated percent: {label:?}"
        );
        let sidebar = view.render_sidebar(120, 30).join("\n");
        assert!(!sidebar.contains("0 tokens"), "no fabricated zero token row: {sidebar:?}");
        assert!(!sidebar.contains("Context"), "context section stays hidden: {sidebar:?}");
    }

    /// CP-17: retracting to *no assistant usage* is stable across repeated
    /// provider observations, and a known context window alone can never
    /// revive a fabricated `0`/`0%` row. Every all-zero pass keeps the footer
    /// cell blank (hit-stable) and the sidebar token row hidden; a single real
    /// token restores both surfaces.
    #[test]
    fn absent_usage_retraction_is_stable_with_known_window() {
        let mut view = StatusView::default();
        for _ in 0..3 {
            // A known window must not turn all-zero classes into `0 (0%)`.
            view.set_usage(0, 0, Some(0), Some(0), Some(200_000));
            let label = view.usage_status_label();
            assert!(
                label.as_deref().is_some_and(|label| label.trim().is_empty()),
                "footer cell stays blank across retracts: {label:?}"
            );
            assert!(
                !label.as_deref().is_some_and(|s| s.chars().any(|c| c.is_ascii_digit()) || s.contains('%')),
                "no fabricated zero/percent across retracts: {label:?}"
            );
            assert!(
                !view.render_sidebar(120, 30).iter().any(|r| r == "Context" || r.contains("0 tokens")),
                "sidebar stays hidden across retracts"
            );
        }

        // One real token restores the footer label and the sidebar row.
        view.set_usage(1, 0, None, None, None);
        assert_eq!(view.usage_status_label().as_deref(), Some("1"));
        assert!(view.render_sidebar(120, 30).iter().any(|r| r == "Context" || r.contains("1 tokens")));
    }

    #[test]
    fn unconfirmed_connection_never_renders_connected() {
        let view = StatusView::default();
        let rows = view.render(120, 30);
        assert!(rows.contains(&"daemon: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r.contains("daemon: connected")));
        let mut confirmed = StatusView::default();
        confirmed.set_connection(true);
        assert!(confirmed
            .render(120, 30)
            .contains(&"daemon: connected".to_owned()));
        confirmed.set_connection_unknown();
        assert!(confirmed
            .render(120, 30)
            .contains(&"daemon: Unavailable".to_owned()));
    }

    /// Root cause gate for the reported `context: Unavailable`: the selected
    /// model's catalog `context_window` is commonly absent
    /// (`/api/config/providers` keys `id|name|provider_id|context_window`;
    /// the key is optional), so `tui_entry.rs:4232` calls
    /// `set_context_window(None)` and the measured provider usage must still
    /// render. A confirmed usage observation is never retracted by a missing
    /// limit, and no reserved-buffer or other invented capacity is shown.
    #[test]
    fn measured_usage_survives_missing_model_context_window() {
        let mut view = StatusView::default();
        // Real event order: usage arrives, then the selected-model limit is
        // reconciled from a catalog entry that has no `context_window`.
        view.set_usage(120, 30, None, None, None);
        view.set_context_window(None);
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=150 window=unreported"));
        assert!(!rows.iter().any(|r| r == "context: Unavailable"));
        // Only the capacity caption is unknown; no invented limit appears.
        let sidebar = view.render_sidebar(120, 30);
        assert!(sidebar.iter().any(|r| r == "Context"));
        assert!(sidebar.iter().any(|r| r == "150 tokens"));
        assert!(!sidebar.iter().any(|r| r.contains("capacity") || r.contains("unreported")));
        assert!(!sidebar.iter().any(|r| r.contains('%')));
        // A later confirmed limit upgrades the same measured total.
        view.set_context_window(Some(200000));
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| *r == "context: used=150 window=200000"));
    }

    #[test]
    fn both_headings_visible_at_120x30() {
        let mut view = StatusView::default();
        view.apply_mcp(&good_map()).unwrap();
        view.set_model(Some("m".to_owned()));
        let rows = view.render(120, 30);
        assert_eq!(rows[0], "Status");
        let mcp_at = rows.iter().position(|r| r == "MCP").expect("MCP heading");
        assert!(mcp_at < 30);
        assert!(rows.len() <= 30);
        assert!(rows.iter().all(|r| r.chars().count() <= 120));
        // Degenerate sizes still behave.
        assert!(StatusView::default().render(0, 30).is_empty());
        assert_eq!(StatusView::default().render(120, 2), ["Status", "MCP"]);
    }

    #[test]
    fn malformed_snapshot_retains_last_good_and_marks_stale() {
        let mut view = StatusView::default();
        view.apply_mcp(&good_map()).unwrap();
        assert_eq!(view.entries().len(), 2);
        let err = view.apply_mcp(&json!([1, 2])).unwrap_err();
        assert!(err.contains("root"));
        assert_eq!(view.entries().len(), 2);
        assert!(view.mcp_stale().is_some());
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| r.contains("stale")));
    }

    #[test]
    fn authenticated_session_projection_renders_connected_but_excluded_servers() {
        let mut view = StatusView::default();
        // This is the authenticated GET /api/sessions/{id}/mcp response,
        // rather than the legacy global GET /api/mcp status map.  The two
        // connected servers deliberately differ only in session inclusion.
        let session_projection = json!({
            "status": {
                "alpha": {"status": "connected"},
                "beta": {"status": "connected"}
            },
            "included": {"alpha": false, "beta": true}
        });
        view.apply_mcp(&session_projection)
            .expect("session MCP projection should be accepted");
        let rows = view.render_sidebar(38, 30);
        let alpha = rows.iter().position(|row| row.contains("alpha")).expect("alpha row");
        let beta = rows.iter().position(|row| row.contains("beta")).expect("beta row");
        // `mcp.tsx:20-32` renders its own capitalised labels; the wire
        // status string is never painted verbatim.
        assert_eq!(rows[alpha], "• alpha          Connected (excluded)");
        assert_eq!(rows[beta], "• beta                      Connected");
    }

    #[test]
    fn malformed_session_inclusion_is_rejected_atomically() {
        let mut view = StatusView::default();
        view.apply_mcp(&json!({"alpha": {"status": "connected"}})).unwrap();
        let before = view.render_sidebar(38, 30);
        let malformed = json!({
            "status": {"alpha": {"status": "connected"}},
            "included": {"alpha": "not-a-boolean", "missing": true}
        });
        assert!(view.apply_mcp(&malformed).is_err());
        assert_eq!(view.render_sidebar(38, 30), before);
    }

    #[test]
    fn every_configured_server_is_reachable_with_matching_scrolled_hit_rows() {
        let status: serde_json::Map<String, Value> = (0..MAX_MCP_ENTRIES)
            .map(|index| (format!("server-{index:02}"), json!({"status":"connected"}))).collect();
        let included: serde_json::Map<String, Value> = status.keys().enumerate()
            .map(|(index, name)| (name.clone(), json!(index + 1 != MAX_MCP_ENTRIES))).collect();
        let mut view = StatusView::default();
        view.apply_mcp(&json!({"status":status,"included":included})).unwrap();
        let last = format!("server-{:02}", MAX_MCP_ENTRIES - 1);
        assert!(!view.render_sidebar(38, 8).join("\n").contains(&last));
        view.scroll_sidebar(isize::MAX, 8);
        let visible = view.render_sidebar(38, 8);
        let row = visible.iter().position(|line| line.contains(&last)).expect("last MCP server must be reachable");
        assert_eq!(view.mcp_sidebar_hit(38, 8, row), Some((last.as_str(), false)));
        view.scroll_sidebar(isize::MIN, 8);
        let first = view.render_sidebar(38, 8);
        let heading = first.iter().position(|row| row == "▼ MCP").expect("expanded MCP heading");
        assert_eq!(view.mcp_sidebar_row_hit(38, 8, heading), Some(McpSidebarHit::Toggle));
        let row = first.iter().position(|line| line.contains("server-00")).expect("first MCP server must remain reachable");
        assert_eq!(view.mcp_sidebar_hit(38, 8, row), Some(("server-00", true)));
    }

    #[test]
    fn direct_binding_commit_retracts_previous_session_mcp_authority() {
        let mut view = StatusView::default();
        view.set_session_binding(Some(opencode_rk_contracts::SessionId::new().to_string()), Some("First".into()), Some(0));
        view.apply_mcp(&json!({"status":{"alpha":{"status":"connected"}},"included":{"alpha":true}})).unwrap();
        assert_eq!(view.mcp_included("alpha"), Some(true));
        view.set_session_binding(Some(opencode_rk_contracts::SessionId::new().to_string()), Some("Second".into()), Some(0));
        assert_eq!(view.mcp_included("alpha"), None, "the binding transaction must invalidate old-session authority before a new fetch");
    }

    #[test]
    fn repeated_small_wheel_steps_reach_the_end_without_resetting_offset() {
        let status: serde_json::Map<String, Value> = (0..MAX_MCP_ENTRIES)
            .map(|index| (format!("server-{index:02}"), json!({"status":"connected"}))).collect();
        let included: serde_json::Map<String, Value> = status.keys()
            .map(|name| (name.clone(), json!(true))).collect();
        let mut view = StatusView::default();
        view.apply_mcp(&json!({"status":status,"included":included})).unwrap();
        for _ in 0..100 { view.scroll_sidebar(3, 8); }
        assert!(view.render_sidebar(38, 8).join("\n").contains("server-63"));
        let final_rows = view.render_sidebar(38, 8);
        view.scroll_sidebar(3, 8);
        assert_eq!(view.render_sidebar(38, 8), final_rows);
    }

    #[test]
    fn todo_projection_matches_the_backend_collection_budget_at_its_exact_limit() {
        let mut todos = (0..20).map(|index| serde_json::json!({
            "id":format!("todo-{index}"), "content":"x".repeat(2900),
            "status":"pending", "priority":"medium"
        })).collect::<Vec<_>>();
        let used = serde_json::to_vec(&todos).unwrap().len();
        let mut remaining = MAX_TODO_COLLECTION_BYTES - used;
        for todo in &mut todos {
            let content = todo["content"].as_str().unwrap();
            let add = remaining.min(4096 - content.len());
            todo["content"] = Value::String(format!("{content}{}", "x".repeat(add)));
            remaining -= add;
        }
        assert_eq!(remaining, 0);
        assert_eq!(serde_json::to_vec(&todos).unwrap().len(), MAX_TODO_COLLECTION_BYTES);
        let typed: Vec<Todo> = serde_json::from_value(Value::Array(todos.clone())).unwrap();
        validate_todos(&typed).expect("the exact collection bound is accepted by storage");
        let mut view = StatusView::default();
        view.apply_todos(&json!({"todos":todos})).expect("the UI must accept every backend-valid collection, including envelope overhead");
        assert_eq!(view.todos(), Some(typed.as_slice()));
    }

    #[test]
    fn persisted_todos_preserve_order_statuses_and_atomic_invalid_refreshes() {
        let mut view = StatusView::default();
        let expected = json!({"todos":[
            {"id":"z","content":"Inspect persisted payload","status":"in_progress","priority":"high"},
            {"id":"a","content":"Keep declared order","status":"completed","priority":"low"}
        ]});
        view.apply_todos(&expected).unwrap();
        let rows = view.render_sidebar(120, 40);
        let z = rows.iter().position(|row| row.contains("Inspect persisted payload")).unwrap();
        let a = rows.iter().position(|row| row.contains("Keep declared order")).unwrap();
        assert!(z < a);
        assert!(rows[z].starts_with("[•] "));
        assert!(rows[a].starts_with("[✓] "));
        assert!(!rows[z].contains("[high]"));
        let previous = view.todos().unwrap().to_vec();
        for invalid in [json!({"todos":null}), json!({"todos":[],"extra":true}),
            json!({"todos":[{"id":"x","content":"Bad status","status":"invented","priority":"low"}]})] {
            assert!(view.apply_todos(&invalid).is_err());
            assert_eq!(view.todos(), Some(previous.as_slice()));
        }
        view.set_session_binding(Some(SessionId::new().to_string()), Some("Another session".into()), Some(0));
        assert!(view.todos().is_none());
        view.apply_todos(&json!({"todos":[]})).unwrap();
        assert!(!view.render_sidebar(38, 30).iter().any(|row| row == "Todo" || row.contains("No todos")));
    }

    #[test]
    fn todo_identifiers_do_not_push_the_task_and_status_out_of_the_sidebar() {
        let mut view = StatusView::default();
        view.apply_todos(&json!({"todos":[{
            "id":"i".repeat(128), "content":"Readable task", "status":"pending", "priority":"low"
        }]})).unwrap();
        let rows = view.render_sidebar(38, 30);
        let line = rows.iter().find(|row| row.contains("Readable task")).expect("task content must remain visible regardless of ID length");
        assert!(line.starts_with("[ ] "));
        assert!(!line.contains(&"i".repeat(128)));
    }

    #[test]
    fn unknown_status_and_unknown_field_rejected() {
        let mut view = StatusView::default();
        assert!(view
            .apply_mcp(&json!({"a": {"status": "totally_new"}}))
            .is_err());
        assert!(view.apply_mcp(&json!({"a": {"status": "failed"}})).is_err());
        assert!(view
            .apply_mcp(&json!({"a": {"status": "disabled", "error": "x"}}))
            .is_err());
        assert!(view
            .apply_mcp(&json!({"a": {"status": "disabled", "environment": {"K": "v"}}}))
            .is_err());
        assert!(!view.mcp_acknowledged());
        assert!(view.entries().is_empty());
    }

    // SIDE-07: the upstream `pending` member
    // (`packages/schema/src/mcp.ts:72-88`) must be accepted, projected to the
    // live "Connecting" sidebar row, and worded `Connecting …`. If the
    // `pending` parse arm or the sidebar mapping is removed this fails.
    #[test]
    fn side07_pending_mcp_status_reaches_the_connecting_sidebar_row() {
        let mut view = StatusView::default();
        view.apply_mcp(&json!({"alpha": {"status": "pending"}}))
            .unwrap();
        assert_eq!(view.entries()[0].status, McpStatus::Pending);
        assert_eq!(view.entries()[0].status.as_str(), "pending");
        assert_eq!(view.entries()[0].status.footer_word(), "Connecting …");
        let rendered: String = view.render_sidebar(38, 30).join("\n");
        assert!(
            rendered.contains("Connecting"),
            "pending must paint the live Connecting row: {rendered:?}"
        );
        // An unknown field is still rejected on the new arm.
        assert!(view
            .apply_mcp(&json!({"beta": {"status": "pending", "error": "x"}}))
            .is_err());
    }

    #[test]
    fn control_char_name_and_secret_error_never_render() {
        let mut view = StatusView::default();
        assert!(view
            .apply_mcp(&json!({"bad\u{1}name": {"status": "disabled"}}))
            .is_err());
        view.apply_mcp(&json!({"ok": {"status": "failed", "error": "sk-SECRET123 token=abc"}}))
            .unwrap();
        assert_eq!(view.entries()[0].status.error_code(), Some(INTERNAL_CODE));
        let rendered: String = view.render(120, 30).join("\n");
        let detail: String = view.render_detail("ok", 120).join("\n");
        for leak in ["SECRET123", "token=abc", "sk-"] {
            assert!(!rendered.contains(leak), "rendered leaked {leak}");
            assert!(!detail.contains(leak), "detail leaked {leak}");
        }
        assert!(rendered.contains("error=internal"));
    }

    #[test]
    fn entry_count_bounded_to_64() {
        let build = |n: usize| {
            let mut map = serde_json::Map::new();
            for i in 0..n {
                map.insert(format!("s{i:03}"), json!({"status": "disabled"}));
            }
            Value::Object(map)
        };
        let mut view = StatusView::default();
        view.apply_mcp(&build(MAX_MCP_ENTRIES)).unwrap();
        assert_eq!(view.entries().len(), MAX_MCP_ENTRIES);
        let err = view.apply_mcp(&build(MAX_MCP_ENTRIES + 1)).unwrap_err();
        assert!(err.contains("exceeds"));
        assert_eq!(view.entries().len(), MAX_MCP_ENTRIES);
    }

    #[test]
    fn loading_until_ack_then_no_servers_for_fresh_empty() {
        let mut view = StatusView::default();
        assert!(view.render(120, 30).iter().any(|r| r.contains(LOADING)));
        view.apply_mcp(&json!({})).unwrap();
        assert!(view.mcp_acknowledged());
        let rows = view.render(120, 30);
        assert!(rows.iter().any(|r| r.contains(NO_SERVERS)));
        assert!(!rows.iter().any(|r| r.contains(LOADING)));
    }

    #[test]
    fn absent_fields_render_unavailable_and_intents_have_no_effect() {
        let mut view = StatusView::default();
        let rows = view.render(120, 30);
        for label in ["model:", "provider:", "agent:", "session:", "context:"] {
            assert!(rows.iter().any(|r| r.starts_with(label)));
        }
        assert!(rows.iter().filter(|r| r.ends_with(UNAVAILABLE)).count() >= 4);
        view.set_model(Some("  ".to_owned()));
        assert!(view
            .render(120, 30)
            .contains(&format!("model: {UNAVAILABLE}")));
        view.apply_mcp(&good_map()).unwrap();
        let before = view.entries().to_vec();
        let intent = view.intent_disconnect("alpha").unwrap();
        assert_eq!(
            intent,
            McpIntent::Disconnect {
                name: "alpha".to_owned()
            }
        );
        assert_eq!(view.entries(), before.as_slice());
        assert!(view.intent_connect("missing").is_err());
        assert!(!CONNECT_SUPPORTED);
    }

    #[test]
    fn model_slot_default_unset_and_selected_are_distinct() {
        // Default: never observed => Unavailable, never `unset`.
        let mut view = StatusView::default();
        let rows = view.render(120, 30);
        assert!(rows.contains(&"model: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r == "model: unset"));
        // Confirmed no-selection => exact canonical label.
        view.set_model(None);
        let rows = view.render(120, 30);
        assert!(rows.contains(&"model: unset".to_owned()));
        assert!(!rows.iter().any(|r| r == "model: Unavailable"));
        // Confirmed selection => the actual label.
        view.set_model(Some("gpt-5.2".to_owned()));
        assert!(view.render(120, 30).contains(&"model: gpt-5.2".to_owned()));
        // Failed refresh retracts to unknown without inventing `unset`.
        view.set_model_unknown();
        let rows = view.render(120, 30);
        assert!(rows.contains(&"model: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r == "model: unset"));
        // An invalid label is not an observation: last good state is kept,
        // and it is never relabelled `unset`.
        view.set_model(Some("gpt-5.2".to_owned()));
        view.set_model(Some("   ".to_owned()));
        assert!(view.render(120, 30).contains(&"model: gpt-5.2".to_owned()));
        let mut never_observed = StatusView::default();
        never_observed.set_model(Some("\u{1}\u{2}".to_owned()));
        assert!(never_observed
            .render(120, 30)
            .contains(&"model: Unavailable".to_owned()));
    }

    #[test]
    fn lost_connection_does_not_fabricate_unset() {
        let mut view = StatusView::default();
        view.set_connection(true);
        view.set_model(Some("gpt-5.2".to_owned()));
        view.set_connection(false);
        let rows = view.render(120, 30);
        assert!(rows.contains(&"daemon: disconnected".to_owned()));
        assert!(rows.contains(&"model: gpt-5.2".to_owned()));
        assert!(!rows.iter().any(|r| r == "model: unset"));
        view.set_connection_unknown();
        let rows = view.render(120, 30);
        assert!(rows.contains(&"daemon: Unavailable".to_owned()));
        assert!(rows.contains(&"model: gpt-5.2".to_owned()));
        // A confirmed unset is likewise not erased or invented by a
        // connection change: connection loss reconciles the caller only.
        let mut fresh = StatusView::default();
        fresh.set_model(None);
        fresh.set_connection_unknown();
        let rows = fresh.render(120, 30);
        assert!(rows.contains(&"model: unset".to_owned()));
        assert!(!rows.iter().any(|r| r == "model: Unavailable"));
    }

    const BOUND_ID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

    /// RECOVERY-DURABILITY-001 regression: an accepted authenticated
    /// snapshot maps to the visible `session: Chat (live)` title row with
    /// the execution UUID preserved as a SEPARATE identity row, and the
    /// Status pane heading stays row 0 (primary right-pane contract).
    #[test]
    fn accepted_binding_renders_title_live_and_uuid_separate() {
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Chat".to_owned()), None);
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Chat (live)".to_owned()));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        assert_eq!(rows[0], "Status");
        // The title row and the identity row are distinct rows.
        let titles = rows.iter().filter(|r| r.starts_with("session:")).count();
        assert_eq!(titles, 1);
        assert_eq!(
            rows.iter().filter(|r| r.starts_with("session id:")).count(),
            1
        );
    }

    /// Initial/unbound state and any bare-id observation can never claim
    /// `(live)`: no accepted binding fact, no title, no marker — and a
    /// bare id retracts a previous bound pair instead of leaving a
    /// mismatched stale title.
    #[test]
    fn unbound_bare_id_never_claims_live() {
        let mut view = StatusView::default();
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Unavailable".to_owned()));
        assert!(rows.contains(&"session id: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r.contains("(live)")));
        view.set_session(Some(BOUND_ID.to_owned()));
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Unavailable".to_owned()));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        assert!(!rows.iter().any(|r| r.contains("(live)")));
        // A later bare observation retracts an earlier bound pair.
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Chat".to_owned()), None);
        assert!(view
            .render(120, 30)
            .contains(&"session: Chat (live)".to_owned()));
        view.set_session(Some(BOUND_ID.to_owned()));
        let rows = view.render(120, 30);
        assert!(!rows.iter().any(|r| r.contains("(live)")));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
    }

    /// A successful switch changes id and title TOGETHER (never a stale
    /// title paired with a new id), and a binding with an unusable title
    /// keeps the identity without any live claim or fabricated name.
    #[test]
    fn switch_changes_id_and_title_together_never_mismatched() {
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Alpha".to_owned()), None);
        view.set_session_binding(Some(B.to_owned()), Some("Beta".to_owned()), None);
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Beta (live)".to_owned()));
        assert!(rows.contains(&format!("session id: {B}")));
        assert!(!rows.iter().any(|r| r.contains("Alpha")));
        assert!(!rows.iter().any(|r| r.contains(BOUND_ID)));
        // Unusable (blank-after-sanitize) title: id kept, no live, no name.
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("   ".to_owned()), None);
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Unavailable".to_owned()));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        assert!(!rows.iter().any(|r| r.contains("(live)")));
    }

    /// Hostile titles (escape sequences, control bytes, oversized input)
    /// are sanitized and bounded: no control character reaches the row,
    /// the cut is marked with `…`, the identity row is untouched, and a
    /// control-only title can never fabricate a name or a live claim.
    #[test]
    fn hostile_title_sanitized_bounded_no_escape_no_fake_identity() {
        let hostile = format!(
            "\u{1b}[31mevil\u{1b}[0m\u{7}\nlinebreak {}",
            "t".repeat(4096)
        );
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some(hostile), None);
        // Width 200 keeps the full bounded row visible for exact checks.
        let rows = view.render(200, 30);
        let title_row = rows
            .iter()
            .find(|r| r.starts_with("session:"))
            .expect("title row");
        assert!(!title_row.chars().any(char::is_control), "no control leak");
        assert!(
            title_row.chars().count()
                <= "session: ".chars().count() + MAX_FIELD_CHARS + " (live)".chars().count(),
            "bounded with cut marker"
        );
        assert!(title_row.contains('…'), "dot-ellipsis on truncation");
        assert!(title_row.ends_with(" (live)"), "still the bound title");
        // Raw escape bytes never survive into the rendered row.
        assert!(!title_row.contains('\u{1b}'));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        // Control-only title: nothing displayable -> no name, no live.
        let mut view2 = StatusView::default();
        view2.set_session_binding(
            Some(BOUND_ID.to_owned()),
            Some("\u{1b}[2J\u{7}".to_owned()),
            None,
        );
        let rows2 = view2.render(120, 30);
        assert!(rows2.contains(&"session: Unavailable".to_owned()));
        assert!(!rows2.iter().any(|r| r.contains("(live)")));
        // Width masking: every rendered row fits the requested width.
        let narrow = view.render(20, 30);
        assert!(narrow.iter().all(|r| r.chars().count() <= 20));
    }

    /// RECOVERY-DURABILITY-001 (v2 fail-closed guard): the accepted-binding
    /// setter itself validates the canonical session id, so a malformed or
    /// noncanonical id can never render `(live)`, a title, or a forged
    /// identity row — while the canonical lowercase UUID + bound title
    /// control still renders `session: Chat (live)` with the id row.
    /// Table-driven against the REAL setter (no mirrored predicate).
    #[test]
    fn accepted_binding_requires_canonical_id_rejects_five_shapes() {
        let rejected = [
            Some("not-a-session-id".to_owned()),
            // Parses as a UUID, but not the canonical lowercase spelling.
            Some("AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA".to_owned()),
            // Parses as a UUID, but not the canonical hyphenated spelling.
            Some("aaaaaaaaaaaa4aaa8aaaaaaaaaaaaaaa".to_owned()),
            Some(String::new()),
            None,
        ];
        for id in rejected {
            let mut view = StatusView::default();
            view.set_session_binding(id, Some("Chat".to_owned()), None);
            let rows = view.render(120, 30);
            assert!(
                !rows.iter().any(|r| r.contains("(live)")),
                "no live claim without a canonical id: {rows:?}"
            );
            assert!(
                rows.contains(&"session: Unavailable".to_owned()),
                "no title claim without a canonical id: {rows:?}"
            );
            assert!(
                rows.contains(&"session id: Unavailable".to_owned()),
                "rejected id never forges an identity row: {rows:?}"
            );
        }
        // Valid control: canonical id + accepted bound title still renders.
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Chat".to_owned()), None);
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Chat (live)".to_owned()));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
    }

    /// RECOVERY-DURABILITY-001 (v3 sanitizer regression): ANSI sequences
    /// are stripped BEFORE the live decision — a control-sequence-only or
    /// control-only title sanitizes to nothing (`Unavailable`, no `(live)`,
    /// canonical id row retained truthfully), while ANSI-wrapped real text
    /// still renders its title live. Unterminated sequences drop with no
    /// printable residue, and an oversized ESC-prefixed title stays a
    /// bounded, control-free `…` prefix. Table-driven against the REAL
    /// setter/renderer (no mirrored predicate).
    #[test]
    fn ansi_titles_fail_closed_or_render_sanitized() {
        // ANSI-only (CSI / OSC) and control-only payloads: nothing
        // displayable remains -> title Unavailable, never live; the
        // canonical id row stays truthful.
        for raw in [
            "\u{1b}[2J",
            "\u{1b}]0;evil window title\u{7}",
            "\u{7}\u{1b}[0m",
        ] {
            let mut view = StatusView::default();
            view.set_session_binding(Some(BOUND_ID.to_owned()), Some(raw.to_owned()), None);
            let rows = view.render(120, 30);
            assert!(
                rows.contains(&"session: Unavailable".to_owned()),
                "no printable ANSI residue: {raw:?} -> {rows:?}"
            );
            assert!(!rows.iter().any(|r| r.contains("(live)")), "{raw:?}");
            assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        }
        // ANSI-wrapped real text: sequence stripped, title still live.
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(BOUND_ID.to_owned()),
            Some("\u{1b}[31mChat\u{1b}[0m".to_owned()),
            None,
        );
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Chat (live)".to_owned()));
        // Unterminated trailing CSI: dropped to end of input, the leading
        // legit text is honored and no parameter residue survives.
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(BOUND_ID.to_owned()),
            Some("Ready\u{1b}[38;5;".to_owned()),
            None,
        );
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Ready (live)".to_owned()));
        assert!(!rows.iter().any(|r| r.contains("38;5")));
        // Oversized ESC-prefixed title: bounded sanitized `…` prefix, no
        // control byte and no raw escape reach the rendered row.
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(BOUND_ID.to_owned()),
            Some(format!("\u{1b}[2Jevil{}", "t".repeat(4096))),
            None,
        );
        // Width 200 keeps the full bounded row visible for exact checks.
        let rows = view.render(200, 30);
        let title_row = rows
            .iter()
            .find(|r| r.starts_with("session:"))
            .expect("title row");
        assert!(!title_row.chars().any(char::is_control), "no control leak");
        assert!(!title_row.contains('\u{1b}'), "no raw escape");
        assert!(title_row.contains('…'), "dot-ellipsis on truncation");
        assert!(
            title_row.chars().count()
                <= "session: ".chars().count() + MAX_FIELD_CHARS + " (live)".chars().count(),
            "bounded with cut marker"
        );
        assert!(title_row.ends_with(" (live)"), "still the bound title");
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
    }

    /// RECOVERY-DURABILITY-001 (v4): the accepted tuple is (canonical id,
    /// display title, confirmed persisted snapshot count). The confirmed
    /// count travels ONLY with an accepted canonical binding (including a
    /// valid empty-history 0), survives an unusable display title (its
    /// provenance is the accepted snapshot, not the title), and is
    /// cleared — never fabricated — for invalid, bare or unavailable
    /// bindings. Driven through the REAL setter/renderer.
    #[test]
    fn accepted_tuple_carries_confirmed_count_and_retracts_without_binding() {
        // Accepted tuple: title live, UUID separate, confirmed count shown.
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Chat".to_owned()), Some(7));
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Chat (live)".to_owned()));
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        assert!(rows.contains(&"messages: 7".to_owned()));
        // A confirmed empty-history count of 0 is a valid accepted fact,
        // distinct from `Unavailable` (never fabricated, never conflated).
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Chat".to_owned()), Some(0));
        let rows = view.render(120, 30);
        assert!(rows.contains(&"messages: 0".to_owned()));
        assert!(rows.contains(&"session: Chat (live)".to_owned()));
        // Unusable title + accepted canonical id: no live claim, but the
        // confirmed snapshot count remains a truthful accepted fact.
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("   ".to_owned()), Some(7));
        let rows = view.render(120, 30);
        assert!(rows.contains(&"session: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r.contains("(live)")));
        assert!(rows.contains(&"messages: 7".to_owned()));
        // Invalid/bare ids fail closed for the WHOLE tuple: no count.
        for raw in ["aaaa", "", "AAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"] {
            let mut view = StatusView::default();
            view.set_session_binding(Some(raw.to_owned()), Some("Chat".to_owned()), Some(7));
            let rows = view.render(120, 30);
            assert!(rows.contains(&"session: Unavailable".to_owned()), "{raw:?}");
            assert!(
                rows.contains(&"messages: Unavailable".to_owned()),
                "{raw:?}"
            );
            assert!(!rows.iter().any(|r| r.contains("messages: 7")), "{raw:?}");
        }
        // A bare id observation retracts the whole previous tuple.
        let mut view = StatusView::default();
        view.set_session_binding(Some(BOUND_ID.to_owned()), Some("Chat".to_owned()), Some(7));
        view.set_session(Some(BOUND_ID.to_owned()));
        let rows = view.render(120, 30);
        assert!(rows.contains(&format!("session id: {BOUND_ID}")));
        assert!(rows.contains(&"session: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r.contains("(live)")));
        assert!(rows.contains(&"messages: Unavailable".to_owned()));
        assert!(!rows.iter().any(|r| r.contains("messages: 7")));
    }

    /// RECOVERY-DURABILITY-001 (v4): the count row is bounded and width-
    /// safe — the full confirmed usize decimal fits the real 39-column
    /// right pane (label 9 + up to 20 digits = 29 < 39) with no clipping
    /// artifact and no unbounded content.
    #[test]
    fn count_row_is_width_bounded_at_39_columns() {
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(BOUND_ID.to_owned()),
            Some("Chat".to_owned()),
            Some(usize::MAX),
        );
        // Width 39 = the actual production right pane at 120 columns.
        let rows = view.render(39, 30);
        let count_row = rows
            .iter()
            .find(|r| r.starts_with("messages:"))
            .expect("count row");
        assert_eq!(
            count_row,
            &format!("messages: {}", usize::MAX),
            "the full confirmed decimal fits the real right pane unclipped"
        );
        assert!(count_row.chars().count() <= 39, "bounded by the pane width");
        assert!(rows.contains(&"session: Chat (live)".to_owned()));
    }
}
    #[test]
    fn sidebar_hides_unobserved_todos_without_claiming_an_empty_collection() {
        let view = StatusView::default();
        let rows = view.render_sidebar(38, 30);
        assert!(!rows.iter().any(|row| row == "Todo" || row == "Todos"));
        assert!(!rows.iter().any(|row| row.contains("Unavailable") || row.contains("No todos")));
    }


#[cfg(test)]
mod mcp_sidebar_behavior_regression {
    use super::{McpSidebarHit, StatusView};
    use serde_json::json;

    fn three_servers() -> serde_json::Value {
        json!({
            "a": {"status":"connected"},
            "b": {"status":"failed", "error":"timeout"},
            "c": {"status":"needs_auth"}
        })
    }

    #[test]
    fn three_servers_default_expanded_collapse_and_reexpand() {
        let mut view = StatusView::default();
        view.apply_mcp(&three_servers()).unwrap();
        assert!(view.mcp_sidebar_open());
        assert!(view.render_sidebar(80, 20).iter().any(|row| (row.contains("• a ") && row.ends_with("Connected"))));
        assert!(view.toggle_mcp_sidebar());
        assert!(!view.mcp_sidebar_open());
        assert!(view.render_sidebar(80, 20).iter().any(|row| row.contains("▶ MCP")));
        assert!(!view.render_sidebar(80, 20).iter().any(|row| (row.contains("• a ") && row.ends_with("Connected"))));
        assert!(view.toggle_mcp_sidebar());
        assert!(view.mcp_sidebar_open());
        assert!(view.render_sidebar(80, 20).iter().any(|row| (row.contains("• a ") && row.ends_with("Connected"))));
    }

    #[test]
    fn collapsed_summary_reports_active_and_errors() {
        let mut view = StatusView::default();
        view.apply_mcp(&three_servers()).unwrap();
        view.toggle_mcp_sidebar();
        assert!(view.render_sidebar(80, 20).iter().any(|row| row == "▶ MCP (1 active, 2 errors)"));
    }

    #[test]
    fn one_and_two_servers_are_always_expanded() {
        for snapshot in [json!({"a":{"status":"connected"}}), json!({"a":{"status":"connected"},"b":{"status":"disabled"}})] {
            let mut view = StatusView::default();
            view.apply_mcp(&snapshot).unwrap();
            assert!(!view.toggle_mcp_sidebar());
            assert!(view.mcp_sidebar_open());
            assert!(view.render_sidebar(80, 20).iter().any(|row| (row.contains("• a ") && row.ends_with("Connected"))));
        }
    }

    #[test]
    fn accepted_refresh_preserves_user_collapse_state() {
        let mut view = StatusView::default();
        let snapshot = three_servers();
        view.apply_mcp(&snapshot).unwrap();
        view.toggle_mcp_sidebar();
        assert!(!view.mcp_sidebar_open());
        view.apply_mcp(&snapshot).unwrap();
        assert!(!view.mcp_sidebar_open());
        assert!(view.render_sidebar(80, 20).iter().any(|row| row.contains("▶ MCP")));
    }

    /// SIDE-09: a disclosure seeded from the persisted
    /// `plugin.opencode.sidebar.mcp.view` store (`sidebar/mcp.tsx:6/25-31`,
    /// namespaced by `plugin/api.tsx:201`) must survive the first `apply_mcp`
    /// ACK. Before the fix the first ACK force-set `mcp_open = Some(true)`,
    /// clobbering the persisted collapse so a restart always reopened the
    /// section. An unresolved disclosure still takes the upstream default
    /// `initial: { open: true }`.
    #[test]
    fn persisted_collapse_survives_the_first_ack() {
        let mut view = StatusView::default();
        view.set_mcp_sidebar_open(Some(false));
        view.apply_mcp(&three_servers()).unwrap();
        assert!(
            !view.mcp_sidebar_open(),
            "the seeded collapse is not clobbered by the first ACK"
        );
        let rows = view.render_sidebar(80, 20);
        assert!(
            rows.iter().any(|row| row == "▶ MCP (1 active, 2 errors)"),
            "persisted collapse renders the upstream collapsed heading: {rows:?}"
        );
        assert!(
            !rows.iter().any(|row| row.contains("• a ")),
            "the collapsed rows stay hidden: {rows:?}"
        );
        // Never seeded: the first ACK applies the upstream `open: true` default.
        let mut fresh = StatusView::default();
        fresh.apply_mcp(&three_servers()).unwrap();
        assert!(fresh.mcp_sidebar_open(), "unresolved disclosure defaults open");
    }

    /// SIDE-09 pin (no invented hover): the pinned footer hover
    /// (`footer.tsx:98-109`) is a paint-only fact for the footer path row
    /// (`Footer::role`). It must never alter any MCP row — text, role or span
    /// plan. The MCP plugin binds no `onMouseOver` (`sidebar/mcp.tsx`), so a
    /// hover treatment on an MCP row would be invented.
    #[test]
    fn footer_hover_never_changes_mcp_rows_or_spans() {
        use crate::native_ui_style::{LineSpan, Role};
        let mut view = StatusView::default();
        view.set_working_directory(Some("/projects/oc2".into()), Some("main".into()));
        view.apply_mcp(&three_servers()).unwrap();
        let mcp_rows = |view: &StatusView| -> Vec<(String, Role)> {
            view.render_sidebar_styled(38, 30)
                .into_iter()
                .filter(|line| line.text.contains("MCP") || line.text.contains("• "))
                .map(|line| (line.text, line.role))
                .collect()
        };
        let span_plan = |view: &StatusView| -> Vec<(usize, LineSpan)> {
            view.sidebar_span_styles_at(38, super::MAX_ROWS)
        };
        let before_rows = mcp_rows(&view);
        let before_spans = span_plan(&view);
        assert!(!before_rows.is_empty(), "MCP rows are present");
        view.set_footer_hovered(true);
        assert_eq!(
            mcp_rows(&view),
            before_rows,
            "hover never rewrites MCP row text or role"
        );
        assert_eq!(
            span_plan(&view),
            before_spans,
            "hover never adds or moves a painted span"
        );
        view.set_footer_hovered(false);
        assert_eq!(mcp_rows(&view), before_rows);
        assert_eq!(span_plan(&view), before_spans);
    }

    /// SIDE-11: a collapse persisted while the list was long survives the
    /// list shrinking to <=2 servers. Upstream keeps the flag
    /// (`mcp.tsx:29-34` refuses to toggle at <=2), still prints the muted
    /// summary (`mcp.tsx:41-46`) and always shows the rows without an arrow
    /// (`mcp.tsx:36-38/49`).
    #[test]
    fn collapse_persisted_from_a_longer_list_survives_shrinking_to_two() {
        let mut view = StatusView::default();
        view.apply_mcp(&three_servers()).unwrap();
        assert!(view.toggle_mcp_sidebar());
        assert!(!view.mcp_sidebar_open());
        view.apply_mcp(&json!({
            "a": {"status":"connected"},
            "b": {"status":"failed", "error":"timeout"}
        }))
        .unwrap();
        assert!(!view.mcp_sidebar_open(), "the persisted flag is not reset");
        let rows = view.render_sidebar(80, 20);
        assert!(rows.iter().any(|row| row == "MCP (1 active, 1 error)"), "{rows:?}");
        assert!(!rows.iter().any(|row| row.starts_with('▶')), "no arrow at <=2");
        assert!(rows.iter().any(|row| (row.contains("• a ") && row.ends_with("Connected"))), "{rows:?}");
        assert!(rows.iter().any(|row| (row.contains("• b ") && row.ends_with("Error"))), "{rows:?}");
        // Toggling is still refused while <=2 servers exist.
        assert!(!view.toggle_mcp_sidebar());
        assert!(!view.mcp_sidebar_open());
        assert!(view.render_sidebar(80, 20).iter().any(|row| row == "MCP (1 active, 1 error)"));
    }

    /// SIDE-11: a Todo collapse persisted while the list was long survives the
    /// list shrinking to <=2 rows. Upstream keeps the flag (`todo.tsx:26`
    /// refuses to toggle at <=2), still prints the plain heading
    /// (`todo.tsx:37-39`) and always shows the rows without an arrow
    /// (`todo.tsx:26/42`).
    #[test]
    fn todo_collapse_persisted_from_a_longer_list_survives_shrinking_to_two() {
        let mut view = StatusView::default();
        view.apply_todos(&json!({"todos":[
            {"id":"t1","content":"First task","status":"pending","priority":"high"},
            {"id":"t2","content":"Second task","status":"in_progress","priority":"high"},
            {"id":"t3","content":"Third task","status":"pending","priority":"low"}
        ]}))
        .unwrap();
        assert!(view.toggle_todo_sidebar());
        assert!(!view.todo_sidebar_open());
        view.apply_todos(&json!({"todos":[
            {"id":"t1","content":"First task","status":"pending","priority":"high"},
            {"id":"t2","content":"Second task","status":"in_progress","priority":"high"}
        ]}))
        .unwrap();
        assert_eq!(view.todo_open, Some(false), "the persisted flag is not reset");
        assert!(view.todo_sidebar_open(), "<=2 rows stay visible despite the persisted collapse");
        let rows = view.render_sidebar(80, 20);
        assert!(rows.iter().any(|row| row == "Todo"), "{rows:?}");
        assert!(!rows.iter().any(|row| row.starts_with('▶')), "no arrow at <=2");
        assert!(rows.iter().any(|row| row.contains("[ ] First task")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("[•] Second task")), "{rows:?}");
        // Toggling is still refused while <=2 rows exist.
        assert!(!view.toggle_todo_sidebar());
        assert!(view.todo_sidebar_open());
        assert!(view.render_sidebar(80, 20).iter().any(|row| row == "Todo"));
    }

    #[test]
    fn typed_header_only_survives_title_todo_collision_and_scroll() {
        let mut view = StatusView::default();
        view.set_session_binding(Some(opencode_rk_contracts::SessionId::new().to_string()), Some("MCP incident".into()), Some(0));
        view.apply_todos(&json!({"todos":[{"id":"m","content":"MCP text","status":"pending","priority":"high"}]})).unwrap();
        view.apply_mcp(&three_servers()).unwrap();
        let initial = view.render_sidebar(80, 10);
        let title = initial.iter().position(|row| row == "MCP incident").unwrap();
        let todo = initial.iter().position(|row| row.contains("MCP text")).unwrap();
        assert_ne!(view.mcp_sidebar_row_hit(80, 10, title), Some(McpSidebarHit::Toggle));
        assert_ne!(view.mcp_sidebar_row_hit(80, 10, todo), Some(McpSidebarHit::Toggle));
        // `sidebar.tsx:32-76` pins the title box: scrolling moves only the
        // body, and the header stays at its original rows.
        view.scroll_sidebar(2, 5);
        let scrolled = view.render_sidebar(80, 5);
        assert_eq!(scrolled.get(1).map(String::as_str), Some("MCP incident"));
        assert_eq!(scrolled.get(3).map(String::as_str), Some("• b                                                                       Error"));
        assert_ne!(view.mcp_sidebar_row_hit(80, 5, 1), Some(McpSidebarHit::Toggle));
        // Returning to the top restores the MCP heading as the body's first
        // visible row, still below the pinned title.
        view.scroll_sidebar(-2, 5);
        let top = view.render_sidebar(80, 5);
        assert_eq!(top.get(3).map(String::as_str), Some("▼ MCP"));
        assert_eq!(view.mcp_sidebar_row_hit(80, 5, 3), Some(McpSidebarHit::Toggle));
        assert_ne!(view.mcp_sidebar_row_hit(80, 5, 0), Some(McpSidebarHit::Toggle));
    }
}

#[cfg(test)]
mod todo_sidebar_behavior_regression {
    use super::{McpSidebarHit, StatusView};
    use serde_json::json;

    fn todos(count: usize) -> serde_json::Value {
        json!({"todos": (0..count).map(|index| json!({
            "id": format!("t{index}"),
            "content": if index == 0 {
                "工作 🦀 e\u{301} alpha beta gamma delta epsilon zeta eta theta"
            } else {
                "Task"
            },
            "status": "pending",
            "priority": "low"
        })).collect::<Vec<_>>()})
    }

    #[test]
    fn todo_heading_row_hit_uses_typed_authority_not_text_collisions() {
        let mut view = StatusView::default();
        view.set_session_binding(
            Some(opencode_rk_contracts::SessionId::new().to_string()),
            Some("Todo".into()),
            Some(0),
        );
        view.apply_todos(&todos(3)).unwrap();
        view.apply_mcp(&json!({
            "a":{"status":"connected"},
            "b":{"status":"disabled"},
            "c":{"status":"needs_auth"}
        }))
        .unwrap();
        let rows = view.render_sidebar(38, 40);
        let heading = rows
            .iter()
            .position(|row| row == "▼ Todo")
            .expect("expanded Todo heading");
        assert_eq!(view.todo_sidebar_row_hit(38, 40, heading), Some(true));
        let title = rows.iter().position(|row| row == "Todo").unwrap();
        let task = rows.iter().position(|row| row.contains("工作")).unwrap();
        let mcp = rows
            .iter()
            .position(|row| row == "▼ MCP")
            .expect("MCP heading");
        assert_eq!(view.todo_sidebar_row_hit(38, 40, title), None);
        assert_eq!(view.todo_sidebar_row_hit(38, 40, task), None);
        assert_eq!(view.todo_sidebar_row_hit(38, 40, mcp), None);
        assert_eq!(
            view.mcp_sidebar_row_hit(38, 40, heading),
            None,
            "Todo heading never inherits MCP authority"
        );
        assert_eq!(
            view.mcp_sidebar_row_hit(38, 40, mcp),
            Some(McpSidebarHit::Toggle)
        );
    }

    #[test]
    fn todo_heading_persisted_collapse_survives_first_ack_and_small_list_negative() {
        let mut view = StatusView::default();
        view.set_todo_sidebar_open(Some(false));
        view.apply_todos(&todos(3)).unwrap();
        assert!(!view.todo_sidebar_open());
        let rows = view.render_sidebar(38, 20);
        let heading = rows
            .iter()
            .position(|row| row == "▶ Todo (3 remaining)")
            .unwrap();
        assert_eq!(view.todo_sidebar_row_hit(38, 20, heading), Some(true));

        view.apply_todos(&todos(2)).unwrap();
        assert!(view.todo_sidebar_open(), "<=2 rows stay expanded");
        assert_eq!(view.todo_open, Some(false), "raw persisted flag survives");
        let rows = view.render_sidebar(38, 20);
        let heading = rows.iter().position(|row| row == "Todo").unwrap();
        assert_eq!(view.todo_sidebar_row_hit(38, 20, heading), None);
        assert!(!view.toggle_todo_sidebar(), "<=2 has no real toggle");

        view.apply_todos(&todos(3)).unwrap();
        assert!(!view.todo_sidebar_open(), "regrowth restores persisted collapse");
        let rows = view.render_sidebar(38, 20);
        let heading = rows
            .iter()
            .position(|row| row == "▶ Todo (3 remaining)")
            .unwrap();
        assert_eq!(view.todo_sidebar_row_hit(38, 20, heading), Some(true));
    }
}

/// SIDE-07 / SIDE-10: per-span paint plan exposed to the painter.
///
/// The composition root (`native_view.rs`) owns the wiring; this module only
/// produces the `(row index, span)` pairs. Nothing here is acceptance evidence
/// for rendered parity — it is the exact data the painter will consume.
#[cfg(test)]
mod sidebar_span_style_tests {
    use super::StatusView;
    use crate::native_ui_style::{span_at, LineSpan, ATTR_BOLD, ATTR_NONE, ATTR_STRIKETHROUGH};
    use crate::native_theme_runtime::Slot;

    fn view() -> StatusView {
        let mut view = StatusView::default();
        let id = opencode_rk_contracts::SessionId::new().to_string();
        view.set_session_binding(Some(id), Some("Confined session".into()), Some(2));
        view.set_context(Some(1_000), Some(200_000));
        view.set_cost(Some(1.5));
        view.apply_mcp(&serde_json::json!({
            "alpha": {"status": "connected"},
            "beta": {"status": "failed", "error": "timeout"},
            "gamma": {"status": "needs_auth"},
            "delta": {"status": "disabled"}
        }))
        .unwrap();
        view.apply_todos(&serde_json::json!({
            "todos": [
                {"id": "a", "content": "Cancelled work", "status": "cancelled", "priority": "high"},
                {"id": "b", "content": "Running work", "status": "in_progress", "priority": "high"},
                {"id": "c", "content": "Later work", "status": "pending", "priority": "high"}
            ]
        }))
        .unwrap();
        view
    }

    /// The integration accessor signature is pinned: it takes only `&self` and
    /// returns `(row index, span)` pairs. The integrator calls exactly these two
    /// functions.
    #[test]
    fn sidebar_span_styles_signature_is_pinned() {
        let accessor: fn(&StatusView) -> Vec<(usize, LineSpan)> = StatusView::sidebar_span_styles;
        let framed: fn(&StatusView, usize, usize) -> Vec<(usize, LineSpan)> =
            StatusView::sidebar_span_styles_at;
        let view = view();
        let plan = accessor(&view);
        assert!(!plan.is_empty());
        assert_eq!(plan, framed(&view, 38, super::MAX_ROWS));
        // The pinned frame is the width the composition root renders with.
        assert_eq!(
            super::native_sidebar::content_width(super::native_sidebar::SESSION_SIDEBAR_WIDTH),
            38
        );
    }

    /// SIDE-07: the MCP dot, the bold server name and the muted status text of
    /// the same row are three separate spans (`mcp.tsx:62-85`).
    #[test]
    fn mcp_row_spans_paint_dot_name_and_status() {
        let view = view();
        let rows = view.render_sidebar_styled(38, 30);
        let plan = view.sidebar_span_styles_at(38, 30);
        let index = rows
            .iter()
            .position(|line| line.text.starts_with("• alpha ") && line.text.ends_with("Connected"))
            .expect("connected server row");
        let spans: Vec<LineSpan> = plan
            .iter()
            .filter(|(row, _)| *row == index)
            .map(|(_, span)| *span)
            .collect();
        assert_eq!(
            spans,
            [
                LineSpan::new(0, 1, Slot::Success, ATTR_NONE),
                LineSpan::new(2, 5, Slot::Text, ATTR_BOLD),
                // Right-aligned status (`flexGrow={1}` name, sidebar/mcp.tsx:67).
                LineSpan::new(28, 9, Slot::TextMuted, ATTR_NONE),
            ]
        );
        // `span_at` resolves any cell of the row to the upstream `<text>`.
        assert_eq!(span_at(&spans, 0).map(|span| span.slot), Some(Slot::Success));
        assert_eq!(span_at(&spans, 3).map(|span| span.attributes), Some(ATTR_BOLD));
        assert_eq!(span_at(&spans, 28).map(|span| span.slot), Some(Slot::TextMuted));
        // A failed server paints its status with the error colour; its dot too.
        let failed = rows
            .iter()
            .position(|line| line.text.starts_with("• beta ") && line.text.ends_with("Error"))
            .expect("failed server row");
        let failed_spans: Vec<LineSpan> = plan
            .iter()
            .filter(|(row, _)| *row == failed)
            .map(|(_, span)| *span)
            .collect();
        assert_eq!(failed_spans[0].slot, Slot::Error);
        assert_eq!(failed_spans.last().map(|span| span.slot), Some(Slot::Error));
        // `needs_auth` keeps a warning dot but muted status text (`mcp.tsx:15-21/82-85`).
        let auth = rows
            .iter()
            .position(|line| line.text.starts_with("• gamma ") && line.text.ends_with("Sign in"))
            .expect("needs-auth row");
        let auth_spans: Vec<LineSpan> = plan
            .iter()
            .filter(|(row, _)| *row == auth)
            .map(|(_, span)| *span)
            .collect();
        assert_eq!(auth_spans[0].slot, Slot::Warning);
        assert_eq!(auth_spans.last().map(|span| span.slot), Some(Slot::TextMuted));
        // Every span addresses cells the painted row actually has.
        for (row, span) in &plan {
            let line = rows.get(*row).expect("painted row");
            let cells = super::native_sidebar::cell_width(&line.text);
            assert!(span.end_cell() <= cells, "{:?} {span:?}", line.text);
        }
    }

    /// SIDE-10: a cancelled todo reaches the painter faint and struck through,
    /// and in-progress keeps the warning foreground (`todo-item.tsx:5-21`).
    #[test]
    fn cancelled_todo_spans_are_faint_and_struck_through() {
        let view = view();
        let rows = view.render_sidebar_styled(38, 30);
        let plan = view.sidebar_span_styles_at(38, 30);
        let index = rows
            .iter()
            .position(|line| line.text == "[-] Cancelled work")
            .expect("cancelled todo row");
        let spans: Vec<LineSpan> = plan
            .iter()
            .filter(|(row, _)| *row == index)
            .map(|(_, span)| *span)
            .collect();
        assert_eq!(spans[0], LineSpan::new(0, 3, Slot::TextMuted, ATTR_NONE));
        assert_eq!(
            spans[1],
            LineSpan::new(4, 14, Slot::TextMuted, ATTR_STRIKETHROUGH)
        );
        assert_eq!(
            span_at(&spans, 4).map(|span| span.attributes),
            Some(ATTR_STRIKETHROUGH)
        );
        let running = rows
            .iter()
            .position(|line| line.text == "[•] Running work")
            .expect("in-progress todo row");
        let running_spans: Vec<LineSpan> = plan
            .iter()
            .filter(|(row, _)| *row == running)
            .map(|(_, span)| *span)
            .collect();
        assert_eq!(running_spans[1].slot, Slot::Warning);
        assert_eq!(running_spans[1].attributes, ATTR_NONE);
    }

    /// SIDE-07: headings stay bold base text and the context/limit values stay
    /// muted inside them (`sidebar.tsx:32-48`, `context.tsx:23-37`,
    /// `limit.tsx:27-32`); rows without an override keep their `Line::role`.
    #[test]
    fn heading_and_usage_rows_carry_whole_row_spans() {
        let view = view();
        let rows = view.render_sidebar_styled(38, 30);
        let plan = view.sidebar_span_styles_at(38, 30);
        let spans_for = |needle: &str| -> Vec<LineSpan> {
            let index = rows
                .iter()
                .position(|line| line.text == needle)
                .unwrap_or_else(|| panic!("missing row {needle:?}"));
            plan.iter()
                .filter(|(row, _)| *row == index)
                .map(|(_, span)| *span)
                .collect()
        };
        assert_eq!(
            spans_for("Confined session"),
            [LineSpan::new(0, 16, Slot::Text, ATTR_BOLD)]
        );
        assert_eq!(spans_for("Context"), [LineSpan::new(0, 7, Slot::Text, ATTR_BOLD)]);
        assert_eq!(
            spans_for("1,000 tokens"),
            [LineSpan::new(0, 12, Slot::TextMuted, ATTR_NONE)]
        );
        assert_eq!(
            spans_for("$1.50 spent"),
            [LineSpan::new(0, 11, Slot::TextMuted, ATTR_NONE)]
        );
        // Separator and footer rows carry no override at all.
        assert!(spans_for("").is_empty());
        let blank_plan_rows: Vec<usize> = plan
            .iter()
            .filter(|(row, _)| rows.get(*row).is_some_and(|line| line.text.is_empty()))
            .map(|(row, _)| *row)
            .collect();
        assert!(blank_plan_rows.is_empty());
    }

    /// A frame that clips the body still yields spans that only address painted
    /// rows, and the pinned full-height plan matches the tall frame.
    #[test]
    fn span_plan_never_addresses_an_unpainted_row() {
        let mut view = view();
        for height in [5usize, 8, 12, 30, super::MAX_ROWS] {
            let rows = view.render_sidebar_styled(38, height);
            for (row, span) in view.sidebar_span_styles_at(38, height) {
                let line = rows.get(row).expect("painted row");
                let cells = super::native_sidebar::cell_width(&line.text);
                assert!(span.end_cell() <= cells, "height {height}: {:?}", line.text);
            }
        }
        assert_eq!(
            view.sidebar_span_styles(),
            view.sidebar_span_styles_at(38, super::MAX_ROWS)
        );
        // Scrolling moves the whole body; the plan follows the same frame.
        view.scroll_sidebar(3, 12);
        let rows = view.render_sidebar_styled(38, 12);
        for (row, span) in view.sidebar_span_styles_at(38, 12) {
            let line = rows.get(row).expect("painted row");
            assert!(span.end_cell() <= super::native_sidebar::cell_width(&line.text));
        }
    }

    /// Nothing confirmed: nothing to override, so the painter keeps using the
    /// row roles (never an invented span).
    #[test]
    fn unobserved_sidebar_has_no_span_overrides() {
        let view = StatusView::default();
        assert!(view.sidebar_span_styles().is_empty());
        assert!(view.sidebar_span_styles_at(38, 30).is_empty());
    }

    /// The footer usage label renders compact `Locale.number` units
    /// (`util/locale.ts:19-27`), NOT the grouped `.toLocaleString()` shape the
    /// sidebar context row uses (`sidebar/context.tsx:29`). The `999950`
    /// threshold avoids a rounded `1000.0K`.
    #[test]
    fn footer_usage_label_uses_compact_locale_number_units() {
        let mut view = StatusView::default();
        view.set_usage(999, 0, None, None, None);
        assert_eq!(view.usage_status_label().as_deref(), Some("999"));
        let mut view = StatusView::default();
        view.set_usage(1_000, 0, None, None, None);
        assert_eq!(view.usage_status_label().as_deref(), Some("1.0K"));
        let mut view = StatusView::default();
        view.set_usage(999_949, 0, None, None, None);
        assert_eq!(view.usage_status_label().as_deref(), Some("999.9K"));
        let mut view = StatusView::default();
        view.set_usage(999_950, 0, None, None, None);
        assert_eq!(view.usage_status_label().as_deref(), Some("1.0M"));
        // A known window appends `" (percent%)"` with the compact value.
        let mut view = StatusView::default();
        view.set_usage(500, 500, None, None, Some(10_000));
        assert_eq!(view.usage_status_label().as_deref(), Some("1.0K (10%)"));
        // The sidebar row keeps grouped thousands.
        let mut view = StatusView::default();
        view.set_usage(1_000, 0, None, None, None);
        assert!(view.render_sidebar(120, 30).iter().any(|r| r == "1,000 tokens"));
    }
}
