#![forbid(unsafe_code)]
//! Route-aware native Home, conversation, sidebar and modal presentation.
//!
//! This file is integration-owned glue over the six `native_view_*` part
//! modules (layout/sessions/chat/pages/status/dialogs). It exposes only
//! startup/resize/render plus page/session action intents. Deliberately
//! IO-free: fetching (`GET /api/sessions`, `GET /api/mcp`) and every HTTP
//! transition stay in `tui_entry`; render functions only format bounded
//! strings for the preserved native bridge paint path.
//!
//! Honest-capability rule: labels/`Unavailable` lines are emitted from real
//! connection/backend facts only — never dummy data.

use crate::native_children::{SubagentSession, SubagentsTab};
use crate::native_dock::{
    ComposerDock, DockBlock, DockBody, DockBodyRow, DockKey, DockKeyOutcome, DockStatusCell,
    DockStyle, DockTabId, TerminalEffect, TerminalSelection, TerminalsTab, MAX_DOCK_ROWS,
};
use crate::native_modal_layer::DialogRect;
use crate::native_view_chat::ChatView;
use crate::native_tabs::TabReservation;
use crate::native_view_dialogs::DialogView;
use crate::native_view_layout::{compose_frame, fit, Layout, RightPane};
use crate::native_view_pages::{Page, PageRow, PageState};
use crate::native_view_sessions::{SessionRow, SessionView};
use crate::native_view_status::StatusView;
use serde_json::Value;
#[cfg(test)]
include!("native_hover_stationary_tests.rs");
#[cfg(test)]
include!("native_hover_rail_tests.rs");

/// Draft bytes carried into one render (paint sanitizes control chars and
/// clips to pane width; this bound just keeps allocation fixed-size).
const MAX_RENDER_DRAFT_CHARS: usize = 4096;
const MAX_FRAME_CELLS: usize = 1 << 20;

/// CP-27: composer-layer command ids dispatched while the Terminals tab owns
/// the dock (`terminals-tab.tsx:51,57,30`). They are model ids, not keybind
/// config entries; the live loop maps arrow/enter to these before calling
/// [`NativeView::dock_terminal_command`].
pub const TERMINAL_UP_COMMAND: &str = "composer.terminal.up";
pub const TERMINAL_DOWN_COMMAND: &str = "composer.terminal.down";
pub const TERMINAL_SELECT_COMMAND: &str = "composer.terminal.select";

/// Pinned Home prompt max-width configuration (home.tsx:33-36).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PromptWidth {
    #[default]
    Default,
    Auto,
    Fixed(u16),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogSize {
    #[default]
    Medium,
    Large,
    XLarge,
}

impl DialogSize {
    fn width(self) -> u16 {
        match self {
            Self::Medium => 60,
            Self::Large => 88,
            Self::XLarge => 116,
        }
    }

    /// The same size class expressed in the dialog stack's terms
    /// (`crate::native_modal_layer::DialogSize`, `dialogWidth()` at
    /// `packages/tui/src/ui/dialog.tsx:30-34`).
    fn stack(self) -> crate::native_modal_layer::DialogSize {
        match self {
            Self::Medium => crate::native_modal_layer::DialogSize::Medium,
            Self::Large => crate::native_modal_layer::DialogSize::Large,
            Self::XLarge => crate::native_modal_layer::DialogSize::XLarge,
        }
    }
}

/// Shared modal geometry; panel position and inner padding are distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalPresentation {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub content_x: u16,
    pub content_y: u16,
    pub content_width: u16,
    pub bottom_padding: u16,
    pub backdrop_alpha: u8,
}

impl ModalPresentation {
    pub fn content_point(self, x: u16, y: u16, height: usize) -> Option<(u16, usize)> {
        let column = x.checked_sub(self.content_x)?;
        let row = usize::from(y.checked_sub(self.content_y)?);
        (column < self.content_width && row < height).then_some((column, row))
    }
}

/// CP-15: owned editor-selection fact produced by the host editor
/// integration. The rail's [`crate::native_status_rail::EditorContext`]
/// borrows its path/ranges at paint time, so the producer stores owned bytes
/// here. `None` is an explicit "no editor observation" (oc2 has no host editor
/// selection event yet): it paints no file slot and never invents a path/range.
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditorFact {
    path: String,
    ranges: Vec<crate::native_status_rail::EditorRange>,
    state: crate::native_status_rail::EditorState,
}

/// Producer tuple for [`NativeView::set_editor_selection`]:
/// `(path, ranges, state)` observed from the host editor integration.
pub type EditorSelectionFact = (
    String,
    Vec<crate::native_status_rail::EditorRange>,
    crate::native_status_rail::EditorState,
);

pub struct NativeView {
    layout: Layout,
    sessions: SessionView,
    chat: ChatView,
    diff_view_preference: crate::native_diff_view::DiffViewPreference,
    /// Live `/diff` session-panel state (`diff-viewer.tsx:1311-1358`).
    diff_panel: crate::native_diff_view::DiffPanelState,
    pages: PageState,
    memory: crate::native_memory::Memory,
    compaction: crate::native_compaction_settings::CompactionSettingsView,
    context: crate::native_context::ContextView,
    /// Per-span foreground styling in absolute frame coordinates
    /// `(x, y, cells, slot, attributes)`. The context page publishes its own
    /// usage spans here; the composer dock publishes its tab/hint spans on the
    /// chat route, where the tab title and hint labels are `bold` upstream
    /// (`routes/session/index.tsx:102-104,113-114,136-138`) and the esc label
    /// is muted and not bold. The attribute channel lets the painter keep that
    /// distinction without a second vec.
    context_usage_styles: Vec<(u16, u16, u16, crate::native_theme_runtime::Slot, u32)>,
    /// Per-span sidebar styling in absolute frame coordinates
    /// `(x, y, cells, slot, attributes)`. The sidebar rows carry one role for
    /// the whole row, so dot/name/status and struck-through todo colours have
    /// no other channel to the painter.
    sidebar_span_styles: Vec<(u16, u16, u16, crate::native_theme_runtime::Slot, u32)>,
    command_palette: crate::native_command_palette::CommandPalette,
    status: StatusView,
    /// Stack-owning dialog facade. `open_*`, `answer`, `ack`, `is_open` and
    /// `intercepts_input` are wired end to end: the shell routes keys, paste
    /// and ACK correlation here, and the modal rows painted by `render` are
    /// composed from this stack's top entry (`DialogView::compose_at`), so the
    /// painted dialog and the input-gating entry are one object. The
    /// `/connect` and `/models` credential pickers still paint through the
    /// existing `native_setup` center-dialog overlay path in `tui_entry`; they
    /// are overlays, not stack entries.
    pub dialogs: DialogView,
    /// Facade-owned permission retry correlation (NOT part of the approved
    /// `DialogView`): the attempt number of the last dispatched reply whose
    /// acknowledgement did NOT legitimately resolve the decision
    /// (`AckOutcome::Rejected` — the module reopened the choice). While
    /// set, the empty-GET poll must never close the dialog: the decision
    /// awaits an EXPLICIT user retry (Esc re-sends reject), never an
    /// automatic resend, auto-approve or silent local close.
    permission_retry_attempt: Option<u64>,
    workspace: String,
    /// Active submit keymap fact (set once by `tui_entry`): keeps the
    /// Pages Help rows truthful about which key submits vs inserts newline.
    submit_with_ctrl_j: bool,
    /// Session route fact: true when the main column shows the active
    /// session (transcript + composer); false = home (no active
    /// conversation). Set explicitly by the input loop from the real
    /// transcript/backend state; the view never guesses it from
    /// startup memory/error text.
    session_route: bool,
    /// Sidebar hidden by explicit user toggle (`session.sidebar.toggle`).
    sidebar_hidden: bool,
    sidebar_open: bool,
    /// `config.session.scrollbar`: when true the transcript viewport reserves
    /// the upstream two cells (viewport `paddingRight` 1 + track 1) and paints
    /// the track/thumb. Off by default, exactly as upstream.
    scrollbar_enabled: bool,
    /// Geometry of the last painted transcript scrollbar, if any.
    transcript_scrollbar: Option<TranscriptScrollbar>,
    /// Geometry of the last painted sidebar scrollbar, if any.
    sidebar_scrollbar: Option<SidebarScrollbar>,
    /// Active session is a child (`parentID` present): upstream suppresses
    /// the sidebar entirely.
    parent_session: bool,
    prompt_width: PromptWidth,
    shell_mode: bool,
    placeholder_index: usize,
    dialog_size: DialogSize,
    composer_agent: Option<String>,
    /// CP-09: the composer's one-shot metadata reveal tween
    /// (`util/signal.ts:20-49`, `component/prompt/index.tsx:1594-1608`). Built
    /// once from the first observed mount; a later re-show of an already
    /// revealed prompt jumps straight to full alpha instead of replaying the
    /// `createFadeIn` (upstream's mounted-once `revealedPromptMetadata` WeakSet).
    composer_reveal: Option<crate::native_prompt_pane::MetadataReveal>,
    send_pointer: Option<(u16, u16)>,
    /// Bounds from the same frame that paints the Context Usage footer label.
    context_usage_hit: Option<(u16, u16, u16)>,
    /// Failed plugin runtime count for the Home footer plugin block
    /// (`packages/tui/src/feature-plugins/home/footer.tsx:52-75`). No live
    /// source exists yet (LAY-20 blocker); default 0 keeps the block hidden.
    home_plugins_failed: usize,
    /// Pending global forms on Home: `forms()` in `routes/home.tsx:36-38`,
    /// the `"global"`-owner elicitation forms keyed in the client store
    /// (`packages/client/src/solid/data.ts:129-130`). Nonzero disables the
    /// Home prompt (`routes/home.tsx:102` `Prompt
    /// disabled={forms().length > 0}`) and raises the absolute form band one
    /// row above the terminal bottom (`routes/home.tsx:109-116`, reduced by
    /// [`crate::native_home::form_overlay`]).
    global_forms: usize,
    /// CP-22: `currentLocation.error` for the bound session's directory
    /// (`routes/session/index.tsx:1630-1641`), fed by the live loop from the
    /// authenticated session snapshot. The bottom-slot resolver honours it
    /// instead of assuming a healthy project. `false` until a session binds,
    /// so Home and the initial frame are unchanged.
    session_location_missing: bool,
    /// CP-22: the bottom slot that the last render actually gave ownership of
    /// the composer foot to. Published by the render path so the resolver's
    /// decision is observable on the rendered frame, not just in isolation.
    rendered_bottom_slot: Option<crate::native_prompt_pane::PromptSlot>,
    composer_variant: Option<String>,
    composer_model: Option<(String, String)>,
    composer_effort: Option<String>,
    /// CP-08: catalogue reload in flight (`index.tsx:1551` `loading`): while
    /// set, `composer_metadata` retains the memo's previous model label.
    composer_loading: bool,
    /// CP-08: the last resolved prompt labels (`PromptDisplay`,
    /// `index.tsx:1537-1572`), advanced by `next_prompt_display`.
    composer_display: crate::native_prompt_pane::PromptDisplay,
    /// CP-42: streaming/retry chrome of the mounted prompt
    /// (`index.tsx:1674-1983`); driven by the live worker edges.
    prompt_surface: crate::native_composer::PromptSurface,
    /// Running family members other than the active session
    /// (`prompt/footer.tsx:22-28` `subagents()`); painted in the prompt footer
    /// row as `N subagent(s)`.
    live_subagents: usize,
    /// CP-15: live editor-selection fact for the `prompt.footer.file` rail
    /// slot. `None` until the host editor integration reports a selection;
    /// never synthesized from the composer draft or the transcript.
    rail_editor: Option<EditorFact>,
    /// Live `command.palette.show` shortcut (`footer.tsx:110-120`): the
    /// `{key} commands` hint. Set from the resolved keymap, never guessed.
    rail_command_shortcut: Option<String>,
    /// Live `agent.cycle` shortcut (`footer.tsx:99-108`): the `{key} agents`
    /// hint, shown only while the live/status branch is empty.
    rail_agent_shortcut: Option<String>,
    /// Whether the composer owns input (`useInteractivity`, `footer.tsx:60`):
    /// the shortcuts render disabled + DIM while a side panel is focused.
    rail_interactive: bool,
    /// CP-11: `config.animations ?? true` (`index.tsx:1912`). When off the
    /// running status slot paints the static `[⋯]` marker instead of the
    /// scanner. Fed from the live resolved config alongside the title state.
    rail_animations: bool,
    /// CP-11: elapsed scanner time in ms for the running status slot
    /// (`index.tsx:1913-1917`). Fed from the live turn clock so the spinner
    /// advances; 0 paints the first frame.
    rail_elapsed_ms: u64,
    /// CP-13: the live `session.interrupt` arming state
    /// (`PromptInterruptStatus`, `prompt/index.tsx:500-531`). The runner
    /// presses it from the live Escape key; the paint reads it to choose the
    /// armed label + flash colour. Carried into `RailFacts` by the composer
    /// footer against the same monotonic clock.
    rail_interrupt: crate::native_status_rail::InterruptArm,
    /// CP-13: monotonic ms for the arming flash (`index.tsx:117-136`).
    rail_now_ms: u64,
    /// STATE-001/003/004: the live prompt/assistant footer
    /// (`ShellFooter`, `component/prompt/index.tsx:1899-1967`). Owns the
    /// 40 ms footer scanner, the retry countdown, the error/free-limit rows,
    /// the gated token diagnostics and the delayed background hint. Default
    /// empty, so an idle view paints zero extra rows.
    state_footer: crate::native_shell::ShellFooter,
    /// STATE-001: live progress spinner (`native_progress::Spinner`, the
    /// generic 80 ms `spinner.tsx` clock, distinct from the 40 ms footer
    /// scanner). Its `advance_visible`/`destroy`/frame-list paths were
    /// otherwise test-only.
    progress_spinner: crate::native_progress::Spinner,
    /// STATE-001 culling fact: a hidden/culled progress spinner neither
    /// accrues time nor paints a frame.
    progress_visible: bool,
    /// STATE-003: monotonic ms of the last live footer advance, used by the
    /// paint to render the retry countdown against the same clock.
    footer_now_ms: u64,
    /// CP-14: `VcsInfo.branch` of the live session's directory
    /// (`prompt/index.tsx` location). `None` hides the branch (unknown dir).
    rail_branch: Option<String>,
    /// CP-14: whether the directory checkout is a linked git worktree
    /// (`VcsInfo.worktree`).
    rail_worktree: bool,
    /// First running subagent, the navigation target of the footer live
    /// label (`session.child.first`, `routes/session/index.tsx:1391-1398`).
    live_first_child: Option<String>,
    /// Painted bounds `(x, y, cells)` of the footer live label in frame
    /// coordinates, so the label admits a pointer hit exactly where it drew.
    live_footer_hit: Option<(u16, u16, u16)>,
    /// Painted prompt status/location slot `(x, y, cells)`.
    prompt_footer_hit: Option<(u16, u16, u16)>,
    footer_live_hovered: bool,
    footer_location_hovered: bool,
    /// CP-38: image cells tracked from the live paste path, painted as the
    /// composer preview strip (`native_paste::image_preview`).
    pub(crate) preview_items: Vec<crate::native_paste::PreviewItem>,
    /// Strip rows painted by the last session render, if any.
    preview_strip_painted: Option<u16>,
    /// `session.image_preview` gate (`routes/session/index.tsx:2663`);
    /// `None`-set default stays true.
    image_preview_enabled: bool,
    /// Composer auxiliary dock (`routes/session/composer/index.tsx`). The
    /// always-mounted Subagents and Shell tabs are registered; the guarded
    /// Terminals tab is mounted by the live terminal-list producer through
    /// [`NativeView::set_terminals_available`] (see `dock_block_for`).
    dock: ComposerDock,
    /// CP-27: the guarded terminals tab model, fed by the live session-loop
    /// producer (`terminals-tab.tsx:9-114`). Its rows always end with the
    /// New-terminal row.
    terminals: TerminalsTab,
    /// CP-27: whether the live producer observed a terminal-list field for the
    /// active session. An empty array is truthy upstream and still mounts the
    /// tab, so this is an observation flag, not `!entries.is_empty()`.
    terminals_available: bool,
    /// CP-27: the visible terminal id already projected into `terminals`.
    /// Re-feeding entries on every poll must not reset keyboard navigation, so
    /// `activate` only re-runs when this id actually changes.
    terminal_visible_id: Option<String>,
    /// Active-session queued prompts shown above the composer.
    queued_prompts: crate::native_view_chat::QueueDock,
    /// MSG-009: the staged session revert card, rendered in the transcript after
    /// the reverted rows (`index.tsx:2254-2324`). `None` when no revert is staged.
    session_revert: Option<crate::native_view_chat::RevertCard>,
    /// MSG-009 P1: session the notice surfaces are bound to. Session
    /// transitions rebind (clearing both notice vecs) so a previous session's
    /// notices never paint under the new route. `None` while unbound/home.
    notice_session: Option<String>,
    /// Subagents tab state fed from the observed `/children` listing.
    dock_tab: SubagentsTab,
    /// Session the retained child rows belong to.
    dock_session: Option<String>,
    /// Retained `/children` rows (running and inactive), in server order.
    live_child_rows: Vec<crate::native_children::live::ChildRow>,
    /// TOOL-006: live background-shell facts (`GET /api/shell`) the Shell tab
    /// body reads; held across scans so an expanded/running shell's output
    /// stays observable.
    live_shell_rows: Vec<crate::native_shell::ShellEntry>,
    /// Last non-empty output line per shell id, from the held live shells.
    /// Retained so the `composer.shell.select` output action can surface the
    /// captured text (read via [`Self::live_shell_tail`]); deliberately NOT
    /// painted as extra dock rows — upstream reaches output through the action
    /// (`shell-tab.tsx:29-32`), never a second list row.
    live_shell_tails: Vec<(String, String)>,
    /// CP-26: id of the running shell currently focused in the action model
    /// (`ShellTab::selected`), fed from the live loop so the painted dock marks
    /// the SAME row `ShellActive` + bold (`shell-tab.tsx:125-137`,
    /// audit-composer.md:182). Without this mirror the running-only selection
    /// was invisible in the frame.
    live_shell_selected: Option<String>,
    /// Painted dock pointer targets `(x, y, cells)` in frame coordinates.
    dock_hit: Vec<(u16, u16, u16)>,
    chat_row_classes: Vec<crate::native_view_chat::ChatRowClass>,
    chat_text_bounds: Vec<Option<(u16, u16)>>,
    chat_markdown_spans: Vec<Vec<crate::native_view_chat::ChatRunSpan>>,
    /// Per-render message identity for each visible row: the message's batch
    /// index in the current rendered slice, or `NO_MESSAGE_GROUP` for
    /// scaffold/gap rows. Recomputed every render — NOT a durable persisted
    /// message ID. Whole-card hover groups rows by this identity instead of
    /// guessing boundaries from contiguous classes.
    chat_row_groups: Vec<u32>,
    /// Last pointer position from a hover (kind==7) event. The per-row hover
    /// mask is recomputed per-frame in `render_content` against the final
    /// layout, so stale row identity is never carried across frames.
    chat_hover_pointer: Option<(u16, u16)>,
    /// Per-render-row mask of rows that display the user-message hover
    /// background (upstream `theme.decrease` on `background.raised.base`):
    /// all rows of the one user message card under the pointer.
    chat_hovered_rows: Vec<bool>,
    /// Persisted global + per-box appearance; the framed composer reads the
    /// `BoxId::ChatComposer` effective values (default = upstream sharp).
    box_appearance: crate::native_box_style::BoxAppearance,
    context_window: Option<u64>,
    ui_regions: Vec<crate::native_ui_style::Region>,
    modal_underlay_rows: Vec<String>,
    overlay_roles: Vec<crate::native_ui_style::Role>,
    /// Busy state of the most recently rendered frame.  Native painting uses
    /// `composer_region` for its optional center loader overlay; while a turn
    /// is busy the footer is the sole loader surface, so that overlay must be
    /// suppressed without changing the composer rows themselves.
    frame_busy: bool,
    mcp_hit: Vec<(String, bool, u16, u16, u16)>,
    mcp_toggle_hit: Option<(u16, u16, u16)>,
    /// SIDE-12: absolute hit rect (left, top, width) of the painted
    /// getting-started dismiss row, published only while the onboarding box
    /// shows. Invalidated on any scroll/resize/route change exactly like
    /// `mcp_toggle_hit`, so a stale rect can never dismiss a hidden box.
    onboarding_dismiss_hit: Option<(u16, u16, u16)>,
    /// SIDE-14: absolute hit rect (left, top, width) of the pinned footer
    /// location row (`footer.tsx:94-112`), published only while a working
    /// directory is known. Invalidated on any scroll/resize/route change
    /// exactly like `onboarding_dismiss_hit`, so a stale rect can never open
    /// the working-directory menu over a hidden footer.
    footer_hit: Option<(u16, u16, u16)>,
    sidebar_content_height: usize,
    /// Frame reservation owned by the live session-tab shell.
    tab_reservation: TabReservation,
    markdown_mode: crate::markdown_runs::MarkdownMode,
    /// LAY-13: live right-pane resize producer for the docked `/diff` panel.
    /// `docked_pane_width` is the width committed by the `PaneResize` state
    /// machine (display-clamped by `clamp_session_pane_width`). It feeds both
    /// `presentation()` and the painted frame so the dock, the handle and the
    /// pointer hit band all share one geometry source. A wider frame restores
    /// the committed value instead of the width it only clamped for display.
    docked_pane_width: u16,
    /// LAY-13: true while the handle is hovered or a drag is active. Upstream
    /// paints the 1-cell highlight only in those two states
    /// (`ui/pane-resize-handle.tsx:27-29`).
    resize_handle_highlight: bool,
    /// LAY-13: painted 2-cell grab target `(x, y, width, height)` in absolute
    /// frame coordinates, published only while a docked panel owns the right
    /// pane. Cleared on resize/route change so a stale band can never be
    /// grabbed (`component/session-frame.tsx:381-384`).
    resize_handle_hit: Option<(u16, u16, u16, u16)>,
    /// LAY-13: painted 1-cell highlight `(x, y)` inside the target.
    resize_highlight_cell: Option<(u16, u16)>,
}

#[cfg(test)]
mod page_spacing_tests {
    use super::*;

    #[test]
    fn live_render_uses_right_pane_precedence_for_open_dock() {
        // LAY-11 supersedes the old "dock owns the slot" contract: the
        // auxiliary composer dock is NOT the upstream `session.panel`, so it
        // must never take the right-pane slot from the sidebar. Both geometry
        // call sites (`presentation()` and the live renderer) consume the same
        // precedence authority with the real panel fact (`false` here), so the
        // painted frame and the published geometry cannot disagree.
        let mut view = NativeView::new(160, 30);
        view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({
            "status": {"alpha": {"status": "connected"}},
            "included": {"alpha": true}
        }))
        .unwrap();
        assert!(view.sidebar_visible());
        assert_eq!(
            crate::native_view_layout::right_pane(
                false,
                view.sidebar_open,
                view.sidebar_visible(),
                false
            ),
            RightPane::Sidebar
        );
        let closed = view.render("draft", &[], false, &[]);
        assert_eq!(closed.len(), 30);
        assert!(
            !view.sidebar_span_styles().is_empty(),
            "sidebar paints while it owns the right pane"
        );
        assert_eq!(view.presentation().sidebar_width, 42);
        // Dock open: the dock does NOT own the right pane, so the sidebar
        // keeps its spans and its geometry is unchanged.
        view.toggle_dock();
        assert!(view.dock_open());
        assert_eq!(
            crate::native_view_layout::right_pane(
                false,
                view.sidebar_open,
                view.sidebar_visible(),
                false
            ),
            RightPane::Sidebar
        );
        let _open = view.render("draft", &[], false, &[]);
        assert!(
            !view.sidebar_span_styles().is_empty(),
            "the dock does not take the right pane; the sidebar still paints"
        );
        assert_eq!(view.presentation().sidebar_width, 42);
    }

    #[test]
    fn live_binding_transition_rebinds_status_without_fabricated_anchor_store() {
        // LAY-17 is caller-owned: `NativeView` never holds the transcript
        // projection, so a binding transition can neither save the outgoing
        // session's anchor (its rows are gone) nor restore the incoming one
        // (its projection has not arrived). What must hold here is the real
        // seam behavior: the status projection rebinds to the new session and
        // nothing fabricates session-keyed scroll state from thin air.
        let mut view = NativeView::new(120, 24);
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        view.set_session_binding(Some(A.to_owned()), None, Some(0));
        view.set_session_binding(Some(B.to_owned()), None, Some(0));
        assert_eq!(view.status.session_id(), Some(B));
        assert!(view.status.session_id() != Some(A));
    }
    #[test]
    fn mcp_heading_hit_uses_painted_tab_reservation_coordinate() {
        let mut view = NativeView::new(148, 30); view.set_session_route(true);
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(crate::native_tabs::TabOrientation::Horizontal, 148, 30));
        view.apply_mcp(&serde_json::json!({"status":{"a":{"status":"connected"},"b":{"status":"disabled"},"c":{"status":"needs_auth"}},"included":{"a":true,"b":true,"c":true}})).unwrap();
        let _ = view.render("", &[], false, &[]); let (left, top, _) = view.mcp_toggle_hit.expect("painted MCP heading hit");
        assert_eq!(top, view.tab_reservation().y_offset().saturating_add(1)); assert!(!view.mcp_sidebar_toggle_action(left + 1, top.saturating_sub(1))); assert!(view.mcp_sidebar_toggle_action(left + 1, top));
        let _ = view.render("", &[], false, &[]); assert_eq!(view.mcp_toggle_hit.expect("repainted heading").1, top);
    }

    #[test]
    fn scroll_and_resize_clear_old_mcp_heading_geometry_until_repaint() {
        let mut view = NativeView::new(148, 30); view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({"a":{"status":"connected"},"b":{"status":"disabled"},"c":{"status":"needs_auth"}})).unwrap(); let _ = view.render("", &[], false, &[]);
        assert!(view.mcp_toggle_hit.is_some()); view.scroll_sidebar_at(view.presentation().sidebar_offset.unwrap() + 1, 2, 1); assert!(view.mcp_toggle_hit.is_none()); let _ = view.render("", &[], false, &[]); assert!(view.mcp_toggle_hit.is_some()); view.resize(160, 30); assert!(view.mcp_toggle_hit.is_none());
    }

    /// SIDE-12: the getting-started `✕` publishes a one-cell hit rect only while
    /// the box shows; a press on that cell dismisses it (and clears the hit), a
    /// press elsewhere on the row does not, and a dismissed box republishes
    /// nothing. Upstream binds the dismiss `onMouseUp` to the `✕` text alone
    /// (`footer.tsx:45-55`), not the whole row.
    #[test]
    fn onboarding_dismiss_hit_is_published_only_while_the_box_shows() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.set_onboarding(Some(crate::native_view_status::native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let _ = view.render("", &[], false, &[]);
        let (x, top, width) = view.onboarding_dismiss_hit.expect("painted dismiss hit");
        assert_eq!(width, 1, "the dismiss hit is exactly the trailing ✕ cell");
        assert!(
            !view.onboarding_dismiss_action(x.saturating_sub(1), top),
            "a press on the row but left of the ✕ does nothing (footer.tsx:45-55)"
        );
        assert!(
            !view.onboarding_dismiss_action(x + 1, top),
            "a press past the ✕ does nothing"
        );
        assert!(
            !view.onboarding_dismiss_action(x, top.saturating_sub(1)),
            "a miss above the row does nothing"
        );
        assert!(
            view.onboarding_dismiss_action(x, top),
            "a press on the ✕ dismisses the showing box"
        );
        let _ = view.render("", &[], false, &[]);
        assert!(
            view.onboarding_dismiss_hit.is_none(),
            "a dismissed box publishes no dismiss hit"
        );
    }

    /// SIDE-12: a scroll invalidates the published dismiss geometry until the
    /// next paint, so a stale rect can never dismiss a hidden box.
    #[test]
    fn scroll_clears_old_onboarding_dismiss_geometry_until_repaint() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.set_onboarding(Some(crate::native_view_status::native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let _ = view.render("", &[], false, &[]);
        assert!(view.onboarding_dismiss_hit.is_some());
        view.scroll_sidebar_at(view.presentation().sidebar_offset.unwrap() + 1, 2, 1);
        assert!(view.onboarding_dismiss_hit.is_none());
    }

    /// SIDE-14: the pinned footer location row publishes a hit rect only while
    /// a working directory is known, and the hover fact flips once per real
    /// transition (`footer.tsx:98-109`). A scroll invalidates the geometry
    /// until the next paint, so a stale rect can never hover a hidden row.
    #[test]
    fn footer_hit_is_published_only_while_a_directory_is_known() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        let _ = view.render("", &[], false, &[]);
        assert!(view.footer_hit.is_none(), "no directory publishes no footer hit");
        assert!(!view.set_footer_hover(1, 1), "no footer to hover");

        view.set_sidebar_location(Some("/projects/oc2".into()), Some("main".into()));
        let _ = view.render("", &[], false, &[]);
        let (left, top, width) = view.footer_hit.expect("painted footer hit");
        assert!(width > 0);
        assert!(view.set_footer_hover(left, top), "hover over the row sets it");
        assert!(!view.set_footer_hover(left, top), "no transition, no repaint");
        assert!(
            view.set_footer_hover(left, top.saturating_add(1)),
            "moving off the row clears it"
        );
        assert!(!view.status.footer_hovered(), "hover is cleared off-row");
        view.scroll_sidebar_at(left, top, 1);
        assert!(view.footer_hit.is_none(), "scroll clears stale footer geometry");
    }

    /// SIDE-14: a press on the pinned footer opens the local `DialogSelect`
    /// working-directory menu (`working-directory-actions.tsx:16-58`); a click
    /// while text is selected is ignored (`openMenu`'s `getSelectedText()`
    /// early-return); the focused row maps back to its action; `Workspaces` is
    /// never offered without a live move route.
    #[test]
    fn footer_click_opens_the_working_directory_menu() {
        use crate::native_view_status::native_sidebar::FooterAction;
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.set_sidebar_location(Some("/projects/oc2".into()), Some("main".into()));
        let _ = view.render("", &[], false, &[]);
        let (left, top, width) = view.footer_hit.expect("painted footer hit");
        assert!(
            !view.footer_click(left, top.saturating_sub(1), false),
            "a miss above the row does nothing"
        );
        assert!(
            !view.footer_click(left.saturating_add(width), top, false),
            "a press past the row does nothing"
        );
        assert!(view.footer_click(left, top, false), "a press opens the menu");
        assert_eq!(
            view.dialogs.open_kind(),
            Some(crate::native_view_dialogs::DialogKind::Select)
        );
        assert_eq!(view.dialogs.focused_choice(), Some("Copy path"));
        assert_eq!(view.working_directory_choice(), Some(FooterAction::CopyPath));
        view.dialogs.next();
        assert_eq!(view.working_directory_choice(), Some(FooterAction::OpenFolder));
        // No `Workspaces` row: no live move route offers it (`can_move = false`).
        assert_eq!(view.footer_menu(false, false).map(|items| items.len()), Some(2));
        view.dialogs.close();
        assert!(
            !view.footer_click(left, top, true),
            "a click while text is selected must not open the menu"
        );
        assert!(!view.dialogs.is_open(), "the selection guard opened nothing");
    }

    /// DIALOG-06: the LIVE working-directory `DialogSelect` filters as the
    /// user types, and Enter still resolves the ORIGINAL action even though
    /// the visible row list changed. Backspace restores the full list.
    #[test]
    fn dialog06_live_footer_menu_filters_and_keeps_the_original_action() {
        use crate::native_view_status::native_sidebar::FooterAction;
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.set_sidebar_location(Some("/projects/oc2".into()), Some("main".into()));
        let _ = view.render("", &[], false, &[]);
        let (left, top, _) = view.footer_hit.expect("painted footer hit");
        assert!(view.footer_click(left, top, false));
        assert_eq!(view.dialogs.focused_choice(), Some("Copy path"));

        for ch in "open".chars() {
            assert!(view.dialogs.select_push_filter(ch));
        }
        let rows = view.dialogs.render(56, 12);
        assert!(
            rows.iter().any(|row| row.contains("2. Open folder")),
            "the matching row survives: {rows:?}"
        );
        assert!(
            !rows.iter().any(|row| row.contains("1. Copy path")),
            "the hidden row is not painted: {rows:?}"
        );
        assert_eq!(
            view.working_directory_choice(),
            Some(FooterAction::OpenFolder),
            "confirm returns the ORIGINAL action identity"
        );

        for _ in 0.."open".len() {
            assert!(view.dialogs.select_backspace());
        }
        assert!(view
            .dialogs
            .render(56, 12)
            .iter()
            .any(|row| row.contains("1. Copy path")));
        assert_eq!(view.working_directory_choice(), Some(FooterAction::CopyPath));
        // A query that matches nothing must not leave the previous action
        // armed: the live footer route would otherwise confirm a hidden row.
        assert!(view.dialogs.select_push_filter('z'));
        assert_eq!(view.working_directory_choice(), None);
        assert!(view.dialogs.select_backspace());
        assert_eq!(view.working_directory_choice(), Some(FooterAction::CopyPath));
        view.dialogs.close();
    }

    #[test]
    fn sidebar_span_styles_land_on_the_painted_mcp_row() {
        use crate::native_theme_runtime::Slot;
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({
            "status": {"alpha": {"status": "connected"}},
            "included": {"alpha": true}
        }))
        .unwrap();
        let frame = view.render("draft", &[], false, &[]);
        let y = frame
            .iter()
            .position(|line| line.contains("alpha"))
            .unwrap() as u16;
        let left = view.presentation().sidebar_offset.unwrap();
        let spans = view.sidebar_span_styles();
        assert!(!spans.is_empty(), "the sidebar must publish spans");
        // The dot is the first cell of the row and is the status colour, not
        // the row role; name and status follow it.
        let dot = spans
            .iter()
            .find(|(x, row, cells, slot, _)| *row == y && *cells == 1 && *slot == Slot::TextMuted && u32::from(*x) >= u32::from(left))
            .or_else(|| spans.iter().find(|(_, row, _, _, _)| *row == y))
            .expect("a span on the MCP row");
        assert_eq!(dot.1, y, "span rows must match the painted row");
        assert!(
            u32::from(dot.0) >= u32::from(left),
            "spans are translated into absolute frame columns"
        );
        assert!(
            spans.iter().any(|(_, row, _, slot, attributes)| *row == y && (*slot == Slot::Text || *attributes != 0)),
            "name/status spans must carry their own styling"
        );
        // Hidden panes publish nothing, so the painter cannot style stale cells.
        view.set_sidebar_hidden(true);
        let _ = view.render("draft", &[], false, &[]);
        assert!(view.sidebar_span_styles().is_empty());
    }

    #[test]
    fn sidebar_click_authority_is_retracted_before_hidden_or_rebound_frames() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({
            "status": {"alpha": {"status": "connected"}},
            "included": {"alpha": true}
        }))
        .unwrap();
        let frame = view.render("draft", &[], false, &[]);
        let y = frame
            .iter()
            .position(|line| line.contains("• alpha"))
            .unwrap() as u16;
        let x = view.presentation().sidebar_offset.unwrap() + 3;
        assert_eq!(view.mcp_sidebar_action(x, y), Some(("alpha".into(), true)));
        view.set_sidebar_hidden(true);
        assert!(
            view.mcp_sidebar_action(x, y).is_none(),
            "a hidden pane must not retain clickable rows"
        );
        view.set_sidebar_hidden(false);
        view.set_session_binding(
            Some(opencode_rk_contracts::SessionId::new().to_string()),
            Some("New session".into()),
            Some(0),
        );
        assert!(
            view.mcp_sidebar_action(x, y).is_none(),
            "old-session inclusion cannot authorize a new-session click"
        );
    }

    #[test]
    fn mcp_row_click_opens_the_server_list_with_the_clicked_server_focused() {
        // SIDE-08: a sidebar MCP row click opens `DialogMcp` with the clicked
        // server focused (`sidebar/mcp.tsx:56-60`); a failed server's click
        // carries its error as the details body.
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({
            "status": {
                "zeta": {"status": "connected"},
                "alpha": {"status": "failed", "error": "enoent"},
                "mid": {"status": "disabled"}
            },
            "included": {"zeta": true, "alpha": true, "mid": false}
        }))
        .unwrap();
        assert!(view.mcp_server_failed("alpha"));
        assert!(!view.mcp_server_failed("zeta"));
        view.mcp_dialog_open("alpha", true).unwrap();
        assert_eq!(
            view.dialogs.open_kind(),
            Some(crate::native_view_dialogs::DialogKind::Mcp)
        );
        // The list is name-sorted, so the focused server is `alpha` (index 0),
        // and its toggle identity is the current inclusion.
        assert_eq!(
            view.mcp_dialog_toggle(),
            Some(("alpha".to_string(), true))
        );
        let rows = view.dialogs.render(56, 14);
        assert!(rows.iter().any(|row| row.contains("MCP servers")), "{rows:?}");
        assert!(
            rows.iter().any(|row| row.contains("Failed !")),
            "the failed status word must render: {rows:?}"
        );
        assert!(
            rows.iter().any(|row| row.contains("enoent")),
            "the failed server's error must render as details: {rows:?}"
        );
    }

    #[test]
    fn sidebar_scrolling_keeps_the_last_server_visible_and_clickable() {
        for (cols, framed) in [(148, false), (100, false), (148, true)] {
            let mut view = NativeView::new(cols, 30);
            view.set_session_route(true);
            if view.presentation().sidebar_offset.is_none() {
                view.toggle_sidebar();
            }
            if framed {
                view.set_box_appearance(crate::native_box_style::BoxAppearance {
                    preset: crate::native_box_style::RadiusPreset::IosSquircle,
                    ..Default::default()
                });
            }
            let status: serde_json::Map<String, Value> = (0..64)
                .map(|index| {
                    (
                        format!("server-{index:02}"),
                        serde_json::json!({"status":"connected"}),
                    )
                })
                .collect();
            let included: serde_json::Map<String, Value> = status
                .keys()
                .map(|name| (name.clone(), serde_json::json!(false)))
                .collect();
            view.apply_mcp(&serde_json::json!({"status":status,"included":included}))
                .unwrap();
            view.render("unchanged draft", &[], false, &[]);
            let x = view.presentation().sidebar_offset.unwrap() + 3;
            assert!(
                !view.scroll_sidebar_at(x, 29, isize::MAX),
                "footer is not sidebar content"
            );
            assert!(view.scroll_sidebar_at(x, 2, isize::MAX));
            let frame = view.render("unchanged draft", &[], false, &[]);
            let y = frame
                .iter()
                .position(|line| line.contains("server-63"))
                .expect("last server must remain reachable") as u16;
            assert!(y < 29);
            assert_eq!(
                view.mcp_sidebar_action(x, y),
                Some(("server-63".into(), false))
            );
        }
    }

    #[test]
    fn sidebar_scrollbar_spans_the_body_and_pins_its_tail() {
        for (framed, expected_top) in [(false, 1u16), (true, 2u16)] {
            let mut view = NativeView::new(148, 30);
            view.set_session_route(true);
            if framed {
                view.set_box_appearance(crate::native_box_style::BoxAppearance {
                    preset: crate::native_box_style::RadiusPreset::IosSquircle,
                    ..Default::default()
                });
            }
            let status: serde_json::Map<String, Value> = (0..64)
                .map(|index| {
                    (
                        format!("server-{index:02}"),
                        serde_json::json!({"status":"connected"}),
                    )
                })
                .collect();
            let included: serde_json::Map<String, Value> = status
                .keys()
                .map(|name| (name.clone(), serde_json::json!(false)))
                .collect();
            view.apply_mcp(&serde_json::json!({"status":status,"included":included}))
                .unwrap();
            view.render("draft", &[], false, &[]);
            let left = view.presentation().sidebar_offset.expect("wide sidebar");
            let bar = view
                .sidebar_scrollbar()
                .expect("overflowing body shows the absolute bar");
            // One column over the body's reserved right padding: pane-local
            // 2 (paddingLeft) + 37 (body width of the 38-cell content).
            assert_eq!(bar.x, left + 39);
            assert_eq!(bar.y, expected_top, "body starts below the pinned header");
            assert!(
                bar.y + bar.height <= 29,
                "track never covers the shared footer row"
            );
            assert_eq!(bar.offset, 0);
            let (start, len) = bar.thumb.expect("overflowing body has a thumb");
            assert_eq!(start, 0, "top of content pins the thumb at the track top");
            assert!(len >= 1 && len < bar.height);

            let x = left + 3;
            assert!(view.scroll_sidebar_at(x, 2, isize::MAX));
            view.render("draft", &[], false, &[]);
            let scrolled = view.sidebar_scrollbar().expect("bar stays");
            assert!(scrolled.offset > 0);
            let (start, len) = scrolled.thumb.expect("thumb stays");
            assert_eq!(
                start + len,
                scrolled.height,
                "the tail pins the thumb to the track bottom"
            );
        }
    }

    #[test]
    fn sidebar_scrollbar_absent_when_the_body_fits() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({"status":{"alpha":{"status":"connected"}},"included":{"alpha":true}}))
            .unwrap();
        view.render("draft", &[], false, &[]);
        assert!(view.sidebar_scrollbar().is_none());
        // Narrow layouts never compose the pane inline, so no bar exists.
        let mut narrow = NativeView::new(100, 30);
        narrow.set_session_route(true);
        narrow.render("draft", &[], false, &[]);
        assert!(narrow.sidebar_scrollbar().is_none());
    }

    #[test]
    fn sidebar_footer_renders_only_the_confirmed_session_directory() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        let frame = view.render("draft", &[], false, &[]);
        assert!(
            !frame.iter().any(|row| row.contains("/Users/mymac/Projects/demo")),
            "no footer without a confirmed directory"
        );
        view.set_sidebar_location(Some("/Users/mymac/Projects/demo".to_owned()), None);
        let frame = view.render("draft", &[], false, &[]);
        assert!(
            frame.iter().any(|row| row.contains("/Users/mymac/Projects/demo")),
            "confirmed directory paints the pinned footer: {frame:?}"
        );
        // Wide/CJK paths stay inside the 38-cell footer budget.
        view.set_sidebar_location(Some("/tmp/工作🦀/project".to_owned()), None);
        let frame = view.render("draft", &[], false, &[]);
        let footer = frame
            .iter()
            .find(|row| row.contains("project"))
            .expect("CJK path stays visible");
        assert!(
            crate::native_sidebar::cell_width(footer.trim_end()) <= 148,
            "footer never overruns the pane"
        );
        // Clearing the fact hides the footer; a stale session path never
        // survives a binding change.
        view.set_sidebar_location(None, None);
        let frame = view.render("draft", &[], false, &[]);
        assert!(!frame.iter().any(|row| row.contains("project")));
    }

    #[test]
    fn accepted_projection_invalidates_old_sidebar_coordinates_until_repaint() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.apply_mcp(
            &serde_json::json!({"status":{"beta":{"status":"connected"}},"included":{"beta":true}}),
        )
        .unwrap();
        let frame = view.render("draft", &[], false, &[]);
        let y = frame
            .iter()
            .position(|line| line.contains("• beta"))
            .unwrap() as u16;
        let x = view.presentation().sidebar_offset.unwrap() + 3;
        assert_eq!(view.mcp_sidebar_action(x, y), Some(("beta".into(), true)));
        view.apply_mcp(&serde_json::json!({
            "status":{"alpha":{"status":"connected"},"beta":{"status":"connected"}},
            "included":{"alpha":true,"beta":true}
        }))
        .unwrap();
        assert!(
            view.mcp_sidebar_action(x, y).is_none(),
            "a new projection cannot authorize stale coordinates"
        );
        view.render("draft", &[], false, &[]);
        assert_eq!(view.mcp_sidebar_action(x, y), Some(("alpha".into(), true)));
    }

    #[test]
    fn hiding_and_reshowing_sidebar_requires_fresh_painted_hit_geometry() {
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        view.apply_mcp(&serde_json::json!({"status":{"alpha":{"status":"connected"}},"included":{"alpha":true}})).unwrap();
        let frame = view.render("draft", &[], false, &[]);
        let y = frame
            .iter()
            .position(|line| line.contains("• alpha"))
            .unwrap() as u16;
        let x = view.presentation().sidebar_offset.unwrap() + 3;
        assert!(view.mcp_sidebar_action(x, y).is_some());
        view.set_sidebar_hidden(true);
        view.set_sidebar_hidden(false);
        assert!(
            view.mcp_sidebar_action(x, y).is_none(),
            "visibility changes invalidate the painted hit generation"
        );
        view.render("draft", &[], false, &[]);
        view.toggle_sidebar();
        view.toggle_sidebar();
        assert!(view.mcp_sidebar_action(x, y).is_none());
    }
    #[test]
    fn memory_scroll_uses_the_rendered_panel_viewport_at_normal_and_wide_widths() {
        for width in [100, 180] {
            let mut view = NativeView::new(width, 30);
            view.open_page(Page::Memory);
            let content = format!("{}\nFINAL_MEMORY_LINE", "instruction line\n".repeat(100));
            view.load_memory(
                &serde_json::json!({"sources":[{
                    "path":"/fixture/AGENTS.md","content":content,"included":true,"reason":null
                }]})
                .to_string(),
            )
            .unwrap();
            view.scroll_memory_content(isize::MAX);
            let frame = view.render("preserved draft", &[], false, &[]).join("\n");
            assert!(
                frame.contains("FINAL_MEMORY_LINE"),
                "last source line is unreachable at width {width}"
            );
        }
    }
    #[test]
    fn every_page_has_outer_space_heading_hierarchy_and_selected_row_roles() {
        for page in [
            Page::Sessions,
            Page::Help,
            Page::Models,
            Page::Providers,
            Page::Agents,
            Page::Workspaces,
            Page::Status,
            Page::Mcp,
            Page::Diff,
            Page::Context,
            Page::Commands,
            Page::Memory,
        ] {
            let mut view = NativeView::new(100, 30);
            view.open_page(page);
            view.set_page_rows(vec![PageRow {
                id: "one".into(),
                label: "Example item".into(),
                detail: "Secondary description".into(),
                enabled: true,
                    directory: None,
            }]);
            if page == Page::Memory {
                view.load_memory(r#"{"sources":[{"path":"/fixture/AGENTS.md","content":"Example instruction","included":true,"reason":null}]}"#).unwrap();
            }
            let frame = view.render("unsent", &[], false, &[]);
            assert!(frame[0].trim().is_empty(), "{page:?}: outer top margin");
            let regions = view.ui_regions();
            assert!(
                regions
                    .iter()
                    .any(|row| row.role == crate::native_ui_style::Role::Heading),
                "{page:?}: heading role"
            );
            if page != Page::Status {
                let selected = regions
                    .iter()
                    .find(|row| row.role == crate::native_ui_style::Role::Selected)
                    .expect("selection role");
                assert!(
                    selected.x >= 4 && selected.width <= 92,
                    "{page:?}: horizontal insets"
                );
            }
        }
    }
    #[test]
    fn selected_page_row_stays_visible_after_many_arrow_moves_and_resize() {
        let mut view = NativeView::new(80, 16);
        view.open_page(Page::Sessions);
        view.set_page_rows(
            (0..30)
                .map(|i| PageRow {
                    id: format!("id-{i}"),
                    label: format!("Item {i}"),
                    detail: "details".into(),
                    enabled: true,
                    directory: None,
                })
                .collect(),
        );
        for _ in 0..25 {
            view.page_next();
        }
        let frame = view.render("", &[], false, &[]).join("\n");
        assert!(frame.contains("Item 25"));
        let regions = view.ui_regions();
        assert!(regions
            .iter()
            .any(|row| row.role == crate::native_ui_style::Role::Selected && row.y < 16));
    }
}

#[cfg(test)]
mod native_home_feedback_tests {
    use super::*;
    #[test]
    fn native_home_displays_rejected_turn_without_hiding_the_draft() {
        let mut view = NativeView::new(100, 30);
        view.set_session_route(false);
        let messages = [crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::System,
            "error: provider HTTP 429; prompt preserved",
        )];
        let rows = view
            .render_typed("retained café", &messages, false, &[])
            .join("\n");
        assert!(rows.contains("HTTP 429"));
        assert!(rows.contains("retained café"));
        assert!(!view.session_route);
    }
}

#[cfg(test)]
mod msg009_live_notice_tests {
    use super::*;

    const PARENT: &str = "11111111-1111-1111-1111-111111111111";
    const CHILD: &str = "22222222-2222-2222-2222-222222222222";

    fn session_frame() -> NativeView {
        let mut view = NativeView::new(100, 30);
        view.set_session_route(true);
        view
    }

    fn one_message() -> [crate::native_view_chat::ChatMessage; 1] {
        [crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::User,
            "hello",
        )]
    }

    /// MSG-009: an agent switch recorded by the live loop paints the upstream
    /// switch notice (`SessionSwitchMessageV2`, `index.tsx:2086-2105`) in the
    /// production typed session frame. The notice bytes are the pinned
    /// `TranscriptNotice::row` output (three-cell margin, muted class).
    #[test]
    fn msg009_live_transcript_notice_renders() {
        let mut view = session_frame();
        view.set_live_notices(&[crate::native_view_chat::TranscriptNotice::AgentSwitched {
            agent: "build".to_owned(),
            previous: Some("plan".to_owned()),
        }]);
        let frame = view.render_typed("draft", &one_message(), false, &[]).join("\n");
        assert!(
            frame.contains("Switched agent from Plan to Build"),
            "live agent-switch notice row missing from the rendered frame:\n{frame}"
        );
    }

    /// MSG-009: a completed child in the retained `/children` listing paints
    /// the upstream synthetic completion notice (`SessionNoticeMessageV2`,
    /// `index.tsx:2108-2155`): `↳ {actor} finished · {description}`.
    #[test]
    fn msg009_live_child_completion_notice_renders() {
        let mut view = session_frame();
        let mut status = crate::native_children::live::Status::default();
        let listing = serde_json::json!({"children": [
            {"session_id": CHILD, "state": "completed", "agent": "explore",
             "description": "Search the auth flow"},
        ]});
        assert_eq!(status.apply(PARENT, &listing), Ok(true));
        view.set_live_children_status(&status);
        let frame = view.render_typed("draft", &one_message(), false, &[]).join("\n");
        assert!(frame.contains("↳ Explore finished"),
            "live child-completion notice row missing from the rendered frame:\n{frame}");
        assert!(frame.contains("Search the auth flow"));
    }

    /// MSG-009 P1 (review): notices are session-owned. Rebinding the notice
    /// surface to a new session clears both notice vecs so session A's rows
    /// never paint under session B's route; rebinding is idempotent.
    #[test]
    fn msg009_notices_cleared_on_session_change() {
        let mut view = session_frame();
        // Seed both notice surfaces for session A.
        view.set_live_notices(&[crate::native_view_chat::TranscriptNotice::AgentSwitched {
            agent: "build".to_owned(),
            previous: Some("plan".to_owned()),
        }]);
        let mut status = crate::native_children::live::Status::default();
        let listing = serde_json::json!({"children": [
            {"session_id": CHILD, "state": "completed", "agent": "explore",
             "description": "Search the auth flow"},
        ]});
        assert_eq!(status.apply(PARENT, &listing), Ok(true));
        view.set_live_children_status(&status);
        let frame = view.render_typed("draft", &one_message(), false, &[]).join("\n");
        assert!(frame.contains("Switched agent from Plan to Build"));
        assert!(frame.contains("↳ Explore finished"));

        // Rebind to session B: the seed clears and neither A row paints.
        assert!(view.bind_notice_session(Some("session-B")));
        let frame = view.render_typed("draft", &one_message(), false, &[]).join("\n");
        assert!(!frame.contains("Switched agent from Plan to Build"));
        assert!(!frame.contains("↳ Explore finished"));

        // Rebinding to the same session is a no-op.
        assert!(!view.bind_notice_session(Some("session-B")));
    }
}

/// Painted transcript scrollbar for one frame
/// (`routes/session/index.tsx:1527-1537`): a one-column track on the
/// transcript's right edge with a thumb sized by viewport/content ratio.
///
/// The descriptor carries geometry only. Track and thumb colors are themed by
/// the painter (`decrease(background.raised.base)` and `border.base`), so this
/// type stays independent of any one palette.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TranscriptScrollbar {
    /// Absolute screen column of the one-cell track.
    pub x: u16,
    /// First transcript row (the track spans the transcript viewport).
    pub y: u16,
    /// Transcript viewport height in rows.
    pub height: u16,
    /// Total styled content rows, including rows scrolled out of view.
    pub total_rows: usize,
    /// Rows scrolled away from the content top.
    pub offset: usize,
    /// Thumb `(start, len)` within the track; `None` when the content fits.
    pub thumb: Option<(u16, u16)>,
}

/// Painted sidebar scrollbar for one frame (`routes/session/sidebar.tsx:56-69`):
/// the ABSOLUTE one-column track over the body's reserved right padding, with
/// the header and footer pinned outside it.
///
/// Geometry only. Upstream paints the track with the sidebar's own raised
/// surface and the thumb with `theme.scrollbar.base`; the painter owns those
/// colors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SidebarScrollbar {
    /// Absolute screen column of the one-cell track.
    pub x: u16,
    /// First body row (the track spans the scrolled body only).
    pub y: u16,
    /// Body viewport height in rows.
    pub height: u16,
    /// Total body rows, including rows scrolled out of view.
    pub total_rows: usize,
    /// Rows scrolled away from the body top.
    pub offset: usize,
    /// Thumb `(start, len)` within the track.
    pub thumb: Option<(u16, u16)>,
}

/// Region geometry for the current frame, without ANSI. Downstream style
/// writers derive cell positions from this instead of parsing the frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewPresentation {
    /// Viewport width in cells.
    pub cols: u16,
    /// Viewport height in rows.
    pub rows: u16,
    /// Main-column start cell (always 0: no permanent left pane).
    pub main_offset: u16,
    /// Main-column outer width in cells.
    pub main_width: u16,
    /// Upstream view horizontal padding applied inside the main column:
    /// `terminal width < 44 ? 1 : 2` (`routes/session/index.tsx:1513-1515`).
    /// Keys on the full terminal width, never the remaining main-column width.
    pub main_padding: u16,
    /// Sidebar start cell, or `None` when the sidebar is not shown.
    pub sidebar_offset: Option<u16>,
    /// Sidebar width in cells (`0` when not shown).
    pub sidebar_width: u16,
}

impl ViewPresentation {
    /// LAY-12: the transcript viewport in frame coordinates, derived from the
    /// same geometry authority the live renderer consumes. The session column
    /// owns the main width inside its view padding; the pane focus guard uses
    /// this rectangle to decide which wheel events may scroll the transcript
    /// while a right pane holds focus (`session-frame.tsx:287-306`). The full
    /// frame height is used so every wheel over the session column resolves
    /// inside the viewport (the composer rows simply have nothing to scroll).
    #[must_use]
    pub fn transcript_rect(&self) -> crate::native_pane_resize::CellRect {
        let x = self.main_offset.saturating_add(self.main_padding);
        let width = self
            .main_width
            .saturating_sub(self.main_padding.saturating_mul(2));
        crate::native_pane_resize::CellRect::new(x, 0, width, self.rows)
    }
}

/// Captured binding identity of one in-flight turn worker. A worker is
/// launched under one `(session, generation)` binding and its events may be
/// applied only while both still match the current binding; a superseded
/// (stale) worker's events are drained and discarded, never rendered.
pub struct OwnedWorker<W> {
    pub worker: W,
    session_id: String,
    generation: u64,
}

impl<W> OwnedWorker<W> {
    pub fn new(worker: W, session_id: impl Into<String>, generation: u64) -> Self {
        Self {
            worker,
            session_id: session_id.into(),
            generation,
        }
    }

    /// True only while this worker still owns the current binding: same
    /// active session AND same binding generation (generations never wrap:
    /// they are reserved through [`reserve_generation`] before any bind
    /// side effect and committed only after a successful bind).
    pub fn owns(&self, active: Option<&str>, generation: u64) -> bool {
        self.generation == generation && active == Some(self.session_id.as_str())
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// Reserve the NEXT binding generation before any bind side effect (fetch,
/// create POST, switch). `None` on `u64` exhaustion: the caller fails closed
/// with zero mutation and no `OwnedWorker` identity is ever constructed; a
/// generation is committed (`binding_generation = prospective`) ONLY after a
/// successful bind, so identities are never reused or wrapped.
pub fn reserve_generation(current: u64) -> Option<u64> {
    current.checked_add(1)
}

/// Maximum characters in the facade-owned page query buffer (Sessions
/// filter / Ctrl-K command buffer). Together with the pages module's own
/// [`crate::native_view_pages::MAX_QUERY_BYTES`] byte cap this keeps the
/// applied query always byte-identical to the typed buffer — the facade
/// refuses characters past the bound instead of letting the part module
/// silently re-clip. The buffer is never the composer draft.
const MAX_PAGE_QUERY_CHARS: usize = 256;

/// Bind preflight bound: mirrors the sessions module row cap
/// (`SessionView::set_rows` keeps at most its own first-cap entries). A
/// fresh listing at or below this bound can never be truncated by the
/// refresh, so the proved target membership provably survives `set_rows`
/// (canonical-UUID ids are sanitize-stable and dedup keeps at least one
/// occurrence). A larger listing is refused with zero mutation instead of
/// risking a truncated refresh that silently breaks the active
/// acknowledgement. ponytail: if the module row cap changes, widen in
/// lockstep.
const MAX_BIND_FRESH_ROWS: usize = 256;

/// Successful bind commit: the newly active session id and the composer
/// draft restored for it (the store keeps its own copy — nothing is
/// cleared by the view).
pub struct BindCommit {
    pub session_id: String,
    pub draft: String,
}

impl NativeView {
    pub fn ui_regions(&self) -> Vec<crate::native_ui_style::Region> {
        self.ui_regions.clone()
    }
    pub fn context_usage_styles(&self) -> &[(u16, u16, u16, crate::native_theme_runtime::Slot, u32)] { &self.context_usage_styles }
    pub fn sidebar_span_styles(&self) -> &[(u16, u16, u16, crate::native_theme_runtime::Slot, u32)] { &self.sidebar_span_styles }
    pub fn set_overlay_roles(&mut self, roles: Vec<crate::native_ui_style::Role>) {
        self.overlay_roles = roles;
    }

    pub fn page_panel(&self) -> Option<(u16, u16, u16, u16)> {
        if matches!(self.page(), Page::Chat | Page::Theme) {
            return None;
        }
        let presentation = self.presentation();
        let width = presentation
            .main_width
            .saturating_sub(if presentation.main_width >= 20 { 4 } else { 0 })
            .min(104);
        let y = u16::from(self.render_height() >= 8);
        Some((
            presentation.main_offset + (presentation.main_width - width) / 2,
            y.saturating_add(self.tab_reservation.y_offset()),
            width,
            (self.render_height() as u16).saturating_sub(2 * y),
        ))
    }

    pub fn open_command_palette(&mut self, has_session: bool) {
        self.command_palette.open(has_session);
    }
    pub fn command_palette_open(&self) -> bool {
        self.command_palette.is_open()
    }
    pub fn close_command_palette(&mut self) {
        self.command_palette.close();
    }
    pub fn command_palette_push(&mut self, ch: char) -> bool {
        self.command_palette.push_query(ch)
    }
    pub fn command_palette_backspace(&mut self) -> bool {
        self.command_palette.backspace()
    }
    pub fn command_palette_next(&mut self) {
        self.command_palette.next();
    }
    pub fn command_palette_prev(&mut self) {
        self.command_palette.prev();
    }
    pub fn command_palette_activate(&self) -> Option<crate::native_command_palette::PaletteAction> {
        self.command_palette.activate()
    }
    pub fn command_palette_render(&self) -> Vec<String> {
        let geometry = self.modal_presentation();
        self.command_palette
            .render(geometry.content_width, self.modal_content_height())
    }

    /// DIALOG-11 pointer hover: map a terminal cell onto the palette row the
    /// frame actually painted.
    ///
    /// Geometry is taken from the same `modal_presentation`/`modal_content_height`
    /// pair `command_palette_render` uses, so hover and paint cannot disagree.
    /// Returns `true` only when the hovered row really changed.
    pub fn command_palette_hover(&mut self, x: u16, y: u16) -> bool {
        if !self.command_palette.is_open() {
            return false;
        }
        let geometry = self.modal_presentation();
        if x < geometry.content_x
            || x >= geometry.content_x.saturating_add(geometry.content_width)
        {
            return false;
        }
        let Some(row) = y.checked_sub(geometry.content_y).map(usize::from) else {
            return false;
        };
        self.command_palette
            .hover_row(geometry.content_width, self.modal_content_height(), row)
    }

    /// Startup composition for the given kernel geometry.
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            state_footer: crate::native_shell::ShellFooter::new(),
            progress_spinner: crate::native_progress::Spinner::new(),
            progress_visible: true,
            footer_now_ms: 0,
            layout: Layout::new(cols, rows),
            sessions: SessionView::default(),
            chat: ChatView::default(),
            diff_view_preference: crate::native_diff_view::DiffViewPreference::Auto,
            diff_panel: crate::native_diff_view::DiffPanelState::default(),
            pages: PageState::default(),
            memory: crate::native_memory::Memory::new(),
            compaction: crate::native_compaction_settings::CompactionSettingsView::new(),
            context: crate::native_context::ContextView::new(),
            context_usage_styles: Vec::new(),
            sidebar_span_styles: Vec::new(),
            status: StatusView::default(),
            dialogs: DialogView::default(),
            command_palette: crate::native_command_palette::CommandPalette::default(),
            permission_retry_attempt: None,
            workspace: String::new(),
            submit_with_ctrl_j: false,
            session_route: true,
            sidebar_hidden: false,
            sidebar_open: false,
            scrollbar_enabled: false,
            transcript_scrollbar: None,
            sidebar_scrollbar: None,
            parent_session: false,
            prompt_width: PromptWidth::Default,
            shell_mode: false,
            placeholder_index: 0,
            dialog_size: DialogSize::Medium,
            composer_agent: None,
            composer_reveal: None,
            send_pointer: None,
            context_usage_hit: None,
            home_plugins_failed: 0,
            global_forms: 0,
            session_location_missing: false,
            rendered_bottom_slot: None,
            composer_variant: None,
            composer_model: None,
            composer_effort: None,
            composer_loading: false,
            composer_display: crate::native_prompt_pane::PromptDisplay::default(),
            prompt_surface: crate::native_composer::PromptSurface::new(),
            live_subagents: 0,
            rail_editor: None,
            live_first_child: None,
            live_footer_hit: None,
            prompt_footer_hit: None,
            footer_live_hovered: false,
            footer_location_hovered: false,
            preview_items: Vec::new(),
            preview_strip_painted: None,
            image_preview_enabled: true,
            rail_command_shortcut: None,
            rail_agent_shortcut: None,
            rail_interactive: true,
            rail_animations: true,
            rail_elapsed_ms: 0,
            rail_interrupt: crate::native_status_rail::InterruptArm::default(),
            rail_now_ms: 0,
            rail_branch: None,
            rail_worktree: false,
            queued_prompts: crate::native_view_chat::QueueDock::default(),
            session_revert: None,
            notice_session: None,
            dock: {
                // CP-23 (`composer/index.tsx:127-128`): both always-mounted
                // tabs (Subagents, Shell) are registered in the production
                // view, in JSX mount order; Terminals stays gated on `terminals`.
                ComposerDock::session()
            },
            terminals: TerminalsTab::new(),
            terminals_available: false,
            terminal_visible_id: None,
            dock_tab: SubagentsTab::new(),
            dock_session: None,
            live_child_rows: Vec::new(),
            live_shell_rows: Vec::new(),
            live_shell_tails: Vec::new(),
            live_shell_selected: None,
            dock_hit: Vec::new(),
            chat_row_classes: Vec::new(),
            chat_text_bounds: Vec::new(),
            chat_markdown_spans: Vec::new(),
            chat_row_groups: Vec::new(),
            chat_hover_pointer: None,
            chat_hovered_rows: Vec::new(),
            box_appearance: crate::native_box_style::BoxAppearance::default(),
            context_window: None,
            ui_regions: Vec::new(),
            modal_underlay_rows: Vec::new(),
            overlay_roles: Vec::new(),
            frame_busy: false,
            mcp_hit: Vec::new(),
            mcp_toggle_hit: None,
            onboarding_dismiss_hit: None,
            footer_hit: None,
            sidebar_content_height: 0,
            tab_reservation: TabReservation::default(),
            markdown_mode: crate::markdown_runs::MarkdownMode::Rendered,
            docked_pane_width: crate::native_view_layout::default_pane_width(cols),
            resize_handle_highlight: false,
            resize_handle_hit: None,
            resize_highlight_cell: None,
        }
    }

    /// Kernel geometry changed: rebuild layout, keep scroll/page state.
    /// Install the reservation computed for the current renderer frame.
    /// Every geometry query below observes this same value.
    pub fn set_tab_reservation(&mut self, reservation: TabReservation) {
        if self.tab_reservation != reservation {
            self.mcp_hit.clear();
            self.mcp_toggle_hit = None;
            self.onboarding_dismiss_hit = None;
            self.footer_hit = None;
            self.context_usage_hit = None;
            self.live_footer_hit = None;
            self.resize_handle_hit = None;
            self.resize_highlight_cell = None;
            self.invalidate_chat_hover();
        }
        self.tab_reservation = reservation;
    }

    #[must_use]
    pub fn set_markdown_mode(&mut self, mode: crate::markdown_runs::MarkdownMode) {
        self.markdown_mode = mode;
        self.chat.set_markdown_mode(mode);
    }

    /// Publish the live spinner frame index for busy tool rows (TOOL-002);
    /// `None` paints the reduced-motion fallback. Forwarded to [`ChatView`].
    pub fn set_spin_frame(&mut self, frame: Option<u64>) {
        self.chat.set_spin_frame(frame);
    }

    pub fn tab_reservation(&self) -> TabReservation {
        self.tab_reservation
    }

    /// LAY-13: the committed docked-pane width, clamped for the current
    /// available width (`clampSessionPaneWidth`, `ui/layout.ts:22-26`). The
    /// clamp is display-only: the stored value survives a reflow so a wider
    /// frame restores the committed width.
    #[must_use]
    fn pane_width_for(&self, available: u16) -> u16 {
        crate::native_view_layout::clamp_session_pane_width(self.docked_pane_width, available)
    }

    /// LAY-13: install the live resize state. `width` is the `PaneResize::size()`
    /// of the input-loop state machine and `active` is hovered-or-resizing.
    /// Both `presentation()` and the painted frame read these on the next
    /// render, so the pointer hit band can never disagree with the dock.
    pub fn set_pane_resize(&mut self, width: u16, active: bool) {
        self.docked_pane_width = width;
        self.resize_handle_highlight = active;
    }

    /// LAY-13: the committed docked-pane width (pre-clamp).
    #[must_use]
    pub fn docked_pane_width(&self) -> u16 {
        self.docked_pane_width
    }

    /// LAY-13: the painted 2-cell handle target `(x, y, width, height)` in
    /// absolute frame coordinates, or `None` when no docked panel owns the
    /// right pane (fullscreen/sidebar/narrow).
    #[must_use]
    pub fn resize_handle_hit(&self) -> Option<(u16, u16, u16, u16)> {
        self.resize_handle_hit
    }

    /// LAY-13: the painted 1-cell highlight `(x, y)` inside the target.
    #[must_use]
    pub fn resize_highlight_cell(&self) -> Option<(u16, u16)> {
        self.resize_highlight_cell
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        self.footer_hit = None;
        self.context_usage_hit = None;
        self.live_footer_hit = None;
        self.prompt_footer_hit = None;
        self.resize_handle_hit = None;
        self.resize_highlight_cell = None;
        self.sidebar_content_height = 0;
        self.invalidate_chat_hover();
        self.layout = Layout::new(cols, rows);
    }

    // ---------- startup facts (set from tui_entry, no IO here) ----------

    pub fn set_model(&mut self, model: Option<String>) {
        self.composer_model = None;
        self.status.set_model(model);
    }

    pub fn set_context_window(&mut self, window: Option<u64>) {
        self.context_window = window;
        // The selected model is display state, not usage authority. A late
        // context-window call records the window for the next `set_usage`, but
        // must not rebind the denominator of usage already observed from a
        // producer. The render loop uses `set_render_context_window` for exactly
        // this reason.
        self.status.set_render_context_window(window);
    }

    /// Frame-selected metadata must not replace a usage producer's limit
    /// (`packages/tui/src/util/session.ts:46-66` `contextUsage`). The frame's
    /// `selected` model is display state, not usage authority.
    pub fn set_render_context_window(&mut self, window: Option<u64>) {
        self.status.set_render_context_window(window);
    }

    /// Update the sidebar's selected-model allowance projection.
    pub fn set_limit(&mut self, limit: Option<crate::native_view_status::native_sidebar::LimitSection>) {
        self.status.set_limit(limit);
    }
    /// Display-only setter retained for test/legacy callers. New production
    /// code must use [`Self::set_usage_for_window`], which carries a
    /// usage-bearing window rather than the selected-derived `self.context_window`.
    pub fn set_usage(
        &mut self,
        input: u64,
        output: u64,
        cached: Option<u64>,
        reasoning: Option<u64>,
    ) {
        self.set_usage_for_window(input, output, cached, reasoning, self.context_window);
    }

    /// Record provider usage together with the exact denominator of the model
    /// that produced it (`util/session.ts:46-66` `contextUsage`). The live-turn
    /// wiring passes the producer's window (or `None` when unknown/zero); later
    /// render frames must not replace it.
    pub fn set_usage_for_window(
        &mut self,
        input: u64,
        output: u64,
        cached: Option<u64>,
        reasoning: Option<u64>,
        window: Option<u64>,
    ) {
        self.status.set_usage(input, output, cached, reasoning, window);
    }

    /// Compatibility shim for the first layout handoff.  Busy state is
    /// deliberately frame-authoritative: callers must pass the current value
    /// through `render`/`render_typed`; retaining this value would leave a
    /// stale spinner after cancellation or error.
    #[deprecated(note = "pass the authoritative busy value to render instead")]
    pub fn set_loading(&mut self, loading: bool) {
        let _ = loading;
    }

    /// The directory shown by the footer is the backend-selected project
    /// directory supplied by the caller.  This explicit name is an alias for
    /// the existing workspace setter so integrations need not infer it from
    /// the process cwd.
    pub fn set_project_directory(&mut self, directory: String) {
        self.set_workspace(directory);
    }

    /// Session sidebar footer location (`footer.tsx:87-109`). The directory is
    /// the authenticated session's own `directory`; the branch is shown only
    /// when a producer confirmed it. `None` hides the pinned footer instead of
    /// reusing another session's or the Home workspace's path.
    pub fn set_sidebar_location(&mut self, directory: Option<String>, branch: Option<String>) {
        self.status.set_working_directory(directory, branch);
    }

    /// Catalogue display names are presentation only. The status retains the
    /// qualified identity used by the daemon and persisted configuration.
    pub fn set_composer_model(&mut self, model: &str, provider: &str) {
        let valid = [model, provider].iter().all(|name| {
            !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
        });
        self.composer_model = if valid {
            Some((model.to_owned(), provider.to_owned()))
        } else {
            None
        };
        // CP-08: the live prompt labels are the ported memo transition
        // (`next_prompt_display`, `routes/session/index.tsx:1537-1567`):
        // previous labels are retained while a catalogue reload is in flight
        // and resolved through this single transition. The validation above
        // gates the memo so an unobservable identity never overwrites it.
        if valid {
            self.composer_display = crate::native_prompt_pane::next_prompt_display(
                &self.composer_display,
                &crate::native_prompt_pane::PromptDisplayInput {
                    location_matches: true,
                    loading: self.composer_loading,
                    failed: false,
                    agent_id: self.composer_agent.as_deref(),
                    model,
                    provider,
                    variant: self.composer_variant.as_deref(),
                },
            );
        }
    }

    /// CP-08: the model-catalogue load edge driven by the live loop
    /// (`model_load` in `tui_entry::native_loop`). While set, the prompt keeps
    /// the memo's previous model label instead of dropping to the status
    /// summary (`index.tsx:1551-1567`).
    pub fn set_composer_catalog_loading(&mut self, loading: bool) {
        self.composer_loading = loading;
    }

    /// CP-42: the streaming/retry chrome lifecycle, pinned exactly to the
    /// live worker edges (`index.tsx:1674-1983`): begins when a turn worker
    /// actually starts, finishes when it settles. The raised surface and
    /// input enablement never change with the phase.
    pub fn set_prompt_turn(&mut self, streaming: bool) {
        if streaming {
            self.prompt_surface.begin_streaming();
        } else {
            self.prompt_surface.finish();
        }
    }

    /// CP-42: live phase of the mounted prompt surface.
    #[must_use]
    pub fn prompt_turn_phase(&self) -> crate::native_composer::TurnPhase {
        self.prompt_surface.phase()
    }

    /// Model state was never observed (failed catalogue fetch): honest
    /// `Unavailable`, never `None` (which would claim "confirmed unset").
    pub fn set_model_unknown(&mut self) {
        self.composer_model = None;
        self.status.set_model_unknown();
    }

    pub fn set_connection(&mut self, connected: bool) {
        self.status.set_connection(connected);
    }

    pub fn modal_underlay_rows(&self) -> Vec<String> {
        self.modal_underlay_rows.clone()
    }

    /// Connection never observed (failed fetch): `Unavailable`, not a
    /// fabricated connected/disconnected claim.
    pub fn set_connection_unknown(&mut self) {
        self.status.set_connection_unknown();
    }

    /// SIDE-12: getting-started facts for the pinned sidebar footer
    /// (`sidebar/footer.tsx:18-23`). `None` means the connection list was
    /// never observed, so no onboarding box is claimed.
    ///
    /// Uses the `native_view_status::native_sidebar` instance that `StatusView`
    /// projects and paints (the canonical `crate::native_sidebar` is a distinct
    /// module instance and would not type-check).
    pub fn set_onboarding(
        &mut self,
        onboarding: Option<crate::native_view_status::native_sidebar::Onboarding>,
    ) {
        self.status.set_onboarding(onboarding);
    }

    /// Active submit keymap fact for truthful Help rows.
    pub fn set_submit_with_ctrl_j(&mut self, submit_with_ctrl_j: bool) {
        self.submit_with_ctrl_j = submit_with_ctrl_j;
    }

    pub fn set_prompt_width(&mut self, value: PromptWidth) {
        self.prompt_width = value;
    }
    pub fn chat_row_classes(&self) -> &[crate::native_view_chat::ChatRowClass] {
        &self.chat_row_classes
    }
    pub fn chat_text_bounds(&self) -> &[Option<(u16, u16)>] {
        &self.chat_text_bounds
    }
    /// Per-render message identity per row (batch index or
    /// `NO_MESSAGE_GROUP`): projection metadata for the last rendered frame,
    /// never a durable message id.
    pub fn chat_row_groups(&self) -> &[u32] {
        &self.chat_row_groups
    }
    pub fn chat_hovered_rows(&self) -> &[bool] {
        &self.chat_hovered_rows
    }
    /// Record pointer position from a hover (kind==7) event. Returns true
    /// when the pointer moved (caller can skip paint otherwise). Gated by the
    /// same modal/input exclusions as tab hover in the input loop.
    pub fn set_chat_pointer(&mut self, x: u16, y: u16) -> bool {
        let old = self.chat_hover_pointer;
        self.chat_hover_pointer = Some((x, y));
        old != Some((x, y))
    }
    /// Drop the old frame's mask while retaining the latest pointer for the
    /// next hit-grid projection, including stationary-pointer scroll/resize.
    pub fn invalidate_chat_hover(&mut self) {
        self.chat_hovered_rows.clear();
    }

    /// Relinquish pointer ownership on route changes or modal open.
    pub fn clear_chat_hover(&mut self) {
        self.chat_hover_pointer = None;
        self.invalidate_chat_hover();
    }

    pub fn chat_markdown_spans(&self) -> &[Vec<crate::native_view_chat::ChatRunSpan>] { &self.chat_markdown_spans }

    /// Backend message id owning each painted body row of the last styled
    /// transcript render. The transcript mouse-up hit-test resolves the row
    /// under the pointer to this id and opens the message menu keyed by it.
    #[must_use]
    pub fn chat_message_owners(&self) -> Vec<Option<String>> {
        self.chat.message_owners()
    }

    /// Backend message id owning `row`, or `None` when the row belongs to no
    /// message. Empty before the first render of a frame.
    #[must_use]
    pub fn chat_message_owner_at(&self, row: usize) -> Option<String> {
        self.chat.message_owner_at(row)
    }

    /// TOOL-008: child-session id owning each painted body row of the last
    /// styled transcript render (`frame row -> subtask child sessionID`).
    #[must_use]
    pub fn chat_child_owners(&self) -> Vec<Option<String>> {
        self.chat.child_owners()
    }

    /// Child-session id owning `row`, or `None` when the row belongs to no
    /// subtask child. Empty before the first render of a frame.
    #[must_use]
    pub fn chat_child_owner_at(&self, row: usize) -> Option<String> {
        self.chat.child_owner_at(row)
    }

    /// TOOL-011: stable per-message `ToolState` part index owning each painted
    /// body row of the last styled transcript render (`frame row -> tool part
    /// index`). The transcript click resolves an execute row to its part and
    /// opens the `DialogExecute` content viewer.
    #[must_use]
    pub fn chat_tool_owners(&self) -> Vec<Option<usize>> {
        self.chat.tool_owners()
    }

    /// Stable `ToolState` part index owning `row`, or `None` when the row owns
    /// no execute tool part. Empty before the first render of a frame.
    #[must_use]
    pub fn chat_tool_owner_at(&self, row: usize) -> Option<usize> {
        self.chat.tool_owner_at(row)
    }

    /// MSG-001/002: `(group id, kind)` owning each painted group-header row of
    /// the last styled transcript render (`frame row -> group`).
    #[must_use]
    pub fn chat_group_owners(&self) -> Vec<Option<(String, crate::native_message_rows::GroupKind)>> {
        self.chat.group_owners()
    }

    /// `(group id, kind)` owning `row`, or `None` when the row is not a group
    /// header. The transcript click toggles that group's disclosure.
    #[must_use]
    pub fn chat_group_owner_at(&self, row: usize) -> Option<(String, crate::native_message_rows::GroupKind)> {
        self.chat.group_owner_at(row)
    }

    /// Toggle the disclosure of the group whose header is painted at `row`,
    /// for the active session. `None` when `row` is not a group header.
    pub fn chat_toggle_group_at(&self, row: usize) -> Option<bool> {
        self.chat.toggle_group_at(row)
    }

    pub fn set_prompt_mode(&mut self, shell: bool) {
        self.shell_mode = shell;
    }

    /// CP-09: the prompt's muted state (`component/prompt/index.tsx:1588`,
    /// `highlight()`'s first branch). A disabled prompt — a pending global
    /// form or a missing session location — keeps the plain `border.base`
    /// instead of an agent/shell highlight.
    pub(crate) fn composer_muted(&self) -> bool {
        self.global_forms > 0 || self.session_location_missing
    }

    /// CP-09: the prompt's shell mode (`index.tsx:1589`, `highlight()`'s second
    /// branch). A getter over `set_prompt_mode` so the live border paint can
    /// resolve `text.action.primary.$focused` for the shell highlight.
    pub(crate) fn prompt_shell(&self) -> bool {
        self.shell_mode
    }

    /// CP-09: advance the composer metadata reveal for this frame and return
    /// its `0..=1` alpha. `remount` is the WeakSet hit supplied by the live
    /// loop: an already revealed prompt jumps to full alpha and never replays
    /// the fade. The tween is keyed to the caller's render clock (`now_ms`);
    /// `animations_enabled = false` collapses it to a static full alpha.
    pub(crate) fn composer_metadata_alpha(
        &mut self,
        now_ms: u64,
        remount: bool,
        visible: bool,
        animations_enabled: bool,
    ) -> f64 {
        let reveal = self
            .composer_reveal
            .get_or_insert_with(|| crate::native_prompt_pane::MetadataReveal::new(remount));
        reveal.alpha(now_ms, visible, animations_enabled)
    }

    /// CP-09: discard the tween for a prompt that belongs to a different
    /// session. Upstream's reveal flag lives in a WeakSet keyed to one prompt
    /// component instance, so a newly opened session is a fresh mount that
    /// replays the fade, while a remount of the same prompt (the same session
    /// re-shown) is a WeakSet hit that never replays it. The live loop calls
    /// this when the composer's session identity changes.
    pub(crate) fn reset_composer_reveal(&mut self) {
        self.composer_reveal = None;
    }

    pub fn set_placeholder_index(&mut self, index: usize) {
        self.placeholder_index = index % 3;
    }

    /// Size class of the center overlay.
    ///
    /// Writes the dialog store the modal stack reads (`dialog.setSize()`,
    /// `packages/tui/src/ui/dialog.tsx:432-434`) AND the local preset that
    /// positions overlays with no stack entry (command palette, theme page,
    /// generic action overlays). Opening a stack dialog still resets the store
    /// to medium (`replace()`, `:400-419`), so an overlay size never leaks into
    /// the next dialog; the local preset survives that reset, which is why the
    /// two are kept separately.
    pub fn set_dialog_size(&mut self, size: DialogSize) {
        self.dialog_size = size;
        self.dialogs.set_dialog_size(size.stack());
    }

    pub fn set_composer_agent(&mut self, agent: Option<String>, variant: Option<String>) {
        fn clean(value: Option<String>) -> Option<String> {
            value
                .map(|text| {
                    crate::native_transcript::strip_ansi(&text)
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(128)
                        .collect::<String>()
                })
                .filter(|text| !text.trim().is_empty())
        }
        self.composer_agent = clean(agent);
        self.composer_variant = clean(variant);
    }

    /// Set the provider effort actually selected for the next request.  The
    /// caller must pass an observed/catalogued value; this view never invents
    /// a default when the daemon did not report one.
    pub fn set_composer_effort(&mut self, effort: Option<String>) {
        self.composer_effort = effort.and_then(|value| {
            let cleaned = crate::native_transcript::strip_ansi(&value)
                .chars()
                .filter(|c| !c.is_control())
                .take(32)
                .collect::<String>();
            (!cleaned.trim().is_empty()).then_some(cleaned)
        });
    }

    /// Live subagent facts for the prompt footer (`prompt/footer.tsx:22-28`):
    /// the count of running family members and the first one's session id.
    /// The caller supplies observed `/children` rows; this view never derives
    /// children from local guesses.
    pub fn set_live_children(&mut self, running: usize, first: Option<String>) {
        self.live_subagents = running;
        self.live_first_child = first.filter(|_| running > 0);
    }

    /// CP-15: install the observed editor-selection fact for the composer's
    /// `prompt.footer.file` rail slot. `None` is an explicit no-selection
    /// producer: it renders no file label and never invents a path or range.
    /// The caller passes exactly what the host editor integration reported;
    /// this view only projects the confirmed tuple at paint time.
    pub fn set_editor_selection(&mut self, fact: Option<EditorSelectionFact>) {
        self.rail_editor = fact.map(|(path, ranges, state)| EditorFact {
            path,
            ranges,
            state,
        });
    }

    /// Alias using the rail's `EditorContext` vocabulary. Same producer as
    /// [`Self::set_editor_selection`], kept so either integration spelling is
    /// unambiguous.
    pub fn set_editor_context(&mut self, fact: Option<EditorSelectionFact>) {
        self.set_editor_selection(fact);
    }

    /// CP-16: real shell-record count from the acknowledged `GET /api/shell`
    /// listing held by the Shell dock. Zero means no listing was observed —
    /// never a fabricated count.
    #[must_use]
    pub fn live_shell_count(&self) -> usize {
        self.live_shell_rows.len()
    }

    /// Borrow the retained editor fact as the rail's selection context.
    fn rail_editor_context(&self) -> Option<crate::native_status_rail::EditorContext<'_>> {
        let fact = self.rail_editor.as_ref()?;
        Some(crate::native_status_rail::EditorContext {
            path: &fact.path,
            ranges: &fact.ranges,
            state: fact.state,
        })
    }

    /// Resolved footer shortcut hints (`footer.tsx:99-120`): the `commands`
    /// (`command.palette.show`) and `agents` (`agent.cycle`) key labels. Pass
    /// `None` when the keymap entry is unbound so no hint is fabricated.
    pub fn set_rail_shortcuts(&mut self, commands: Option<String>, agents: Option<String>) {
        self.rail_command_shortcut = commands.filter(|key| !key.is_empty());
        self.rail_agent_shortcut = agents.filter(|key| !key.is_empty());
    }

    /// CP-11: the live running-status clock (`index.tsx:1912-1917`).
    /// `animations` is the resolved `config.animations ?? true`; `elapsed_ms`
    /// is the monotonic time since the current provider turn started, used
    /// only to advance the scanner frame. The running status slot replaces
    /// the idle directory label while the turn is busy.
    pub fn set_rail_status_clock(&mut self, animations: bool, elapsed_ms: u64) {
        self.rail_animations = animations;
        self.rail_elapsed_ms = elapsed_ms;
    }

    /// STATE-001/003/004: the live assistant/prompt footer
    /// (`ShellFooter`, `component/prompt/index.tsx:1899-1967`). The same object
    /// the running loop advances via [`Self::shell_footer_advance`].
    pub fn shell_footer(&self) -> &crate::native_shell::ShellFooter {
        &self.state_footer
    }

    /// STATE-001/003/004: mutable access for the input loop's live feed.
    pub fn shell_footer_mut(&mut self) -> &mut crate::native_shell::ShellFooter {
        &mut self.state_footer
    }

    /// STATE-001/004: advance the live footer clock by one renderer frame.
    ///
    /// Drives the 40 ms footer scanner (`Spinner::advance_visible`), which
    /// neither accrues time nor counts a predecessor while the footer is
    /// hidden or animations are off, and fires the delayed background hint.
    /// Also advances the generic 80 ms `progress_spinner` on the same frame so
    /// its culling/destroy/frame-list paths are reachable from the live view.
    /// Returns true when a painted footer row changed.
    pub fn shell_footer_advance(&mut self, frame_id: u64, delta_ms: u64, now_ms: u64) -> bool {
        self.footer_now_ms = now_ms;
        let changed = self.state_footer.advance(frame_id, delta_ms, now_ms);
        let spinner_changed =
            self.progress_spinner
                .advance_visible(self.progress_visible, frame_id, delta_ms);
        changed || spinner_changed
    }

    /// STATE-001: the live generic progress spinner (`spinner.tsx`, 80 ms).
    pub fn progress_spinner(&self) -> &crate::native_progress::Spinner {
        &self.progress_spinner
    }

    /// STATE-001 culling: a hidden/culled spinner stops accruing time.
    pub fn set_progress_visible(&mut self, visible: bool) {
        self.progress_visible = visible;
    }

    /// STATE-001 destroy: `destroySelf()` stops the timer permanently.
    pub fn progress_spinner_destroy(&mut self) {
        self.progress_spinner.destroy();
    }

    /// STATE-001 frame-list change: an accepted change resets the clock.
    pub fn progress_spinner_set_frames(
        &mut self,
        frames: Vec<String>,
    ) -> crate::native_progress::FrameListChange {
        self.progress_spinner.set_frames(frames)
    }

    /// STATE-001 parent background composition: the spinner defaults to
    /// `transparent`, so the parent row background shows through unchanged.
    pub fn progress_spinner_background(
        &self,
        parent: crate::native_progress::Rgba,
    ) -> crate::native_progress::Rgba {
        crate::native_progress::Background::Transparent.compose(parent)
    }

    /// STATE-004: the delayed background hint rows painted above the prompt
    /// box (`index.tsx:1918` `marginTop={1}`), empty while hidden.
    pub fn footer_hint_rows(&self, width: u16) -> Vec<String> {
        self.state_footer
            .hint_rows(width)
            .into_iter()
            .map(|row| row.text)
            .collect()
    }

    /// STATE-003: the error / retry / token diagnostic rows painted between
    /// the prompt box and the composer footer row.
    pub fn footer_diagnostic_rows(&self, now_ms: u64, width: u16) -> Vec<String> {
        self.state_footer
            .diagnostic_rows(now_ms, width)
            .into_iter()
            .map(|row| row.text)
            .collect()
    }

    /// STATE-003: the live error edge, shared by the running loop and tests.
    ///
    /// A `cancelled` code is the interruption form (the error line is
    /// suppressed). A `provider.free-limit` code owns the free-limit notice.
    /// Any other code is the ordinary `Error:` line. NO retry state is
    /// synthesized: the Rust server emits no `message.retry`, and a fabricated
    /// countdown would suppress the real error/free-limit line
    /// (`native_progress.rs:318-328`). A real retry row appears only when a
    /// genuine `RetryState` is set through [`Self::shell_footer_mut`].
    pub fn feed_live_error(&mut self, code: Option<&str>, message: &str, _now_ms: u64) {
        let code = code.unwrap_or("");
        let interrupted = code == "cancelled";
        let free_limit = code.contains("free-limit");
        self.state_footer.set_retry(None);
        self.state_footer.set_error(Some(crate::native_shell::FooterError {
            message: message.to_owned(),
            interrupted,
            // No `retryAfterMs` is carried on the live error event, so the
            // reset instant is unknown; the notice uses its generic first
            // line rather than a fabricated time.
            free_limit_reset: None,
        }));
        let _ = free_limit;
    }

    /// STATE-004: feed the live eligible background work with a STABLE start
    /// time per subject. `running` is `(subject_id, started_ms)`; `started_ms`
    /// must be the real start of the work (the first frame it was observed
    /// running), never the current frame clock, otherwise the hint identity
    /// changes every frame and the 3 s delay resets forever
    /// (`native_progress.rs:724-738`).
    pub fn feed_background_work(&mut self, now_ms: u64, running: &[(String, u64)]) {
        let tools: Vec<crate::native_progress::RunningTool> = running
            .iter()
            .map(|(id, started)| {
                crate::native_progress::RunningTool::new(
                    "shell",
                    id.clone(),
                    "shell",
                    "running",
                    *started,
                )
            })
            .collect();
        self.state_footer.set_background_work(now_ms, &tools);
    }

    /// STATE-001: paint the live generic progress spinner glyph
    /// (`spinner.tsx`), so the 80 ms clock is visible, not test-only.
    #[must_use]
    pub fn progress_spinner_render(&self) -> String {
        self.progress_spinner.render(self.rail_animations, None)
    }

    /// STATE-001: remount the live spinner at a fresh turn (`component/prompt`
    /// remounts its scanner on a running edge).
    pub fn reset_progress_spinner(&mut self) {
        self.progress_spinner = crate::native_progress::Spinner::new();
    }

    /// CP-13: install the live `session.interrupt` arming state + the
    /// monotonic clock the flash reads (`prompt/index.tsx:500-531`,
    /// `:117-136`). Set from the input loop on every frame; the composer
    /// footer's running status slot owns the paint.
    pub fn set_rail_interrupt(
        &mut self,
        interrupt: crate::native_status_rail::InterruptArm,
        now_ms: u64,
    ) {
        self.rail_interrupt = interrupt;
        self.rail_now_ms = now_ms;
    }

    /// CP-14: install the live session directory's branch facts
    /// (`VcsInfo`). `branch` is `None` when the directory is not a git
    /// checkout, which hides the branch term; `worktree` marks a linked
    /// worktree. Fed from the same `git_vcs_info` producer the tab titles
    /// use.
    pub fn set_rail_location(&mut self, branch: Option<String>, worktree: bool) {
        self.rail_branch = branch;
        self.rail_worktree = worktree;
    }

    /// Whether the composer owns input (`useInteractivity`): footer hints read
    /// disabled + DIM while a side panel/window is focused (`footer.tsx:60`).
    pub fn set_rail_interactive(&mut self, interactive: bool) {
        self.rail_interactive = interactive;
    }

    /// LAY-12: whether the session pane owns input (`useInteractivity`).
    /// `false` means a right pane holds focus and the session-pane focus guard
    /// is up (`session-frame.tsx:287`). Public so the live focus tests read the
    /// same fact the loop feeds into the guard.
    #[must_use]
    pub const fn rail_interactive(&self) -> bool {
        self.rail_interactive
    }

    /// Confirmed session cost in USD, surfaced by the right-footer status list
    /// (`footer.tsx:38-46`). `None`/zero hides the money row.
    pub fn set_cost(&mut self, cost: Option<f64>) {
        self.status.set_cost(cost);
    }

    /// SIDE-04: confirmed five-class provider usage (`util/session.ts:52-55`),
    /// replacing the inclusive-total measured arithmetic. Mirrors
    /// [`crate::native_view_status::StatusView::set_usage_classes`].
    pub fn set_usage_classes(
        &mut self,
        classes: Option<crate::native_view_status::native_sidebar::UsageClasses>,
    ) {
        self.status.set_usage_classes(classes);
    }

    /// Footer live label hit `(x, y, cells)` from the last painted frame.
    #[must_use]
    pub fn live_footer_hit(&self) -> Option<(u16, u16, u16)> {
        self.live_footer_hit
    }

    #[must_use]
    pub fn prompt_footer_hit(&self) -> Option<(u16, u16, u16)> { self.prompt_footer_hit }

    pub fn set_prompt_footer_hover(&mut self, x: u16, y: u16) -> bool {
        let hovered = self.prompt_footer_hit.is_some_and(|(left, top, width)|
            x >= left && x < left.saturating_add(width) && y == top);
        let live = hovered && self.live_footer_counts_label().is_some();
        let location = hovered && !self.prompt_surface.is_busy();
        if self.footer_live_hovered == live && self.footer_location_hovered == location { return false; }
        self.footer_live_hovered = live;
        self.footer_location_hovered = location;
        true
    }

    /// Subagent target under the pointer, when the live label was admitted.
    #[must_use]
    pub fn live_footer_action(&self, x: u16, y: u16) -> Option<&str> {
        let (left, top, cells) = self.live_footer_hit?;
        (y == top && x >= left && x < left.saturating_add(cells))
            .then_some(self.live_first_child.as_deref())
            .flatten()
    }

    /// CP-15/CP-16: the `prompt.footer` rail facts — real, caller-confirmed
    /// live counts (running children from `/children`, shell records from
    /// `GET /api/shell`) and the observed editor-selection file slot. The
    /// shared shell footer deliberately does NOT carry these fields: the
    /// rail's `Live`/`EditorFile` spans map to `RailSlot::Footer`/`File`, so
    /// feeding them there would paint the facts a second time in the
    /// statusline row. This single producer feeds the in-body composer footer
    /// row instead (`footer.tsx` plugin slot, not the shared shell statusline).
    fn composer_footer_facts(&self) -> crate::native_status_rail::RailFacts<'_> {
        crate::native_status_rail::RailFacts {
            subagents: self.live_subagents,
            shells: self.live_shell_count(),
            editor: self.rail_editor_context(),
            live_hovered: self.footer_live_hovered,
            ..crate::native_status_rail::RailFacts::new(usize::from(self.layout.cols))
        }
    }

    /// CP-15/CP-16: the combined live-count span projected from
    /// [`Self::composer_footer_facts`] through the rail's `Live` segment —
    /// never a hardcoded `0/0` and never a fabricated count. Both zero means
    /// no fact was observed, so the rail emits no `Live` span and no label is
    /// painted (never a fabricated `0 subagents · 0 shells`).
    fn live_footer_counts_label(&self) -> Option<String> {
        let spans = crate::native_status_rail::rail_spans(&self.composer_footer_facts());
        let text: String = spans
            .iter()
            .filter(|span| span.segment == crate::native_status_rail::RailSegment::Live)
            .map(|span| span.text.as_str())
            .collect();
        (!text.is_empty()).then_some(text)
    }

    /// Install the retained `/children` facts: the footer count/navigation
    /// target plus the structural rows the Subagents dock renders. The caller
    /// passes exactly what the server reported; no row is synthesized.
    pub fn set_live_children_status(
        &mut self,
        status: &crate::native_children::live::Status,
    ) {
        self.set_live_children(status.running(), status.first().map(str::to_owned));
        let session = status.session().map(str::to_owned);
        if session == self.dock_session && status.rows() == self.live_child_rows.as_slice() {
            return;
        }
        // Rows bound to another session must never paint under this route; the
        // dock is a per-session surface (`Composer` is mounted per session).
        if session != self.dock_session {
            self.dock.close();
        }
        self.dock_session = session;
        self.live_child_rows = status.rows().to_vec();
        // MSG-009: finished children project the upstream synthetic completion
        // notice (`SessionNoticeMessageV2`, `index.tsx:2108-2155`). Upstream
        // appends a one-shot synthetic session message server-side; this
        // server has none yet, so the notice re-derives from the retained
        // `/children` rows (named residual: no persisted notice, no click
        // navigation into the child).
        self.chat.set_child_notices(
            status
                .rows()
                .iter()
                .filter(|row| {
                    matches!(row.state.as_str(), "completed" | "error" | "cancelled")
                })
                .map(|row| crate::native_view_chat::ChildCompletionNotice {
                    source: crate::native_view_chat::ChildCompletionSource::Subagent,
                    agent: row.agent.clone(),
                    state: crate::native_view_chat::ChildCompletionState::from_state(Some(
                        &row.state,
                    )),
                    description: row.description.clone().unwrap_or_default(),
                    child_id: Some(row.session_id.clone()),
                })
                .collect(),
        );
        self.sync_dock_rows();
        self.dock_hit.clear();
    }

    /// MSG-009: install the live transcript switch notices (agent switches).
    /// The caller owns the producer state (accumulation, session binding);
    /// this only replaces the painted set. Location switches have no live
    /// producer: the oc2 server has no `session.moved` event, so the
    /// `LocationSwitched` variant stays a named residual.
    pub fn set_live_notices(&mut self, notices: &[crate::native_view_chat::TranscriptNotice]) {
        self.chat.set_notices(notices.to_vec());
    }

    /// MSG-009: rebind the notice surface to the active session. Every session
    /// transition (tab switch, close, home) must call this so notices from a
    /// previous session never paint under the new route. Returns true when the
    /// session changed (notices were cleared).
    pub fn bind_notice_session(&mut self, session: Option<&str>) -> bool {
        if self.notice_session.as_deref() == session {
            return false;
        }
        self.notice_session = session.map(str::to_owned);
        self.chat.set_notices(Vec::new());
        self.chat.set_child_notices(Vec::new());
        true
    }

    /// Drop the retained child facts (daemon unavailable or listing rejected).
    pub fn clear_live_children_status(&mut self) {
        self.set_live_children(0, None);
        self.dock.close();
        self.dock_session = None;
        self.live_child_rows.clear();
        self.chat.set_child_notices(Vec::new());
        self.sync_dock_rows();
        self.dock_hit.clear();
    }

    /// TOOL-006: retain the live background-shell projection. `entries` is the
    /// daemon's `GET /api/shell` row list; `shells` are the held live shells
    /// whose accumulated output supplies each row's visible tail line.
    pub fn set_live_shell_rows(
        &mut self,
        entries: Vec<crate::native_shell::ShellEntry>,
        shells: &[crate::native_shell::BackgroundShell],
    ) {
        let tails: Vec<(String, String)> = shells
            .iter()
            .filter_map(|shell| {
                let id = shell.shell_id()?.to_owned();
                let text = shell.output_text()?;
                let tail = text.lines().rev().find(|line| !line.trim().is_empty())?.to_owned();
                Some((id, tail))
            })
            .collect();
        if entries == self.live_shell_rows && tails == self.live_shell_tails {
            return;
        }
        self.live_shell_rows = entries;
        self.live_shell_tails = tails;
        // A focused shell that stopped running can no longer be a painted row;
        // drop the stale id so no other row inherits its highlight.
        let selected_stale = self.live_shell_selected.as_ref().map_or(false, |id| {
            !self
                .live_shell_rows
                .iter()
                .any(|entry| entry.is_running() && entry.id == *id)
        });
        if selected_stale {
            self.live_shell_selected = None;
        }
    }

    /// The retained live background-shell rows (`GET /api/shell` order).
    #[must_use]
    pub fn live_shell_rows(&self) -> &[crate::native_shell::ShellEntry] {
        &self.live_shell_rows
    }

    /// CP-26: the last non-empty output line captured for a shell id. The dock
    /// never paints this as a row; it is the text the `composer.shell.select`
    /// output action surfaces on the transcript. Exposed so the retained tails
    /// are genuinely readable state rather than write-only bookkeeping.
    #[must_use]
    pub fn live_shell_tail(&self, id: &str) -> Option<&str> {
        self.live_shell_tails
            .iter()
            .find(|(shell_id, _)| shell_id == id)
            .map(|(_, tail)| tail.as_str())
    }

    /// CP-26: id of the running shell the action model currently focuses.
    #[must_use]
    pub fn live_shell_selected(&self) -> Option<&str> {
        self.live_shell_selected.as_deref()
    }

    /// CP-26: mirror the action model's focused shell into the view so the
    /// painted dock marks the SAME row `ShellActive` + bold. `None` clears the
    /// focus. A stale id (shell no longer running) simply highlights no row;
    /// the live loop re-feeds a valid id on the next listing projection.
    pub fn set_live_shell_selected(&mut self, id: Option<&str>) {
        let next = id.filter(|text| !text.is_empty()).map(str::to_owned);
        if self.live_shell_selected == next {
            return;
        }
        self.live_shell_selected = next;
        self.dock_hit.clear();
        self.refresh_dock_hints();
    }

    /// CP-27: mount/unmount the guarded Terminals tab from the live terminal
    /// producer. Upstream gates the mount on `props.terminals` being present;
    /// an empty array is still a mount, so the caller passes `true` whenever
    /// the active session's terminal field was observed, not only when it has
    /// rows. Unmounting clears the painted pointer targets and re-syncs the
    /// active tab so no stale Terminals selection survives the gate closing.
    pub fn set_terminals_available(&mut self, available: bool) {
        if self.terminals_available == available {
            return;
        }
        self.terminals_available = available;
        self.dock.set_terminals_enabled(available);
        if available {
            // Upstream re-runs the activation effect when the tab mounts, so
            // force the next `set_terminals` to re-activate the visible row
            // even when its identity is unchanged from before the unmount.
            self.terminal_visible_id = None;
        }
        self.dock_hit.clear();
        self.sync_dock_active();
        self.refresh_dock_hints();
    }

    /// CP-27: replace the active session's terminal records from the live
    /// listing and activate the currently visible terminal. `set_entries`
    /// never re-clamps the cursor; `activate` is re-run only when the visible
    /// identity changes, so a poll cannot undo the operator's up/down choice.
    pub fn set_terminals(
        &mut self,
        entries: Vec<crate::native_dock::TerminalEntry>,
        visible_id: Option<&str>,
    ) {
        let visible = visible_id.filter(|id| !id.is_empty()).map(str::to_owned);
        self.terminals.set_entries(entries);
        if self.terminal_visible_id != visible {
            self.terminals.activate(visible.as_deref());
            self.terminal_visible_id = visible;
        }
        self.dock_hit.clear();
    }

    /// CP-27: mark a terminal visible after a successful select effect. The
    /// model re-activates so the visible row paints `TerminalCurrent`.
    pub fn set_visible_terminal(&mut self, id: Option<&str>) {
        let visible = id.filter(|id| !id.is_empty()).map(str::to_owned);
        if self.terminal_visible_id == visible {
            return;
        }
        self.terminals.activate(visible.as_deref());
        self.terminal_visible_id = visible;
        self.dock_hit.clear();
    }

    /// The terminal currently visible on the session route (`None` when the
    /// producer has not observed one).
    #[must_use]
    pub fn visible_terminal_id(&self) -> Option<&str> {
        self.terminal_visible_id.as_deref()
    }

    /// CP-27: the cursor row chosen inside the terminals tab (`None` before
    /// activation). Exposed for the live loop's effect dispatch and tests.
    #[must_use]
    pub fn terminal_selected(&self) -> Option<usize> {
        self.terminals.selected()
    }

    /// CP-27: record an upstream select/create failure so the live loop can
    /// surface the exact `Unable to load terminal` toast.
    pub fn terminal_failure(&mut self) {
        self.terminals.fail();
    }

    /// Take the pending terminal failure toast, if any.
    pub fn take_terminal_toast(&mut self) -> Option<String> {
        self.terminals.take_toast()
    }

    /// CP-27: dispatch a `composer.terminal.*` command id while the Terminals
    /// tab owns the dock. Up/down only move the cursor; select closes the
    /// composer first, then reports the `TerminalEffect` for the caller to
    /// perform against the daemon. `None` means the command was not claimed
    /// (inactive tab or unknown id), so the key falls through to the composer.
    #[must_use]
    pub fn dock_terminal_command(&mut self, id: &str) -> Option<TerminalSelection> {
        if !self.dock.is_active(DockTabId::Terminals) {
            return None;
        }
        let selection = match id {
            TERMINAL_UP_COMMAND => {
                self.terminals.up();
                TerminalSelection { close_composer: false, effect: TerminalEffect::Noop }
            }
            TERMINAL_DOWN_COMMAND => {
                self.terminals.down();
                TerminalSelection { close_composer: false, effect: TerminalEffect::Noop }
            }
            TERMINAL_SELECT_COMMAND => {
                let selection = self.terminals.select();
                if selection.close_composer {
                    self.dock.close();
                    self.sync_dock_active();
                }
                selection
            }
            _ => return None,
        };
        self.dock_hit.clear();
        self.refresh_dock_hints();
        Some(selection)
    }

    /// CP-24: mirror the dock's active tab into the model unconditionally, so
    /// the mirror tracks the dock on EVERY transition (open, close, tab switch,
    /// child-status change), independent of `dock_session`.
    /// (`composer.active("subagents")`, subagents-tab.tsx:73-96;
    /// keybind.ts:249-252.)
    fn sync_dock_active(&mut self) {
        self.dock_tab
            .set_active(self.dock.is_active(DockTabId::Subagents));
    }

    /// CP-23: late-bind the live tab models to the composer's footer hints.
    /// The shell tab's focus id is mirrored into the view for painting
    /// (`live_shell_selected`), but the resolved output/kill bindings still
    /// live in the loop's `SessionDock`; its hint list stays empty here rather
    /// than fabricating a row from an unresolved binding.
    fn refresh_dock_hints(&mut self) {
        self.dock.set_hints(
            DockTabId::Subagents,
            self.dock_tab
                .hints(&crate::native_children::SubagentShortcuts::upstream_defaults()),
        );
        self.dock.set_hints(DockTabId::Shell, Vec::new());
    }

    fn sync_dock_rows(&mut self) {
        let Some(session) = self.dock_session.clone() else {
            self.dock_tab.set_sessions("", "", Vec::new());
            self.sync_dock_active();
            self.refresh_dock_hints();
            return;
        };
        let mut sessions = Vec::with_capacity(self.live_child_rows.len() + 1);
        if !self
            .live_child_rows
            .iter()
            .any(|row| row.session_id == session)
        {
            // `subagent_family` needs the root session present to project the
            // tree; the root itself is never painted as an entry, so its state
            // is only a structural placeholder.
            sessions.push(SubagentSession::new(session.clone(), "unknown"));
        }
        for row in &self.live_child_rows {
            let mut entry = SubagentSession::new(row.session_id.clone(), row.state.clone());
            if let Some(parent) = &row.parent_id {
                entry = entry.with_parent(parent.clone());
            }
            if let Some(agent) = &row.agent {
                entry = entry.with_agent(agent.clone());
            }
            if let Some(description) = &row.description {
                entry = entry.with_title(description.clone());
            }
            sessions.push(entry);
        }
        self.dock_tab.set_sessions(&session, &session, sessions);
        self.dock_tab.set_viewport(MAX_DOCK_ROWS);
        // CP-24: mirror the dock's active tab into the model so commands only
        // dispatch while the Subagents tab owns the dock
        // (`composer.active("subagents")`, subagents-tab.tsx:73-96).
        self.sync_dock_active();
        self.refresh_dock_hints();
    }

    /// Whether the auxiliary dock currently owns the slot above the composer.
    #[must_use]
    pub fn dock_open(&self) -> bool {
        self.dock.visible()
    }

    /// Update the active-session queue snapshot; ownership is filtered by the loop.
    pub fn set_queued_prompts(
        &mut self,
        prompts: impl IntoIterator<Item = crate::native_view_chat::QueuedPrompt>,
    ) {
        self.queued_prompts = crate::native_view_chat::QueueDock::new(prompts);
        self.dock.set_queued(
            self.queued_prompts.prompts().iter().map(|prompt| prompt.text.clone()).collect(),
        );
    }

    /// MSG-009: set (or clear) the staged session revert card. The card renders
    /// in the transcript after the reverted rows (`index.tsx:2254-2324`).
    pub fn set_session_revert(
        &mut self,
        revert: Option<crate::native_view_chat::RevertCard>,
    ) {
        self.session_revert = revert;
    }

    /// Active dock tab while open.
    #[must_use]
    pub fn dock_active_tab(&self) -> Option<DockTabId> {
        self.dock.active()
    }

    /// CP-27: the tabs currently registered on the composer dock. Exposed so
    /// the live producer's mount/unmount decision (`set_terminals_available`)
    /// can be observed from the loop-level producer tests as well as from the
    /// view's own tests.
    #[must_use]
    pub fn dock_registered_tabs(&self) -> Vec<DockTabId> {
        self.dock.registered_tabs()
    }

    /// CP-24: the parent session the dock rows are bound to (the composer's
    /// session), used as the parent for a subagent navigate transition.
    #[must_use]
    pub fn dock_session_id(&self) -> Option<&str> {
        self.dock_session.as_deref()
    }

    /// Upstream `session.child.first` (`routes/session/index.tsx:1391-1398`):
    /// a child session or an already-open store closes, otherwise the dock
    /// opens on the Subagents tab.
    pub fn toggle_dock(&mut self) {
        if self.dock.store_open() || self.parent_session {
            self.dock.close();
        } else {
            self.dock.open(Some(DockTabId::Subagents));
        }
        self.dock_hit.clear();
        self.sync_dock_active();
    }

    /// Composer layer keys (`composer/index.tsx:72-82`). Only called while the
    /// dock is open, so composer text input is never stolen.
    pub fn dock_key(&mut self, key: DockKey, parent: Option<&str>) -> DockKeyOutcome {
        let outcome = self.dock.key(key);
        let outcome = if outcome == DockKeyOutcome::Closed {
            match crate::native_status_rail::composer_close(parent) {
                crate::native_status_rail::ComposerClose::NavigateToParent(id) => DockKeyOutcome::NavigateToParent(id.to_owned()),
                crate::native_status_rail::ComposerClose::Close => DockKeyOutcome::Closed,
            }
        } else { outcome };
        if !matches!(outcome, DockKeyOutcome::Ignored) {
            self.dock_hit.clear();
        }
        self.sync_dock_active();
        self.refresh_dock_hints();
        outcome
    }

    /// CP-24: dispatch a subagents-tab command id through the live dock tab,
    /// but only while the Subagents tab actually owns the dock
    /// (`composer.active("subagents")`, subagents-tab.tsx:73-96,142-196).
    /// Returns `None` when the tab is not active, so the caller can let the
    /// key fall through to the composer text path.
    #[must_use]
    pub fn dock_command(&mut self, id: &str) -> Option<crate::native_children::SubagentAction> {
        if !self.dock.is_active(DockTabId::Subagents) {
            return None;
        }
        let action = self.dock_tab.command(id);
        if !matches!(action, crate::native_children::SubagentAction::None) {
            self.dock_hit.clear();
        }
        self.refresh_dock_hints();
        Some(action)
    }

    /// Painted dock pointer targets `(x, y, cells)` in frame coordinates.
    #[must_use]
    pub fn dock_hits(&self) -> &[(u16, u16, u16)] {
        &self.dock_hit
    }

    /// Admit a dock click. The only pointer target the dock paints is the
    /// right-aligned `esc` affordance (`composer/index.tsx:123-125`).
    pub fn dock_click(&mut self, x: u16, y: u16) -> bool {
        if !self.dock.visible() {
            return false;
        }
        let hit = self.dock_hit.iter().any(|(left, row, cells)| {
            y == *row && x >= *left && x < left.saturating_add(*cells)
        });
        if !hit {
            return false;
        }
        self.dock.close();
        self.dock_hit.clear();
        // CP-24: the dock closed by a hit must re-sync the active-tab mirror
        // just like the keyboard/command paths, or the tab keeps a stale
        // selection into the next open.
        self.sync_dock_active();
        true
    }

    /// Update the active composer list from a live pointer move.  The dock's
    /// body starts after padding, title, and the separator row; output-tail
    /// rows in the shell tab are deliberately not selectable.
    pub fn dock_hover(&mut self, x: u16, y: u16, draft: &str) -> bool {
        let Some((_, composer_y, _, _)) = self.composer_region(draft) else { return false; };
        let inset = self.session_route_inset();
        let Some(block) = self.dock_block_for(self.presentation().main_width.saturating_sub(2 * inset)) else { return false; };
        // The same container padding the painted dock rows receive, so the
        // pointer rectangle always matches the painted cells.
        let padding = inset.min(self.presentation().main_width / 2);
        let body_y = composer_y.saturating_sub(block.height()).saturating_add(3);
        if y < body_y || y >= body_y.saturating_add(u16::try_from(block.body_rows).unwrap_or(u16::MAX))
            || x < self.tab_reservation.x_offset().saturating_add(padding) { return false; }
        let row = usize::from(y - body_y);
        match self.dock.active() {
            Some(DockTabId::Subagents) => !matches!(self.dock_tab.hover(row), crate::native_children::SubagentAction::None),
            Some(DockTabId::Terminals) => {
                // Rows are terminals then the trailing New-terminal row; a hover
                // past the last real record lands on Create, never past the
                // painted body. `block.body_rows` is the MAX_DOCK_ROWS-clipped
                // painted count, so an unpainted row can never take selection.
                if row >= block.body_rows {
                    return false;
                }
                self.terminals.hover(Some(row));
                true
            }
            // CP-26: shell rows are the running subset of the live listing in
            // paint order. A pointer move focuses that same shell id in the
            // view (the live loop mirrors it into the action model), so the
            // hovered row paints `ShellActive` + bold exactly like a keyboard
            // selection (`shell-tab.tsx:128`).
            Some(DockTabId::Shell) => {
                if row >= block.body_rows {
                    return false;
                }
                let Some(entry) = self
                    .live_shell_rows
                    .iter()
                    .filter(|entry| entry.is_running())
                    .nth(row)
                else {
                    return false;
                };
                self.live_shell_selected = Some(entry.id.clone());
                self.dock_hit.clear();
                true
            }
            _ => false,
        }
    }

    fn dock_block_for(&self, width: u16) -> Option<DockBlock> {
        let body = if self.dock.is_active(DockTabId::Shell) {
            // CP-26: upstream lists only running shells (`shell-tab.tsx:20-22`)
            // as one row per command (`shell-tab.tsx:139`). Output is NOT a
            // second dock row — it is reached through `composer.shell.select`
            // (the shell-output action), so the tail projection is deliberately
            // not painted here.
            let rows: Vec<DockBodyRow> = self
                .live_shell_rows
                .iter()
                .filter(|entry| entry.is_running())
                .map(|entry| {
                    // CP-26: the running-only action model's focused row must be
                    // visible in the painted dock, not merely tracked internally.
                    // Mirror `ShellTab::row_style` (`shell-tab.tsx:125-137`).
                    let active = self.live_shell_selected.as_deref() == Some(entry.id.as_str());
                    let (style, bold) = if active {
                        (DockStyle::ShellActive, true)
                    } else {
                        (DockStyle::ShellBase, false)
                    };
                    DockBodyRow::new(entry.row_label().to_owned(), style, bold)
                })
                .collect();
            if rows.is_empty() {
                DockBody::Empty(crate::native_shell::SHELL_EMPTY_TEXT.to_owned())
            } else {
                DockBody::Rows(rows)
            }
        } else if self.dock.is_active(DockTabId::Subagents) {
            let rows = self.dock_tab.visible_rows();
            if rows.is_empty() {
                DockBody::Empty(self.dock_tab.empty_text())
            } else {
                DockBody::Rows(
                    rows.into_iter()
                        .map(|row| {
                            let (style, bold) = SubagentsTab::row_style(&row);
                            let mut entry = DockBodyRow::new(row.label, style, bold);
                            if !row.status.is_empty() {
                                entry = entry.with_status(DockStatusCell::new(
                                    row.status,
                                    row.status_style,
                                ));
                            }
                            entry
                        })
                        .collect(),
                )
            }
        } else if self.dock.is_active(DockTabId::Terminals) {
            // CP-27: the guarded tab body is the live terminal records plus the
            // trailing New-terminal row (`terminals-tab.tsx:71`), clipped by the
            // same cell count the painter uses for every dock row.
            let rows: Vec<DockBodyRow> = self
                .terminals
                .rows()
                .into_iter()
                .map(|row| {
                    let label = TerminalsTab::row_text(&row, width);
                    DockBodyRow::new(label, row.style, row.active)
                })
                .collect();
            if rows.is_empty() {
                DockBody::Empty(crate::native_dock::NEW_TERMINAL_LABEL.to_owned())
            } else {
                DockBody::Rows(rows)
            }
        } else {
            return None;
        };
        self.dock.block(width, MAX_DOCK_ROWS, &body)
    }

    fn render_height(&self) -> usize {
        let cols = usize::from(self.layout.cols);
        if cols == 0 {
            return 0;
        }
        usize::from(self.layout.rows)
            .saturating_sub(usize::from(self.tab_reservation.y_offset()))
            .min(256)
            .min(MAX_FRAME_CELLS / cols)
    }

    /// Rows of the composed full-screen frame: the tab strip is INCLUDED and
    /// the shared footer is its last row.  Modal coordinates (`y`,
    /// `content_y`) and the footer exclusion both live in THIS frame, so the
    /// modal content budget and the modal paint clip must use this height,
    /// never `render_height()` (which is tab-reduced and mixes frames).
    /// Mirrors the exact composed buffer length in `render_content`: the
    /// tab-shift path resizes the frame to `min(rows, 256)` rows; without a
    /// tab reservation the frame is `render_height()` rows.
    fn full_frame_rows(&self) -> usize {
        let cols = usize::from(self.layout.cols);
        if cols == 0 {
            return 0;
        }
        let rows = usize::from(self.layout.rows).min(256);
        if self.tab_reservation.width > 0 || self.tab_reservation.height > 0 {
            rows
        } else {
            rows.min(MAX_FRAME_CELLS / cols)
        }
    }

    pub fn home_prompt_width(&self) -> u16 {
        let width = self.presentation().main_width;
        let requested = match self.prompt_width {
            PromptWidth::Default => 75,
            PromptWidth::Auto => 75usize
                .max(usize::from(width) * 7 / 10)
                .min(u16::MAX as usize) as u16,
            PromptWidth::Fixed(value) => value.max(1),
        };
        width.saturating_sub(if self.layout.cols < 44 { 2 } else { 4 }).min(requested)
    }

    fn home_prompt_inset(&self) -> u16 { if self.layout.cols < 44 { 1 } else { 2 } }

    fn home_text_width(&self) -> u16 {
        self.home_prompt_width().saturating_sub(1 + 2 * self.home_prompt_inset())
    }

    pub fn modal_presentation(&self) -> ModalPresentation {
        // The final row is the shared native footer.  Modal bounds must be
        // calculated against the rows above it, otherwise modal compositing
        // paints over the footer and leaves hit regions inconsistent with the
        // visible action rows.
        //
        // Every coordinate below is a FULL-VIEWPORT coordinate (the composed
        // frame includes the horizontal tab strip), matching upstream
        // dialog.tsx where the backdrop is absolute at left=0/top=0 with the
        // complete terminal width/height and the panel is centered against it.
        // The upstream `paddingTop = dimensions().height / 4` is a FRACTIONAL
        // source value; the terminal-row rounding is established by capture
        // evidence, not source arithmetic: in all 24 pinned cases
        // (`10-render-capture/dialog-geometry-summary.json`, SHA-256
        // 9d6067be0d0d41547cd0882f8238958415bbf2b8bfb714d3207a267365e5e828)
        // the panel top is exactly floor((rows + 2) / 4).
        let full_rows = self.layout.rows;
        // Center against the FULL viewport columns, not the content area after
        // subtracting the left rail.  Raw capture evidence
        // (`dialog-geometry-vertical-120x20.json`, SHA-256
        // f8d00f461a129f46e35d5c90dad50538fae55bcb3a5be82b61ffef27fc8365f7)
        // shows the 60-cell dialog background at columns 30..=89 of a
        // 120-column vertical-tab frame: outer panel x = (120 - 60) / 2 = 30
        // while the header cell sits at x = 34 (panel x + 4).  The header x
        // is NOT the outer panel x; the same +4 header inset holds in all 24
        // capture cases (80-wide horizontal fixtures: header 14, panel 10).
        let center_cols = self.layout.cols;
        // The dialog store is the presentation authority while a dialog is
        // open (`ui/dialog.tsx:432-434`): the panel that paints and the entry
        // that gates input must use one size class. Overlays with no stack
        // entry (command palette, theme page, generic action overlays) keep
        // the local preset.
        let size = if self.dialogs.is_open() {
            self.dialogs.dialog_size()
        } else {
            self.dialog_size.stack()
        };
        let width = crate::native_modal_layer::dialog_panel_width(size, center_cols);
        let box_id = if self.command_palette.is_open() {
            crate::native_box_style::BoxId::Menu
        } else {
            crate::native_box_style::BoxId::Dialog
        };
        let padding = u16::from(
            self.box_appearance
                .effective(box_id)
                .padding
                .min(crate::native_box_style::MAX_PADDING),
        );
        // Panel top = floor((full_rows + 2) / 4) (capture-backed, see above),
        // clamped to stay on a row above the footer (full_rows - 1) whenever
        // the frame has at least two rows.
        let max_y = full_rows.saturating_sub(2);
        let y = (full_rows.saturating_add(2) / 4).min(max_y);
        // Center against the full viewport for both x and y.  When a left rail
        // or top tab strip exists, the modal panel overlays them (per upstream
        // absolute positioning); the panel coordinate must not receive the
        // reservation offset added again.
        let x = crate::native_modal_layer::dialog_panel_x(size, center_cols);
        let inset = 2u16.saturating_add(padding).min(width);
        ModalPresentation {
            x,
            y,
            width,
            content_x: x.saturating_add(inset),
            // Content starts below the panel's top padding row (upstream
            // panel `paddingTop=1`) plus the configured box padding, counted
            // exactly once.  The min keeps the content start on a real frame
            // row for degenerate small/padded terminals; the budget formula
            // then zeroes out instead of underflowing.
            content_y: y
                .saturating_add(1)
                .saturating_add(padding)
                .min(full_rows.saturating_sub(1)),
            content_width: width.saturating_sub(2 * inset),
            bottom_padding: padding,
            backdrop_alpha: 150,
        }
    }

    /// DIFF-001 review fix: the patch-pane width the diff viewer will have once
    /// opened, so its open-time split rule is resolved from the viewer's real
    /// available width (`diff-viewer.tsx:345-353`: `patchPaneWidth >=
    /// MIN_SPLIT_WIDTH` = 100) rather than the default modal size. The viewer
    /// opens as [`crate::native_modal_layer::DialogSize::XLarge`]
    /// (`native_view_dialogs::open_diff_viewer`), so measure that size class
    /// from the current terminal width; the caller must NOT read
    /// [`NativeView::modal_presentation`] before opening, which would report
    /// the Medium default and always resolve Unified.
    #[must_use]
    pub fn diff_viewer_patch_width(&self) -> u16 {
        let size = crate::native_modal_layer::DialogSize::XLarge;
        let width = self.layout.cols.saturating_sub(2).min(size.width());
        let padding = u16::from(
            self.box_appearance
                .effective(crate::native_box_style::BoxId::Dialog)
                .padding
                .min(crate::native_box_style::MAX_PADDING),
        );
        let inset = 2u16.saturating_add(padding).min(width);
        width.saturating_sub(2 * inset)
    }

    /// Panel rect handed to [`DialogView::compose_at`] for this frame.
    ///
    /// `compose_at` derives the body width by re-applying `DialogLayout`'s
    /// side padding (`packages/tui/src/ui/dialog.tsx:139-157`, `DIALOG_INSET`
    /// = 3 per side, and `native_view_dialogs::frame_over`), while the native
    /// modal keeps its capture-backed two-cell framing (`content_x - x`,
    /// asserted by the rendered-view parity fixture
    /// `modal_heading_uses_upstream_top_padding_and_inner_two_cell_inset`).
    /// The rect therefore carries the body at exactly the capture-measured
    /// width, so the composed rows, [`ModalPresentation`] and pointer hit
    /// testing all agree on one body width. `x`/`y` keep the content origin
    /// and `height` is the full terminal height, which is the same value
    /// [`NativeView::dialog_layout_metrics`] gives the layout for
    /// terminal-derived select viewports.
    fn dialog_frame_rect(&self, modal: ModalPresentation) -> DialogRect {
        DialogRect {
            x: modal.content_x,
            y: modal.content_y,
            width: modal
                .content_width
                .saturating_add(2 * crate::native_modal_layer::DIALOG_INSET),
            height: self.layout.rows,
        }
    }

    pub fn sidebar_backdrop_alpha(&self) -> u8 {
        if self.sidebar_visible() && !self.sidebar_wide() {
            70
        } else {
            0
        }
    }

    /// Window modal content below its top inset and above its bottom border.
    ///
    /// The budget is computed in ONE coordinate frame: the full composed
    /// viewport (`full_frame_rows()`), in which `content_y` is absolute and
    /// the last row is the shared footer.  Never start from
    /// `render_height()`: that height is tab-reduced while `content_y` is
    /// not, which silently loses one modal row for horizontal tabs (the
    /// mixed-frame defect reviewed in
    /// `modal-full-viewport-review-combined/REPORT.md` finding 4).
    pub fn dialog_layout_metrics(&self, content_width: u16) -> crate::native_view_dialogs::DialogLayoutMetrics {
        crate::native_view_dialogs::DialogLayoutMetrics::new(
            usize::from(content_width),
            self.modal_content_height(),
            usize::from(self.layout.rows),
            self.dialogs.production_viewport_policy(),
        )
    }

    pub fn modal_content_height(&self) -> usize {
        let modal = self.modal_presentation();
        if modal.content_width == 0 {
            return 0;
        }
        self.full_frame_rows()
            .saturating_sub(1) // footer row is excluded from modal content
            .saturating_sub(usize::from(modal.content_y)) // rows above content
            .saturating_sub(1) // panel bottom border/padding row
            .saturating_sub(usize::from(modal.bottom_padding))
    }

    fn composer_metadata(&self) -> String {
        // CP-05/CP-06: the live in-box metadata row is resolved by the ported
        // `promptMetadataLayout` model (`metadata.tsx:117-167`) instead of a
        // parallel re-derivation, so the candidate order, the <44-column
        // agent/provider drop, the provider-shortening fallback and the
        // nine-cell model floor all come from the single authoritative model.
        // COMPOSER-PARITY: with no selected model the row paints upstream's
        // unconnected empty state (`context/local.tsx:398-417`) — never a
        // status summary leaking through as the model label (`unset`).
        let mode = if self.shell_mode {
            crate::native_prompt_pane::PromptMode::Shell
        } else {
            crate::native_prompt_pane::PromptMode::Normal
        };
        let input = if self.composer_loading && !self.composer_display.model_label.is_empty() {
            // CP-08: a catalogue reload retains the memo's previous labels
            // (`index.tsx:1551-1567`) instead of falling back to the status
            // summary.
            crate::native_prompt_pane::PromptMetadataInput {
                mode,
                agent: self.composer_agent.as_deref(),
                // Upstream `auto` comes from `local.permission.mode`; no confirmed
                // mode fact reaches this view, so it must not fabricate that label.
                auto: false,
                model: self.composer_display.model_label.as_str(),
                provider: self.composer_display.provider_label.as_str(),
                variant: self.composer_variant.as_deref(),
                // Workspace usage-limit text is not produced by the live path yet.
                limit: None,
                effort: self.composer_effort.as_deref(),
            }
        } else if let Some((model, provider)) = self.composer_model.as_ref() {
            crate::native_prompt_pane::PromptMetadataInput {
                mode,
                agent: self.composer_agent.as_deref(),
                auto: false,
                model,
                provider,
                variant: self.composer_variant.as_deref(),
                limit: None,
                effort: self.composer_effort.as_deref(),
            }
        } else {
            // Shell mode short-circuits before the empty-state labels
            // (`metadata.tsx:26`): the row keeps the shell/agent label and
            // never leaks "No provider selected Connect a provider" there.
            let mut unconnected =
                crate::native_prompt_pane::PromptMetadataInput::unconnected(self.composer_agent.as_deref());
            unconnected.mode = mode;
            unconnected
        };
        let layout = crate::native_prompt_pane::metadata_layout(&input, self.layout.cols);
        crate::native_prompt_pane::metadata_text(&layout)
    }

    /// Prompt-footer slot text for this frame plus the `(start_cell, cells)`
    /// of a live count when one fits.
    ///
    /// Upstream paints the live span in the `prompt.footer` row BELOW the
    /// prompt box (`prompt/footer.tsx:80-96`) and leaves the in-box
    /// `PromptMetadataRow` to agent/model facts; this row is that slot. A
    /// label that would be clipped is not painted, so the count is never
    /// truncated mid-word and its hit rectangle always covers painted cells.
    /// CP-11: the `prompt.footer.status` Switch text for a given running
    /// state (`index.tsx:1901-1967`). Running paints the scanner + interrupt
    /// label; with no live move/pending facts the idle branch is empty so the
    /// caller keeps the directory label.
    fn composer_status_text(&self, running: bool) -> String {
        // CP-11/CP-42: `rail_spans` owns the `prompt.footer.status` Switch
        // (`index.tsx:1911-1967`). The RailFacts carry the live location slot
        // (idle directory) and the running/move/pending precedence; the
        // streaming/retry chrome (`PromptSurface::is_busy`) joins the caller's
        // provider-turn fact so the same scanner covers a retry frame.
        // CP-13: the live interrupt arm feeds the running slot (armed label +
        // flash) against the monotonic clock.
        // CP-14: the idle slot is the home-abbreviated directory with the
        // session's live VCS branch appended (`index.tsx:1636-1643`), and the
        // hover fact selects base vs muted (`:1947`).
        let home = std::env::var("HOME").unwrap_or_default();
        let location = (!self.workspace.is_empty()).then(|| {
            crate::native_status_rail::location_label(
                &self.workspace,
                &home,
                self.rail_branch.as_deref(),
            )
        });
        let facts = crate::native_status_rail::RailFacts {
            running: running || self.prompt_surface.is_busy(),
            animations: self.rail_animations,
            elapsed_ms: self.rail_elapsed_ms,
            interrupt: self.rail_interrupt,
            now_ms: self.rail_now_ms,
            location: location.as_deref(),
            live_hovered: self.footer_live_hovered,
            location_hovered: self.footer_location_hovered,
            // Same budget the caller's `footer_directory` fallback used.
            // Live counts / editor facts ride `composer_footer_facts()` and
            // paint in the composer footer row, not this Status slot.
            location_width: usize::from(self.layout.cols.saturating_sub(4)),
            ..crate::native_status_rail::RailFacts::new(usize::from(self.layout.cols))
        };
        crate::native_status_rail::slot_text(
            &crate::native_status_rail::rail_spans(&facts),
            crate::native_status_rail::RailSlot::Status,
        )
    }

    /// CP-15: text of the `prompt.footer.file` rail slot. The editor selection
    /// is a distinct rail fact (`index.tsx:1968-1981`): a confirmed selection
    /// paints its file/selection label, an explicit `None` producer paints
    /// nothing. Never derived from the composer draft or the transcript.
    fn composer_editor_text(&self) -> String {
        crate::native_status_rail::slot_text(
            &crate::native_status_rail::rail_spans(&self.composer_footer_facts()),
            crate::native_status_rail::RailSlot::File,
        )
    }

    fn composer_footer_row(
        &self,
        row_width: u16,
        inner_width: u16,
        rail: bool,
        running: bool,
    ) -> (String, Option<(u16, u16)>) {
        // CP-11: the `prompt.footer.status` slot owns the left term. While a
        // provider turn is running it paints the scanner + interrupt label and
        // replaces the idle directory (`index.tsx:1911-1967`); idle paints the
        // rail's location slot (the working directory). `rail` selects the
        // status slot over the in-box metadata row.
        // The running fact always owns this row: upstream paints
        // `prompt.footer.status` (spinner + interrupt label) beneath the prompt
        // box regardless of the in-box metadata row
        // (`prompt/index.tsx:1901-1967`). Idle keeps the previous split: the
        // rail style shows the location, the framed style its metadata.
        let base = if running || rail {
            let status = self.composer_status_text(running);
            if status.is_empty() {
                footer_directory(&self.workspace, inner_width)
            } else {
                status
            }
        } else {
            self.composer_metadata()
        };
        // CP-15: the editor-file slot is a distinct rail fact. Paint a
        // confirmed selection fact in the same footer row; an explicit `None`
        // producer contributes nothing, so no path/range is ever fabricated.
        let base = match self.composer_editor_text() {
            editor if editor.is_empty() => base,
            editor if base.is_empty() => editor,
            editor => format!("{base} · {editor}"),
        };
        let Some(label) = self.live_footer_counts_label().filter(|_| !self.shell_mode) else {
            return (base, None);
        };
        let width = usize::from(row_width);
        // The padding the route inset adds in front of this row (LAY-02,
        // degraded on tiny widths exactly like `padded_inset`), and the
        // interior width it fits the text into.
        let padding = usize::from(self.session_route_inset().min(row_width / 2));
        let interior = width.saturating_sub(2 * padding);
        let start = prompt_metadata_cells(&base).saturating_add(3);
        let cells = prompt_metadata_cells(&label);
        if start.saturating_add(cells) > interior {
            return (base, None);
        }
        (
            format!("{base} · {label}"),
            Some((
                (padding + start).min(usize::from(u16::MAX)) as u16,
                cells.min(usize::from(u16::MAX)) as u16,
            )),
        )
    }

    /// CP-12/13/14/20: per-span styles for the in-body composer footer row.
    ///
    /// [`Self::composer_footer_row`] still owns the row text byte-for-byte;
    /// this derives the very same rail facts and publishes each span's
    /// `RailRole -> theme slot` style at its final painted cell. That moves the
    /// row from one flat `ChatRowClass::Metadata` run to a distinct style run
    /// per span, so the armed interrupt keeps its warning hue (brightened
    /// inside the 0.22 s flash), a hovered location switches to base, and the
    /// hint halves keep their disabled+DIM identity.
    ///
    /// Group boundaries mirror the ` · ` the text path inserts between the
    /// status, file and live-count groups. Every range is clamped to the fitted
    /// text width so a truncated row never paints over the trailing padding.
    /// `include_live` mirrors the text path's fit decision: a live count that
    /// did not fit is not painted and therefore contributes no style.
    fn composer_footer_span_styles(
        &self,
        row: u16,
        left: u16,
        fit_width: u16,
        running: bool,
        include_live: bool,
    ) -> Vec<(u16, u16, u16, crate::native_theme_runtime::Slot, u32)> {
        if self.shell_mode {
            return Vec::new();
        }
        // The status-slot facts are exactly those `composer_status_text`
        // projects; the file/live facts are exactly those
        // `composer_footer_facts` projects. Combining them into one `RailFacts`
        // yields the same spans, in the same order, as the two text producers.
        let home = std::env::var("HOME").unwrap_or_default();
        let location = (!self.workspace.is_empty()).then(|| {
            crate::native_status_rail::location_label(
                &self.workspace,
                &home,
                self.rail_branch.as_deref(),
            )
        });
        let facts = crate::native_status_rail::RailFacts {
            running: running || self.prompt_surface.is_busy(),
            animations: self.rail_animations,
            elapsed_ms: self.rail_elapsed_ms,
            interrupt: self.rail_interrupt,
            now_ms: self.rail_now_ms,
            location: location.as_deref(),
            live_hovered: self.footer_live_hovered,
            location_hovered: self.footer_location_hovered,
            location_width: usize::from(self.layout.cols.saturating_sub(4)),
            subagents: self.live_subagents,
            shells: self.live_shell_count(),
            editor: self.rail_editor_context(),
            ..crate::native_status_rail::RailFacts::new(usize::from(self.layout.cols))
        };
        let spans: Vec<crate::native_status_rail::RailSpan> =
            crate::native_status_rail::rail_spans(&facts)
                .into_iter()
                .filter(|span| {
                    include_live || span.slot() != crate::native_status_rail::RailSlot::Footer
                })
                .collect();
        let cell_width = |text: &str| {
            crate::native_view_layout::visit_unpadded_cells(text, 4096, |_, _| {})
        };
        let separator_width = cell_width(" · ").min(usize::from(u16::MAX)) as u16;
        let mut cursor = usize::from(left);
        let mut current: Option<crate::native_status_rail::RailSlot> = None;
        let mut out = Vec::new();
        // Push a range clamped to the row's fitted text window.
        let push = |out: &mut Vec<(u16, u16, u16, crate::native_theme_runtime::Slot, u32)>,
                    start: usize,
                    cells: usize,
                    slot: crate::native_theme_runtime::Slot,
                    attrs: u32| {
            let start = start.min(usize::from(u16::MAX)) as u16;
            let room = fit_width.saturating_sub(start.saturating_sub(left));
            let cells = (cells.min(usize::from(u16::MAX)) as u16).min(room);
            if cells > 0 {
                out.push((start, row, cells, slot, attrs));
            }
        };
        for span in &spans {
            let cells = cell_width(&span.text);
            if cells == 0 {
                continue;
            }
            if current.is_some_and(|slot| slot != span.slot()) {
                push(
                    &mut out,
                    cursor,
                    separator_width as usize,
                    crate::native_theme_runtime::Slot::TextMuted,
                    crate::native_ui_style::ATTR_NONE,
                );
                cursor = cursor.saturating_add(separator_width as usize);
            }
            // The styled-span helper is the single authority mapping a rail
            // role to its theme slot + attribute bitmask for one span.
            if let Some(style) = crate::native_status_rail::footer_span_styles(
                std::slice::from_ref(span),
                cursor,
            )
            .into_iter()
            .next()
            {
                push(&mut out, style.start_cell, style.cells, style.slot, style.attributes);
            }
            cursor = cursor.saturating_add(cells);
            current = Some(span.slot());
        }
        out
    }

    // ---------- route / sidebar facts (set from the input loop) ----------

    /// Main-column route: `true` shows the active session (transcript +
    /// composer), `false` shows Home. Set explicitly from the real
    /// transcript/backend state; startup memory/error text must never force
    /// this on its own.
    /// Install the persisted global + per-box appearance. The native
    /// composer frame resolves `BoxId::ChatComposer` from this value.
    pub fn set_box_appearance(&mut self, appearance: crate::native_box_style::BoxAppearance) {
        if self.box_appearance != appearance {
            self.mcp_hit.clear();
            self.mcp_toggle_hit = None;
            self.onboarding_dismiss_hit = None;
            self.footer_hit = None;
        }
        self.box_appearance = appearance;
    }

    pub fn set_session_route(&mut self, session_route: bool) {
        if self.session_route != session_route {
            self.mcp_hit.clear();
            self.mcp_toggle_hit = None;
            self.onboarding_dismiss_hit = None;
            self.footer_hit = None;
            self.context_usage_hit = None;
            self.live_footer_hit = None;
            self.dock_hit.clear();
            // The dock belongs to the session route; leaving it must not keep
            // the composer layer consuming keys over Home.
            if !session_route {
                self.dock.close();
            }
            // CP-24: re-sync the active-tab mirror on the route transition, so
            // a close here resets the tab selection like every other path.
            self.sync_dock_active();
            self.clear_chat_hover();
        }
        self.session_route = session_route;
    }

    /// Toggle the optional wide sidebar (`session.sidebar.toggle`).
    pub fn toggle_sidebar(&mut self) {
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        self.footer_hit = None;
        self.live_footer_hit = None;
        let visible = self.sidebar_visible();
        self.sidebar_hidden = visible;
        self.sidebar_open = !visible;
    }

    /// Force the sidebar hidden/shown. Hidden wins over the wide auto rule.
    pub fn set_sidebar_hidden(&mut self, hidden: bool) {
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        self.footer_hit = None;
        self.live_footer_hit = None;
        self.sidebar_hidden = hidden;
        self.sidebar_open = false;
    }

    /// `config.session.scrollbar` — off unless the user enabled it, matching
    /// upstream's `?? false` default.
    pub fn set_scrollbar_enabled(&mut self, enabled: bool) {
        self.scrollbar_enabled = enabled;
        if !enabled {
            self.transcript_scrollbar = None;
        }
    }

    #[must_use]
    pub fn scrollbar_enabled(&self) -> bool { self.scrollbar_enabled }

    /// CP-02: thread the resolved `promptBg` surface
    /// (`prompt/index.tsx:1676`) into the chat composer so the lip row honours
    /// a transparent background (`index.tsx:1879,1890-1895`). `None` keeps the
    /// opaque default. Callers pass the theme's
    /// `native_prompt_pane::prompt_surface(...).rgba`.
    pub fn set_prompt_background(&mut self, background: Option<[u8; 4]>) {
        self.chat.set_prompt_background(background);
    }

    /// MSG-008: thread the resolved session `tps` setting
    /// (`config.data.session.tps`, `routes/session/index.tsx:2061`) into the
    /// chat view so the completion footer's throughput span honours it.
    pub fn set_tps_enabled(&mut self, enabled: bool) {
        self.chat.set_tps_enabled(enabled);
    }

    pub fn set_diff_view(&mut self, preference: crate::native_diff_view::DiffViewPreference) {
        self.diff_view_preference = preference;
        self.chat.set_diff_view(preference);
    }

    #[must_use]
    pub fn diff_view_preference(&self) -> crate::native_diff_view::DiffViewPreference {
        self.diff_view_preference
    }

    /// Toggle the live `/diff` right panel (`diff-viewer.tsx:1326-1336`).
    pub fn toggle_diff_panel(&mut self, patch: Option<String>, fullscreen_requested: bool) -> bool {
        self.diff_panel.toggle(patch, fullscreen_requested)
    }

    pub fn close_diff_panel(&mut self) {
        self.diff_panel.close();
    }

    #[must_use]
    pub fn diff_panel_open(&self) -> bool {
        self.diff_panel.open
    }

    #[must_use]
    pub fn diff_panel_fullscreen(&self) -> bool {
        if !self.diff_panel.open {
            return false;
        }
        crate::native_pane_resize::diff_panel_layout(
            self.layout.cols,
            self.tab_reservation.x_offset(),
            self.layout.rows,
            true,
            self.diff_panel.fullscreen_requested,
            crate::native_view_layout::default_pane_width(
                self.layout.cols.saturating_sub(self.tab_reservation.x_offset()),
            ),
        )
        .presentation
            == crate::native_pane_resize::PanelPresentation::Fullscreen
    }

    /// LAY-10 (`app.tsx:615-619`): `tabsVisible = tabsAvailable && !fullscreenPanel`.
    /// The tab shell (horizontal strip or vertical rail) hides *only* while the
    /// live diff panel is fullscreen; a docked panel keeps it. The live loop
    /// resolves this once per frame, before it builds the rail, through this
    /// same method the live-view tests call — so an inverted condition in the
    /// painter cannot hide behind a re-implemented test expression. It is
    /// computed from current state every frame, so a resize that re-docks the
    /// panel naturally brings the tabs back with no sticky bookkeeping.
    #[must_use]
    pub fn tabs_visible(&self) -> bool {
        crate::native_pane_resize::tabs_visible(
            self.tab_reservation.orientation.is_some(),
            self.diff_panel_fullscreen(),
        )
    }

    #[must_use]
    pub fn diff_panel_patch(&self) -> Option<&str> {
        self.diff_panel.patch.as_deref()
    }

    /// Scrollbar painted by the last render, if the bar is shown and the
    /// transcript content overflows its viewport.
    #[must_use]
    pub fn transcript_scrollbar(&self) -> Option<TranscriptScrollbar> {
        self.transcript_scrollbar
    }

    /// Sidebar scrollbar painted by the last render, when the composed body
    /// overflows its viewport. `None` while the body fits or the pane is
    /// hidden.
    #[must_use]
    pub fn sidebar_scrollbar(&self) -> Option<SidebarScrollbar> {
        self.sidebar_scrollbar
    }

    pub fn sidebar_hidden(&self) -> bool {
        self.sidebar_hidden
    }

    /// Mark the active session as a child (`parentID` present): upstream
    /// suppresses the sidebar regardless of width or toggle.
    pub fn set_parent_session(&mut self, parent_session: bool) {
        if self.parent_session != parent_session {
            self.mcp_hit.clear();
            self.mcp_toggle_hit = None;
            self.onboarding_dismiss_hit = None;
            self.footer_hit = None;
            self.live_footer_hit = None;
            self.dock_hit.clear();
        }
        // A child session never keeps the dock open: its `onClose` navigates to
        // the parent, and the footer command closes unconditionally
        // (`routes/session/index.tsx:1395-1396`).
        if parent_session {
            self.dock.close();
        }
        // CP-24: re-sync the active-tab mirror on the parent-session transition.
        self.sync_dock_active();
        self.parent_session = parent_session;
    }

    /// Current region geometry (no ANSI): positions for the style writer.
    #[must_use]
    pub fn presentation(&self) -> ViewPresentation {
        if self.diff_panel.open {
            let layout = crate::native_pane_resize::diff_panel_layout(
                self.layout.cols,
                self.tab_reservation.x_offset(),
                self.layout.rows,
                true,
                self.diff_panel.fullscreen_requested,
                self.pane_width_for(
                    self.layout.cols.saturating_sub(self.tab_reservation.x_offset()),
                ),
            );
            return ViewPresentation {
                cols: self.layout.cols,
                rows: self.layout.rows,
                main_offset: self.tab_reservation.x_offset(),
                main_width: layout.session_width,
                // LAY-02: the route inset keys on the full terminal width,
                // never on the pane width left beside the diff panel.
                main_padding: crate::native_view_layout::session_horizontal_inset(self.layout.cols),
                sidebar_offset: Some(layout.pane.x),
                sidebar_width: layout.pane.width,
            };
        }
        // LAY-11: the right-pane geometry consumes the real `session.panel`
        // fact, not `dock_open()`. The auxiliary composer dock is not the
        // upstream session-frame panel (the `/diff` panel is handled by its
        // own branch above), so opening it must not suppress the sidebar. oc2
        // has no right-pane terminal, but the terminal-selected fact and a
        // real docked width are threaded instead of the old literal `false/0`.
        let available = self
            .layout
            .cols
            .saturating_sub(self.tab_reservation.x_offset());
        let pane = crate::native_view_layout::session_pane_layout_focused(
            self.layout.cols,
            self.tab_reservation.x_offset(),
            self.layout.rows,
            self.session_route,
            self.parent_session,
            self.sidebar_open,
            self.sidebar_hidden,
            false,
            false,
            crate::native_view_layout::default_pane_width(available),
        );
        // Degenerate viewports keep the reviewed `cols.min(42)` clamp: the
        // pane never claims more columns than the terminal owns.
        let sidebar_width = pane.sidebar_width.min(self.layout.cols);
        let sidebar_offset = pane
            .sidebar_offset
            .map(|offset| offset.min(self.layout.cols.saturating_sub(sidebar_width)));
        ViewPresentation {
            cols: self.layout.cols,
            rows: self.layout.rows,
            main_offset: pane.main_offset,
            main_width: pane.main_width,
            // LAY-02 (`index.tsx:1513-1515`): the route inset flips 1 -> 2 at
            // FULL terminal width 44, whatever the tab rail/sidebar left over.
            main_padding: crate::native_view_layout::session_horizontal_inset(self.layout.cols),
            sidebar_offset,
            sidebar_width,
        }
    }

    fn sidebar_wide(&self) -> bool {
        self.layout.cols.saturating_sub(self.tab_reservation.x_offset()) > 120
    }

    fn sidebar_visible(&self) -> bool {
        self.session_route
            && !self.parent_session
            && self.layout.rows >= 2
            && (self.sidebar_open || (!self.sidebar_hidden && self.sidebar_wide()))
    }

    /// LAY-08: the sidebar is shown as a narrow OVERLAY (visible, but the
    /// terminal is not wide enough to dock it). Upstream
    /// `routes/session/index.tsx:252-261` enables the "Close sidebar"
    /// Escape/Ctrl+C layer exactly on `sidebarVisible && dimensions().width -
    /// verticalTabsWidth <= 120`, which is `sidebar_visible() && !sidebar_wide()`.
    #[must_use]
    pub fn narrow_sidebar_overlay_open(&self) -> bool {
        self.sidebar_visible() && !self.sidebar_wide()
    }

    /// LAY-02 session-route horizontal inset (`routes/session/index.tsx:1513-1515`):
    /// `dimensions().width < 44 ? 1 : 2`, keyed on the FULL terminal width so
    /// the tab rail and the right sidebar shrinking the session column never
    /// move the predicate. This reads the SAME published value that
    /// [`Self::presentation`] exposes as [`ViewPresentation::main_padding`], so
    /// the composer's `width - 2 * inset` math, the painted frame, the geometry
    /// projection and the pointer rectangles cannot disagree — there is exactly
    /// one inset authority for the session route.
    fn session_route_inset(&self) -> u16 {
        self.presentation().main_padding
    }

    /// Horizontal cell budget of the session content column: the main-column
    /// width minus the route inset on both sides (`routes/session/index.tsx:
    /// 1513-1516`) and the transcript's own scrollbar reservation
    /// (`:1527-1537`) while the bar is shown. `chat_message_rows`, the rendered
    /// anchor capture/restore and `render_content` all measure text through
    /// this one value so pagination wraps exactly like the painted frame.
    fn session_content_width(&self) -> u16 {
        // LAY-02: derive the content width from the SAME published presentation
        // that owns `main_padding`, so measuring text and the painted frame use
        // one inset authority and `presentation()` is computed only once.
        let presentation = self.presentation();
        presentation
            .main_width
            .saturating_sub(2 * presentation.main_padding)
            .saturating_sub(crate::native_view_layout::transcript_scrollbar_reservation(
                self.scrollbar_enabled,
            ))
    }

    fn session_body_height(&self) -> usize {
        let height = self.render_height();
        if height >= 4 { height - 2 } else { height }
    }

    /// CP-22: resolve the live session composer slot through the shared
    /// `native_status_rail::bottom_slot` precedence authority.
    /// `composer_open` is the auxiliary composer/dock; a child session with no
    /// forms also takes the auxiliary slot. The three inputs that used to be
    /// literals now come from live facts:
    ///
    /// - `forms` is the pending global-form count mirrored from the live modal
    ///   form overlay by [`NativeView::sync_global_forms`] on every render;
    /// - `location_missing` is the loop-fed `currentLocation.error` proxy for
    ///   the bound session's directory;
    /// - `enabled` is the real `session_route` fact (this resolver is only
    ///   reached on that route, so `Hidden` is a resolver-level terminal state
    ///   that paints nothing when the route is not owned by the session).
    fn session_prompt_slot(&self, permission_pending: bool) -> crate::native_prompt_pane::PromptSlot {
        use crate::native_prompt_pane::PromptSlot;
        let facts = crate::native_status_rail::BottomFacts {
            composer_open: self.dock.visible(),
            child_session: self.parent_session,
            forms: self.global_forms,
            permissions: usize::from(permission_pending),
            location_missing: self.session_location_missing,
            enabled: self.session_route,
        };
        match crate::native_status_rail::bottom_slot(&facts) {
            crate::native_status_rail::BottomSlot::Composer => PromptSlot::AuxiliaryComposer,
            crate::native_status_rail::BottomSlot::Permission => PromptSlot::Permission,
            crate::native_status_rail::BottomSlot::Form => PromptSlot::Form,
            crate::native_status_rail::BottomSlot::LocationMissing => PromptSlot::LocationMissing,
            crate::native_status_rail::BottomSlot::Prompt => PromptSlot::Prompt,
            crate::native_status_rail::BottomSlot::Empty => PromptSlot::Hidden,
        }
    }

    /// Rows the auxiliary dock currently consumes above the composer.
    fn painted_dock_height(&self, width: u16) -> usize {
        self.dock_block_for(width)
            .map_or(0, |block| usize::from(block.height()))
    }

    /// Composer box coordinates shared with the painter. The box is derived
    /// from route and bounded draft rows, never from visible text matching.
    pub fn composer_region(&self, draft: &str) -> Option<(u16, u16, u16, u16)> {
        let height = self.render_height();
        // LAY-02 single source: read main_width AND main_padding from one
        // published presentation so the composer box and the painted frame
        // cannot disagree about the route inset (1 below terminal width 44,
        // else 2). `session_route_inset()` exposes this same value to the
        // other session-route consumers.
        let presentation = self.presentation();
        let width = presentation.main_width;
        if height == 0 || width <= 4 || !matches!(self.pages.page(), Page::Chat | Page::Theme) {
            return None;
        }
        // Upstream child sessions replace the main composer with return-parent UI.
        if self.parent_session { return None; }
        if self.session_route {
            // LAY-02: the published main_padding owns the composer box
            // placement, so the region, the painted frame and the cursor
            // projection all derive from the same inset authority.
            let inset = presentation.main_padding;
            // The dock takes its rows out of the shared body budget, exactly
            // like the composer slot sharing the scrollbox (`index.tsx:1591-1611`).
            let dock_height = self.painted_dock_height(width.saturating_sub(2 * inset));
            let body_height = self.session_body_height().saturating_sub(dock_height);
            // Shared with the actual ChatComposer renderer; Home's legacy
            // rail remains a separate layout path.
            let layout = crate::native_view_chat::session_composer_layout(
                usize::from(width.saturating_sub(2 * inset)),
                body_height,
                draft,
                &self.box_appearance,
                self.layout.cols,
                self.layout.rows,
            );
            let composer_height = layout.height;
            Some((
                self.tab_reservation.x_offset().saturating_add(inset),
                // The shared body budget includes the header; the composer
                // starts immediately after its remaining transcript rows, and
                // the dock rows spliced above it push it back down by their
                // own height.
                body_height
                    .saturating_sub(composer_height)
                    .saturating_add(dock_height)
                    .saturating_add(usize::from(self.tab_reservation.y_offset())) as u16,
                width.saturating_sub(2 * inset),
                composer_height as u16,
            ))
        } else {
            let (count, _, input_top) = self.home_positions(draft);
            let prompt_width = self.home_prompt_width();
            Some((
                self.tab_reservation
                    .x_offset()
                    .saturating_add((width - prompt_width).div_ceil(2)),
                input_top
                    .saturating_sub(1)
                    .saturating_add(usize::from(self.tab_reservation.y_offset())) as u16,
                prompt_width,
                (count + 4).min(height - input_top.saturating_sub(1)) as u16,
            ))
        }
    }

    pub fn home_logo_region(&self, draft: &str) -> Option<(u16, u16)> {
        let height = self.render_height().saturating_sub(self.home_footer_rows());
        let width = self.presentation().main_width;
        let (_, top, input_top) = self.home_positions(draft);
        let (logo_width, logo_height) = crate::native_home_logo::dimensions(self.layout.cols, self.layout.rows);
        if self.session_route
            || !matches!(self.pages.page(), Page::Chat | Page::Theme)
            || logo_height == 0 || logo_width > width
            || top + usize::from(logo_height) > input_top.saturating_sub(2)
            || top + usize::from(logo_height) > height
        {
            return None;
        }
        Some((
            self.tab_reservation.x_offset().saturating_add((width - logo_width).div_ceil(2)),
            (top as u16).saturating_add(self.tab_reservation.y_offset()),
        ))
    }

    /// The same cell rectangle drives both drawing and pointer admission.
    /// LAY-02: read `main_width` and `main_padding` from ONE published
    /// presentation so the rail geometry cannot disagree with the composer
    /// box about the session route's 1/2-column inset.
    pub fn session_prompt_rail(&self, draft: &str) -> bool {
        let presentation = self.presentation();
        self.session_route && crate::native_view_chat::session_composer_layout(
            usize::from(presentation.main_width.saturating_sub(2 * presentation.main_padding)),
            self.session_body_height(), draft, &self.box_appearance, self.layout.cols, self.layout.rows,
        ).rail
    }

    /// The same cell rectangle drives both drawing and pointer admission.
    pub fn send_button_region(&self, draft: &str) -> Option<(u16, u16, u16)> {
        if self.pages.page() != Page::Chat {
            return None;
        }
        let (left, top, width, height) = self.composer_region(draft)?;
        if width < 14 || height < 3 {
            return None;
        }
        let rail = self.session_prompt_rail(draft);
        let row = top.checked_add(height.checked_sub(if self.session_route && !rail { 1 } else { 2 })?)?;
        Some((
            left.checked_add(width.checked_sub(8)?)?,
            row,
            6,
        ))
    }

    pub fn send_button_hit(&self, draft: &str, x: u16, y: u16) -> bool {
        if self.dialogs.is_open() || self.command_palette.is_open() {
            return false;
        }
        if !self.sidebar_wide()
            && self.sidebar_visible()
            && self
                .presentation()
                .sidebar_offset
                .is_some_and(|left| x >= left)
        {
            return false;
        }
        self.send_button_region(draft)
            .is_some_and(|(left, row, width)| {
                y == row && x >= left && x < left.saturating_add(width)
            })
    }

    /// Actual Context Usage footer cells, absent until a matching frame renders.
    pub fn context_usage_region(&self) -> Option<(u16, u16, u16)> {
        self.context_usage_hit
    }

    /// Feed the Home footer plugin-failure block. No plugin status surface
    /// exists in the cli yet, so this stays 0 and the block stays hidden,
    /// matching the upstream `Show when={failed()}` gate.
    pub fn set_home_plugins_failed(&mut self, failed: usize) {
        self.home_plugins_failed = failed;
    }

    /// Feed the Home global-forms count: `forms()` in `routes/home.tsx:36-38`,
    /// the `"global"`-owner elicitation forms
    /// (`packages/client/src/solid/data.ts:129-130`). CP-22: production now
    /// mirrors the live modal form overlay through [`Self::sync_global_forms`]
    /// on every render; this setter remains the explicit/injected feed used by
    /// tests. There is still no separate `"global"`-owner elicitation feed —
    /// `crates/server/src/mcp_runtime.rs:178` exposes captured
    /// `elicitation/create` requests but nothing consumes them, and no
    /// `.../form` route is registered — so the live count is driven by the
    /// session form poll only.
    pub fn set_global_forms(&mut self, forms: usize) {
        self.global_forms = forms;
    }

    /// Current global-forms count (`forms().length`, `routes/home.tsx:102`).
    #[must_use]
    pub fn global_forms(&self) -> usize {
        self.global_forms
    }

    /// CP-22: mirror the live pending form into `global_forms` at the start of
    /// every render. The modal form overlay (`DialogView::open_form`, driven by
    /// the session form poll) is the production producer; this makes the
    /// global-forms feed live instead of a test-only setter. Closing the form
    /// clears the count again, so the Form bottom slot is never sticky.
    pub fn sync_global_forms(&mut self) {
        self.global_forms = usize::from(self.dialogs.form().is_some());
    }

    /// CP-22: feed the active session's location-missing fact. The only
    /// location fact on the wire is the authenticated snapshot's directory; a
    /// bound session without one is this port's `currentLocation.error`
    /// signal (`routes/session/index.tsx:1630-1641`). Re-fed on every snapshot
    /// refresh, so a route restored without a fresh bind cannot keep a stale
    /// value. `false` by default keeps Home and the initial frame unchanged.
    pub fn set_session_location_missing(&mut self, missing: bool) {
        self.session_location_missing = missing;
    }

    /// CP-22 live location-missing fact read by [`Self::session_prompt_slot`].
    #[must_use]
    pub fn session_location_missing(&self) -> bool {
        self.session_location_missing
    }

    /// CP-22: the bottom slot the last render gave ownership of the composer
    /// foot to. `None` before the first render / off the session route.
    #[must_use]
    pub(crate) fn rendered_bottom_slot(&self) -> Option<crate::native_prompt_pane::PromptSlot> {
        self.rendered_bottom_slot
    }

    /// `Prompt disabled={forms().length > 0}` (`routes/home.tsx:102`) reduced
    /// through [`crate::native_home::form_overlay`]. Consumed by
    /// [`NativeView::home_cursor_at`] so the disabled prompt projects no
    /// insertion point.
    #[must_use]
    pub fn home_prompt_disabled(&self) -> bool {
        crate::native_home::form_overlay(self.global_forms).prompt_disabled
    }

    /// Admit a click only within the exact last-rendered usage label.
    pub fn context_usage_hit(&self, x: u16, y: u16) -> bool {
        self.pages.page() == Page::Chat
            && self.session_route
            && !self.dialogs.intercepts_input()
            && !self.command_palette_open()
            && self.context_usage_hit.is_some_and(|(left, row, width)| {
                width > 0 && y == row && x >= left && x < left.saturating_add(width)
            })
    }

    /// Same destination as `/context`; does not mutate composer or binding state.
    pub fn open_context_usage(&mut self) {
        self.open_page(Page::Context);
    }

    pub fn set_send_pointer(&mut self, draft: &str, x: u16, y: u16) -> bool {
        let old = self
            .send_pointer
            .is_some_and(|(x, y)| self.send_button_hit(draft, x, y));
        self.send_pointer = Some((x, y));
        old != self.send_button_hit(draft, x, y)
    }

    pub fn home_cursor(&self, draft: &str) -> Option<(u16, u16)> {
        self.home_cursor_at(draft, draft.len())
    }

    pub fn set_prompt_cursor(&mut self, cursor: usize) { self.chat.set_prompt_cursor(cursor); }

    /// Project the actual insertion offset onto the clipped Home draft rows.
    pub fn home_cursor_at(&self, draft: &str, byte_cursor: usize) -> Option<(u16, u16)> {
        if self.session_route {
            return None;
        }
        // `Prompt disabled={forms().length > 0}` (`routes/home.tsx:102`):
        // upstream paints the disabled cursor in the background colour
        // (`component/prompt/index.tsx:355`), so no insertion point is
        // projected while a global form owns the Home prompt.
        if self.home_prompt_disabled() {
            return None;
        }
        let (left, top, width, height) = self.composer_region(draft)?;
        let inset = self.home_prompt_inset();
        if width <= 1 + 2 * inset || height <= 4 {
            return None;
        }
        let draft = crate::native_prompt_layout::bounded_source(draft);
        let visible_len = draft.len();
        if byte_cursor > visible_len || !draft.is_char_boundary(byte_cursor) {
            return None;
        }
        let input = crate::native_prompt_layout::wrap_prompt(draft, usize::from(self.home_text_width()), byte_cursor);
        let start = input.window_start(usize::from(height - 4));
        let (column, row) = input.cursor?;
        Some((left + 1 + inset + column as u16, top + 1 + row.saturating_sub(start) as u16))
    }

    /// Cursor position for the session composer, using the same bounded,
    /// unpadded cell accounting as `render_composer`.
    pub fn chat_cursor(&self, draft: &str, byte_cursor: usize) -> Option<(u16, u16)> {
        if !self.session_route || self.pages.page() != Page::Chat {
            return None;
        }
        let (left, top, width, height) = self.composer_region(draft)?;
        let body_height = self
            .session_body_height()
            .saturating_sub(self.painted_dock_height(width));
        let frame = self
            .box_appearance
            .effective(crate::native_box_style::BoxId::ChatComposer);
        let layout = crate::native_view_chat::session_composer_layout(
            usize::from(width),
            body_height,
            draft,
            &self.box_appearance,
            self.layout.cols,
            self.layout.rows,
        );
        let pad = usize::from(frame.padding);
        let (text_left, text_top, text_width, text_height) = if layout.rail {
            // Inset keys on the TERMINAL width (`prompt/index.tsx:1691-1692`),
            // never the pane width; `prompt_inset` owns the strict `< 44`.
            let inset: u16 = crate::native_prompt_layout::prompt_inset(self.layout.cols);
            (left.checked_add(1 + inset)?, top.checked_add(1)?,
                usize::from(width).checked_sub(1 + 2 * usize::from(inset))?,
                usize::from(height).checked_sub(4)?)
        } else if layout.framed {
            let content_width = usize::from(width).checked_sub(2 + 2 * pad)?;
            let content_height = usize::from(height).checked_sub(2 + 2 * pad)?;
            (
                left.checked_add((1 + pad + 2) as u16)?,
                top.checked_add((1 + pad) as u16)?,
                content_width.checked_sub(2)? ,
                content_height,
            )
        } else {
            (
                left.checked_add(2)?,
                top,
                usize::from(width).checked_sub(2)?,
                usize::from(height),
            )
        };
        if text_width == 0 || text_height == 0 {
            return None;
        }
        let input = crate::native_prompt_layout::wrap_prompt(draft, text_width, byte_cursor);
        let start = input.window_start(text_height);
        let (column, row) = input.cursor?;
        Some((text_left.checked_add(column as u16)?, text_top.checked_add(row.saturating_sub(start) as u16)?))
    }

    pub fn set_session(&mut self, session: Option<String>) {
        self.status.set_session(session);
    }

    /// Return the visual shell to Home after the client closes its last tab.
    /// This is deliberately only a client-side projection: it does not delete
    /// or mutate the daemon session, and the caller owns the tab/worker state.
    pub fn reset_to_home_after_tab_close(&mut self) {
        self.close_page();
        self.set_session_route(false);
        self.set_session(None);
        // MSG-009 P1: home shows no session, so its notice surface unbinds.
        self.bind_notice_session(None);
    }

    /// Forward an ACCEPTED authenticated binding (id + title + confirmed
    /// persisted message count from the SAME accepted snapshot) into the
    /// status projection. See
    /// [`crate::native_view_status::StatusView::set_session_binding`].
    pub fn set_session_binding(
        &mut self,
        session: Option<String>,
        title: Option<String>,
        message_count: Option<usize>,
    ) {
        if self.status.session_id() != session.as_deref() {
            self.status.clear_usage();
            self.status.clear_mcp_inclusion();
        }
        self.status
            .set_session_binding(session, title, message_count);
        // A binding transition is the live tab-switch seam, but this view does
        // NOT own the transcript projection (the caller paints it per frame
        // from `NativeChatHistory`), so no session-keyed scroll anchor can be
        // saved or restored here: the outgoing session's mounted anchor rows
        // are already gone and the incoming projection has not arrived. The
        // upstream `sessionTabs` store (`context/session-tabs.tsx`) needs a
        // caller-side seam; see the LAY-17 repair record.
    }

    /// Forward the sidebar title's rename-pending facts into the status
    /// projection: the title paints DIM while its rename is pending with
    /// animations off, else BOLD (`routes/session/sidebar.tsx:33-45`). See
    /// [`crate::native_view_status::StatusView::set_title_state`].
    pub fn set_title_state(&mut self, pending: bool, animations: bool) {
        self.status.set_title_state(pending, animations);
    }

    pub fn set_workspace(&mut self, workspace: String) {
        self.workspace = workspace;
    }

    pub fn set_session_rows(&mut self, rows: Vec<SessionRow>, active: Option<String>) {
        self.sessions.set_rows(rows, active);
    }

    /// DIALOG-13: canonical session rows, for seeding the live picker fallback.
    #[must_use]
    pub fn session_rows(&self) -> &[SessionRow] { self.sessions.rows() }

    pub fn set_page_rows(&mut self, rows: Vec<PageRow>) {
        self.pages.set_rows(rows);
    }

    pub fn load_memory(&mut self, body: &str) -> Result<(), String> {
        self.memory.load_response(body)
    }
    pub fn set_memory_error(&mut self, error: &str) {
        self.memory.set_error(error);
    }
    pub fn memory_mut(&mut self) -> &mut crate::native_memory::Memory {
        &mut self.memory
    }
    pub fn memory(&self) -> &crate::native_memory::Memory {
        &self.memory
    }
    pub fn compaction(&self) -> &crate::native_compaction_settings::CompactionSettingsView {
        &self.compaction
    }
    pub fn compaction_mut(
        &mut self,
    ) -> &mut crate::native_compaction_settings::CompactionSettingsView {
        &mut self.compaction
    }
    pub fn load_context(&mut self, body: &str) -> Result<(), String> {
        self.context.load_response(body)
    }
    pub fn set_context_error(&mut self, error: &str) {
        self.context.set_error(error);
    }
    pub fn invalidate_context(&mut self) {
        self.context.invalidate();
    }
    pub fn context_mut(&mut self) -> &mut crate::native_context::ContextView {
        &mut self.context
    }
    pub fn context(&self) -> &crate::native_context::ContextView {
        &self.context
    }
    pub fn select_context_step(&mut self, down: bool) {
        self.context.select_step(down);
    }
    pub fn scroll_context_detail(&mut self, down: bool) {
        self.context.scroll_detail(down);
    }
    pub fn scroll_memory_content(&mut self, lines: isize) {
        let Some((_, _, width, height)) = self.page_panel() else {
            return;
        };
        let inset = if width >= 8 { 2 } else { 0 };
        let vertical = u16::from(height >= 4);
        self.memory.scroll_content(
            lines,
            usize::from(width.saturating_sub(2 * inset)),
            usize::from(height.saturating_sub(2 * vertical)),
        );
    }

    /// Backend MCP snapshot (`GET /api/mcp`) projected into the right pane.
    pub fn apply_mcp(&mut self, value: &Value) -> Result<(), String> {
        self.status.apply_mcp(value)?;
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        Ok(())
    }

    /// SIDE-09: seed the MCP sidebar disclosure from the persisted plugin store
    /// before the first [`Self::apply_mcp`], so a persisted collapse is not
    /// clobbered by the first-ack default (`native_view_status.rs`
    /// `set_mcp_sidebar_open`). `None` keeps the upstream `open: true` default.
    pub fn set_mcp_sidebar_open(&mut self, open: Option<bool>) {
        self.status.set_mcp_sidebar_open(open);
    }

    /// SIDE-09: current MCP sidebar disclosure. The mouse toggle handler reads
    /// this to persist the exact upstream `{ open: bool }` value after a real
    /// toggle, mirroring `mcp.tsx:29-31` `updateView((draft) => { draft.open =
    /// !draft.open })`.
    #[must_use]
    pub fn mcp_sidebar_open(&self) -> bool {
        self.status.mcp_sidebar_open()
    }

    pub fn apply_todos(&mut self, value: &Value) -> Result<(), String> {
        let result = self.status.apply_todos(value);
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        result
    }

    pub fn set_todos_error(&mut self, reason: &str) {
        self.status.set_todos_error(reason);
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
    }

    pub fn mcp_sidebar_toggle_action(&mut self, x: u16, y: u16) -> bool {
        if self.presentation().sidebar_offset.is_none() || self.dialogs.intercepts_input() || self.command_palette_open() { return false; }
        let Some((left, top, width)) = self.mcp_toggle_hit else { return false; };
        if x < left || x >= left.saturating_add(width) || y != top { return false; }
        if !self.status.toggle_mcp_sidebar() { return false; }
        self.mcp_hit.clear(); self.mcp_toggle_hit = None; self.onboarding_dismiss_hit = None; true
    }

    /// SIDE-12: the getting-started `✕` (`footer.tsx:44-49`, the `onMouseUp`
    /// dismiss). Hit-tests the published dismiss row and, on a real press,
    /// marks the onboarding fact dismissed. Returns `true` only when a showing
    /// box was actually dismissed, so the caller persists the upstream
    /// `getting-started` key exactly once per real press and never for a stale
    /// or hidden box.
    pub fn onboarding_dismiss_action(&mut self, x: u16, y: u16) -> bool {
        if self.presentation().sidebar_offset.is_none() || self.dialogs.intercepts_input() || self.command_palette_open() { return false; }
        let Some((left, top, width)) = self.onboarding_dismiss_hit else { return false; };
        if x < left || x >= left.saturating_add(width) || y != top { return false; }
        let dismissed = self.status.dismiss_onboarding();
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        dismissed
    }

    /// SIDE-14: pinned footer hover routing (`footer.tsx:98-109`
    /// `onMouseOver`/`onMouseOut` on the `sidebar.footer.location` box).
    /// Returns `true` when the hover fact changed, so the caller repaints only
    /// on a real transition. A pointer outside the published footer row clears
    /// the hover; a pointer over it sets it.
    pub fn set_footer_hover(&mut self, x: u16, y: u16) -> bool {
        let hovered = self.presentation().sidebar_offset.is_some()
            && !self.dialogs.intercepts_input()
            && !self.command_palette_open()
            && self.footer_hit.is_some_and(|(left, top, width)| {
                x >= left && x < left.saturating_add(width) && y == top
            });
        if self.status.footer_hovered() == hovered {
            return false;
        }
        self.status.set_footer_hovered(hovered);
        true
    }

    /// SIDE-14: a pointer press on the pinned footer location row opens the
    /// working-directory menu (`footer.tsx:98-109` `onMouseUp` ->
    /// `working-directory-actions.tsx:16-58`). `selection_active` mirrors
    /// upstream `openMenu`'s `renderer.getSelection()?.getSelectedText()`
    /// early-return: a click while text is selected must not open the menu.
    /// Returns `true` only when the menu actually opened, so the caller
    /// repaints once per real open and never for a click on a stale or hidden
    /// footer.
    pub fn footer_click(&mut self, x: u16, y: u16, selection_active: bool) -> bool {
        if self.presentation().sidebar_offset.is_none()
            || self.dialogs.intercepts_input()
            || self.command_palette_open()
        {
            return false;
        }
        let Some((left, top, width)) = self.footer_hit else {
            return false;
        };
        if x < left || x >= left.saturating_add(width) || y != top {
            return false;
        }
        // DIALOG-14: the live `DialogWorkspaces` route now exists, so the
        // footer menu offers `Workspaces` (`can_move = true`,
        // `working-directory-actions.tsx:16-58`).
        self.open_working_directory_menu(selection_active, true).is_ok()
    }

    /// SIDE-14: the pinned footer's working-directory menu
    /// (`working-directory-actions.tsx:16-58`). `None` while a text selection
    /// is active or when the directory is unknown. `Workspaces` is offered only
    /// when the caller can move the session.
    #[must_use]
    pub fn footer_menu(
        &self,
        selection_active: bool,
        can_move: bool,
    ) -> Option<Vec<crate::native_view_status::native_sidebar::FooterMenuItem>> {
        self.status.footer_menu(selection_active, can_move)
    }

    /// SIDE-14: the confirmed working directory the pinned footer shows.
    #[must_use]
    pub fn footer_directory(&self) -> Option<&str> {
        self.status.footer_directory()
    }

    /// SIDE-14: open the live `DialogSelect` working-directory menu
    /// (`working-directory-actions.tsx:20-56`, `dialog.replace(<DialogSelect
    /// title="Working directory" ...>)`). A local select list, not a backend
    /// decision: Enter is handled by the caller reading
    /// [`Self::working_directory_choice`] and Esc closes through
    /// [`DialogView::close`]. Refuses while a dialog is already open.
    pub fn open_working_directory_menu(
        &mut self,
        selection_active: bool,
        can_move: bool,
    ) -> Result<(), crate::native_view_dialogs::DialogError> {
        let items = self
            .status
            .footer_menu(selection_active, can_move)
            .ok_or(crate::native_view_dialogs::DialogError::NoChoices)?;
        let choices: Vec<String> = items.iter().map(|item| item.title.to_owned()).collect();
        self.dialogs
            .open_request(crate::native_view_dialogs::DialogRequest {
                id: "working-directory".to_owned(),
                session_id: String::new(),
                kind: crate::native_view_dialogs::DialogKind::Select,
                title: crate::native_view_status::native_sidebar::FOOTER_MENU_TITLE.to_owned(),
                choices,
                message: None,
                disabled: Vec::new(),
                error: None,
                description: None,
            })
    }

    /// SIDE-14: the focused working-directory menu action, or `None` when the
    /// menu is not open. Maps the focused row title back to its
    /// [`crate::native_view_status::native_sidebar::FooterAction`].
    #[must_use]
    pub fn working_directory_choice(
        &self,
    ) -> Option<crate::native_view_status::native_sidebar::FooterAction> {
        if self.dialogs.open_kind() != Some(crate::native_view_dialogs::DialogKind::Select) {
            return None;
        }
        let title = self.dialogs.focused_choice()?;
        [
            crate::native_view_status::native_sidebar::FooterAction::CopyPath,
            crate::native_view_status::native_sidebar::FooterAction::OpenFolder,
            crate::native_view_status::native_sidebar::FooterAction::Workspaces,
        ]
        .into_iter()
        .find(|action| action.title() == title)
    }

    pub fn mcp_sidebar_action(&self, x: u16, y: u16) -> Option<(String, bool)> {
        if self.presentation().sidebar_offset.is_none()
            || self.dialogs.intercepts_input()
            || self.command_palette_open()
        {
            return None;
        }
        self.mcp_hit
            .iter()
            .find(|(_, _, left, top, width)| {
                x >= *left && x < left.saturating_add(*width) && y == *top
            })
            .filter(|(name, included, _, _, _)| self.status.mcp_included(name) == Some(*included))
            .map(|(name, included, _, _, _)| (name.clone(), *included))
    }

    /// SIDE-08: open the `DialogMcp` server list (`component/dialog-mcp.tsx`)
    /// with `name` focused. Every server is listed in name order
    /// (`dialog-mcp.tsx:53-58`) carrying the exact upstream status footer
    /// word; when `details` is set (a click on a *failed* server,
    /// `sidebar/mcp.tsx:57` `details={status === "failed"}`) that server's
    /// error text becomes the dialog body.
    pub fn mcp_dialog_open(
        &mut self,
        name: &str,
        details: bool,
    ) -> Result<(), crate::native_view_dialogs::DialogError> {
        let mut servers: Vec<(String, String)> = self
            .status
            .mcp_entries()
            .iter()
            .map(|entry| (entry.name.clone(), entry.status.footer_word().to_owned()))
            .collect();
        servers.sort_by(|a, b| a.0.cmp(&b.0));
        let focused = servers.iter().position(|(server, _)| server == name);
        let detail_text = if details {
            self.status
                .mcp_entries()
                .iter()
                .find(|entry| entry.name == name)
                .and_then(|entry| entry.status.error_text())
                .map(str::to_owned)
        } else {
            None
        };
        self.dialogs.open_mcp(&servers, focused, detail_text)
    }

    /// SIDE-08: the focused MCP server's toggle identity `(name, included)`,
    /// or `None` when the MCP dialog is closed or the focused server has no
    /// toggle authority. The caller performs the same `PUT
    /// /api/sessions/{id}/mcp/{name}` the sidebar row toggle uses.
    #[must_use]
    pub fn mcp_dialog_toggle(&self) -> Option<(String, bool)> {
        if self.dialogs.open_kind() != Some(crate::native_view_dialogs::DialogKind::Mcp) {
            return None;
        }
        let name = self.dialogs.focused_choice()?;
        let included = self.status.mcp_included(name)?;
        Some((name.to_owned(), included))
    }

    /// DIALOG-15: the focused MCP server's Enter outcome
    /// (`dialog-mcp.tsx:94-108` `select`): an auth-gated server opens the
    /// integration flow, a failed one shows its error details, everything
    /// else is inert. Routes through the tested [`mcp_enter`] by projecting
    /// the live status onto its model. The live `McpStatus` carries no
    /// `integrationID`, so `needs_auth` is treated as integration-gated
    /// (upstream's `needs_auth && integrationID` branch); the missing
    /// sign-in producer is recorded separately.
    ///
    /// [`mcp_enter`]: crate::native_palette::pickers::mcp_enter
    #[must_use]
    pub fn mcp_dialog_enter(
        &self,
    ) -> Option<(String, crate::native_palette::pickers::McpEnter)> {
        use crate::native_palette::pickers::{mcp_enter, McpEnter, McpStatus as PickerStatus};
        use crate::native_view_status::McpStatus;
        if self.dialogs.open_kind() != Some(crate::native_view_dialogs::DialogKind::Mcp) {
            return None;
        }
        let name = self.dialogs.focused_choice()?.to_owned();
        let projected = match self
            .status
            .mcp_entries()
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| &entry.status)
        {
            Some(McpStatus::NeedsAuth) => PickerStatus::NeedsAuth {
                error: String::new(),
                integration: Some(String::new()),
            },
            Some(McpStatus::Failed { error }) => PickerStatus::Failed {
                error: error.clone(),
            },
            Some(McpStatus::NeedsClientRegistration { error }) => PickerStatus::Failed {
                error: error.clone(),
            },
            Some(McpStatus::Connected) => PickerStatus::Connected,
            Some(McpStatus::Pending) => PickerStatus::Pending,
            Some(McpStatus::Disabled) | None => PickerStatus::Disabled,
        };
        let enter: McpEnter = mcp_enter(&projected);
        Some((name, enter))
    }

    /// SIDE-08: whether the named MCP server's status is `failed`, which is
    /// what makes a sidebar row click open the dialog in details mode
    /// (`sidebar/mcp.tsx:57` `details={item.status.status === "failed"}`).
    #[must_use]
    pub fn mcp_server_failed(&self, name: &str) -> bool {
        self.status
            .mcp_entries()
            .iter()
            .find(|entry| entry.name == name)
            .is_some_and(|entry| entry.status.error_text().is_some())
    }

    pub fn scroll_sidebar_at(&mut self, x: u16, y: u16, lines: isize) -> bool {
        let presentation = self.presentation();
        let Some(left) = presentation.sidebar_offset else {
            return false;
        };
        let Some(content_y) = y.checked_sub(self.tab_reservation.y_offset()) else {
            return false;
        };
        if x < left
            || x >= left.saturating_add(presentation.sidebar_width)
            || usize::from(content_y) >= self.render_height().saturating_sub(1)
            || self.sidebar_content_height == 0
            || self.dialogs.intercepts_input()
            || self.command_palette_open()
        {
            return false;
        }
        self.status
            .scroll_sidebar(lines, self.sidebar_content_height);
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        self.footer_hit = None;
        true
    }

    // ---------- page action intents (pure state; HTTP stays outside) ----

    // ---------- CP-38: live image preview strip (prompt/index.tsx:399, 1699-1766) ----------

    /// Gate the strip on `session.image_preview` (`routes/session/index.tsx:2663`,
    /// default true per the brief's upstream citation).
    pub fn set_image_preview_enabled(&mut self, enabled: bool) {
        self.image_preview_enabled = enabled;
        if !enabled {
            self.preview_strip_painted = None;
        }
    }

    /// CP-38: track image attachments discovered on the live paste path,
    /// bounded so a hostile paste cannot grow the strip unbounded. Overflow
    /// beyond the model's visible cap paints the `+N more` cell.
    pub fn push_preview_items(
        &mut self,
        items: impl IntoIterator<Item = crate::native_paste::PreviewItem>,
    ) {
        const MAX_PREVIEW_ITEMS: usize = 32;
        for item in items {
            if self.preview_items.len() >= MAX_PREVIEW_ITEMS {
                break;
            }
            self.preview_items.push(item);
        }
    }

    /// CP-38: drop every tracked preview cell (draft cleared / prompt sent).
    pub fn clear_preview_items(&mut self) {
        self.preview_items.clear();
        self.preview_strip_painted = None;
    }

    /// Strip geometry from the done model; `None` while gated off or empty.
    fn preview_geometry(&self) -> Option<crate::native_paste::AttachmentPreview> {
        if !self.image_preview_enabled || self.preview_items.is_empty() {
            return None;
        }
        Some(crate::native_paste::image_preview(
            self.layout.rows,
            self.preview_items.len(),
        ))
    }

    /// Images for the preview dialog, one per tracked cell.
    #[must_use]
    pub fn preview_images(&self) -> Vec<crate::native_image_preview::PreviewImage> {
        self.preview_items
            .iter()
            .map(|item| crate::native_image_preview::PreviewImage::new(item.uri.clone()))
            .collect()
    }

    /// MEDIA-001: the tracked composer attachments as prompt files, so the
    /// live strip consumes the shared `image_attachments` gallery model instead
    /// of re-deriving cell labels. Single tracked `uri` plus a synthesized
    /// display name; no decoded payload is claimed. The `[Image N]` mention is
    /// assigned in [`Self::gallery_images`] *after* the helper's filter, so a
    /// filtered-out non-image never leaves a gap in the painted numbering.
    #[must_use]
    fn prompt_files(&self) -> Vec<crate::native_image_preview::PromptFile> {
        self.preview_items
            .iter()
            .enumerate()
            .map(|(index, item)| crate::native_image_preview::PromptFile {
                uri: item.uri.clone(),
                name: Some(format!("image-{index}")),
                description: None,
                mention: None,
            })
            .collect()
    }

    /// MEDIA-001 live gallery: the tracked attachments filtered/deduped by the
    /// shared `image_attachments` helper (`prompt/index.tsx:397`). Its length is
    /// the strip's real cell count; each `mention` is the painted name label,
    /// numbered `[Image N]` over the surviving cells only.
    #[must_use]
    pub fn gallery_images(&self) -> Vec<crate::native_image_preview::PreviewImage> {
        crate::native_image_preview::image_attachments(&self.prompt_files())
            .into_iter()
            .enumerate()
            .map(|(index, mut image)| {
                image.mention = Some(format!("[Image {}]", index + 1));
                image
            })
            .collect()
    }

    /// Click resolution for the strip or its overflow indicator
    /// (`native_paste::preview_click_index`): `(initial index, images)`.
    /// Overflow clicks land on the first hidden image (index 3).
    #[must_use]
    pub fn preview_click_target(
        &self,
    ) -> Option<(i64, Vec<crate::native_image_preview::PreviewImage>)> {
        let model = self.preview_geometry()?;
        let initial = crate::native_paste::preview_click_index(&self.preview_items, model.overflow)?;
        Some((initial as i64, self.preview_images()))
    }

    /// Click resolution for a pointer at `offset` cells from the strip's left
    /// edge (`prompt/index.tsx:1712-1766`): the clicked visible cell opens
    /// that image; the overflow cell opens the first hidden image. `None` when
    /// the click lands on a gap or past every cell.
    #[must_use]
    pub fn preview_click_target_at(
        &self,
        offset: u16,
    ) -> Option<(i64, Vec<crate::native_image_preview::PreviewImage>)> {
        let model = self.preview_geometry()?;
        let initial = crate::native_paste::preview_click_index_at(
            &self.preview_items,
            model.overflow,
            offset,
            model.width,
        )?;
        Some((initial as i64, self.preview_images()))
    }

    /// Open the image-preview page for the tracked cells. `false` with no
    /// tracked images (`component/prompt/index.tsx:403-406` no-op).
    pub fn open_image_preview_page(&mut self) -> bool {
        // The live loop has not negotiated a terminal image protocol yet; the
        // dialog still opens with the record (`ImageProtocol::None` renders
        // the caption/error path instead of pixels).
        let Some((initial, images)) = self.preview_click_target() else {
            return false;
        };
        self.pages.open_image_preview(
            images,
            initial,
            crate::native_image_preview::ImageProtocol::None,
        )
    }

    /// Open the image-preview page for the image at the clicked strip cell
    /// (`prompt/index.tsx:1712-1766`). `false` when the click misses every
    /// cell or nothing is tracked.
    pub fn open_image_preview_page_at(&mut self, offset: u16) -> bool {
        let Some((initial, images)) = self.preview_click_target_at(offset) else {
            return false;
        };
        self.pages.open_image_preview(
            images,
            initial,
            crate::native_image_preview::ImageProtocol::None,
        )
    }

    /// Painted strip hit rect `(left, top, width, height)` in screen cells,
    /// derived from the composer frame so scroll/tab shifts stay truthful.
    #[must_use]
    pub fn preview_strip_hit(&self, draft: &str) -> Option<(u16, u16, u16, u16)> {
        let count = self.preview_strip_painted?;
        let (left, top, width, _) = self.composer_region(draft)?;
        // The strip rows are composed by the same `padded_inset` container
        // pass as the composer, so the painted strip's first cell is exactly
        // the composer region's left edge. Adding a second fixed two-cell
        // gutter here would desync the click rectangle below the 44-column
        // boundary (and already missed the painted row at wide widths).
        Some((left, top.saturating_sub(count), width, count))
    }

    /// CP-38 strip rows: one framed cell per visible preview (failed decodes
    /// keep the upstream `No preview` error cell), a `+N` overflow cell, plus
    /// the model's trailing padding row. Empty when gated off or untracked.
    fn preview_strip_block(&self) -> Vec<String> {
        let Some(model) = self.preview_geometry() else {
            return Vec::new();
        };
        // MEDIA-001: the live strip consumes the shared `image_attachments`
        // gallery model (`prompt/index.tsx:397`) instead of re-deriving cell
        // labels inline. Each image's `mention` is the painted cell name; a
        // failed decode still keeps the upstream `No preview` error cell.
        let gallery = self.gallery_images();
        let cells = crate::native_paste::visible_previews(&self.preview_items);
        let width = usize::from(model.width).max(6);
        let inner = width - 2;
        let height = usize::from(model.height).max(3);
        let mut strip: Vec<String> = Vec::with_capacity(usize::from(model.container_height));
        for row in 0..height {
            let mut line = String::new();
            for (index, preview) in cells.iter().enumerate() {
                if index > 0 {
                    line.push(' ');
                }
                if row == 0 {
                    line.push_str(&format!("▛{}▜", "▀".repeat(inner)));
                } else if row == height - 1 {
                    line.push_str(&format!("▙{}▟", "▄".repeat(inner)));
                } else if row == 1 {
                    let label = if preview.failed {
                        "No preview".to_owned()
                    } else {
                        // MEDIA-001: the cell's name comes from the shared
                        // gallery model entry for this tracked uri; a tracked
                        // uri the helper filtered out (non-image) keeps the
                        // positional label so the strip never regresses.
                        gallery
                            .iter()
                            .find(|image| image.uri == preview.uri)
                            .and_then(|image| image.mention.clone())
                            .unwrap_or_else(|| format!("[Image {}]", index + 1))
                    };
                    let label: String = label.chars().take(inner).collect();
                    let pad = inner - label.chars().count();
                    line.push_str(&format!(
                        "▌{}{}{}▐",
                        " ".repeat(pad / 2),
                        label,
                        " ".repeat(pad - pad / 2)
                    ));
                } else {
                    line.push_str(&format!("▌{}▐", " ".repeat(inner)));
                }
            }
            if model.overflow {
                let hidden = self.preview_items.len() - cells.len();
                if !line.is_empty() {
                    line.push(' ');
                }
                // Upstream overflow cell: fixed `width={8}`, `+{n} more`
                // centered (`prompt/index.tsx:1744-1766`).
                if row == 1 {
                    let label = format!("+{hidden} more");
                    let label: String = label.chars().take(8).collect();
                    let pad = 8usize.saturating_sub(label.chars().count());
                    line.push_str(&format!(
                        "{}{}{}",
                        " ".repeat(pad / 2),
                        label,
                        " ".repeat(pad - pad / 2)
                    ));
                } else {
                    line.push_str(&" ".repeat(8));
                }
            }
            strip.push(line);
        }
        // The model's `container_height` is `height + 1`: one padding row.
        strip.push(String::new());
        strip
    }

    pub fn open_page(&mut self, page: Page) {
        self.pages.open(page);
        self.clear_chat_hover();
    }

    pub fn close_page(&mut self) {
        self.pages.close();
        self.clear_chat_hover();
    }

    /// Load the session graph and switch to the read-only graph page
    /// (`Page::Graph`). The trigger is the Subagents dock's `g`, because
    /// upstream has no graph route: the diagram is inline content there, so a
    /// slash command would be invented.
    pub fn open_graph(&mut self, graph: crate::native_graph::GraphView) {
        self.pages.open_graph(graph);
    }

    /// Cursor navigation inside the loaded graph; `false` when none is loaded.
    pub fn graph_navigate(&mut self, direction: crate::native_graph::NavDir) -> bool {
        self.pages.graph_navigate(direction)
    }

    pub fn page(&self) -> Page {
        self.pages.page()
    }

    pub fn page_next(&mut self) {
        self.pages.next();
    }

    /// The loaded graph surface, if any (hit testing + tests).
    #[must_use]
    pub fn graph(&self) -> Option<&crate::native_graph::GraphPanel> {
        self.pages.graph()
    }

    pub fn page_prev(&mut self) {
        self.pages.prev();
    }
    pub fn page_selected(&self) -> Option<&PageRow> {
        self.pages.selected()
    }

    pub fn theme_dialog(&self) -> Vec<String> {
        if self.pages.page() != Page::Theme {
            return Vec::new();
        }
        let geometry = self.modal_presentation();
        // Same full-viewport-frame budget as the painted theme dialog in
        // `render_content` (which uses `modal_content_height().min(16)`).
        let height = self.modal_content_height().min(16);
        let mut rows = self
            .pages
            .render(usize::from(geometry.content_width), height);
        if let Some(title) = rows.first_mut() {
            *title = "Themes".into();
        }
        if let Some(search) = rows.get_mut(1) {
            *search = format!("Search: {}", self.pages.query());
        }
        rows
    }

    /// Confirmation handler: open the selected (enabled) page row, close on
    /// `Chat`. Disabled rows stay closed — their `detail` already states the
    /// explicit unsupported/unavailable reason.
    pub fn open_selected(&mut self) {
        let id = self
            .pages
            .selected()
            .map(|row| (row.id.clone(), row.enabled));
        match id {
            Some((_, false)) => {}
            Some((row_id, true)) => match row_id.as_str() {
                "chat" => self.pages.close(),
                // NOTE: no "sessions" arm — the real `Page::Sessions` is
                // opened by the `/sessions` command, which also loads its
                // authenticated rows (open first, then load: rows bind to
                // the page current at load time). No fake route (e.g. via
                // Chat) exists and the index carries no dead session row.
                "status" => self.pages.open(Page::Status),
                "mcp" => self.pages.open(Page::Mcp),
                "models" => self.pages.open(Page::Models),
                "providers" => self.pages.open(Page::Providers),
                "workspaces" => self.pages.open(Page::Workspaces),
                "agents" => self.pages.open(Page::Agents),
                "theme" => self.pages.open(Page::Theme),
                "diff" => self.pages.open(Page::Diff),
                "context" => self.pages.open(Page::Context),
                "commands" => self.open_commands_page(),
                "help" => {
                    // Help page rows come from the approved keymap adapter
                    // with the ACTIVE submit mode; keys not wired in this
                    // native loop are marked disabled with the honest reason
                    // (no unsupported key is advertised as actionable).
                    self.pages.open(Page::Help);
                    let mut rows = crate::native_view_pages::help_rows_for_submit_mode(
                        self.submit_with_ctrl_j,
                    );
                    for row in &mut rows {
                        if matches!(row.id.as_str(), "key-context" | "key-help") {
                            row.enabled = false;
                            row.detail = "not wired in the native loop".to_owned();
                        }
                    }
                    self.pages.set_rows(rows);
                }
                _ => {}
            },
            None => self.pages.close(),
        }
    }

    /// Page confirmation (Enter on an open page) — the SINGLE production
    /// confirm path. Pure page state only: the composer draft is passed in
    /// deliberately so the one place a confirm could ever touch it can be
    /// asserted byte-identical afterwards. No confirm path may clear the
    /// draft; only an accepted turn does.
    pub fn confirm_page(&mut self, composer: &mut String) {
        let before = composer.clone();
        self.open_selected();
        debug_assert_eq!(
            *composer, before,
            "page confirm must never mutate the composer draft"
        );
    }

    /// Build the real intent for the selected row of the open page. For a
    /// caller-fed backend page (`Page::Sessions` with authenticated rows)
    /// this becomes a pending [`PageAction::Request`] the caller must run
    /// through its own guarded bind transaction and resolve with a real
    /// backend verdict — never a pretend ACK.
    pub fn activate_open_page(&mut self) -> crate::native_view_pages::PageAction {
        self.pages.activate()
    }

    /// Apply a real backend verdict to the pending page request. `Ack::Ok`
    /// (only after an actual bind success) returns the request for the
    /// caller to apply and reload rows with `set_page_rows`; `Ack::Rejected`
    /// retains rows/selection, records the bounded reason as the visible
    /// page error and returns [`PageAction::Unsupported`].
    pub fn resolve_page_ack(
        &mut self,
        ack: crate::native_view_pages::Ack,
    ) -> Option<crate::native_view_pages::PageAction> {
        self.pages.resolve_pending(ack)
    }

    // ---------- page query (typed filter / command buffer) ----------

    /// Current bounded page query: the Sessions filter, or the typed
    /// command buffer while the Commands page owns focus. A facade-owned
    /// buffer living in `PageState` — never the composer draft, never a
    /// per-session stored draft.
    pub fn page_query(&self) -> &str {
        self.pages.query()
    }

    /// Append one character to the page query. The buffer is bounded to
    /// [`MAX_PAGE_QUERY_CHARS`] characters AND the pages module's byte
    /// cap, so the applied query is always byte-identical to what was
    /// typed (the part module never has to re-clip). Returns `false` when
    /// the bound refuses the character; the query is then left intact.
    pub fn page_query_push(&mut self, character: char) -> bool {
        let query = self.pages.query();
        if query.chars().count() + 1 > MAX_PAGE_QUERY_CHARS
            || query.len() + character.len_utf8() > crate::native_view_pages::MAX_QUERY_BYTES
        {
            return false;
        }
        let mut text = query.to_owned();
        text.push(character);
        self.pages.search(&text);
        true
    }

    /// Remove the last character from the page query. Returns `false`
    /// when the buffer is already empty; the selection is only re-clamped
    /// onto the rows the new filter makes visible.
    pub fn page_query_backspace(&mut self) -> bool {
        let mut text = self.pages.query().to_owned();
        if text.pop().is_none() {
            return false;
        }
        self.pages.search(&text);
        true
    }

    /// Open the Commands page with its static route rows bound to the
    /// current page (open FIRST, then load: rows bind at load time — the
    /// same ordering as `/sessions`). The SINGLE production open path:
    /// the `/commands` route, the Ctrl-K command input and the index row
    /// all route through here, so the page is never reachable without its
    /// rows.
    pub fn open_commands_page(&mut self) {
        self.pages.open(Page::Commands);
        self.pages
            .set_rows(crate::native_view_pages::command_rows());
    }

    /// Command-mode dispatch on the open Commands page. The typed query
    /// IS the command buffer: independent of, and never touching, the
    /// composer draft. An exact recognized local route typed in the
    /// buffer wins; otherwise the selected (filtered) row's static route;
    /// `None` when neither resolves — the caller reports an honest
    /// unknown-command and no route is ever fabricated.
    pub fn dispatch_command(&mut self) -> Option<&'static str> {
        let typed = self.pages.query().trim().to_owned();
        if let Some(page) = Page::from_route(&typed) {
            return page.route();
        }
        match self.pages.activate() {
            crate::native_view_pages::PageAction::Route(route) => Some(route),
            _ => None,
        }
    }

    // ---------- chat scroll intents ----------

    pub fn scroll_up(&mut self, lines: usize) {
        self.chat.scroll_up(lines);
        self.invalidate_chat_hover();
    }

    pub fn scroll_down(&mut self, lines: usize) {
        self.chat.scroll_down(lines);
        self.invalidate_chat_hover();
    }

    /// Tail-relative chat viewport state owned by the active client tab.
    #[must_use]
    pub fn chat_scroll_offset(&self) -> usize {
        self.chat.scroll_offset()
    }

    /// Restore a previously accepted tab viewport without changing the
    /// pagination policy.
    pub fn set_chat_scroll_offset(&mut self, rows: usize) {
        self.chat.set_scroll(rows);
        self.invalidate_chat_hover();
    }

    /// TOOL-002: replace the bounded pending-permission tool-call id set
    /// polled from the backend. The chat render joins it against
    /// `ChatPart::ToolState { id }` and paints the matching row
    /// `ChatRowClass::ToolPermission` (`routes/session/index.tsx:2793-2799`
    /// + `:2837-2847`).
    pub fn set_pending_permission_calls(&mut self, calls: &[String]) {
        self.chat.set_pending_permission_calls(calls);
    }

    /// MSG-002: publish the resolved session transcript settings to the live
    /// chat renderer.
    pub fn set_transcript_options(
        &mut self,
        verbosity: crate::native_message_rows::Verbosity,
        grouping: crate::native_message_rows::Grouping,
        thinking: crate::native_message_rows::ThinkingMode,
    ) {
        self.chat.set_transcript_options(verbosity, grouping, thinking);
    }

    /// MSG-002: publish the active session id so the live render keys group
    /// disclosure per session.
    pub fn set_active_session_id(&mut self, id: &str) {
        self.chat.set_active_session_id(id);
    }

    pub fn chat_at_scroll_ceiling(&self) -> bool {
        self.chat.at_scroll_ceiling()
    }

    pub fn chat_at_tail(&self) -> bool {
        self.chat.at_tail()
    }

    pub fn follow_tail(&mut self) {
        self.chat.follow_tail();
        self.invalidate_chat_hover();
    }

    // ---------- session picker intents ----------

    /// Move the highlight only. The active session never changes here;
    /// [`session_confirm`] applies a backend-ACKed switch.
    pub fn session_next(&mut self) -> Option<String> {
        self.sessions.select_next()
    }

    pub fn session_prev(&mut self) -> Option<String> {
        self.sessions.select_prev()
    }

    /// Backend ACK applied: the highlighted session is now active.
    pub fn session_confirm(&mut self, id: &str) {
        self.sessions.acknowledge_active(id);
    }

    // ---------- permission reply retry correlation (facade-owned) ----------

    /// Correlated acknowledgement: the real `DialogView::ack` plus the
    /// retry-await flag in the same production call the dispatch uses.
    /// Records the flag ONLY on the actual [`AckOutcome::Rejected`] outcome
    /// (dialog reopened after a failed or non-accepting ACK) — never
    /// merely because the intent kind was `DecisionIntent::Reject`: a
    /// successful user deny answered with an empty `204` legitimately
    /// closes ([`AckOutcome::Closed`], flag cleared) and is never retried.
    /// A stale attempt or mismatched identity is refused by the module
    /// with no state change; this wrapper then preserves the flag and
    /// focus untouched.
    pub fn ack_permission_reply(
        &mut self,
        ack: crate::native_view_dialogs::DialogAck,
    ) -> Result<crate::native_view_dialogs::AckOutcome, crate::native_view_dialogs::DialogError>
    {
        let attempt = ack.attempt;
        let outcome = self.dialogs.ack(ack)?;
        match outcome {
            crate::native_view_dialogs::AckOutcome::Closed => {
                self.permission_retry_attempt = None;
            }
            crate::native_view_dialogs::AckOutcome::Rejected => {
                self.permission_retry_attempt = Some(attempt);
            }
        }
        Ok(outcome)
    }

    /// True while an open decision awaits an EXPLICIT user retry after a
    /// non-accepted acknowledgement. Never true for an unsubmitted dialog
    /// (nothing was dispatched) and never after a legitimate resolution.
    pub fn permission_retry_open(&self) -> bool {
        self.permission_retry_attempt.is_some()
    }

    /// Clear the retry-await flag. Only reachable after a legitimate
    /// resolution: an empty-`204` ack (`AckOutcome::Closed`) or a fresh
    /// prompt opening a new decision cycle (the flag survives only while
    /// its own dialog stays open — an open dialog blocks every close path
    /// except those explicit resolutions).
    pub fn permission_retry_clear(&mut self) {
        self.permission_retry_attempt = None;
    }

    /// Empty-GET poll resolution: an open dialog closes ONLY when it has
    /// no dispatched reply awaiting explicit retry (an unsubmitted dialog
    /// whose backend request was resolved elsewhere — the legitimate
    /// authenticated-GET resolution). Returns true only when this call
    /// actually closed the dialog; never closes a reopened (rejected-ACK)
    /// decision and no-ops when nothing is open.
    pub fn permission_backend_resolved_close(&mut self) -> bool {
        if self.permission_retry_attempt.is_some() || !self.dialogs.is_open() {
            return false;
        }
        self.dialogs.close();
        true
    }

    // ---------- two-phase session bind (draft transaction) ----------

    /// One transactional commit for a backend-ACKed session bind. Pure (the
    /// caller has already performed the authenticated fetches); all-or-nothing:
    ///
    /// 0. the fresh listing must contain the target as an actual row —
    ///    validated BEFORE the first mutation, so a listing that cannot
    ///    prove membership refuses with zero state change;
    /// 0b. the target must parse as a canonical session id (the same
    ///     contracts parser the authenticated listing fetch uses);
    /// 0c. the accepted fresh listing must fit the row bound — at or below
    ///     it the post-refresh effective rows provably still contain the
    ///     target, so the active acknowledgement can never silently no-op;
    /// 1. a fetch error refuses with **zero** mutation (rows, draft store,
    ///    active marker, status and transcript are untouched);
    /// 2. the outgoing session's unsent global draft is saved under its own
    ///    id in the real bounded `SessionView` store — unknown id / oversize
    ///    / capacity refuses the whole switch instead of silently
    ///    discarding (that check-then-write refuses BEFORE any mutation);
    /// 3. the authenticated fresh listing is registered for the current
    ///    active marker; detached drafts (an outgoing session absent from
    ///    the fresh listing) are RETAINED — a refresh never prunes, only an
    ///    explicit user discard may remove a draft;
    /// 4. the target's stored draft is restored into the returned value —
    ///    the store keeps its copy (never cleared here);
    /// 5. only then do the active marker, status session and transcript
    ///    commit. After a successful draft save NOTHING can fail: the
    ///    refresh, restore and acknowledgement are infallible given the
    ///    preflight proofs (0/0b/0c) — a `debug_assert` documents that
    ///    invariant instead of manufacturing an error after the commit.
    pub fn bind_commit(
        &mut self,
        // (target id, history, fresh listing rows, confirmed persisted
        // message_count of the SAME authenticated snapshot). The count is
        // only ever projected from this accepted tuple — never derived
        // from transcript rows or provider deltas.
        fetched: Result<(String, Vec<String>, Vec<SessionRow>, usize), String>,
        global_draft: &str,
        transcript: &mut Vec<String>,
        append: fn(&mut Vec<String>, String),
    ) -> Result<BindCommit, String> {
        let (target, history, fresh_rows, confirmed_count) =
            fetched.map_err(|error| format!("bind refused, state unchanged: {error}"))?;
        // ---------- preflight: every acknowledgement condition is proved
        // BEFORE the first mutation (the outgoing draft save). Afterwards
        // nothing can fail, so no half-committed state can exist.
        // Step 0: target membership proven by THIS authenticated listing
        // before the old-draft save, row registration or any
        // status/transcript change.
        if !fresh_rows.iter().any(|row| row.id == target) {
            return Err(format!(
                "bind refused, state unchanged: target session {target} missing from fresh listing"
            ));
        }
        // Step 0b: the target must be a canonical session id — the SAME
        // contracts parser `parse_session_listing` and the sessions module
        // commit path already use. Canonical UUIDs are sanitize-stable, so
        // the refresh can never alter or empty this id on the way to the
        // acknowledgement.
        if target.parse::<opencode_rk_contracts::SessionId>().is_err() {
            return Err(format!(
                "bind refused, state unchanged: target session {target} is not a canonical session id"
            ));
        }
        // Step 0c: the accepted listing must fit the row bound. Above it
        // the refresh keeps only its first cap entries, so the target (or
        // every row before it) could be truncated away and the active
        // acknowledgement would silently no-op mid-commit. At or below it
        // the post-refresh effective rows provably still contain the
        // target: canonical ids survive sanitize and dedup keeps at least
        // one occurrence.
        if fresh_rows.len() > MAX_BIND_FRESH_ROWS {
            return Err(format!(
                "bind refused, state unchanged: fresh listing too large ({} rows, bound {MAX_BIND_FRESH_ROWS})",
                fresh_rows.len()
            ));
        }
        // Phase A: save the outgoing draft under the old *known* id using the
        // current listing. Nothing above this line mutates; set_draft itself
        // is check-then-write (all-or-nothing).
        if let Some(old) = self.sessions.active_id().map(str::to_owned) {
            let stored = self.sessions.draft(&old);
            let needs_save =
                stored != Some(global_draft) && !(global_draft.is_empty() && stored.is_none());
            if needs_save {
                self.sessions
                    .set_draft(&old, global_draft)
                    .map_err(|error| format!("refusing switch: {error}"))?;
            }
        }
        // Phase B: register the acknowledged membership from the
        // authenticated listing (preflight 0/0b/0c proved it contains the
        // target and that the refresh keeps it). Infallible. Drafts are
        // NOT pruned here: a detached draft (its session absent from the
        // fresh listing) is retained per the existing user contract — a
        // refresh never silently deletes; only an explicit user discard
        // removes a draft.
        let active = self.sessions.active_id().map(str::to_owned);
        // The SAME accepted authenticated listing that proved membership
        // (preflight 0) carries the bound title: `bind_session` builds the
        // `LiveSnapshot` from this exact payload, so row title and
        // snapshot title are the identical authenticated value. Extract it
        // before the rows are consumed by `set_rows`.
        let bound_title = fresh_rows
            .iter()
            .find(|row| row.id == target)
            .map(|row| row.title.clone());
        self.sessions.set_rows(fresh_rows, active);
        // Phase C/D: restore the target draft (store copy retained), then
        // commit the active marker, status and transcript. All infallible:
        // preflight proved canonical id + bounded-listing membership and
        // `set_rows` cannot drop the target, so the acknowledgement cannot
        // no-op — the debug assertion documents the invariant instead of
        // manufacturing an error after the commit.
        let draft = self.sessions.draft(&target).unwrap_or_default().to_owned();
        self.sessions.acknowledge_active(&target);
        debug_assert_eq!(
            self.sessions.active_id(),
            Some(target.as_str()),
            "preflight proved canonical id + bounded membership; ack cannot no-op"
        );
        // Identity + accepted title + confirmed persisted count commit
        // together: all three come from this one successful bind
        // transaction's authenticated snapshot, so the rendered tuple can
        // never be a stale title or count on a new id (a bind whose
        // listing title is unusable keeps the id and confirmed count with
        // no live claim).
        self.status
            .set_session_binding(Some(target.clone()), bound_title, Some(confirmed_count));
        transcript.clear();
        for line in history {
            append(transcript, line);
        }
        Ok(BindCommit {
            session_id: target,
            draft,
        })
    }

    // ---------- render ----------

    /// Compose one bounded frame: the main column (chat/page/dialog), plus
    /// the optional fixed 42-column sidebar only when `cols > 120`. There is
    /// no permanent left all-sessions pane and no permanent right status
    /// pane (upstream `session/index.tsx:255-278`). Returns at most
    /// `layout.rows` lines, ready for the preserved `native_paint` path.
    pub fn render(
        &mut self,
        draft: &str,
        transcript: &[String],
        busy: bool,
        overlay: &[String],
    ) -> Vec<String> {
        self.render_content(draft, transcript, None, busy, overlay, None)
    }

    pub fn render_typed(
        &mut self,
        draft: &str,
        messages: &[crate::native_view_chat::ChatMessage],
        busy: bool,
        overlay: &[String],
    ) -> Vec<String> {
        self.render_content(draft, &[], Some(messages), busy, overlay, None)
    }

    /// Renders a session-route permission prompt in the chat body. The
    /// dialog remains owned by `DialogView`, so keyboard input and broker ACK
    /// correlation are unchanged; this method only changes placement.
    pub fn render_typed_permission(
        &mut self,
        draft: &str,
        messages: &[crate::native_view_chat::ChatMessage],
        busy: bool,
        overlay: &[String],
        permission_rows: &[String],
    ) -> Vec<String> {
        self.render_content(
            draft,
            &[],
            Some(messages),
            busy,
            overlay,
            Some(permission_rows),
        )
    }

    /// Exact styled transcript height for a bounded message batch. Used by
    /// history pagination to preserve a rendered-row anchor across eviction.
    pub fn chat_message_rows(&self, messages: &[crate::native_view_chat::ChatMessage]) -> usize {
        let width = usize::from(self.session_content_width());
        self.chat
            .styled_message_rows(width, messages, &self.box_appearance)
    }

    pub fn chat_rendered_anchor(
        &self,
        entries: &[(String, crate::native_view_chat::ChatMessage)],
    ) -> Option<crate::native_view_chat::RenderedChatAnchor> {
        let width = usize::from(self.session_content_width());
        let ids = entries.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        let messages = entries
            .iter()
            .map(|(_, message)| message.clone())
            .collect::<Vec<_>>();
        self.chat
            .rendered_anchor(width, &messages, &ids, &self.box_appearance)
    }

    pub fn restore_chat_rendered_anchor(
        &mut self,
        entries: &[(String, crate::native_view_chat::ChatMessage)],
        anchor: &crate::native_view_chat::RenderedChatAnchor,
    ) -> bool {
        let width = usize::from(self.session_content_width());
        let ids = entries.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        let messages = entries
            .iter()
            .map(|(_, message)| message.clone())
            .collect::<Vec<_>>();
        let Some(scroll) =
            self.chat
                .scroll_for_anchor(width, &messages, &ids, &self.box_appearance, anchor, 0)
        else {
            return false;
        };
        self.chat.set_scroll(scroll);
        true
    }

    fn render_content(
        &mut self,
        draft: &str,
        transcript: &[String],
        messages: Option<&[crate::native_view_chat::ChatMessage]>,
        busy: bool,
        overlay: &[String],
        permission_rows: Option<&[String]>,
    ) -> Vec<String> {
        // A provider turn owns the footer loader.  Approval/setup overlays
        // retain their existing center loader semantics and must not be
        // relabeled as a conversation spinner.
        // Thinking is a main-pane header status. It must not suppress the
        // composer hit region or move interaction geometry into the footer.
        self.frame_busy = false;
        // CP-22: the bottom-slot resolver reads a live form feed, not a
        // test-only constant. Mirror the modal form overlay into `global_forms`
        // before any slot decision is made for this frame.
        self.sync_global_forms();
        self.rendered_bottom_slot = None;
        self.chat_row_classes.clear();
        self.chat_text_bounds.clear();
        // Rebuilt per render like its sibling vectors above. Without this
        // clear the previous frame's rows leak through the `resize()`
        // truncation below (keeping the OLD prefix, including the tab-shift
        // prepend), so group identity desynchronizes from frame rows on every
        // re-render: hover masks shift by the tab offset and window-clipped
        // cards resurrect stale full-card runs.
        self.chat_row_groups.clear();
        // Same class of staleness for the derived mask: it must describe the
        // frame being rendered (empty when this render early-returns). The
        // pointer itself deliberately persists across renders.
        self.chat_hovered_rows.clear();
        self.chat_markdown_spans.clear();
        self.transcript_scrollbar = None;
        self.sidebar_scrollbar = None;
        // LAY-13: the handle geometry is rebuilt from this frame only; a frame
        // that early-returns must not leave a stale grab band published.
        self.resize_handle_hit = None;
        self.resize_highlight_cell = None;
        self.chat.set_markdown_mode(self.markdown_mode);
        self.chat.set_terminal_width(self.layout.cols);
        self.chat.set_terminal_height(self.layout.rows);
        self.context_usage_hit = None;
        self.live_footer_hit = None;
        self.dock_hit.clear();
        self.ui_regions.clear();
        self.context_usage_styles.clear();
        self.sidebar_span_styles.clear();
        self.modal_underlay_rows.clear();
        let height = self.render_height();
        if self.layout.cols == 0 || height == 0 {
            return Vec::new();
        }
        let presentation = self.presentation();
        let width = presentation.main_width;
        // LAY-02: the session route's own horizontal inset (1 below the
        // 44-column terminal boundary, else 2) applied by every consumer of
        // the session body below. Read it from the single published
        // presentation already computed above — `session_route_inset()`
        // exposes this same value to consumers without a presentation in hand.
        let route_inset = presentation.main_padding;
        // The shown transcript scrollbar reserves the upstream two cells
        // (viewport `paddingRight` 1 + track 1) on top of the route's own
        // 1+1/2+2 inset, so text never runs under the track.
        let inner_width = self.session_content_width();
        let is_chat = matches!(self.pages.page(), Page::Chat | Page::Theme);
        let mut center = if !is_chat {
            let (left, top, panel_width, panel_height) = self.page_panel().unwrap();
            let inset = if panel_width >= 8 { 2 } else { 0 };
            let content_width = panel_width.saturating_sub(2 * inset);
            let vertical = usize::from(panel_height >= 4);
            let content_height = usize::from(panel_height).saturating_sub(2 * vertical);
            let lines = if self.pages.page() == Page::Status {
                self.status.render_styled(content_width as usize, content_height)
            } else if self.pages.page() == Page::Memory {
                self.memory
                    .render(content_width as usize, content_height)
                    .into_iter()
                    .enumerate()
                    .map(|(index, text)| crate::native_ui_style::Line {
                        text,
                        role: if index == 0 {
                            crate::native_ui_style::Role::Heading
                        } else if index == 1 && self.memory.selected().is_some() && self.memory.error().is_none() {
                            crate::native_ui_style::Role::Selected
                        } else {
                            crate::native_ui_style::Role::Item
                        },
                        detail_from: None,
                    })
                    .collect()
            } else if self.pages.page() == Page::Compaction {
                self.compaction
                    .render(content_width as usize, content_height)
                    .into_iter()
                    .enumerate()
                    .map(|(index, text)| crate::native_ui_style::Line {
                        text,
                        role: if index == 0 {
                            crate::native_ui_style::Role::Heading
                        } else {
                            crate::native_ui_style::Role::Item
                        },
                        detail_from: None,
                    })
                    .collect()
            } else if self.pages.page() == Page::Context {
                self.context
                    .render_styled(content_width as usize, content_height)
                    .into_iter()
                    .enumerate()
                    .map(|(index, line)| {
                        let x = left.saturating_add(inset);
                        let y = (usize::from(top) + vertical + index).min(u16::MAX as usize) as u16;
                        for span in &line.styles {
                            self.context_usage_styles.push((
                                x.saturating_add(span.start_cell.min(u16::MAX as usize) as u16),
                                y,
                                span.cells.min(u16::MAX as usize) as u16,
                                span.slot,
                                crate::native_ui_style::ATTR_NONE,
                            ));
                        }
                        crate::native_ui_style::Line {
                            text: line.text,
                            role: if index == 0 {
                                crate::native_ui_style::Role::Heading
                            } else if index == 1 {
                                crate::native_ui_style::Role::Selected
                            } else {
                                crate::native_ui_style::Role::Item
                            },
                            detail_from: None,
                        }
                    })
                    .collect()
            } else {
                self.pages.render_styled(content_width as usize, content_height)
            };
            let mut center = vec![String::new(); height];
            for (index, line) in lines.into_iter().enumerate().take(content_height) {
                let row = usize::from(top) + vertical + index;
                if row >= height {
                    break;
                }
                let x = left + inset;
                center[row] = format!(
                    "{}{}",
                    " ".repeat(usize::from(x)),
                    fit(&line.text, content_width)
                );
                self.ui_regions.push(crate::native_ui_style::Region {
                    x,
                    y: row as u16,
                    width: content_width,
                    role: line.role,
                    detail_from: line.detail_from,
                    modal: false,
                });
            }
            center
        } else if self.session_route {
            let slot = self.session_prompt_slot(permission_rows.is_some());
            // CP-22: publish the resolved slot as the owner of this frame's
            // bottom surface. Exactly one surface owns it (upstream Switch at
            // 1591-1660); the render branches below consume this decision.
            self.rendered_bottom_slot = Some(slot);
            // The live slot authority: only the Permission slot replaces the
            // composer with the inline prompt. An open auxiliary composer/dock
            // (or a child session without forms) wins the slot (upstream Switch
            // at 1591-1660), so a queued permission is not painted over it.
            let has_permission =
                matches!(slot, crate::native_prompt_pane::PromptSlot::Permission);
            // CP-22: Form, LocationMissing and Hidden suppress the editable
            // prompt's metadata/footer rows — they own the bottom slot instead
            // of being painted *under* a second editable prompt. The live form
            // itself stays owned by the modal overlay (no double form band);
            // LocationMissing paints a single replacement band below.
            let editable_prompt = matches!(
                slot,
                crate::native_prompt_pane::PromptSlot::Prompt
                    | crate::native_prompt_pane::PromptSlot::AuxiliaryComposer
            );
            // Form / LocationMissing / Hidden (like Permission) drop the
            // composer from the chat body entirely: the slot owner replaces it.
            let without_prompt = has_permission || !editable_prompt;
            let permission_rows = if has_permission { permission_rows } else { None };
            // Upstream `SessionQuestion` (`permission.tsx:514-523`) renders the
            // permission prompt inline at the conversation bottom with
            // `maxHeight: 15` and REPLACES the composer (index.tsx Switch at
            // 1610-1621: composer.open OR permission — never both). Reserve
            // that bounded inline height BEFORE rendering the chat so the
            // transcript foot is the prompt, not the composer footer, and do
            // NOT append the composer metadata/blank separator when present.
            let permission_height = has_permission.then(|| {
                permission_rows
                    .map(|rows| rows.iter().take(15).count())
                    .unwrap_or(0)
            });
            // Composer auxiliary dock (`routes/session/composer/index.tsx`).
            // Its rows share the body budget with the transcript and the
            // composer, so both renderers below are given the reduced height.
            let dock = if has_permission {
                None
            } else {
                self.dock_block_for(width.saturating_sub(2 * route_inset))
            };
            let queue_rows = if has_permission || !self.dock.queue_visible() {
                Vec::new()
            } else {
                self.queued_prompts
                    .render_rows(width.saturating_sub(2 * route_inset) as usize)
            };
            let queue_height = queue_rows.len();
            // MSG-009: the staged revert card is part of the transcript foot
            // (`index.tsx:2254-2324`), so it shares the body budget with the
            // transcript and the composer, exactly like the dock/queue.
            let revert_rows = if has_permission {
                Vec::new()
            } else {
                self.session_revert
                    .as_ref()
                    .map(|card| card.render_rows(width.saturating_sub(2 * route_inset) as usize))
                    .unwrap_or_default()
            };
            let revert_height = revert_rows.len();
            let dock_height = dock.as_ref().map_or(0, |block| usize::from(block.height()));
            // CP-38: the image preview strip is a composer sibling that takes
            // its rows out of the shared body budget (`prompt/index.tsx:399`,
            // `:1699-1766`), so the composer keeps its position and the
            // transcript viewport shrinks by the strip height.
            let strip = if draft.is_empty() {
                Vec::new()
            } else {
                self.preview_strip_block()
            };
            let strip_height = strip.len();
            let body_height = if let Some(permission_height) = permission_height {
                // The shared shell footer is still a non-prompt sibling.
                height.saturating_sub(1).saturating_sub(permission_height)
            } else {
                self.session_body_height()
                    .saturating_sub(dock_height)
                    .saturating_sub(queue_height)
                    .saturating_sub(revert_height)
                    .saturating_sub(strip_height)
            };
            let mut body = if let Some(messages) = messages {
                let (rows, markdown_spans) = if without_prompt {
                    self.chat.render_styled_without_prompt_with_spans_mode_grouped(inner_width as usize, body_height,
                        &self.workspace, messages, busy, &self.box_appearance, self.markdown_mode)
                } else { self.chat.render_styled_with_spans_mode_grouped(
                    inner_width as usize,
                    body_height,
                    &self.workspace,
                    messages,
                    draft,
                    busy,
                    &self.box_appearance, self.markdown_mode,
                ) };
                self.chat_markdown_spans.extend(markdown_spans);
                self.chat_row_classes
                    .extend(rows.iter().map(|(_, class, _, _)| *class));
                self.chat_text_bounds
                    .extend(rows.iter().map(|(_, _, bounds, _)| {
                        // The bounds address unpadded row cells; shift by the
                        // route inset the container padding adds in front.
                        bounds.map(|(left, width)| (left.saturating_add(route_inset), width))
                    }));
                self.chat_row_groups
                    .extend(rows.iter().map(|(_, _, _, group)| *group));
                rows.into_iter()
                    .map(|(text, _, _, _)| text)
                    .collect::<Vec<_>>()
            } else {
                let rows = if without_prompt {
                    self.chat.render_legacy_without_prompt(inner_width as usize, body_height,
                        &self.workspace, transcript, busy, &self.box_appearance)
                } else { self.chat.render_legacy_styled(
                    inner_width as usize,
                    body_height,
                    &self.workspace,
                    transcript,
                    draft,
                    busy,
                    &self.box_appearance,
                ) };
                self.chat_row_classes.extend(rows.iter().map(|(_, class, _)| *class));
                self.chat_text_bounds.extend(rows.iter().map(|(_, _, bounds)|
                    // Same route-inset shift as the typed path above.
                    bounds.map(|(left, width)| (left.saturating_add(route_inset), width))));
                // Legacy transcript rows carry role-free text only: no message
                // card identity exists, so none can hover.
                self.chat_row_groups
                    .extend(std::iter::repeat_n(
                        crate::native_view_chat::NO_MESSAGE_GROUP,
                        rows.len(),
                    ));
                rows.into_iter().map(|(text, _, _)| text).collect()
            };
            // The upstream scrollbox starts with a spacer, rather than a
            // permanent workspace/header row. The composer stays at its foot.
            if !busy && self.chat_row_classes.first().is_some_and(|class|
                *class == crate::native_view_chat::ChatRowClass::Header) {
                if let Some(header) = body.first_mut() { header.clear(); }
            }
            let prompt = crate::native_view_chat::session_composer_layout(
                usize::from(inner_width), body_height, draft, &self.box_appearance,
                self.layout.cols,
                self.layout.rows,
            );
            let mut body = body;
            if prompt.rail && editable_prompt && !has_permission {
                let row = body.len().saturating_sub(2);
                let inset = if crate::native_prompt_layout::prompt_inset(self.layout.cols) == 1 { " " } else { "  " };
                // In-box `PromptMetadataRow` (`component/prompt/index.tsx:1856`);
                // the live count belongs to the footer slot below it.
                let metadata = self.composer_metadata();
                body[row] = format!("┃{inset}{metadata}");
                if let Some(class) = self.chat_row_classes.get_mut(row) {
                    *class = crate::native_view_chat::ChatRowClass::Metadata;
                }
                if let Some(spans) = self.chat_markdown_spans.get_mut(row) { spans.clear(); }
            }
            // MSG-009: the staged revert card sits at the transcript foot,
            // directly after the reverted rows and above the composer
            // siblings (dock/queue). Inserted first so it lands highest.
            if !revert_rows.is_empty() {
                let insert = body.len().saturating_sub(prompt.height);
                let mut revert_texts = Vec::with_capacity(revert_rows.len());
                let mut revert_classes = Vec::with_capacity(revert_rows.len());
                for (text, class) in revert_rows {
                    revert_texts.push(padded_inset(&text, width, route_inset));
                    revert_classes.push(class);
                }
                self.chat_row_classes
                    .splice(insert..insert, revert_classes);
                self.chat_text_bounds
                    .splice(insert..insert, std::iter::repeat_n(None, revert_texts.len()));
                self.chat_row_groups
                    .splice(insert..insert, std::iter::repeat_n(
                        crate::native_view_chat::NO_MESSAGE_GROUP, revert_texts.len()));
                // `chat_markdown_spans` is only populated by the typed render
                // path, so clamp the splice to its own length like the CP-38
                // strip and footer insertions below.
                let spans_at = insert.min(self.chat_markdown_spans.len());
                self.chat_markdown_spans
                    .splice(spans_at..spans_at, std::iter::repeat_n(Vec::new(), revert_texts.len()));
                body.splice(insert..insert, revert_texts);
            }
            // Dock rows sit in the slot directly above the composer, exactly
            // where the composer started before the dock claimed its rows.
            // Inserting them here (before `padded`) keeps the rail metadata at
            // `len - 2` and the footer at `len`, and keeps the composer rows
            // bottom-anchored.
            if let Some(block) = dock.as_ref() {
                let insert = body.len().saturating_sub(prompt.height);
                // The same container padding the final `padded_inset` pass
                // applies to these spliced rows, so span/hit columns match.
                let dock_padding = route_inset.min(width / 2);
                let x_shift = u32::from(self.tab_reservation.x_offset())
                    .saturating_add(u32::from(dock_padding));
                let y_shift = u32::from(self.tab_reservation.y_offset());
                let mut dock_rows = Vec::with_capacity(block.rows.len());
                for (offset, row) in block.rows.iter().enumerate() {
                    let row_index = insert.saturating_add(offset);
                    for span in &row.spans {
                        let Some(slot) = dock_span_slot(span.style) else { continue; };
                        let cells = u16::try_from(
                            crate::native_view_layout::visit_unpadded_cells(
                                &span.text,
                                usize::from(u16::MAX),
                                |_, _| {},
                            ),
                        )
                        .unwrap_or(u16::MAX);
                        if cells == 0 {
                            continue;
                        }
                        // `context_usage_styles` are absolute and never shifted,
                        // so the tab reservation is folded in here.
                        let attrs = if span.bold {
                            crate::native_ui_style::ATTR_BOLD
                        } else {
                            crate::native_ui_style::ATTR_NONE
                        };
                        self.context_usage_styles.push((
                            u16::try_from(x_shift.saturating_add(u32::from(span.x)))
                                .unwrap_or(u16::MAX),
                            u16::try_from(y_shift.saturating_add(row_index as u32))
                                .unwrap_or(u16::MAX),
                            cells,
                            slot,
                            attrs,
                        ));
                    }
                    dock_rows.push(row.text.clone());
                }
                if let Some((start, end)) = self.dock.esc_hit(block.width) {
                    let cells = end.saturating_sub(start).saturating_add(1);
                    // The title row is the dock block's second row
                    // (`paddingTop` then the tab row).
                    self.dock_hit.push((
                        u16::try_from(x_shift.saturating_add(u32::from(start)))
                            .unwrap_or(u16::MAX),
                        u16::try_from(y_shift.saturating_add(insert as u32 + 1))
                            .unwrap_or(u16::MAX),
                        cells,
                    ));
                }
                let class = crate::native_view_chat::ChatRowClass::Metadata;
                self.chat_row_classes
                    .splice(insert..insert, std::iter::repeat_n(class, dock_rows.len()));
                self.chat_text_bounds
                    .splice(insert..insert, std::iter::repeat_n(None, dock_rows.len()));
                self.chat_row_groups
                    .splice(insert..insert, std::iter::repeat_n(
                        crate::native_view_chat::NO_MESSAGE_GROUP, dock_rows.len()));
                // `chat_markdown_spans` is only populated by the typed render
                // path, so on the plain `render` path it can be shorter than
                // `body`; clamp exactly like the CP-38 strip and footer
                // insertions below.
                let spans_at = insert.min(self.chat_markdown_spans.len());
                self.chat_markdown_spans
                    .splice(spans_at..spans_at, std::iter::repeat_n(Vec::new(), dock_rows.len()));
                body.splice(insert..insert, dock_rows);
            }
            // Queue dock is a composer sibling, inserted immediately above the prompt.
            if !queue_rows.is_empty() {
                let insert = body.len().saturating_sub(prompt.height);
                // Honor the per-row classes from `QueueDock::render_rows` (the
                // two `┃` rails and the summary are `QueueDock`; the trailing
                // margin row is a `Separator`) instead of retagging every row.
                let mut queue_texts = Vec::with_capacity(queue_rows.len());
                let mut queue_classes = Vec::with_capacity(queue_rows.len());
                for (text, class) in queue_rows {
                    queue_texts.push(padded_inset(&text, width, route_inset));
                    queue_classes.push(class);
                }
                self.chat_row_classes.splice(insert..insert, queue_classes);
                self.chat_text_bounds.splice(insert..insert, std::iter::repeat_n(None, queue_texts.len()));
                self.chat_row_groups.splice(insert..insert, std::iter::repeat_n(
                    crate::native_view_chat::NO_MESSAGE_GROUP, queue_texts.len()));
                // Clamp the spans splice exactly like the CP-38 strip and
                // footer insertions below: `chat_markdown_spans` stays empty on
                // the plain `render` path, so `insert..insert` would panic.
                let spans_at = insert.min(self.chat_markdown_spans.len());
                self.chat_markdown_spans
                    .splice(spans_at..spans_at, std::iter::repeat_n(Vec::new(), queue_texts.len()));
                body.splice(insert..insert, queue_texts);
            }
            // CP-38: image preview strip directly above the composer box. The
            // row budget comes from the model (`native_paste::image_preview`,
            // upstream `prompt/index.tsx:399` + `:1699-1766`); the strip rides
            // the composer sibling slot so dock/queue rows stay above it.
            self.preview_strip_painted = None;
            if !strip.is_empty() {
                let insert = body.len().saturating_sub(prompt.height);
                let class = crate::native_view_chat::ChatRowClass::Metadata;
                // The legacy (non-typed) render path fills `chat_row_classes`
                // and `chat_text_bounds` but never `chat_markdown_spans`, so
                // clamp each parallel splice to its own length instead of the
                // body offset (which would panic on the empty span vector).
                let classes_at = insert.min(self.chat_row_classes.len());
                let bounds_at = insert.min(self.chat_text_bounds.len());
                let spans_at = insert.min(self.chat_markdown_spans.len());
                let groups_at = insert.min(self.chat_row_groups.len());
                self.chat_row_classes
                    .splice(classes_at..classes_at, std::iter::repeat_n(class, strip.len()));
                self.chat_text_bounds
                    .splice(bounds_at..bounds_at, std::iter::repeat_n(None, strip.len()));
                self.chat_row_groups
                    .splice(groups_at..groups_at, std::iter::repeat_n(
                        crate::native_view_chat::NO_MESSAGE_GROUP, strip.len()));
                self.chat_markdown_spans
                    .splice(spans_at..spans_at, std::iter::repeat_n(Vec::new(), strip.len()));
                body.splice(
                    insert..insert,
                    strip.iter().map(|row| padded_inset(row, width, route_inset)).collect::<Vec<_>>(),
                );
                self.preview_strip_painted =
                    u16::try_from(strip.len()).ok();
            }
            // The scrollbar reserves its two cells out of the transcript rows
            // only; the composer and footer keep the full padded width, as in
            // upstream where the bar lives inside the scrollbox viewport.
            let transcript_end = self
                .chat
                .transcript_first_row()
                .saturating_add(self.chat.transcript_viewport_rows());
            let narrow_transcript = self.scrollbar_enabled && !without_prompt;
            let mut body: Vec<_> = body
                .into_iter()
                .enumerate()
                .map(|(index, line)| {
                    let row_width = if narrow_transcript && index < transcript_end {
                        width.saturating_sub(2)
                    } else {
                        width
                    };
                    // Markdown spans address painted cells, so they move with
                    // the container padding the route inset adds in front of
                    // the text (degraded on tiny widths exactly like the pad).
                    if let Some(spans) = self.chat_markdown_spans.get_mut(index) {
                        let padding = route_inset.min(row_width / 2);
                        for span in spans.iter_mut() {
                            span.start = span.start.saturating_add(padding);
                            span.end = span.end.saturating_add(padding);
                        }
                    }
                    padded_inset(&line, row_width, route_inset)
                })
                .collect();
            self.chat_row_classes.resize(body.len(), crate::native_view_chat::ChatRowClass::Blank);
            self.chat_text_bounds.resize(body.len(), None);
            self.chat_row_groups.resize(body.len(), crate::native_view_chat::NO_MESSAGE_GROUP);
            self.chat_markdown_spans.resize(body.len(), Vec::new());
            if self.scrollbar_enabled && !without_prompt {
                if let Some(messages) = messages {
                    let viewport = self.chat.transcript_viewport_rows();
                    let total = self.chat.styled_message_rows_mode(
                        inner_width as usize,
                        messages,
                        &self.box_appearance,
                        self.markdown_mode,
                    );
                    let offset = total
                        .saturating_sub(viewport)
                        .saturating_sub(self.chat.scroll_offset());
                    self.transcript_scrollbar = Some(TranscriptScrollbar {
                        // Track on the transcript's right edge: content ends at
                        // `width - 2 * route_inset` and reserves one padding
                        // cell before it.
                        x: width.saturating_sub(route_inset.saturating_add(1)),
                        y: u16::try_from(self.chat.transcript_first_row()).unwrap_or(u16::MAX),
                        height: u16::try_from(viewport).unwrap_or(u16::MAX),
                        total_rows: total,
                        offset,
                        thumb: scrollbar_thumb(viewport, total, offset),
                    });
                }
            }
            if let Some(rows) = permission_rows {
                body.extend(
                    rows.iter()
                        .take(15)
                        .map(|row| padded_inset(row, width, route_inset)),
                );
                self.chat_row_classes.extend(std::iter::repeat_n(
                    crate::native_view_chat::ChatRowClass::Metadata, rows.len().min(15)));
                self.chat_text_bounds.extend(std::iter::repeat_n(None, rows.len().min(15)));
                self.chat_row_groups.extend(std::iter::repeat_n(
                    crate::native_view_chat::NO_MESSAGE_GROUP, rows.len().min(15)));
            }
            if has_permission {
                // Permission prompt replaces the composer — no composer
                // metadata / blank separator row beneath it (upstream Switch).
            } else if matches!(
                slot,
                crate::native_prompt_pane::PromptSlot::LocationMissing
            ) && height >= 2
            {
                // CP-22: `SessionLocationMissing` owns the bottom slot. Paint a
                // single replacement band where the editable composer foot was,
                // using the loop-fed location fact — never a fabricated prompt.
                let band = if self.session_location_missing {
                    "Project location unavailable"
                } else {
                    ""
                };
                body.push(padded_inset(band, width, route_inset));
                self.chat_row_classes
                    .push(crate::native_view_chat::ChatRowClass::Metadata);
                self.chat_text_bounds.push(None);
                self.chat_row_groups
                    .push(crate::native_view_chat::NO_MESSAGE_GROUP);
                self.chat_markdown_spans.push(Vec::new());
            } else if editable_prompt && height >= 4 {
                // STATE-003/004: the live footer feed. The error/retry/token
                // diagnostics and the delayed background hint are direct
                // composer/transcript siblings: diagnostics first, then the
                // hint above the prompt box (`index.tsx:1918,2035-2048`). Both
                // are empty on an idle footer, so the pre-existing layout is
                // unchanged when no progress fact is live.
                let diag = self.state_footer.diagnostic_rows(self.footer_now_ms, width);
                let hint = self.state_footer.hint_rows(width);
                if !diag.is_empty() || !hint.is_empty() {
                    let insert = body.len().saturating_sub(prompt.height);
                    // STATE-003 P2: carry each footer row's own style so the
                    // error/warning rows keep `theme.text.feedback.*` coloring
                    // instead of collapsing to muted `Metadata`.
                    let rows: Vec<crate::native_shell::FooterRow> =
                        diag.into_iter().chain(hint).collect();
                    let extra: Vec<String> =
                        rows.iter().map(|row| padded_inset(&row.text, width, route_inset)).collect();
                    let classes: Vec<crate::native_view_chat::ChatRowClass> =
                        rows.iter().map(footer_row_class).collect();
                    let count = extra.len();
                    self.chat_row_classes.splice(
                        insert.min(self.chat_row_classes.len())..insert.min(self.chat_row_classes.len()),
                        classes,
                    );
                    let bounds_at = insert.min(self.chat_text_bounds.len());
                    self.chat_text_bounds
                        .splice(bounds_at..bounds_at, std::iter::repeat_n(None, count));
                    let groups_at = insert.min(self.chat_row_groups.len());
                    self.chat_row_groups
                        .splice(groups_at..groups_at, std::iter::repeat_n(
                            crate::native_view_chat::NO_MESSAGE_GROUP, count));
                    let spans_at = insert.min(self.chat_markdown_spans.len());
                    self.chat_markdown_spans
                        .splice(spans_at..spans_at, std::iter::repeat_n(Vec::new(), count));
                    body.splice(insert..insert, extra);
                }
                let (footer, live) = self.composer_footer_row(width, inner_width, prompt.rail, busy);
                let row = body.len();
                // The footer row is `padded_inset`, so its text starts at the
                // route inset (degraded on tiny rows). Publish that same left
                // edge with the hit rect instead of a fixed 0/lip offset.
                let footer_padding = route_inset.min(width / 2);
                body.push(padded_inset(&footer, width, route_inset));
                if prompt.rail {
                    let cells = prompt_metadata_cells(&footer).min(usize::from(u16::MAX)) as u16;
                    if cells > 0 {
                        self.prompt_footer_hit = Some((
                            footer_padding,
                            u16::try_from(row).unwrap_or(u16::MAX),
                            cells,
                        ));
                    }
                    // CP-12/13/14/20: publish the row's per-span styles on the
                    // same painted row. `context_usage_styles` are absolute
                    // (never shifted), so the tab-reservation translation is
                    // folded in here exactly as the dock spans do it. The text
                    // stays owned by `composer_footer_row`; this only moves its
                    // styling from one flat Metadata run to per-span runs.
                    let fit_width = width.saturating_sub(footer_padding.saturating_mul(2));
                    let final_row = row.saturating_add(usize::from(self.tab_reservation.y_offset()));
                    let final_left = usize::from(footer_padding)
                        .saturating_add(usize::from(self.tab_reservation.x_offset()));
                    let styles = self.composer_footer_span_styles(
                        u16::try_from(final_row).unwrap_or(u16::MAX),
                        u16::try_from(final_left).unwrap_or(u16::MAX),
                        fit_width,
                        busy,
                        live.is_some(),
                    );
                    self.context_usage_styles.extend(styles);
                }
                if let Some((x, cells)) = live {
                    self.live_footer_hit = Some((
                        x,
                        u16::try_from(row).unwrap_or(u16::MAX),
                        cells,
                    ));
                }
                body.push(String::new());
                self.chat_row_classes.extend([
                    crate::native_view_chat::ChatRowClass::Metadata,
                    crate::native_view_chat::ChatRowClass::Blank,
                ]);
                self.chat_text_bounds.extend([None, None]);
                self.chat_row_groups.extend([
                    crate::native_view_chat::NO_MESSAGE_GROUP,
                    crate::native_view_chat::NO_MESSAGE_GROUP,
                ]);
            }
            body
        } else {
            let mut home = self.home_column(width, height, draft);
            let notice = transcript.last().map(String::as_str).or_else(|| {
                let last = messages?.last()?;
                if last.role != crate::native_view_chat::ChatRole::System {
                    return None;
                }
                last.parts.iter().rev().find_map(|part| match part {
                    crate::native_view_chat::ChatPart::Text(text) => Some(text.as_str()),
                    _ => None,
                })
            });
            if height >= 2 {
                if let Some(notice) = notice
                    .filter(|notice| notice.starts_with("error:") || notice.starts_with("offline:"))
                {
                    home[height - 2] = padded(&crate::native_transcript::strip_ansi(notice), width);
                }
            }
            home
        };
        self.sidebar_content_height = if presentation.sidebar_width == 0 {
            0
        } else if presentation.sidebar_width >= 4
            && height >= 3
            && self
                .box_appearance
                .full_outline(crate::native_box_style::BoxId::Sidebar)
        {
            height.saturating_sub(3)
        } else {
            height.saturating_sub(1)
        };
        let sidebar_styled = if presentation.sidebar_width > 0 {
            // Backend facts remain available in the optional session sidebar;
            // the all-sessions picker is a separate page, never sidebar chrome.
            self.status
                .render_sidebar_styled(38, self.sidebar_content_height)
        } else {
            Vec::new()
        };
        self.mcp_hit.clear();
        self.mcp_toggle_hit = None;
        self.onboarding_dismiss_hit = None;
        self.footer_hit = None;
        let mut sidebar: Vec<String> = sidebar_styled
            .iter()
            .map(|line| padded(&line.text, presentation.sidebar_width))
            .collect();
        let mut sidebar_inset = 2;
        let mut sidebar_top = 0;
        let mut sidebar_text_width = presentation.sidebar_width.saturating_sub(3);
        let mut sidebar_frame_painted = false;
        if presentation.sidebar_width >= 4
            && height >= 3
            && self
                .box_appearance
                .full_outline(crate::native_box_style::BoxId::Sidebar)
        {
            let style = self
                .box_appearance
                .effective(crate::native_box_style::BoxId::Sidebar);
            // The sidebar's fill, border and text clipping must all be
            // derived from one live component rectangle.  In particular,
            // do not compute the border from `sidebar_width` and clip text
            // independently: that was the source of one-cell overflow at
            // the viewport edge (R1).  `BoxGeometry` is intentionally used
            // here at the production render call site, not only in helper
            // tests.
            // `sidebar` is passed to `compose_frame` as a local pane: its
            // origin is (0, 0), and compose_frame supplies the absolute
            // x-offset by concatenating it after the main column. Keep the
            // geometry in that same local coordinate system; absolute
            // coordinates are derived only when publishing ui_regions.
            let geometry = crate::native_box_style::BoxGeometry::for_border(
                style.border_style,
                0,
                0,
                presentation.sidebar_width,
                // The shell reserves its final row for the shared footer
                // composition.  The sidebar status source is likewise
                // requested at `height - 1`; use that same actual painted
                // component height instead of allowing a border row to be
                // clipped/replaced during final frame composition.
                height.saturating_sub(1).min(u16::MAX as usize) as u16,
                style.padding,
            )
            .and_then(|box_geometry| {
                box_geometry.clipped(presentation.sidebar_width, height as u16)
            });
            if let Some(geometry) = geometry {
                let inside = usize::from(geometry.width.saturating_sub(2));
                let pad = usize::from(geometry.pad).min(inside.saturating_sub(1) / 2);
                let frame = crate::native_box_style::TextFrame::new(
                    style,
                    usize::from(geometry.width),
                    pad,
                )
                .expect("BoxGeometry::framed guarantees minimum TextFrame width");
                sidebar_inset = geometry.x.saturating_add(1 + pad as u16);
                sidebar_top = geometry.y;
                let text_width = geometry
                    .text_area()
                    .map(|(_, _, width, _)| width)
                    .unwrap_or(0);
                sidebar_text_width = text_width;
                sidebar_frame_painted = true;
                let mut framed = vec![frame.edge(false)];
                // The box owns the full component height, even when the
                // status renderer returns fewer rows.  Always materialize
                // the complete interior so the bottom border stays on the
                // geometry's bottom edge rather than immediately following
                // the last non-empty status line.
                for index in 0..usize::from(geometry.height.saturating_sub(2)) {
                    let row = sidebar.get(index).map_or("", String::as_str);
                    framed.push(frame.row(row));
                }
                if geometry.height >= 2 {
                    framed.push(frame.edge(true));
                }
                sidebar = framed;
            } else {
                // A clipped/tiny sidebar is not frameable; fail closed
                // rather than inventing a partial border or background.
                sidebar.clear();
                self.sidebar_content_height = 0;
            }
        }
        let sidebar_region_start = self.ui_regions.len();
        // LAY-11: the live renderer must use the SAME right-pane precedence
        // authority as `presentation()` (the two geometry call sites may not
        // disagree, or the painted frame squeezes the main column while the
        // sidebar columns stay unpainted). The auxiliary composer dock is not
        // the upstream `session.panel`: the real panel (`/diff`) owns its own
        // branch above, so the dock never suppresses sidebar painting. Pass
        // the real panel fact (`false` here), never `dock_open()`.
        let right_pane = if self.diff_panel.open {
            RightPane::Panel
        } else {
            crate::native_view_layout::right_pane(
                false,
                self.sidebar_open,
                self.sidebar_visible(),
                false,
            )
        };
        let sidebar_painted = right_pane == RightPane::Sidebar;
        if let Some(left) = presentation.sidebar_offset.filter(|_| sidebar_painted) {
            // Do not publish regions for a frame that failed closed. For a
            // normal unframed pane, the existing local content inset is the
            // two-cell status-panel inset; framed panes use text_area() from
            // the same BoxGeometry that generated their rows.
            let region_count = if sidebar_frame_painted {
                // `BoxGeometry::framed` uses height - 1 because the shell's
                // last row is the shared footer. Exclude both sidebar
                // border rows when publishing text regions.
                sidebar_styled.len().min(height.saturating_sub(3))
            } else if sidebar.is_empty() {
                0
            } else {
                sidebar_styled.len().min(height)
            };
            // Per-span sidebar styling, resolved against the same
            // (width, height) the painted rows came from so row indices line
            // up. Spans are row-local; translate them once here.
            for (index, span) in
                self.status
                    .sidebar_span_styles_at(38, self.sidebar_content_height)
            {
                if index >= region_count {
                    break;
                }
                let start = span.start_cell.min(usize::from(sidebar_text_width)) as u16;
                let cells = span
                    .cells
                    .min(usize::from(sidebar_text_width.saturating_sub(start)))
                    as u16;
                if cells == 0 {
                    continue;
                }
                self.sidebar_span_styles.push((
                    left.saturating_add(sidebar_inset).saturating_add(start),
                    if sidebar_frame_painted {
                        sidebar_top.saturating_add(1).saturating_add(index as u16)
                    } else {
                        index as u16
                    },
                    cells,
                    span.slot,
                    span.attributes,
                ));
            }
            for (index, line) in sidebar_styled.iter().enumerate().take(region_count) {
                self.ui_regions.push(crate::native_ui_style::Region {
                    // `sidebar_inset` is local to the right pane; add the
                    // pane origin exactly once. Text starts after the top
                    // border row, not at the pane's row zero corner.
                    x: left.saturating_add(sidebar_inset),
                    y: if sidebar_frame_painted {
                        sidebar_top.saturating_add(1).saturating_add(index as u16)
                    } else {
                        index as u16
                    },
                    width: sidebar_text_width,
                    role: line.role,
                    detail_from: None,
                    modal: false,
                });
                if matches!(self.status.mcp_sidebar_row_hit(38, self.sidebar_content_height, index), Some(crate::native_view_status::McpSidebarHit::Toggle)) {
                    self.mcp_toggle_hit = Some((left.saturating_add(sidebar_inset), if sidebar_frame_painted { sidebar_top.saturating_add(1).saturating_add(index as u16) } else { index as u16 }, sidebar_text_width));
                }
                // SIDE-12: publish the getting-started `✕` hit rect only while
                // the box is actually showing, so a press can dismiss it
                // (`footer.tsx:44-49`). Upstream binds the `onMouseUp` to the
                // dismiss `<text>` alone (`footer.tsx:45-55`), not the whole
                // row, so the hit is exactly the trailing `✕` cell.
                if self.status.onboarding_dismiss_row(38, self.sidebar_content_height) == Some(index) {
                    let dismiss_column = crate::native_sidebar::cell_width(&sidebar_styled[index].text)
                        .saturating_sub(1);
                    self.onboarding_dismiss_hit = Some((
                        left.saturating_add(sidebar_inset).saturating_add(dismiss_column as u16),
                        if sidebar_frame_painted { sidebar_top.saturating_add(1).saturating_add(index as u16) } else { index as u16 },
                        1,
                    ));
                }
                // SIDE-14: publish the pinned footer location row hit rect
                // while a working directory is known, so a pointer press can
                // open the working-directory menu (`footer.tsx:98-109`
                // `onMouseUp`). Upstream binds the handlers to the
                // `sidebar.footer.location` box, so the hit is the whole
                // painted row.
                if self.status.footer_row(38, self.sidebar_content_height) == Some(index) {
                    self.footer_hit = Some((
                        left.saturating_add(sidebar_inset),
                        if sidebar_frame_painted { sidebar_top.saturating_add(1).saturating_add(index as u16) } else { index as u16 },
                        sidebar_text_width,
                    ));
                }
                if let Some((name, included)) =
                    self.status
                        .mcp_sidebar_hit(38, self.sidebar_content_height, index)
                {
                    self.mcp_hit.push((
                        name.to_owned(),
                        included,
                        left.saturating_add(sidebar_inset),
                        if sidebar_frame_painted {
                            sidebar_top.saturating_add(1).saturating_add(index as u16)
                        } else {
                            index as u16
                        },
                        sidebar_text_width,
                    ));
                }
            }
            // ABSOLUTE body scrollbar (`sidebar.tsx:56-69`): one column over
            // the body's reserved right padding, spanning only the scrolled
            // body (pinned header/footer sit outside it). The track surface is
            // the sidebar's own raised background, so only the thumb paints.
            if presentation.sidebar_width > 0 && self.sidebar_wide() && sidebar_painted {
                let pane_content = 38usize;
                let bar_column = crate::native_sidebar::PADDING_LEFT
                    + crate::native_sidebar::body_width(pane_content);
                if let Some((body_top, viewport, total, offset)) = self
                    .status
                    .sidebar_scroll_facts(pane_content, self.sidebar_content_height)
                    .filter(|_| bar_column < usize::from(presentation.sidebar_width))
                {
                    let y = if sidebar_frame_painted {
                        sidebar_top.saturating_add(1)
                    } else {
                        0
                    }
                    .saturating_add(body_top);
                    self.sidebar_scrollbar = Some(SidebarScrollbar {
                        x: left.saturating_add(bar_column as u16),
                        y,
                        height: viewport,
                        total_rows: total,
                        offset,
                        thumb: scrollbar_thumb(usize::from(viewport), total, offset),
                    });
                }
            }
        }
        let inline = presentation.sidebar_width > 0 && self.sidebar_wide();
        let diff_rows = if self.diff_panel.open {
            crate::native_diff_view::panel_rows(
                &self.diff_panel,
                usize::from(presentation.sidebar_width.saturating_sub(4)),
                height.saturating_sub(2),
            )
        } else {
            Vec::new()
        };
        let diff_panel_lines: Vec<String> = diff_rows
            .iter()
            .map(|row| fit(row, presentation.sidebar_width.saturating_sub(2)))
            .collect();
        let sidebar_for_frame = if right_pane == RightPane::Sidebar {
            sidebar.as_slice()
        } else {
            &[]
        };
        let effective = Layout {
            center_width: width,
            right_width: if self.diff_panel.open || (inline && right_pane == RightPane::Sidebar) {
                presentation.sidebar_width
            } else {
                0
            },
            rows: height as u16,
            ..self.layout
        };
        let mut frame = compose_frame(&effective, &[], &center, sidebar_for_frame);
        if self.diff_panel.open {
            let left = usize::from(presentation.sidebar_offset.unwrap_or(0));
            for (i, row) in diff_panel_lines.iter().enumerate() {
                if i >= frame.len() { break; }
                let mut line = frame[i].chars().take(left).collect::<String>();
                line.push_str(row);
                frame[i] = fit(&line, self.layout.cols);
            }
        }
        if self.tab_reservation.width > 0 || self.tab_reservation.height > 0 {
            let x = usize::from(self.tab_reservation.x_offset());
            let y = usize::from(self.tab_reservation.y_offset());
            let rows = usize::from(self.layout.rows).min(256);
            let width = usize::from(self.layout.cols);
            let mut shifted = vec![String::new(); y.min(rows)];
            for line in frame.into_iter().take(rows.saturating_sub(y)) {
                let mut row = " ".repeat(x.min(width));
                row.push_str(&line);
                shifted.push(fit(&row, self.layout.cols));
            }
            shifted.resize(rows, String::new());
            frame = shifted;
            // Paint classes and selectable intervals describe the returned
            // screen, so they must move with its text under both tab layouts.
            self.chat_row_classes = std::iter::repeat_n(
                crate::native_view_chat::ChatRowClass::Blank, y.min(rows),
            ).chain(self.chat_row_classes.drain(..)).take(rows).collect();
            self.chat_row_groups = std::iter::repeat_n(
                crate::native_view_chat::NO_MESSAGE_GROUP, y.min(rows),
            ).chain(self.chat_row_groups.drain(..)).take(rows).collect();
            self.chat_markdown_spans = std::iter::repeat_n(Vec::new(), y.min(rows)).chain(self.chat_markdown_spans.drain(..).map(|spans| spans.into_iter().map(|span| crate::native_view_chat::ChatRunSpan { start: span.start.saturating_add(x as u16), end: span.end.saturating_add(x as u16), flags: span.flags }).collect())).take(rows).collect();
            self.chat_markdown_spans.resize(rows, Vec::new());
            self.chat_text_bounds = std::iter::repeat_n(None, y.min(rows))
                .chain(self.chat_text_bounds.drain(..).map(|bounds|
                    bounds.map(|(left, width)| (left.saturating_add(x as u16), width))))
                .take(rows).collect();
            self.chat_row_classes.resize(rows, crate::native_view_chat::ChatRowClass::Blank);
            self.chat_text_bounds.resize(rows, None);
            self.chat_row_groups.resize(rows, crate::native_view_chat::NO_MESSAGE_GROUP);
            for (index, region) in self.ui_regions.iter_mut().enumerate() {
                // Sidebar regions already use the absolute right-pane origin;
                // only main-column regions still need the rail translation.
                if index < sidebar_region_start {
                    region.x = region.x.saturating_add(self.tab_reservation.x_offset());
                }
                region.y = region.y.saturating_add(self.tab_reservation.y_offset());
            }
            for hit in &mut self.mcp_hit {
                hit.3 = hit.3.saturating_add(self.tab_reservation.y_offset());
            }
            if let Some(hit) = self.live_footer_hit.as_mut() {
                hit.0 = hit.0.saturating_add(self.tab_reservation.x_offset());
                hit.1 = hit.1.saturating_add(self.tab_reservation.y_offset());
            }
            if let Some(hit) = self.prompt_footer_hit.as_mut() {
                hit.0 = hit.0.saturating_add(self.tab_reservation.x_offset());
                hit.1 = hit.1.saturating_add(self.tab_reservation.y_offset());
            }
            if let Some((_, ref mut top, _)) = self.mcp_toggle_hit {
                *top = top.saturating_add(self.tab_reservation.y_offset());
            }
            if let Some(scrollbar) = self.transcript_scrollbar.as_mut() {
                scrollbar.x = scrollbar.x.saturating_add(self.tab_reservation.x_offset());
                scrollbar.y = scrollbar.y.saturating_add(self.tab_reservation.y_offset());
            }
        }
        // LAY-13: paint the live right-pane resize handle for the docked
        // `/diff` panel. The handle is placed from the SAME frame descriptor
        // arithmetic as upstream (`session-frame.tsx:381-384`): a 2-cell target
        // straddling the session/dock boundary, with exactly one highlighted
        // cell that paints `background.raised.high` only while hovered or
        // resizing (`ui/pane-resize-handle.tsx:12-30`). Publishing the target
        // here makes painting, hover and the input hit band one geometry fact.
        if self.diff_panel.open {
            let available = self
                .layout
                .cols
                .saturating_sub(self.tab_reservation.x_offset());
            let size = self.pane_width_for(available);
            let mut shell_input =
                crate::native_shell_frame::ShellFrameInput::new(self.layout.cols, self.layout.rows);
            shell_input.tabs_width = self.tab_reservation.x_offset();
            shell_input.tabs_height = self.tab_reservation.y_offset();
            shell_input.panel_open = true;
            shell_input.pane_width = size;
            let shell = crate::native_shell_frame::compose_shell(&shell_input);
            if let Some(target) = crate::native_pane_resize::frame_resize_handle(
                &shell,
                false,
                crate::native_pane_resize::HandleHighlight::Right,
            ) {
                if target.target.width > 0 {
                    self.resize_handle_hit = Some((
                        target.target.x,
                        target.target.y,
                        target.target.width,
                        target.target.height,
                    ));
                }
                if target.paints_highlight(self.resize_handle_highlight, self.resize_handle_highlight)
                    && target.highlight.width > 0
                {
                    let x = target.highlight.x;
                    let width = target.highlight.width;
                    let top = target.highlight.y;
                    let bottom = top.saturating_add(target.highlight.height);
                    self.resize_highlight_cell = Some((x, top));
                    // One raised cell per frame row; the region role resolves
                    // to `Slot::BackgroundPanel` (upstream `raised.high`) while
                    // the cell text stays blank, exactly like the handle box.
                    for row in top..bottom {
                        self.ui_regions.push(crate::native_ui_style::Region {
                            x,
                            y: row,
                            width,
                            role: crate::native_ui_style::Role::Action,
                            detail_from: None,
                            modal: false,
                        });
                    }
                }
            }
        }
        if let Some((left, row, button_width)) = self.send_button_region(draft) {
            if let Some(line) = frame.get_mut(usize::from(row)) {
                let right = left.saturating_add(button_width);
                *line = format!(
                    "{}[Send]{}",
                    fit(line, left),
                    crate::native_view_layout::slice_cells(
                        line,
                        right,
                        self.layout.cols.saturating_sub(right)
                    )
                );
                let enabled = !busy && !draft.trim().is_empty();
                let hovered = self
                    .send_pointer
                    .is_some_and(|(x, y)| self.send_button_hit(draft, x, y));
                self.ui_regions.push(crate::native_ui_style::Region {
                    x: left,
                    y: row,
                    width: button_width,
                    role: if !enabled {
                        crate::native_ui_style::Role::Hint
                    } else if hovered {
                        crate::native_ui_style::Role::Selected
                    } else {
                        crate::native_ui_style::Role::Heading
                    },
                    detail_from: None,
                    modal: false,
                });
            }
        }
        if !inline && right_pane == RightPane::Sidebar {
            if let Some(offset) = presentation.sidebar_offset {
                for (row, line) in sidebar.iter().enumerate().take(frame.len()) {
                    frame[row] = fit(
                        &format!(
                            "{}{}",
                            fit(&frame[row], offset),
                            fit(line, presentation.sidebar_width)
                        ),
                        self.layout.cols,
                    );
                }
                // RIGHT-PANEL-OVERLAP: the drawer covers the pane's columns
                // for the FULL frame height (`session-frame.tsx:384-393`: the
                // absolute box spans top/left/right/bottom 0), so rows below
                // the sidebar's own content paint the pane's blank background
                // instead of leaving transcript cells under the pane.
                let blank = " ".repeat(usize::from(presentation.sidebar_width));
                for row in sidebar.len()..frame.len() {
                    frame[row] = fit(
                        &format!("{}{}", fit(&frame[row], offset), &blank),
                        self.layout.cols,
                    );
                }
            }
        }
        // Modal geometry is viewport-owned, rather than restricted to the
        // conversation column: dialog.tsx medium=60, maxWidth=cols-2, top=h/4.
        let modal_geometry = self.modal_presentation();
        let dialog_width = modal_geometry.width;
        let modal_content_height = self.modal_content_height();
        // Rows, panel and entry come from the dialog stack in ONE derivation
        // (`ui/dialog.tsx:472-479` paints only `stack.at(-1)`), so the rows
        // that paint can never belong to a different dialog than the entry
        // that gates input. A closed stack composes nothing. The inline
        // permission body (`render_typed_permission`) paints the same dialog
        // in the chat column, so it keeps the overlay path here.
        let dialog_frame = if permission_rows.is_none() {
            self.dialogs
                .compose_at(self.dialog_frame_rect(modal_geometry), modal_content_height)
        } else {
            None
        };
        let modal_lines = if let Some(frame) = dialog_frame {
            frame.rows
        } else if self.command_palette.is_open() {
            self.command_palette
                .render_styled(modal_geometry.content_width, modal_content_height)
        } else if self.pages.page() == Page::Theme {
            let height = modal_content_height.min(16);
            let mut lines = self
                .pages
                .render_styled(usize::from(modal_geometry.content_width), height);
            if let Some(first) = lines.first_mut() {
                first.text = "Themes".into();
            }
            lines
        } else {
            // Generic overlays use the exact same content budget as native
            // dialogs.  In particular, never let an untrusted/oversized
            // overlay consume the reserved footer row.
            overlay
                .iter()
                .take(modal_content_height)
                .enumerate()
                .map(|(index, text)| crate::native_ui_style::Line {
                    text: text.clone(),
                    role: self
                        .overlay_roles
                        .get(index)
                        .copied()
                        .unwrap_or(if index == 0 {
                            crate::native_ui_style::Role::Heading
                        } else {
                            crate::native_ui_style::Role::Description
                        }),
                    detail_from: None,
                })
                .collect()
        };
        // Modal rows clip at the shared footer of the FULL composed frame
        // (`content_y` is absolute); `height` above is the tab-reduced
        // render height and must not bound modal rows.
        let modal_frame_footer = self.full_frame_rows().saturating_sub(1);
        for (index, line) in modal_lines.iter().enumerate().take(modal_content_height) {
            let y = usize::from(modal_geometry.content_y).saturating_add(index);
            if y >= modal_frame_footer {
                break;
            }
            self.ui_regions.push(crate::native_ui_style::Region {
                x: modal_geometry.content_x,
                y: modal_geometry
                    .content_y
                    .saturating_add(index.min(u16::MAX as usize) as u16),
                width: modal_geometry.content_width,
                role: line.role,
                detail_from: line.detail_from,
                modal: true,
            });
        }
        let modal: Vec<String> = modal_lines.into_iter().map(|line| line.text).collect();
        let content_rows = modal
            .iter()
            .take(modal_content_height)
            .rposition(|line| !line.trim().is_empty())
            .map_or(0, |i| i + 1)
            .min(modal_content_height);
        if content_rows > 0 {
            // Preserve the bounded composed viewport before modal text replaces
            // its cells. The painter needs actual underlying corner glyphs.
            self.modal_underlay_rows = frame.clone();
            let left = self.layout.cols.saturating_sub(dialog_width) / 2;
            let top = usize::from(modal_geometry.content_y);
            // The panel's inner top padding is an empty panel row, not
            // transcript text behind the dialog.
            for row in usize::from(modal_geometry.y)
                ..modal_frame_footer.min(
                    top.saturating_add(content_rows)
                        .saturating_add(1 + usize::from(modal_geometry.bottom_padding)),
                )
            {
                let line = row
                    .checked_sub(top)
                    .and_then(|index| modal.get(index))
                    .filter(|_| row < top + content_rows);
                let right = crate::native_view_layout::slice_cells(
                    &frame[row],
                    left + dialog_width,
                    self.layout.cols.saturating_sub(left + dialog_width),
                );
                frame[row] = format!(
                    "{}{}{}",
                    fit(&frame[row], left),
                    format!(
                        "{}{}{}",
                        " ".repeat(usize::from(modal_geometry.content_x.saturating_sub(left))),
                        fit(
                            line.map_or("", String::as_str),
                            modal_geometry.content_width
                        ),
                        " ".repeat(usize::from(
                            dialog_width
                                .saturating_sub(modal_geometry.content_x.saturating_sub(left))
                                .saturating_sub(modal_geometry.content_width)
                        ))
                    ),
                    right
                );
            }
        }
        // Paint the shared footer last, after modal composition.  The modal
        // geometry reserves this row, so it is never part of modal content or
        // hit regions.  Very short chat frames retain the composer instead of
        // replacing the user's draft with chrome.
        if self.session_route && height >= 4 {
            // The footer is the shared shell row, not a main-column row.  In
            // wide inline-sidebar mode `width` excludes the 42-cell sidebar;
            // using it here leaves the final composed row short and breaks
            // the cell-exact full-frame contract.  Paint the footer against
            // the complete viewport width after sidebar/modal composition.
            // `busy` is the authoritative provider-turn fact.  Keep it on
            // the footer even when a modal/overlay is present; `frame_busy`
            // is only the separate center-composer suppression projection.
            let (footer, context_hit) = self.footer_line(self.layout.cols, busy);
            let footer_row = frame.len().saturating_sub(1);
            frame[footer_row] = footer;
            self.context_usage_hit = context_hit.map(|(left, width)| {
                (left, footer_row as u16, width)
            });
            // CP-12/CP-13/CP-14/CP-20: publish the footer's per-span styles on
            // the same painted row. Text ownership stays with `footer_line`;
            // this only moves styling from one flat run to the rail's roles.
            let footer_styles = self.footer_statusline_span_styles(
                self.layout.cols,
                u16::try_from(footer_row).unwrap_or(u16::MAX),
            );
            self.context_usage_styles.extend(footer_styles);
        }
        // Per-row hover mask from the cached pointer against the FINAL frame
        // (after tab reservation, sidebar inline, modal and footer), using
        // per-render message identity rather than contiguous row classes.
        // Recomputed every frame, so no cached row identity survives a
        // content change.
        self.chat_hovered_rows = self.compute_chat_hover_mask(&frame);
        frame
    }

    /// Whole-card user-message hover rows for the cached pointer (upstream
    /// `UserMessage` `onMouseOver`/`onMouseOut` raises the full box:
    /// `packages/tui/src/routes/session/index.tsx` 2354-2482 at pin
    /// 450e7b92412c780a7b5a75226bb8d49aaca24e22).
    ///
    /// Identity rule: rows are grouped by the per-render message identity
    /// carried from the typed render projection (`chat_row_groups` — batch
    /// index for this render only, never a durable persisted message id),
    /// never by contiguous `UserCard` classes alone. Two adjacent user
    /// messages are distinct cards even when a window slice places their rows
    /// next to each other, and a card's padding rows (including appearance
    /// padding `Blank` rows) hover together with its content rows.
    /// Gap/scaffold rows (`NO_MESSAGE_GROUP`) never hover — except the CP-21
    /// queued-message dock, which is a live hover affordance carried by the
    /// same mask. The pointer must land on a row whose message box contains
    /// user-card content (or on the dock run) and inside the message content
    /// surface; modal/page/palette states suppress hover entirely.
    fn compute_chat_hover_mask(&self, frame: &[String]) -> Vec<bool> {
        let mut mask = vec![false; frame.len()];
        if !self.session_route || self.dialogs.is_open()
            || self.command_palette_open() || self.pages.page() != Page::Chat
        {
            return mask;
        }
        let Some((px, py)) = self.chat_hover_pointer else {
            return mask;
        };
        let presentation = self.presentation();
        // Sidebar cells (inline or overlay) are not the message surface.
        if presentation
            .sidebar_offset
            .is_some_and(|left| u32::from(px) >= u32::from(left))
        {
            return mask;
        }
        let row = usize::try_from(py).unwrap_or(usize::MAX);
        // CP-21: the queued-message dock row is a live hover affordance even
        // though it is a composer sibling carrying NO_MESSAGE_GROUP. Upstream
        // (`routes/session/index.tsx:2496-2513`) deepens its raised.base surface
        // on hover exactly like the user card, so it must reach the same mask
        // the painter consumes (`chat_row_background`). Hover the contiguous
        // QueueDock run (the two `┃` rails around the summary) together.
        if matches!(
            self.chat_row_classes.get(row),
            Some(crate::native_view_chat::ChatRowClass::QueueDock)
        ) {
            let mut start = row;
            while start > 0 && matches!(
                self.chat_row_classes.get(start - 1),
                Some(crate::native_view_chat::ChatRowClass::QueueDock)
            ) {
                start -= 1;
            }
            let mut end = row;
            while end + 1 < self.chat_row_classes.len()
                && matches!(
                    self.chat_row_classes.get(end + 1),
                    Some(crate::native_view_chat::ChatRowClass::QueueDock)
                )
            {
                end += 1;
            }
            if end >= mask.len() {
                return mask;
            }
            let inset = presentation.main_padding.min(presentation.main_width / 2);
            let left = u32::from(presentation.main_offset) + u32::from(inset);
            let right = u32::from(presentation.main_offset)
                + u32::from(presentation.main_width.saturating_sub(inset));
            if u32::from(px) <= left || u32::from(px) >= right {
                return mask;
            }
            for masked in mask.iter_mut().take(end + 1).skip(start) {
                *masked = true;
            }
            return mask;
        }
        let Some(&group) = self.chat_row_groups.get(row) else {
            return mask;
        };
        if group == crate::native_view_chat::NO_MESSAGE_GROUP {
            return mask;
        }
        // Per-render message identity: expand to exactly the rows of this
        // message box, in either direction. Adjacent messages always carry
        // different identities, so their cards never merge.
        let mut start = row;
        while start > 0 && self.chat_row_groups.get(start - 1) == Some(&group) {
            start -= 1;
        }
        let mut end = row;
        while end + 1 < self.chat_row_groups.len()
            && self.chat_row_groups.get(end + 1) == Some(&group)
        {
            end += 1;
        }
        if end >= mask.len() {
            return mask;
        }
        // The message box must contain actual user-card content: assistant,
        // system and tool boxes never raise.
        let owns_user_card = (start..=end).any(|r| matches!(
            self.chat_row_classes.get(r),
            Some(crate::native_view_chat::ChatRowClass::UserCard)
        ));
        if !owns_user_card {
            return mask;
        }
        // The outer box owns the left rail. Only the inner box receives
        // pointer hover, matching the painter's hovered-background boundary.
        let inset = presentation.main_padding.min(presentation.main_width / 2);
        let left = u32::from(presentation.main_offset) + u32::from(inset);
        let right = u32::from(presentation.main_offset)
            + u32::from(presentation.main_width.saturating_sub(inset));
        if u32::from(px) <= left || u32::from(px) >= right {
            return mask;
        }
        for masked in mask.iter_mut().take(end + 1).skip(start) {
            *masked = true;
        }
        mask
    }

    fn footer_line(&self, width: u16, loading: bool) -> (String, Option<(u16, u16)>) {
        let inner = width.saturating_sub(4);
        if inner == 0 {
            return (padded("", width), None);
        }
        // Shell mode is an exclusive live prompt-footer branch. The mode fact
        // is set by the native input controller; do not retain idle directory,
        // version, MCP or context chrome beside it.
        if self.shell_mode {
            let label = crate::native_footer::shell_mode_footer(usize::from(width))
                .unwrap_or_default();
            return (padded(&label, width), None);
        }
        // Active Thinking is rendered inside the bounded conversation body
        // (spinner/working rows), before sidebar composition. The
        // shared shell footer remains MCP/version status plus the statusline
        // hint groups and never
        // places a loader beneath the right sidebar.
        let _ = loading;
        let mut right = env!("CARGO_PKG_VERSION").to_owned();
        if self.status.mcp_acknowledged() && !self.status.entries().is_empty() {
            let connected = self
                .status
                .entries()
                .iter()
                .filter(|entry| {
                    matches!(
                        entry.status,
                        crate::native_view_status::McpStatus::Connected
                    )
                })
                .count();
            right = format!("⊙ {connected} MCP /status  {right}");
        }
        // Right-footer status list (`footer.tsx:38-46`): the
        // `formatContextUsage` row then the money row, joined ` · ` by the
        // rail. The group carries the click target (`/context`), so the whole
        // status cell stays one pointer region.
        let mut usage_rows: Vec<String> = Vec::new();
        if let Some(usage) = self.status.usage_status_label() {
            usage_rows.push(usage);
        }
        if let Some(cost) = self.status.cost() {
            usage_rows.push(crate::native_sidebar::format_money(cost));
        }
        // The built-in footer plugin contribution (`footer.tsx:65-131`): live
        // subagent/shell counts, the usage/cost list and the `commands`/`agents`
        // hints, fitted to the reserved layout width. Version/MCP chrome stays
        // in the `right` right-aligned term (oc2 extension; upstream has no
        // such cell), so the rail never overwrites it.
        let facts = crate::native_status_rail::RailFacts {
            // Live subagent/shell counts and the editor file slot are painted
            // by the in-body `composer_footer_row` (`prompt.footer` slot) via
            // `composer_footer_facts()`, with the child-navigation hit
            // contract. This shared shell footer adds only the usage/cost
            // status list and the `commands`/`agents` hints. Feeding live
            // counts here would paint them a second time: the rail's `Live`
            // span maps to `RailSlot::Footer`, so it survives
            // `footer_statusline_text` and lands in the statusline row too.
            subagents: 0,
            shells: 0,
            editor: None,
            usage: &usage_rows,
            command_shortcut: self.rail_command_shortcut.as_deref(),
            agent_shortcut: self.rail_agent_shortcut.as_deref(),
            interactive: self.rail_interactive,
            animations: self.rail_animations,
            elapsed_ms: self.rail_elapsed_ms,
            // CP-13: thread the live interrupt arm and the render clock, so a
            // second Escape suppresses details at narrow widths and resumes
            // them after the 0.22 s flash / 5000 ms expiry. Without these the
            // default (unarmed) fact would paint a permanently-expanded row.
            interrupt: self.rail_interrupt,
            now_ms: self.rail_now_ms,
            ..crate::native_status_rail::RailFacts::new(usize::from(width))
        };
        let rail_spans = crate::native_status_rail::rail_spans(&facts);
        // FOOTER-CHROME: upstream joins statusline GROUPS with a muted ` · `
        // separator (`mini/footer.width.ts:63-73` `place()` inserts the
        // separator between groups; `mini/footer.view.tsx:990-997` paints it
        // as its own muted span), while parts inside one group concatenate.
        // The flat `slot_text` join dropped that separator, so the `agents`
        // and `commands` hints crammed into one cell run
        // (`shift+tab agentsctrl+p commands`).
        let footer_text = Self::footer_statusline_text(&rail_spans);
        // CP-11: the `prompt.footer.status` Switch (`index.tsx:1901-1967`)
        // lives in the composer footer slot (`composer_footer_row`), not this
        // shared shell row, so a running session replaces the directory there.
        // Upstream paints exactly ONE directory row — the prompt footer
        // location slot (`prompt/index.tsx:1943-1961`, idle-only, muted) —
        // and the statusline groups carry no directory cell
        // (`mini/footer.width.ts:31-46` group ids), so this row never
        // repeats the path the composer footer row already painted.
        // The `/context` click target is the usage/cost status list only
        // (`footer.tsx:38-46`), never the adjacent `commands` hint.
        let usage_width = rail_spans
            .iter()
            .filter(|span| span.segment == crate::native_status_rail::RailSegment::Usage)
            .map(|span| span.text.chars().count())
            .sum::<usize>() as u16;
        let footer_label = (!footer_text.is_empty()).then_some(footer_text);
        let footer_width = footer_label
            .as_ref()
            .map_or(0, |label| label.chars().count()) as u16;
        // Statusline groups lead the row, left-aligned exactly as upstream
        // paints them (`mini/footer.view.tsx:973-997`); the version/MCP
        // chrome trails right like the upstream home footer's trailing
        // version cell (`feature-plugins/home/footer.tsx:104-115`).
        let right_chars = right.chars().count() as u16;
        let footer_gap = u16::from(footer_width > 0 && right_chars > 0);
        let right_width = right_chars.min(inner.saturating_sub(footer_width).saturating_sub(footer_gap));
        let label_width = footer_width.min(inner.saturating_sub(right_width).saturating_sub(footer_gap));
        let gap = usize::from(inner)
            .saturating_sub(usize::from(label_width))
            .saturating_sub(usize::from(right_width));
        let padding = (width / 2).min(2);
        // The usage/cost list leads the statusline groups, so its hit starts
        // at the row's left inset and spans exactly the Usage spans, capped
        // by any label truncation.
        let context_hit = (usage_width > 0).then_some((padding, usage_width.min(label_width)));
        let footer = padded(
            &format!(
                "{}{}{}",
                footer_label
                    .as_ref()
                    .map(|label| fit(label, label_width))
                    .unwrap_or_default(),
                " ".repeat(gap),
                fit(&right, right_width),
            ),
            width,
        );
        (footer, context_hit)
    }

    /// CP-12/CP-13/CP-14/CP-20: per-span styles for the shared shell footer
    /// row. `footer_line` still returns byte-for-byte the same text; this
    /// publishes the rail's `RailRole -> theme slot` styles as absolute cell
    /// ranges so the row is painted per span instead of as one flat Metadata
    /// run. The grouping mirrors [`Self::footer_statusline_text`], so ranges
    /// land on the painted text (groups joined by the muted ` · ` separator).
    fn footer_statusline_span_styles(
        &self,
        width: u16,
        row: u16,
    ) -> Vec<(u16, u16, u16, crate::native_theme_runtime::Slot, u32)> {
        // Shell mode is an exclusive footer branch (`footer_line` returns the
        // shell label before any rail spans); publishing hint styles there
        // would paint ranges over unrelated text.
        if self.shell_mode || width <= 4 {
            return Vec::new();
        }
        let mut usage_rows: Vec<String> = Vec::new();
        if let Some(usage) = self.status.usage_status_label() {
            usage_rows.push(usage);
        }
        if let Some(cost) = self.status.cost() {
            usage_rows.push(crate::native_sidebar::format_money(cost));
        }
        let facts = crate::native_status_rail::RailFacts {
            subagents: 0,
            shells: 0,
            editor: None,
            usage: &usage_rows,
            command_shortcut: self.rail_command_shortcut.as_deref(),
            agent_shortcut: self.rail_agent_shortcut.as_deref(),
            interactive: self.rail_interactive,
            animations: self.rail_animations,
            elapsed_ms: self.rail_elapsed_ms,
            interrupt: self.rail_interrupt,
            now_ms: self.rail_now_ms,
            ..crate::native_status_rail::RailFacts::new(usize::from(width))
        };
        let spans: Vec<crate::native_status_rail::RailSpan> =
            crate::native_status_rail::rail_spans(&facts)
                .into_iter()
                .filter(|span| span.slot() == crate::native_status_rail::RailSlot::Footer)
                .collect();
        let separator_width =
            crate::native_view_layout::visit_unpadded_cells(" · ", 64, |_, _| {});
        let cell_width = |text: &str| {
            crate::native_view_layout::visit_unpadded_cells(text, 4096, |_, _| {})
        };
        // `footer_line` pads the statusline row by `(width / 2).min(2)`; the
        // first group's styles must start on that same cell, and no range may
        // run past the trailing padding into the gap/right chrome when the
        // label is truncated by `fit`.
        let start_cell = usize::from((width / 2).min(2));
        let right_edge = usize::from(width.saturating_sub((width / 2).min(2)));
        let mut cursor = start_cell;
        let mut current: Option<crate::native_status_rail::RailSegment> = None;
        let mut out = Vec::new();
        for span in &spans {
            let cells = cell_width(&span.text);
            if cells == 0 {
                continue;
            }
            if current.is_some_and(|segment| segment != span.segment) {
                let sep_start = cursor.min(usize::from(u16::MAX)) as u16;
                let sep_cells = (separator_width.min(usize::from(u16::MAX)) as u16)
                    .min(right_edge.saturating_sub(usize::from(sep_start)) as u16);
                if sep_cells > 0 {
                    out.push((
                        sep_start,
                        row,
                        sep_cells,
                        crate::native_theme_runtime::Slot::TextMuted,
                        crate::native_ui_style::ATTR_NONE,
                    ));
                }
                cursor = cursor.saturating_add(separator_width);
            }
            // The styled-span helper maps the role onto the theme slot; clamp
            // its painted width to the fitted label so a truncated row cannot
            // paint over unrelated cells.
            if let Some(style) =
                crate::native_status_rail::footer_span_styles(std::slice::from_ref(span), cursor)
                    .into_iter()
                    .next()
            {
                let span_start = style.start_cell.min(usize::from(u16::MAX)) as u16;
                let span_cells = (style.cells.min(usize::from(u16::MAX)) as u16)
                    .min(right_edge.saturating_sub(usize::from(span_start)) as u16);
                if span_cells > 0 {
                    out.push((span_start, row, span_cells, style.slot, style.attributes));
                }
            }
            cursor = cursor.saturating_add(cells);
            current = Some(span.segment);
        }
        out
    }

    /// FOOTER-CHROME: statusline text with upstream's group separator.
    /// Upstream joins footer statusline GROUPS with a muted ` · ` separator
    /// (`mini/footer.width.ts:63-73` `place()` inserts `separator` between
    /// groups; `mini/footer.view.tsx:990-997` paints it as its own muted
    /// span) while parts inside one group concatenate. The rail spans arrive
    /// flat, so consecutive spans sharing one segment are one group and the
    /// grouping restores the upstream cell text exactly.
    fn footer_statusline_text(spans: &[crate::native_status_rail::RailSpan]) -> String {
        let mut groups: Vec<String> = Vec::new();
        let mut current: Option<(crate::native_status_rail::RailSegment, String)> = None;
        for span in spans {
            if span.slot() != crate::native_status_rail::RailSlot::Footer {
                continue;
            }
            match &mut current {
                Some((segment, text)) if *segment == span.segment => text.push_str(&span.text),
                other => {
                    if let Some((_, text)) = other.take() {
                        groups.push(text);
                    }
                    *other = Some((span.segment, span.text.clone()));
                }
            }
        }
        if let Some((_, text)) = current {
            groups.push(text);
        }
        groups.join(" · ")
    }

    // home.tsx: two flex-grow spacers, three fixed rows before the logo,
    // one spacer and one prompt padding row. Keep painter and text geometry
    // derived from the same bounded draft, including compact terminals.
    fn home_positions(&self, draft: &str) -> (usize, usize, usize) {
        let height = self.render_height();
        let height = height.saturating_sub(self.home_footer_rows());
        let bounded = crate::native_prompt_layout::bounded_source(draft);
        let max_input = (usize::from(self.layout.rows) / 3).max(6).min(height.saturating_sub(4).max(1));
        let count = crate::native_prompt_layout::wrap_prompt(&bounded,
            usize::from(self.home_text_width()), self.chat.prompt_cursor(&bounded))
            .rows.len().min(max_input);
        let logo_height = usize::from(crate::native_home_logo::dimensions(self.layout.cols, self.layout.rows).1);
        let required = count + 10 + logo_height;
        if height >= required {
            let top = 3 + (height - required).div_ceil(2);
            (count, top, top + logo_height + 3)
        } else if height >= required.saturating_sub(3) {
            let top = 3usize.saturating_sub(required - height);
            (count, top, top + logo_height + 3)
        } else {
            (
                count,
                0,
                height
                    .saturating_sub(count + 4)
                    .max(usize::from(height > 1)),
            )
        }
    }

    /// Home's footer is a nonshrinking sibling, not an overpainted last row.
    /// Pinned feature-plugins/home/footer.tsx reserves 0, 1, or 3 rows.
    /// LAY-20: `home/footer.tsx:82-86` gates on the FULL terminal dimensions
    /// (`useTerminalDimensions()`), never the tab-reduced route area, so the
    /// 44/14/16 thresholds fire at the same terminal size with or without a
    /// tab rail or strip.
    fn home_footer_rows(&self) -> usize {
        usize::from(crate::native_home::footer_rows(self.layout.cols, self.layout.rows))
    }

    /// Pinned Home composition: centered four-row logo and a 75-cell maximum
    /// prompt, constrained by the parent's two-cell horizontal padding.
    fn home_column(&self, width: u16, height: usize, draft: &str) -> Vec<String> {
        let mut rows = vec![String::new(); height];
        if height == 0 || width == 0 {
            return rows;
        }
        let footer_rows = self.home_footer_rows();
        let body_height = height.saturating_sub(footer_rows);
        let prompt_width = self.home_prompt_width();
        let left = width.saturating_sub(prompt_width).div_ceil(2);
        let draft = crate::native_prompt_layout::bounded_source(draft);
        let wrapped = crate::native_prompt_layout::wrap_prompt(&draft,
            usize::from(self.home_text_width()), self.chat.prompt_cursor(&draft));
        let (count, _, _) = self.home_positions(&draft);
        let first = wrapped.window_start(count);
        let input: Vec<_> = wrapped.rows.iter().skip(first).take(count).map(String::as_str).collect();
        let (_, top, input_top) = self.home_positions(&draft);
        // logo.ts marker substitutions match component/logo.tsx's glyphs;
        // marker-specific shading is applied by the native paint layer.
        if let Some((logo_left, logo_top)) = self.home_logo_region(draft) {
            let logo_left = logo_left.saturating_sub(self.tab_reservation.x_offset());
            let logo_top = usize::from(logo_top.saturating_sub(self.tab_reservation.y_offset()));
            for segment in crate::native_home_logo::segments(self.layout.cols, self.layout.rows) {
                let line: String = segment.raw
                    .chars()
                    .map(|c| match c {
                        '_' => ' ',
                        '^' | '~' => '▀',
                        ',' => '▄',
                        other => other,
                    })
                    .collect();
                let index = logo_top + usize::from(segment.y);
                let x = logo_left + segment.x;
                let prefix = if segment.x == 0 { " ".repeat(usize::from(x)) }
                    else { fit(&rows[index], x) };
                rows[index] = format!("{prefix}{line}");
            }
        }
        let border_top = input_top.saturating_sub(1);
        let box_bottom = input_top.saturating_add(input.len() + 2);
        // Default Home keeps upstream's left rail + 2-cell padding exactly;
        // a configured appearance swaps in its preset corners/line weight.
        let home_effective = self
            .box_appearance
            .effective(crate::native_box_style::BoxId::ChatComposer);
        let home_frame = self.box_appearance.home_composer_outline();
        let home_corners = home_effective.corner_glyphs();
        let (home_h, home_v) = home_effective.border_glyphs();
        let home_v = if !home_effective.has_border() {
            ' '
        } else if home_frame {
            home_v
        } else {
            '┃'
        };
        for index in border_top..box_bottom.min(body_height) {
            if self.box_appearance != crate::native_box_style::BoxAppearance::default()
                && !home_effective.has_border()
            {
                continue;
            }
            let rail = if home_frame && index == border_top {
                home_corners.top_left
            } else {
                home_v
            };
            rows[index] = if home_frame && prompt_width >= 2 {
                if index == border_top {
                    format!(
                        "{}{}{}{}",
                        " ".repeat(left as usize),
                        home_corners.top_left,
                        home_h
                            .to_string()
                            .repeat(prompt_width.saturating_sub(2) as usize),
                        home_corners.top_right
                    )
                } else {
                    format!(
                        "{}{rail}{}{home_v}",
                        " ".repeat(left as usize),
                        " ".repeat(prompt_width.saturating_sub(2) as usize)
                    )
                }
            } else {
                format!(
                    "{}{}{}",
                    " ".repeat(left as usize),
                    rail,
                    " ".repeat(prompt_width.saturating_sub(1) as usize)
                )
            };
        }
        let text_padding = " ".repeat(usize::from(self.home_prompt_inset()));
        for (index, line) in input.iter().enumerate() {
            if input_top + index < body_height {
                let normal = [
                    "Fix a TODO in the codebase",
                    "What is the tech stack of this project?",
                    "Fix broken tests",
                ];
                let shell = ["ls -la", "git status", "pwd"];
                let placeholder = if self.shell_mode {
                    format!("Run a command… \"{}\"", shell[self.placeholder_index])
                } else {
                    format!("Ask anything… \"{}\"", normal[self.placeholder_index])
                };
                let label = if draft.is_empty() {
                    placeholder.as_str()
                } else {
                    line
                };
                rows[input_top + index] = if home_frame && prompt_width >= 5 {
                    format!(
                        "{}{home_v}  {}{home_v}",
                        " ".repeat(left as usize),
                        fit(label, prompt_width.saturating_sub(4))
                    )
                } else {
                    format!(
                        "{}{}{text_padding}{}",
                        " ".repeat(left as usize),
                        home_v,
                        fit(label, self.home_text_width())
                    )
                };
            }
        }
        let model_row = input_top + input.len() + 1;
        if model_row < body_height {
            rows[model_row] = if home_frame && prompt_width >= 5 {
                format!(
                    "{}{home_v}  {}{home_v}",
                    " ".repeat(left as usize),
                    fit(&self.composer_metadata(), prompt_width.saturating_sub(4))
                )
            } else {
                format!(
                    "{}{}{text_padding}{}",
                    " ".repeat(left as usize),
                    home_v,
                    fit(&self.composer_metadata(), prompt_width.saturating_sub(1 + self.home_prompt_inset()))
                )
            };
        }
        if box_bottom < body_height && home_effective.has_border() {
            rows[box_bottom] = if home_frame && prompt_width >= 2 {
                format!(
                    "{}{}{}{}",
                    " ".repeat(left as usize),
                    home_corners.bottom_left,
                    home_h
                        .to_string()
                        .repeat(prompt_width.saturating_sub(2) as usize),
                    home_corners.bottom_right
                )
            } else {
                format!(
                    "{}╹{}",
                    " ".repeat(left as usize),
                    "▀".repeat(prompt_width.saturating_sub(1) as usize)
                )
            };
        }
        if box_bottom + 1 < body_height {
            let hint = "ctrl+p commands";
            let location_width = prompt_width.saturating_sub(hint.len() as u16 + 2);
            rows[box_bottom + 1] = format!(
                "{}{}{}{}",
                " ".repeat(usize::from(left)),
                footer_directory(&self.workspace, location_width),
                " ".repeat(usize::from(prompt_width.saturating_sub(location_width + hint.len() as u16))),
                hint
            );
        }
        if footer_rows == 0 { return rows; }
        // LAY-20: `/mcps`, `/plugins` and the version gate on the full
        // terminal width (`home/footer.tsx:7-13` uses `useTerminalDimensions()`);
        // the band itself still lays out inside the home column width.
        let visibility = crate::native_home::footer_visibility(self.layout.cols);
        let right = if visibility.version { env!("CARGO_PKG_VERSION") } else { "" };
        let (mcp_total, mcp_failed, mcp_connected) =
            if self.status.mcp_acknowledged() && !self.status.entries().is_empty() {
                let entries = self.status.entries();
                let connected = entries
                    .iter()
                    .filter(|entry| {
                        matches!(entry.status, crate::native_view_status::McpStatus::Connected)
                    })
                    .count();
                let failed = entries
                    .iter()
                    .filter(|entry| {
                        matches!(entry.status, crate::native_view_status::McpStatus::Failed { .. })
                    })
                    .count();
                (entries.len(), failed, connected)
            } else {
                (0, 0, 0)
            };
        // Single source of truth for both footer blocks and their gates
        // (`home/footer.tsx:15-75`): `footer_status` hides the MCP block with
        // no entries, hides the plugin block when nothing failed, gates
        // /mcps at 64 and /plugins at 80.
        let visible = crate::native_home::footer_status(
            self.layout.cols,
            mcp_total,
            mcp_failed,
            mcp_connected,
            self.home_plugins_failed,
        );
        let mut parts: Vec<&str> = Vec::new();
        if let Some(mcp) = visible.mcp.as_deref() {
            parts.push(mcp);
        }
        if let Some(plugins) = visible.plugins.as_deref() {
            parts.push(plugins);
        }
        // Blocks join with `FOOTER_GAP` (2) as in `native_home::footer_line`.
        let status = parts.join("  ");
        let inner = width.saturating_sub(4);
        let right_width = (right.chars().count().min(usize::from(inner))) as u16;
        let left_width = inner.saturating_sub(right_width).saturating_sub(2);
        let footer = format!(
            "{}{}{}",
            fit(&status, left_width),
            " ".repeat(usize::from(inner.saturating_sub(left_width + right_width))),
            fit(&right, right_width)
        );
        let footer_row = height - footer_rows + usize::from(footer_rows == 3);
        rows[footer_row] = padded(&footer, width);
        rows
    }
}

/// Footer directory projection keeps the selected project's basename visible.
/// Unlike the general leading `fit`, this drops the oldest path clusters and
/// prefixes an ellipsis when the backend-confirmed directory exceeds the
/// reserved left segment. Clusters are collected through the same cell-aware
/// native layout scanner, so Unicode and combining sequences are never split.
/// STATE-003 P2: the chat row class a footer diagnostic/hint row paints with,
/// so the spliced rows keep their `theme.text.feedback.*` foreground. Uses the
/// row's strongest span style (error > warning > base > muted).
fn footer_row_class(row: &crate::native_shell::FooterRow) -> crate::native_view_chat::ChatRowClass {
    use crate::native_shell::FooterStyle;
    let mut class = crate::native_view_chat::ChatRowClass::Metadata;
    for span in &row.spans {
        class = match span.style {
            FooterStyle::Error => crate::native_view_chat::ChatRowClass::FooterError,
            FooterStyle::Warning => crate::native_view_chat::ChatRowClass::RetryNotice,
            FooterStyle::Base => crate::native_view_chat::ChatRowClass::Text,
            FooterStyle::Muted => class,
        };
        if matches!(
            class,
            crate::native_view_chat::ChatRowClass::FooterError
                | crate::native_view_chat::ChatRowClass::RetryNotice
        ) {
            break;
        }
    }
    class
}

fn footer_directory(path: &str, width: u16) -> String {
    if width == 0 {
        return String::new();
    }
    let bounded: String = crate::native_transcript::strip_ansi(path)
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_RENDER_DRAFT_CHARS)
        .collect();
    let mut clusters: Vec<(String, u16)> = Vec::new();
    // `visit_cells` uses its width argument as the bounded `fit` budget and
    // pads to that many cells.  Do not pass `u16::MAX`: that would materialize
    // tens of thousands of padding cells and make the reverse walk discard
    // the actual path. Two cells per scalar is a safe upper bound for this
    // renderer's width model, while keeping the scan bounded by the already
    // capped path.
    let scan_width = bounded
        .chars()
        .count()
        .saturating_mul(2)
        .min(usize::from(u16::MAX)) as u16;
    crate::native_view_layout::visit_cells(&bounded, scan_width, |_, glyph, cells| {
        clusters.push((glyph.to_owned(), cells));
    });
    // Remove only the scanner's synthetic suffix, while retaining genuine
    // trailing spaces from the backend-confirmed path.
    let trailing_spaces = bounded.chars().rev().take_while(|c| *c == ' ').count();
    while clusters.last().is_some_and(|(glyph, _)| glyph == " ") {
        clusters.pop();
    }
    for _ in 0..trailing_spaces {
        clusters.push((" ".to_owned(), 1));
    }
    let total: u16 = clusters
        .iter()
        .fold(0, |sum, (_, cells)| sum.saturating_add(*cells));
    if total <= width {
        return clusters.into_iter().map(|(glyph, _)| glyph).collect();
    }
    let mut used = 1u16;
    let mut tail = Vec::new();
    for (glyph, cells) in clusters.into_iter().rev() {
        if used.saturating_add(cells) > width {
            break;
        }
        used = used.saturating_add(cells);
        tail.push(glyph);
    }
    tail.reverse();
    format!("…{}", tail.concat())
}

#[cfg(test)]
mod tab_interaction_geometry_tests {
    use super::*;
    use crate::native_tabs::{TabOrientation, TabReservation};

    fn views(orientation: TabOrientation) -> (NativeView, NativeView, TabReservation) {
        let reservation = TabReservation::for_view(orientation, 150, 32);
        let mut translated = NativeView::new(150, 32);
        translated.set_session_route(false);
        translated.set_tab_reservation(reservation);
        let mut plain = NativeView::new(150 - reservation.x_offset(), 32 - reservation.y_offset());
        plain.set_session_route(false);
        (translated, plain, reservation)
    }

    #[test]
    fn modal_rectangles_center_against_full_viewport_not_tab_offset() {
        // SUPERSEDES `modal_rectangles_translate_once_and_stay_inside_content_viewport`
        // (old contract: tabbed geometry equals reduced-view geometry plus the
        // reservation offset).  Upstream dialog.tsx renders the backdrop
        // absolute over the full terminal viewport, so the panel centers
        // against the complete frame and never receives the tab offset.  The
        // preserved invariant from the old test is CONTAINMENT: panel and
        // content rectangles stay inside the viewport and strictly above the
        // footer row, with top-pad/content/footer rows non-overlapping.
        // Preserved from the rejected rewrite: capture-backed exact x/y
        // (floor((rows + 2) / 4) in 24/24 pinned captures).  Restored (the
        // rejected rewrite dropped these): content rect bounds and content
        // containment assertions.
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let (view, plain, _reservation) = views(orientation);
            let actual = view.modal_presentation();
            let expected = plain.modal_presentation();
            // The panel top is floor((full_rows + 2) / 4) against the FULL
            // 32-row terminal, independent of tabs.  The x is centered against
            // the full terminal width without adding x_offset; for Vertical
            // tabs the panel overlays the left rail.
            assert_eq!(actual.x, (150u16.saturating_sub(actual.width)) / 2);
            assert_eq!(actual.y, (32u16.saturating_add(2)) / 4);
            assert_eq!(actual.width, expected.width);
            assert_eq!(actual.content_width, expected.content_width);
            // Panel rectangle contained in the viewport width.
            assert!(actual.x + actual.width <= 150);
            // Content rectangle contained in the panel rectangle.
            assert!(actual.content_x >= actual.x);
            assert!(
                usize::from(actual.content_x) + usize::from(actual.content_width)
                    <= usize::from(actual.x) + usize::from(actual.width)
            );
            // Top pad row, content rows and the footer row do not overlap:
            // content starts below the panel's top padding row and the panel
            // (content + bottom padding + bottom row) ends exactly above the
            // footer row 31.
            assert!(actual.content_y > actual.y);
            assert_eq!(
                usize::from(actual.content_y) + view.modal_content_height()
                    + usize::from(actual.bottom_padding) + 1,
                31,
                "modal panel must end exactly above the footer row"
            );
            assert!(actual.content_y < 31, "modal content must remain above the footer");
            // Hit regions agree with the rectangle: first content cell in,
            // the footer row out.
            assert_eq!(
                actual.content_point(actual.content_x, actual.content_y, view.modal_content_height()),
                Some((0, 0))
            );
            assert_eq!(
                actual.content_point(actual.content_x, 31, view.modal_content_height()),
                None
            );
        }
    }

    #[test]
    fn modal_content_budget_is_independent_of_absolute_tab_offset() {
        // Restores the OLD contract name and its equality intent in the
        // full-viewport frame, and supersedes the rejected
        // `modal_content_budget_grows_when_panel_overlaps_tab_strip` rewrite
        // (which only asserted `ch >= plain.ch`, could pass with unchanged
        // heights, and contradicted its own comment).  Upstream owns the
        // dialog overlay against the full viewport, so for the SAME terminal
        // size the modal content budget is identical with and without a tab
        // reservation: the budget is computed from footer row, content start,
        // panel bottom row and bottom padding in the full frame, never from
        // the tab-reduced render height.  (Equality against the OLD reduced
        // "plain" view is intentionally NOT asserted: that view measures a
        // smaller terminal and the reduced-view translation contract is
        // superseded by the upstream absolute-overlay contract.)
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let (view, _plain, _) = views(orientation);
            let mut untabbed = NativeView::new(150, 32);
            untabbed.set_session_route(false);
            let modal = view.modal_presentation();
            // Exact capture-frame budget: full rows=32 -> panel y=8,
            // content_y=9 (upstream paddingTop=1), so
            // 32 - 1 (footer) - 9 - 1 (panel bottom row) - 0 (padding) = 21.
            assert_eq!(modal.y, 8);
            assert_eq!(modal.content_y, 9);
            assert_eq!(view.modal_content_height(), 21);
            assert_eq!(untabbed.modal_content_height(), 21);
            assert_eq!(
                view.modal_content_height(),
                untabbed.modal_content_height(),
                "{orientation:?}: budget must not depend on the tab reservation"
            );
            // Full-footer exclusion: content plus bottom padding plus the
            // panel's bottom row end exactly above the footer row (31).
            assert_eq!(
                usize::from(modal.content_y) + view.modal_content_height()
                    + usize::from(modal.bottom_padding) + 1,
                32 - 1
            );
            assert!(view.modal_content_height() > 0, "modal content must have positive height");
        }
    }

    #[test]
    fn home_logo_and_page_panel_translate_like_the_content_viewport() {
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let (mut view, mut plain, reservation) = views(orientation);
            let (x, y) = plain.home_logo_region("draft").unwrap();
            assert_eq!(view.home_logo_region("draft"), Some((x + reservation.x_offset(), y + reservation.y_offset())));
            view.open_page(Page::Status);
            plain.open_page(Page::Status);
            let (x, y, width, height) = plain.page_panel().unwrap();
            assert_eq!(view.page_panel(), Some((x + reservation.x_offset(), y + reservation.y_offset(), width, height)));
        }
    }

    #[test]
    fn sidebar_stays_right_aligned_after_either_tab_reservation() {
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let (mut view, _, _) = views(orientation);
            view.set_session_route(true);
            if !view.sidebar_visible() { view.toggle_sidebar(); }
            let presentation = view.presentation();
            assert_eq!(presentation.sidebar_width, 42);
            assert_eq!(presentation.sidebar_offset, Some(108));
            assert_eq!(presentation.sidebar_offset.unwrap() + presentation.sidebar_width, 150);
        }
    }

    #[test]
    fn sidebar_scroll_admits_body_rows_and_excludes_tab_strip_and_footer() {
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let (mut view, _, reservation) = views(orientation);
            view.set_session_route(true);
            if !view.sidebar_visible() { view.toggle_sidebar(); }
            let _ = view.render_typed("draft", &[], false, &[]);
            if reservation.y_offset() > 0 {
                assert!(!view.scroll_sidebar_at(108, 0, 1), "tab strip does not belong to sidebar scrolling");
            }
            assert!(view.scroll_sidebar_at(108, reservation.y_offset(), 1));
            assert!(view.scroll_sidebar_at(108, 30, 1), "last body row remains interactive");
            assert!(!view.scroll_sidebar_at(108, 31, 1), "footer does not belong to sidebar scrolling");
        }
    }
}

#[cfg(test)]
mod framed_composer_tests {
    use super::*;

    #[test]
    fn reservation_translates_live_view_geometry_and_preserves_boundaries() {
        use crate::native_tabs::{TabOrientation, TabReservation};
        // EXPLICIT expected x/y per upstream layout.ts boundary:
        //  - 105 cols: Vertical does not fit (42 + 64 = 106 boundary), falls back
        //    to Horizontal topbar -> x0 y1
        //  - 106 cols: Vertical fits -> rail -> x42 y0 (SESSION_SIDEBAR_WIDTH=42)
        for (cols, expected, expected_x, expected_y) in [
            (105, TabOrientation::Horizontal, 0, 1),
            (106, TabOrientation::Vertical, 42, 0),
        ] {
            let mut view = NativeView::new(cols, 12);
            let reservation = TabReservation::for_view(TabOrientation::Vertical, cols, 12);
            view.set_tab_reservation(reservation);
            assert_eq!(reservation.orientation, Some(expected));
            let presentation = view.presentation();
            assert_eq!(
                presentation.main_offset, expected_x,
                "main_offset must reflect the translated x offset, not reservation.width"
            );
            assert_eq!(
                reservation.x_offset(), expected_x,
                "reservation.x_offset must match presentation main_offset"
            );
            assert_eq!(
                reservation.y_offset(), expected_y,
                "reservation.y_offset must match the orientation boundary contract"
            );
            assert_eq!(presentation.sidebar_offset, None);
            let frame = view.render_typed("draft", &[], false, &[]);
            assert_eq!(frame.len(), 12, "frame height equals render height");
            assert!(
                frame.iter().all(|line| crate::native_view_layout::visit_unpadded_cells(line, cols as usize, |_, _| {}).le(&(cols as usize))),
                "every rendered line fits within cols boundary"
            );
        }
        let mut tiny = NativeView::new(1, 1);
        tiny.set_tab_reservation(TabReservation::for_view(TabOrientation::Horizontal, 1, 1));
        assert!(tiny.render_typed("x", &[], false, &[]).len() <= 1);
    }

    #[test]
    fn inline_permission_rows_are_painted_once_without_modal_regions() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.dialogs
            .open_permission("req-inline", "ses-inline", "Run command")
            .unwrap();
        let rows = view.dialogs.render(
            view.modal_presentation().content_width as usize,
            view.modal_content_height(),
        );
        let rendered = view.render_typed_permission("", &[], false, &[], &rows);
        let needle = "Allow once";
        assert_eq!(
            rendered.iter().filter(|line| line.contains(needle)).count(),
            1,
            "permission choice must not be duplicated by a center modal"
        );
        assert!(
            view.ui_regions().iter().all(|region| !region.modal),
            "inline permission must not publish modal hit regions"
        );
        assert!(
            view.dialogs.intercepts_input(),
            "inline placement must retain permission input focus"
        );
    }

    #[test]
    fn send_control_is_inside_home_and_session_composers() {
        for session in [false, true] {
            let mut view = NativeView::new(100, 32);
            view.set_session_route(session);
            let draft = "send fixture";
            let rows = view.render_typed(draft, &[], false, &[]);
            let (left, top, width, height) = view.composer_region(draft).unwrap();
            let found = rows
                .iter()
                .enumerate()
                .find_map(|(row, text)| {
                    let mut candidate = None;
                    let mut candidate_text = String::new();
                    crate::native_view_layout::visit_cells(
                        text,
                        view.layout.cols,
                        |column, glyph, _| {
                            if candidate_text == "[Send]" {
                                return;
                            }
                            if candidate.is_some() {
                                candidate_text.push_str(glyph);
                                if !"[Send]".starts_with(&candidate_text) {
                                    candidate = None;
                                    candidate_text.clear();
                                }
                            }
                            if candidate.is_none() && glyph == "[" {
                                candidate = Some(column);
                                candidate_text.push('[');
                            }
                        },
                    );
                    candidate.map(|column| (usize::from(column), row))
                })
                .expect("composer includes the requested Send control");
            assert!(found.1 >= usize::from(top) && found.1 < usize::from(top + height));
            assert!(found.0 >= usize::from(left) && found.0 + 6 <= usize::from(left + width));
        }
    }

    #[test]
    fn explicit_composer_outline_has_exact_corners_draft_and_region() {
        let mut view = NativeView::new(60, 24);
        view.set_session_route(true);
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.frame_mode = crate::native_box_style::FrameMode::Outline;
        view.set_box_appearance(appearance);
        let draft = "hello frame";
        let rows = view.render_typed(draft, &[], false, &[]);
        let (left, top, width, region_h) = view.composer_region(draft).expect("region");
        let (left, top, width) = (left as usize, top as usize, width as usize);
        let frame_h = 3usize; // one draft row + two borders (default padding 0)
        assert_eq!(width, view.presentation().main_width as usize - 4);
        assert_eq!(
            top,
            view.render_height() - 2 - frame_h,
            "composer_region follows the frame with the header inside the body budget"
        );
        assert_eq!(region_h as usize, frame_h);
        let row = |index: usize| rows[index].chars().collect::<Vec<_>>();
        assert_eq!(row(top)[left], '┌');
        assert_eq!(row(top)[left + width - 1], '┐');
        assert_eq!(row(top + frame_h - 1)[left], '└');
        assert_eq!(row(top + frame_h - 1)[left + width - 1], '┘');
        assert_eq!(row(top + 1)[left], '│');
        assert_eq!(row(top + 1)[left + width - 1], '│');
        assert!(rows[top + 1].contains(draft), "draft inside the border");
        assert!(!rows[top].contains(draft), "border row is not painted over");
    }

    #[test]
    fn media001_live_gallery_lists_attached_image_names() {
        // MEDIA-001: the live strip consumes the shared `image_attachments`
        // gallery model. Two tracked image data URIs (plus one non-image uri
        // that the helper must filter out) yield exactly the two image cells,
        // each labelled by its synthesized `[Image N]` mention. This fails
        // before the wiring: the strip painted labels inline and never called
        // `image_attachments`, so `gallery_images` did not exist.
        let mut view = NativeView::new(90, 30);
        view.set_session_route(true);
        view.preview_items = vec![
            crate::native_paste::PreviewItem {
                uri: "data:image/png;base64,AAAA".to_owned(),
                failed: false,
            },
            crate::native_paste::PreviewItem {
                uri: "data:application/pdf;base64,BBBB".to_owned(),
                failed: false,
            },
            crate::native_paste::PreviewItem {
                uri: "data:image/png;base64,CCCC".to_owned(),
                failed: false,
            },
        ];
        let gallery = view.gallery_images();
        assert_eq!(gallery.len(), 2, "only the two image data URIs are gallery cells");
        assert_eq!(gallery[0].mention.as_deref(), Some("[Image 1]"));
        assert_eq!(gallery[1].mention.as_deref(), Some("[Image 2]"));
        assert!(gallery[0].uri.starts_with("data:image/png"));
        let rows = view.render("draft", &[], false, &[]);
        let hit = view.preview_strip_hit("draft").expect("strip paints for tracked cells");
        let painted = rows[hit.1 as usize..(hit.1 + hit.3) as usize].join("\n");
        assert!(painted.contains("[Image 1]"), "first cell name painted: {painted}");
        assert!(painted.contains("[Image 2]"), "second cell name painted: {painted}");
    }

    #[test]
    fn cp38_composer_strip_reserves_model_rows_and_paints_visible_cells() {
        let item = |index: usize| crate::native_paste::PreviewItem {
            uri: format!("data:image/png;base64,{index}"),
            failed: false,
        };
        let mut view = NativeView::new(90, 30);
        view.set_session_route(true);
        view.render("draft", &[], false, &[]);
        // 0 images: nothing reserved, nothing clickable.
        assert!(view.preview_strip_hit("draft").is_none(), "no strip for zero images");
        let geometry = crate::native_paste::image_preview(30, 1);
        view.preview_items = (0..1).map(item).collect();
        let rows = view.render("draft", &[], false, &[]);
        let hit = view.preview_strip_hit("draft").expect("strip hit for one image");
        assert_eq!(
            usize::from(hit.3),
            usize::from(geometry.container_height),
            "reserved row count matches the model"
        );
        assert_eq!(
            usize::from(hit.1 + hit.3),
            usize::from(view.composer_region("draft").expect("composer").1),
            "strip sits directly above the composer box"
        );
        let painted = rows[hit.1 as usize..(hit.1 + hit.3) as usize].join("\n");
        assert!(painted.contains("[Image 1]"), "visible cell painted: {painted}");
        // 3 images: same reserved height, three cells.
        view.preview_items = (0..3).map(item).collect();
        let rows = view.render("draft", &[], false, &[]);
        let hit = view.preview_strip_hit("draft").expect("strip hit for three");
        assert_eq!(hit.3, crate::native_paste::image_preview(30, 3).container_height);
        let painted = rows[hit.1 as usize..(hit.1 + hit.3) as usize].join("\n");
        assert!(painted.contains("[Image 2]"), "third cell painted");
        assert!(!painted.contains("more"), "no overflow for three images");
        // 4 images: overflow indicator appears, row count unchanged.
        view.preview_items = (0..4).map(item).collect();
        let rows = view.render("draft", &[], false, &[]);
        let hit = view.preview_strip_hit("draft").expect("strip hit for four");
        assert_eq!(hit.3, crate::native_paste::image_preview(30, 4).container_height);
        let painted = rows[hit.1 as usize..(hit.1 + hit.3) as usize].join("\n");
        assert!(painted.contains("+1 more"), "overflow indicator painted: {painted}");
        // Gated off: the strip disappears entirely.
        view.set_image_preview_enabled(false);
        assert!(view.preview_strip_hit("draft").is_none(), "gate removes the strip");
        view.set_image_preview_enabled(true);
        // Failed decodes keep their bounded error cell with the upstream label.
        view.preview_items = vec![crate::native_paste::PreviewItem {
            uri: "data:image/png;base64,broken".to_owned(),
            failed: true,
        }];
        let rows = view.render("draft", &[], false, &[]);
        let hit = view.preview_strip_hit("draft").expect("failed cell stays visible");
        let painted = rows[hit.1 as usize..(hit.1 + hit.3) as usize].join("\n");
        assert!(painted.contains("No preview"), "error cell label: {painted}");
    }

    #[test]
    fn cp38_click_overflow_opens_third_index_and_plain_click_opens_first() {
        let item = |index: usize| crate::native_paste::PreviewItem {
            uri: format!("data:image/png;base64,{index}"),
            failed: false,
        };
        let mut view = NativeView::new(90, 30);
        view.set_session_route(true);
        view.preview_items = (0..4).map(item).collect();
        let (initial, images) = view
            .preview_click_target()
            .expect("overflow click resolves a target");
        assert_eq!(initial, 3, "overflow click lands on the first hidden image");
        assert_eq!(images.len(), 4, "all tracked images open in the dialog");
        view.preview_items = (0..2).map(item).collect();
        let (initial, _) = view.preview_click_target().expect("plain click target");
        assert_eq!(initial, 0, "plain click opens the first visible image");
        view.preview_items.clear();
        assert!(view.preview_click_target().is_none(), "nothing tracked, no target");
        assert!(!view.open_image_preview_page(), "no-op without images (index.tsx:403-406)");
    }

    /// CP-38: a pointer click resolves the cell under the cursor, so clicking
    /// the second or third visible image opens that image, and clicking the
    /// overflow cell opens the first hidden image (`index.tsx:1712-1766`).
    #[test]
    fn cp38_pointer_click_opens_the_cell_under_the_cursor() {
        let item = |index: usize| crate::native_paste::PreviewItem {
            uri: format!("data:image/png;base64,{index}"),
            failed: false,
        };
        let mut view = NativeView::new(90, 30);
        view.set_session_route(true);
        view.preview_items = (0..4).map(item).collect();
        let width = view.preview_geometry().expect("geometry").width;
        let stride = u16::from(width) + 1;
        // Cell 0, 1, 2 resolve to themselves; the overflow cell (cell 3) opens
        // the first hidden image (index 3).
        assert_eq!(view.preview_click_target_at(0).expect("cell 0").0, 0);
        assert_eq!(view.preview_click_target_at(stride).expect("cell 1").0, 1);
        assert_eq!(view.preview_click_target_at(stride * 2).expect("cell 2").0, 2);
        assert_eq!(view.preview_click_target_at(stride * 3).expect("overflow").0, 3);
        // A click in the one-column gap after a cell hits no cell.
        assert!(
            view.preview_click_target_at(stride - 1).is_none(),
            "gap between cells is not clickable"
        );
        // Past every cell: no target.
        assert!(view.preview_click_target_at(stride * 4).is_none(), "past the strip");
        // The clicked image opens at the resolved index.
        assert!(view.open_image_preview_page_at(stride), "opens the clicked image");
        view.preview_items.clear();
        assert!(view.preview_click_target_at(0).is_none(), "nothing tracked, no target");
    }

    /// CP-38 live producer seam: the paste path appends tracked cells through
    /// `push_preview_items` (bounded) and the send/clear path drops them all
    /// through `clear_preview_items`.
    #[test]
    fn cp38_push_and_clear_preview_items_bound_the_live_tracking() {
        let item = |index: usize| crate::native_paste::PreviewItem {
            uri: format!("data:image/png;base64,{index}"),
            failed: false,
        };
        let mut view = NativeView::new(90, 30);
        view.set_session_route(true);
        view.push_preview_items((0..2).map(item));
        assert_eq!(view.preview_items.len(), 2, "appended two cells");
        // A hostile paste cannot grow the tracked set without bound.
        view.push_preview_items((0..100).map(item));
        assert_eq!(view.preview_items.len(), 32, "tracked set is bounded");
        let rows = view.render("draft", &[], false, &[]);
        let hit = view.preview_strip_hit("draft").expect("strip paints for tracked cells");
        let painted = rows[hit.1 as usize..(hit.1 + hit.3) as usize].join("\n");
        assert!(painted.contains("more"), "overflow cell paints for >3 cells");
        view.clear_preview_items();
        assert!(view.preview_items.is_empty(), "clear drops every cell");
        assert!(
            view.preview_strip_hit("draft").is_none(),
            "cleared strip is no longer clickable"
        );
    }

    #[test]
    fn composer_region_matches_rendered_frame_bottom_for_default_and_padded_styles() {
        for (appearance, draft) in [
            (
                {
                    let mut appearance = crate::native_box_style::BoxAppearance::default();
                    appearance.frame_mode = crate::native_box_style::FrameMode::Outline;
                    appearance
                },
                "default draft",
            ),
            (
                {
                    let mut appearance = crate::native_box_style::BoxAppearance::default();
                    appearance.preset = crate::native_box_style::RadiusPreset::Rounded;
                    appearance.padding = 1;
                    appearance
                },
                "padded draft",
            ),
        ] {
            let mut view = NativeView::new(60, 24);
            view.set_session_route(true);
            view.set_box_appearance(appearance.clone());
            let rows = view.render_typed(draft, &[], false, &[]);
            let (left, top, width, height) = view.composer_region(draft).expect("composer region");
            let row = |index: usize| rows[index].chars().collect::<Vec<_>>();
            let bottom = top as usize + height as usize - 1;
            assert_eq!(
                row(top as usize)[left as usize],
                appearance
                    .effective(crate::native_box_style::BoxId::ChatComposer)
                    .corner_glyphs()
                    .top_left
            );
            assert_eq!(
                row(top as usize)[left as usize + width as usize - 1],
                appearance
                    .effective(crate::native_box_style::BoxId::ChatComposer)
                    .corner_glyphs()
                    .top_right
            );
            assert_eq!(
                row(bottom)[left as usize],
                appearance
                    .effective(crate::native_box_style::BoxId::ChatComposer)
                    .corner_glyphs()
                    .bottom_left
            );
            assert_eq!(
                row(bottom)[left as usize + width as usize - 1],
                appearance
                    .effective(crate::native_box_style::BoxId::ChatComposer)
                    .corner_glyphs()
                    .bottom_right
            );
            assert_eq!(
                bottom,
                rows.iter()
                    .position(|line| line.chars().nth(left as usize)
                        == Some(
                            appearance
                                .effective(crate::native_box_style::BoxId::ChatComposer)
                                .corner_glyphs()
                                .bottom_left
                        ))
                    .expect("rendered bottom corner")
            );
            assert!(
                bottom < rows.len() - 1,
                "composer frame must not include shared footer"
            );
        }
        let mut narrow = NativeView::new(1, 10);
        narrow.set_session_route(true);
        assert_eq!(narrow.composer_region("x"), None);
    }

    #[test]
    fn native_typed_scroll_reaches_oldest_after_repeated_wheels_and_moves_down() {
        let mut view = NativeView::new(80, 24);
        view.set_session_route(true);
        let messages: Vec<crate::native_view_chat::ChatMessage> = (0..61)
            .map(|i| {
                crate::native_view_chat::ChatMessage::text(
                    crate::native_view_chat::ChatRole::Assistant,
                    format!("entry {i:03}"),
                )
            })
            .collect();
        for _ in 0..40 {
            view.scroll_up(5);
            let _ = view.render_typed("", &messages, false, &[]);
        }
        let oldest = view.render_typed("", &messages, false, &[]);
        assert!(
            oldest.iter().any(|row| row.contains("entry 000")),
            "oldest native frame: {oldest:?}"
        );
        view.scroll_down(1);
        let next = view.render_typed("", &messages, false, &[]);
        assert!(
            next.iter().any(|row| row.contains("entry 001")),
            "one-row native frame: {next:?}"
        );
    }

    #[test]
    /// Production entrypoint replay: wheel-up/down through the ACTUAL
    /// `NativeView::render` legacy-chat pipeline that `render_content`
    /// paints in the live loop (`ChatView::render`, raw transcript strings),
    /// NOT the `render_typed` messages pipeline. 61-entry history, 55 wheel-up
    /// ticks of 3 (sixth-scroll present), then one wheel-down, then
    /// `follow_tail`, asserting the full history stays reachable and the
    /// window never freezes short of the true oldest viewport.
    fn production_render_pipeline_reaches_true_oldest_and_moves_one_step_down() {
        let mut view = NativeView::new(100, 30);
        view.set_session_route(true);
        let transcript: Vec<String> = (0..61)
            .map(|i| format!("entry {:03}: {}", i, "x".repeat(96)))
            .collect();
        // Sanity: capture the tail frame first (must show the newest entry).
        let tail = view.render("ty", &transcript, false, &[]).join("\n");
        assert!(tail.contains("entry 060"), "newest row visible at tail");
        for _ in 0..55 {
            view.scroll_up(3);
            let frame = view.render("ty", &transcript, false, &[]);
            assert_eq!(frame.len(), 30, "every render stays exactly 30 rows");
        }
        let oldest = view.render("ty", &transcript, false, &[]);
        let joined = oldest.join("\n");
        assert!(
            joined.contains("entry 000"),
            "oldest viewport after 55*3-row scroll must show entry 000, got first rows: {:?}",
            oldest.iter().take(8).collect::<Vec<_>>()
        );
        view.scroll_down(3);
        let one_down = view.render("ty", &transcript, false, &[]).join("\n");
        assert!(
            !one_down.contains("entry 000"),
            "one wheel-down from the oldest viewport must move content (repaint away from frozen entry 000)"
        );
        view.follow_tail();
        let back = view.render("ty", &transcript, false, &[]).join("\n");
        assert!(back.contains("entry 060"), "re-pin restores the true tail");
    }

    fn configured_preset_applies_rounded_corners_and_inner_padding() {
        let mut view = NativeView::new(60, 24);
        view.set_session_route(true);
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.preset = crate::native_box_style::RadiusPreset::Rounded;
        appearance.padding = 2;
        view.set_box_appearance(appearance);
        let rows = view.render_typed("rounded", &[], false, &[]);
        let (left, top, width, _) = view.composer_region("rounded").expect("region");
        let (left, top, width) = (left as usize, top as usize, width as usize);
        let row = |index: usize| rows[index].chars().collect::<Vec<_>>();
        assert_eq!(row(top)[left], '╭');
        assert_eq!(row(top)[left + width - 1], '╮');
        let frame_h = 2 + 2 * 2 + 1;
        assert_eq!(row(top + frame_h - 1)[left], '╰');
        assert_eq!(row(top + frame_h - 1)[left + width - 1], '╯');
        let pad_row: String = rows[top + 1]
            .chars()
            .skip(left + 1)
            .take(width - 2)
            .collect();
        assert!(pad_row.trim().is_empty(), "inner top padding row");
        assert!(rows[top + 3].contains("rounded"));
    }

    #[test]
    fn narrow_one_column_falls_back_and_home_border_stays_default() {
        let mut narrow = NativeView::new(1, 10);
        narrow.set_session_route(true);
        assert_eq!(narrow.render_typed("x", &[], false, &[]).len(), 10);
        assert_eq!(narrow.composer_region("x"), None);

        let mut home = NativeView::new(80, 30);
        home.set_session_route(false);
        let default_rows = home.render_typed("hi", &[], false, &[]);
        assert!(default_rows.iter().any(|row| row.contains('┃')));
        assert!(default_rows.iter().any(|row| row.contains('╹')));

        let mut rounded = NativeView::new(80, 30);
        rounded.set_session_route(false);
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.preset = crate::native_box_style::RadiusPreset::Rounded;
        rounded.set_box_appearance(appearance);
        let rounded_rows = rounded.render_typed("hi", &[], false, &[]);
        assert!(rounded_rows.iter().any(|row| row.contains('╭')));
        assert!(rounded_rows.iter().any(|row| row.contains('╰')));
        assert!(!rounded_rows.iter().any(|row| row.contains('┃')));
    }

    /// The sidebar is a local pane for `compose_frame`, while its published
    /// regions are screen-absolute. This exercises the real NativeView render
    /// path at a wide terminal and catches both coordinate conventions:
    /// regions must begin in the painted text cell, never at the pane origin,
    /// and must remain contained by the viewport.
    #[test]
    fn wide_sidebar_frame_and_regions_share_bounds_for_each_padding() {
        for padding in 0..=4u8 {
            let mut view = NativeView::new(148, 20);
            view.set_session_route(true);
            let mut appearance = crate::native_box_style::BoxAppearance::default();
            appearance.overrides.insert(
                crate::native_box_style::BoxId::Sidebar,
                crate::native_box_style::BoxOverride {
                    border_style: Some(crate::native_box_style::BorderStyle::Heavy),
                    padding: Some(padding),
                    ..Default::default()
                },
            );
            view.set_box_appearance(appearance);
            let rows = view.render_typed("draft", &[], false, &[]);
            let presentation = view.presentation();
            let left = presentation.sidebar_offset.expect("wide sidebar");
            let width = presentation.sidebar_width;
            assert_eq!(width, 42);
            let chars: Vec<Vec<char>> = rows.iter().map(|row| row.chars().collect()).collect();
            assert_eq!(chars.len(), 20);
            assert_eq!(
                chars[0][usize::from(left)],
                '┏',
                "padding {padding}: top-left"
            );
            assert_eq!(
                chars[0][usize::from(left + width - 1)],
                '┓',
                "padding {padding}: top-right"
            );
            // The shell's final row is reserved for the shared footer; the
            // actual sidebar component therefore ends at render_height - 2.
            let frame_bottom = chars.len() - 2;
            assert_eq!(
                chars[frame_bottom][usize::from(left)],
                '┗',
                "padding {padding}: bottom-left"
            );
            assert_eq!(
                chars[frame_bottom][usize::from(left + width - 1)],
                '┛',
                "padding {padding}: bottom-right"
            );

            let regions: Vec<_> = view
                .ui_regions()
                .into_iter()
                .filter(|region| region.x >= left)
                .collect();
            assert!(!regions.is_empty(), "padding {padding}: sidebar regions");
            let expected_x = left + 1 + u16::from(padding);
            let expected_width = width - 2 - 2 * u16::from(padding);
            for (index, region) in regions.into_iter().enumerate() {
                assert_eq!(region.x, expected_x, "padding {padding}: region x");
                assert_eq!(region.y, 1 + index as u16, "padding {padding}: region y");
                assert_eq!(
                    region.width, expected_width,
                    "padding {padding}: region width"
                );
                assert!(region.x < 148);
                assert!(u32::from(region.x) + u32::from(region.width) <= 148);
                assert!(
                    region.y > 0 && usize::from(region.y) < frame_bottom,
                    "padding {padding}: region avoids border rows"
                );
            }
        }
    }

    /// The manually toggled sidebar uses the same absolute placement when
    /// the pane is overlaid on a sub-wide terminal (no inline layout slot).
    /// This catches regressions where the local pane geometry is accidentally
    /// treated as a full-screen rectangle.
    #[test]
    fn toggled_sidebar_at_subwide_width_stays_contained() {
        let mut view = NativeView::new(100, 12);
        view.set_session_route(true);
        view.toggle_sidebar();
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.overrides.insert(
            crate::native_box_style::BoxId::Sidebar,
            crate::native_box_style::BoxOverride {
                border_style: Some(crate::native_box_style::BorderStyle::Double),
                padding: Some(4),
                ..Default::default()
            },
        );
        view.set_box_appearance(appearance);
        let rows = view.render_typed("draft", &[], false, &[]);
        let left = view.presentation().sidebar_offset.expect("toggled sidebar");
        let width = view.presentation().sidebar_width;
        let first: Vec<char> = rows[0].chars().collect();
        assert_eq!(first[usize::from(left)], '╔');
        assert_eq!(first[usize::from(left + width - 1)], '╗');
        let frame_bottom = rows.len() - 2;
        let bottom: Vec<char> = rows[frame_bottom].chars().collect();
        assert_eq!(bottom[usize::from(left)], '╚');
        assert_eq!(bottom[usize::from(left + width - 1)], '╝');
        assert_eq!(rows.len(), 12);
        for region in view
            .ui_regions()
            .into_iter()
            .filter(|region| region.x >= left)
        {
            assert!(u32::from(region.x) + u32::from(region.width) <= 100);
            assert!(usize::from(region.y) < frame_bottom);
            assert!(region.width > 0);
        }
    }
}

#[cfg(test)]
mod footer_layout_tests {
    use super::*;

    #[test]
    fn configurable_menu_padding_moves_content_without_moving_outer_modal() {
        let mut view = NativeView::new(100, 32);
        view.open_command_palette(false);
        let baseline = view.modal_presentation();
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.overrides.insert(
            crate::native_box_style::BoxId::Menu,
            crate::native_box_style::BoxOverride {
                padding: Some(2),
                ..Default::default()
            },
        );
        view.set_box_appearance(appearance);
        let padded = view.modal_presentation();
        assert_eq!(
            (padded.x, padded.y, padded.width),
            (baseline.x, baseline.y, baseline.width)
        );
        assert_eq!(
            padded.content_width,
            baseline.content_width.saturating_sub(4)
        );
        assert_eq!(padded.content_y, baseline.content_y + 2);
        view.render_typed("", &[], false, &[]);
        let regions: Vec<_> = view.ui_regions().into_iter().filter(|r| r.modal).collect();
        assert!(!regions.is_empty());
        assert_eq!(regions[0].x, baseline.x + 4);
        assert_eq!(regions[0].y, baseline.content_y + 2);
        assert_eq!(
            padded.content_point(regions[0].x, regions[0].y, view.modal_content_height()),
            Some((0, 0))
        );
        assert_eq!(
            padded.content_point(
                padded.content_x - 1,
                padded.content_y,
                view.modal_content_height()
            ),
            None
        );
        assert!(regions
            .iter()
            .all(|r| r.y < 31 && r.x + r.width <= padded.x + padded.width));
        view.close_command_palette();
        assert_eq!(
            view.modal_presentation().content_width,
            baseline.content_width,
            "Menu override must not change Dialog padding"
        );
    }

    #[test]
    fn configurable_dialog_padding_bounds_permission_content_and_footer() {
        let mut view = NativeView::new(80, 20);
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.overrides.insert(
            crate::native_box_style::BoxId::Dialog,
            crate::native_box_style::BoxOverride {
                padding: Some(3),
                ..Default::default()
            },
        );
        view.set_box_appearance(appearance);
        let modal = view.modal_presentation();
        let content_height = view.modal_content_height();
        assert_eq!(modal.content_x, modal.x + 5);
        assert_eq!(modal.content_y, modal.y + 4);
        assert_eq!(
            modal.content_point(modal.content_x + 2, modal.content_y + 1, content_height),
            Some((2, 1))
        );
        assert_eq!(
            modal.content_point(modal.x + 1, modal.content_y + 1, content_height),
            None
        );
        assert_eq!(
            modal.content_point(modal.content_x, 19, content_height),
            None
        );
        for (cols, rows) in [(0, 0), (4, 3), (10, 5)] {
            view.resize(cols, rows);
            let modal = view.modal_presentation();
            assert!(modal.content_x <= cols);
            assert!(view.modal_content_height() == 0);
        }
    }

    #[test]
    fn modal_underlay_snapshot_preserves_composed_cells_and_clears_after_close() {
        let mut view = NativeView::new(80, 20);
        view.set_session_route(true);
        let baseline = view.render_typed("draft", &[], false, &[]);
        assert!(view.modal_underlay_rows().is_empty());
        let overlay = vec!["Visible modal".to_owned(), "Modal action".to_owned()];
        let painted = view.render_typed("draft", &[], false, &overlay);
        let underlay = view.modal_underlay_rows();
        assert_eq!(underlay.len(), baseline.len());
        assert_eq!(
            underlay[..baseline.len() - 1],
            baseline[..baseline.len() - 1]
        );
        assert_ne!(painted, underlay);
        view.render_typed("draft", &[], false, &[]);
        assert!(view.modal_underlay_rows().is_empty());
    }

    #[test]
    fn project_directory_and_loader_share_only_the_composer_footer_row() {
        let mut view = NativeView::new(72, 20);
        view.set_session_route(true);
        view.set_project_directory("/tmp/工作🦀/project".to_owned());
        view.set_loading(true); // deprecated no-op: frame argument is authority
        let rows = view.render_typed("draft", &[], true, &[]);
        assert_eq!(rows.len(), 20);
        // CP-11: `prompt.footer.status` lives in the composer footer slot
        // (`prompt.footer`, `index.tsx:1901-1967`) and paints exactly one
        // branch, so a running session replaces the idle directory there with
        // the scanner + interrupt label.
        let composer_footer = rows.len() - 2;
        assert!(
            rows[composer_footer].contains("interrupt"),
            "running status: {:?}",
            rows[composer_footer]
        );
        // No transcript-header status: the running fact is only this row.
        assert!(!rows[..composer_footer]
            .iter()
            .any(|row| row.contains("Thinking…")));
        let idle = view.render_typed("draft", &[], false, &[]);
        assert!(
            idle[composer_footer].contains("/tmp/") || idle[composer_footer].contains("project"),
            "idle composer footer shows the directory: {:?}",
            idle[composer_footer]
        );
        assert!(!idle[composer_footer].contains("Thinking"));
        // FOOTER-CHROME: upstream paints exactly ONE directory row in the
        // bottom chrome — the prompt footer location slot
        // (`prompt/index.tsx:1943-1961`, idle only) — so the shared shell row
        // never repeats the path in either state (`mini/footer.width.ts:31-46`
        // statusline groups carry no directory cell). The transcript header's
        // workspace identity row is top chrome, outside this contract.
        assert!(
            !rows[19].contains("/tmp/") && !rows[19].contains("project"),
            "shell footer must not duplicate the directory: {:?}",
            rows[19]
        );
        assert_eq!(
            rows[18..].iter().filter(|row| row.contains("project")).count(),
            0,
            "running bottom chrome paints no directory row: {:?}",
            &rows[18..]
        );
        assert_eq!(
            idle[18..].iter().filter(|row| row.contains("project")).count(),
            1,
            "idle bottom chrome paints the directory exactly once: {:?}",
            &idle[18..]
        );
    }

    // Usability contract proposal (RED): active Thinking belongs to the
    // bounded conversation/composer column, not the global shell row beneath
    // the inline right sidebar.  The implementation wave must supersede the
    // older footer-only assertions above through independent review; these
    // tests intentionally fail against the current renderer.
    #[test]
    fn usability_thinking_is_visible_in_main_pane_at_wide_140() {
        let mut view = NativeView::new(140, 20);
        view.set_session_route(true);
        let rows = view.render_typed("draft", &[], true, &[]);
        let main_width = usize::from(view.presentation().main_width);
        let status = rows
            .iter()
            .enumerate()
            .find_map(|(y, row)| row.find("interrupt").map(|x| (x, y)))
            .expect("busy native session must expose the running status");
        assert!(
            status.0 < main_width,
            "running status must be in main pane: {status:?} main_width={main_width}"
        );
        assert!(
            status.1 < rows.len() - 1,
            "running status must not be the global footer row"
        );
        assert!(
            !rows.iter().any(|row| row.contains("Thinking…")),
            "no transcript-header status: {rows:?}"
        );
    }

    #[test]
    fn usability_thinking_is_visible_in_main_pane_at_wide_121() {
        let mut view = NativeView::new(121, 20);
        view.set_session_route(true);
        let rows = view.render_typed("draft", &[], true, &[]);
        let main_width = usize::from(view.presentation().main_width);
        let status = rows
            .iter()
            .enumerate()
            .find_map(|(y, row)| row.find("interrupt").map(|x| (x, y)))
            .expect("busy native session must expose the running status");
        assert!(
            status.0 < main_width,
            "running status must be in main pane: {status:?} main_width={main_width}"
        );
        assert!(
            status.1 < rows.len() - 1,
            "running status must not be the global footer row"
        );
        assert!(
            !rows.iter().any(|row| row.contains("Thinking…")),
            "no transcript-header status: {rows:?}"
        );
    }

    #[test]
    fn usability_narrow_overlay_hides_thinking_behind_right_sidebar() {
        let mut view = NativeView::new(120, 20);
        view.set_session_route(true);
        view.toggle_sidebar();
        let idle = view.render_typed("draft", &[], false, &[]);
        let rows = view.render_typed("draft", &[], true, &[]);
        let right_start = usize::from(view.presentation().sidebar_offset.expect("toggled sidebar"));
        assert!(
            rows.iter().zip(idle.iter()).all(|(busy_row, idle_row)| {
                busy_row
                    .chars()
                    .skip(right_start)
                    .eq(idle_row.chars().skip(right_start))
            }),
            "busy Thinking must not paint or alter any cell in the narrow right overlay"
        );
        assert!(
            rows.iter()
                .zip(idle.iter())
                .any(|(busy_row, idle_row)| busy_row != idle_row),
            "the running status must change the main pane"
        );
    }

    #[test]
    fn modal_bounds_reserve_footer_and_hit_regions_stay_above_it() {
        let mut view = NativeView::new(80, 12);
        view.set_session_route(true);
        let frame = view.render_typed("", &[], true, &["Accept".to_owned(), "Cancel".to_owned()]);
        assert_eq!(frame.len(), 12);
        // The running fact is a main-pane composer-footer change; the shell
        // footer row is identical in both states.
        let idle = view.render_typed("", &[], false, &["Accept".to_owned(), "Cancel".to_owned()]);
        assert!(frame[..11]
            .iter()
            .zip(idle[..11].iter())
            .any(|(busy_row, idle_row)| busy_row != idle_row));
        assert_eq!(frame[11], idle[11], "the shell footer must not carry it");
        let modal = view.modal_presentation();
        assert!(
            modal
                .y
                .saturating_add(modal.content_y.saturating_sub(modal.y))
                < 11
        );
        assert!(view
            .ui_regions()
            .iter()
            .filter(|r| r.modal)
            .all(|r| r.y < 11));
    }

    #[test]
    fn oversized_generic_overlay_preserves_footer_and_has_no_footer_hit_region() {
        let mut view = NativeView::new(48, 7);
        view.set_session_route(true);
        view.set_overlay_roles(vec![crate::native_ui_style::Role::Selected; 64]);
        let overlay = (0..64)
            .map(|index| format!("Choice {index}"))
            .collect::<Vec<_>>();
        let rows = view.render_typed("", &[], true, &overlay);
        assert_eq!(rows.len(), 7);
        let idle_rows = view.render_typed("", &[], false, &overlay);
        // A 7-row frame clips the composer, so no status row is guaranteed to
        // be paintable here; what must hold is that busy never moves into the
        // shared shell footer.
        assert_eq!(
            rows[6], idle_rows[6],
            "the shell footer must not own the running status"
        );
        assert!(view
            .ui_regions()
            .iter()
            .filter(|region| region.modal)
            .all(|region| region.y < 6));
    }

    /// Grid integrity for the initial conversation page: every painted row
    /// occupies exactly the terminal width at wide, mid and cramped sizes, on
    /// both the home and session routes. A row that overflows here is what
    /// bleeds the composer/logo into the sidebar or wraps the terminal.
    #[test]
    fn initial_frame_rows_never_overflow_the_grid() {
        for cols in 20u16..=200 {
            for rows in [7u16, 12, 20, 24, 30, 40] {
                for route in [false, true] {
                    let mut view = NativeView::new(cols, rows);
                    view.set_session_route(route);
                    let draft = if cols % 3 == 0 {
                        "a long single-line draft that has to clip inside the composer box"
                    } else {
                        ""
                    };
                    let frame = view.render_typed(draft, &[], false, &[]);
                    assert_eq!(frame.len(), usize::from(rows), "row count at {cols}x{rows} route={route}");
                    for (index, row) in frame.iter().enumerate() {
                        let mut cells = 0usize;
                        crate::native_view_layout::visit_unpadded_cells(row, row.len(), |_, width| cells += width);
                        assert_eq!(
                            cells,
                            usize::from(cols),
                            "row {index} width at {cols}x{rows} route={route}: {row:?}"
                        );
                    }
                    // The composer must not be laid out beyond its own column:
                    // a region that escapes `main_width` paints over the
                    // sidebar and is exactly the grid overflow users see on
                    // the empty conversation page.
                    if route {
                        if let Some((x, y, w, h)) = view.composer_region(draft) {
                            let main = usize::from(view.presentation().main_width);
                            assert!(
                                usize::from(x).saturating_add(usize::from(w)) <= main,
                                "composer region escapes main column at {cols}x{rows}: x={x} w={w} main={main}"
                            );
                            assert!(
                                usize::from(y).saturating_add(usize::from(h)) <= usize::from(rows),
                                "composer region escapes the frame at {cols}x{rows}: y={y} h={h}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unknown_context_limit_does_not_render_zero_percentage_capacity() {
        let mut view = NativeView::new(140, 24);
        view.set_context_window(None);
        view.set_usage(10, 4, None, None);
        view.set_session_route(true);
        let rows = view.render_typed("", &[], false, &[]).join("\n");
        assert!(!rows.contains("window=0"));
        assert!(!rows.contains("0%"));
    }

    #[test]
    fn active_busy_frame_has_footer_loader_only_not_composer_loader_region() {
        let mut view = NativeView::new(80, 20);
        view.set_session_route(true);
        let rows = view.render_typed("draft", &[], true, &[]);
        assert_eq!(
            rows.iter().filter(|row| row.contains("Thinking")).count(),
            0,
            "no transcript-header status"
        );
        // The running fact is the prompt footer row directly beneath the
        // composer, never the shared shell footer.
        let composer_footer = rows.len() - 2;
        assert!(
            rows[composer_footer].contains("interrupt"),
            "running status row: {:?}",
            rows[composer_footer]
        );
        assert!(!rows[rows.len() - 1].contains("interrupt"));
        assert!(view.composer_region("draft").is_some());
        let idle = view.render_typed("draft", &[], false, &[]);
        assert!(idle.iter().all(|row| !row.contains("interrupt")));
        assert!(view.composer_region("draft").is_some());
    }

    #[test]
    fn compact_busy_frames_keep_composer_region_for_loader_fallback() {
        for height in [1_u16, 2, 3] {
            let mut view = NativeView::new(80, height);
            view.set_session_route(true);
            let rows = view.render_typed("draft", &[], true, &[]);
            assert_eq!(rows.len(), usize::from(height));
            if height >= 4 {
                assert!(
                    rows.iter().any(|row| row.contains("Thinking")),
                    "main Thinking remains visible at height {height}"
                );
            }
            assert!(view.composer_region("draft").is_some(), "height {height}");
        }
    }

    #[test]
    fn footer_directory_tail_keeps_selected_project_name_visible() {
        // FOOTER-CHROME: the directory row is the composer footer row — the
        // single upstream location row (`prompt/index.tsx:1943-1961`); the
        // shared shell row no longer repeats it.
        let mut first = NativeView::new(64, 20);
        first.set_workspace("/very/long/root/selected-alpha".to_owned());
        let alpha_frame = first.render_typed("", &[], false, &[]);
        let alpha = alpha_frame[alpha_frame.len() - 2].clone();
        let mut second = NativeView::new(64, 20);
        second.set_workspace("/very/long/root/selected-beta".to_owned());
        let beta_frame = second.render_typed("", &[], false, &[]);
        let beta = beta_frame[beta_frame.len() - 2].clone();
        assert!(alpha.contains("selected-alpha"));
        assert!(beta.contains("selected-beta"));
        assert_ne!(alpha, beta);
        assert_eq!(alpha.chars().count(), 64);
        let mut narrow = NativeView::new(18, 20);
        narrow.set_workspace("/長い/プロジェクト🦀/名前".to_owned());
        let narrow_frame = narrow.render_typed("", &[], false, &[]);
        let row = narrow_frame[narrow_frame.len() - 2].clone();
        // The composer footer row is cell-exact to its own main-column width
        // (the shell footer below it owns the full terminal row); wide
        // characters make chars() understate the cell count.
        let cells = {
            let mut cells = 0usize;
            crate::native_view_layout::visit_unpadded_cells(&row, usize::from(u16::MAX), |_, width| {
                cells += width;
            });
            cells
        };
        assert_eq!(
            cells,
            usize::from(narrow.presentation().main_width),
            "composer footer row is cell-exact: {row:?}"
        );
        // The bounded tail helper keeps the selected project's basename with
        // an ellipsis prefix when the confirmed directory exceeds the segment
        // (`footer_directory`, the composer footer row's fallback and the
        // home location row's projector). The basename is 14 cells, so a
        // 16-cell segment keeps it whole behind the ellipsis.
        let clipped = footer_directory("/very/long/root/selected-alpha", 16);
        assert!(clipped.contains("selected-alpha"), "tail: {clipped:?}");
        let tighter = footer_directory("/very/long/root/selected-alpha", 12);
        assert!(tighter.starts_with('…'), "ellipsis prefix: {tighter:?}");
        assert!(tighter.ends_with("alpha"), "tail keeps the name suffix: {tighter:?}");
    }

    // FOOTER-CHROME: the bottom chrome renders the project path exactly once
    // (the composer footer row — upstream's single prompt footer location
    // slot, `prompt/index.tsx:1943-1961`), separates the statusline hint
    // groups with upstream's muted ` · ` separator
    // (`mini/footer.width.ts:63-73`, `mini/footer.view.tsx:990-997`), and
    // trails the version chrome right like the upstream home footer's
    // trailing version cell (`feature-plugins/home/footer.tsx:104-115`).
    #[test]
    fn footer_chrome_path_renders_once_and_hints_separate_at_140x40() {
        let mut view = NativeView::new(140, 40);
        view.set_session_route(true);
        view.set_workspace("/private/tmp/p1-ui-session3/project".to_owned());
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("shift+tab".to_owned()));
        let frame = view.render_typed("", &[], false, &[]);
        assert_eq!(frame.len(), 40);
        let composer_footer = frame[frame.len() - 2].clone();
        let shell_row = frame[frame.len() - 1].clone();
        assert!(
            composer_footer.contains("/private/tmp/p1-ui-session3/project"),
            "composer footer carries the path: {composer_footer:?}"
        );
        assert_eq!(
            frame[frame.len() - 2..]
                .iter()
                .filter(|row| row.contains("p1-ui-session3"))
                .count(),
            1,
            "bottom chrome paints the path exactly once: {:?}",
            &frame[frame.len() - 2..]
        );
        assert!(
            !shell_row.contains("p1-ui-session3"),
            "shell row must not repeat the path: {shell_row:?}"
        );
        assert!(
            shell_row.contains("shift+tab agents · ctrl+p commands"),
            "hint groups join with the upstream separator: {shell_row:?}"
        );
        assert!(
            shell_row.trim_end().ends_with(env!("CARGO_PKG_VERSION")),
            "version chrome trails right: {shell_row:?}"
        );
    }

    #[test]
    fn footer_chrome_path_renders_once_and_anchors_at_the_rail_at_80x24() {
        let mut view = NativeView::new(80, 24);
        view.set_session_route(true);
        view.set_workspace("/private/tmp/p1-ui-capture/project".to_owned());
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("shift+tab".to_owned()));
        let frame = view.render_typed("", &[], false, &[]);
        assert_eq!(frame.len(), 24);
        let composer_footer = frame[frame.len() - 2].clone();
        let shell_row = frame[frame.len() - 1].clone();
        assert!(
            composer_footer.contains("/private/tmp/p1-ui-capture/project"),
            "composer footer carries the path: {composer_footer:?}"
        );
        assert!(
            !shell_row.contains("p1-ui-capture"),
            "shell row must not repeat the path: {shell_row:?}"
        );
        // The path anchors at the rail column: the composer footer row shares
        // the composer's 2-cell inset, exactly like the `┃` rail above it
        // (`prompt/index.tsx:1683-1694` left border + padding), at every
        // width.
        assert!(
            composer_footer.starts_with("  /private/tmp"),
            "path anchors at the rail column: {composer_footer:?}"
        );
        assert!(
            shell_row.contains("shift+tab agents · ctrl+p commands"),
            "hint groups join with the upstream separator: {shell_row:?}"
        );
    }

    #[test]
    fn footer_statusline_groups_join_with_the_upstream_separator() {
        // `mini/footer.width.ts:63-73`: groups join ` · ` (mono builds ` - `);
        // parts inside one group concatenate. The usage/cost list leads; the
        // `agents` hint exists only when the live/status branch is empty
        // (`footer.tsx:99-108`), the `commands` hint is its sibling.
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("shift+tab".to_owned()));
        view.set_context_window(Some(5_609));
        view.set_usage(1_234, 0, None, None);
        let row = view.render_typed("", &[], false, &[]).pop().unwrap();
        assert!(
            row.contains("1.2K (22%) · ctrl+p commands"),
            "usage group leads the statusline: {row:?}"
        );
        let mut idle = NativeView::new(120, 32);
        idle.set_session_route(true);
        idle.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("shift+tab".to_owned()));
        let row = idle.render_typed("", &[], false, &[]).pop().unwrap();
        assert!(
            row.contains("shift+tab agents · ctrl+p commands"),
            "hint groups join with the upstream separator: {row:?}"
        );
    }

    // FOOTER-CHROME: the home footer band is the terminal's true bottom at
    // every height — content row plus top/bottom padding, nothing below
    // (`feature-plugins/home/footer.tsx:82-101`; band docking
    // `routes/home.tsx:106-108`).
    #[test]
    fn home_footer_band_docks_at_the_bottom_at_24_and_40_rows() {
        use super::*;
        for (cols, rows) in [(80_u16, 24_u16), (140_u16, 40_u16)] {
            let mut view = NativeView::new(cols, rows);
            view.set_session_route(false);
            view.set_workspace("/fixture/project".into());
            let frame = view.render("", &[], false, &[]);
            assert_eq!(frame.len(), usize::from(rows));
            let footer_rows = usize::from(view.home_footer_rows());
            assert_eq!(footer_rows, 3, "tall terminals pad the band at {cols}x{rows}");
            let body_end = usize::from(rows) - footer_rows;
            let version_row = body_end + 1;
            assert!(
                frame[version_row].contains(env!("CARGO_PKG_VERSION")),
                "version docks at the bottom band at {cols}x{rows}: {:?}",
                frame[version_row]
            );
            assert!(frame[body_end].trim().is_empty(), "band top padding: {cols}x{rows}");
            assert!(frame[body_end + 2].trim().is_empty(), "band bottom padding: {cols}x{rows}");
            for (index, row) in frame.iter().enumerate().skip(version_row + 1) {
                assert!(
                    row.trim().is_empty(),
                    "nothing paints below the docked band at {cols}x{rows} row {index}: {row:?}"
                );
            }
        }
    }

    // FOOTER-CHROME: upstream centers the home prompt block
    // (`routes/home.tsx:80-105` `alignItems="center"` + `maxWidth={75}`) and
    // the prompt footer location row lives INSIDE that centered block
    // (`prompt/index.tsx:1898-1961`), so the home path anchor follows the
    // centered prompt at every width — col 3 at 80 cols, col 33 at 140 — the
    // same `div_ceil` centering `native_home.rs` documents for Yoga's rounded
    // spacer split.
    #[test]
    fn home_footer_path_follows_the_centered_prompt_anchor() {
        use super::*;
        for (cols, expected_left) in [(80_u16, 3_usize), (140_u16, 33_usize)] {
            let mut view = NativeView::new(cols, 40);
            view.set_session_route(false);
            view.set_workspace("/fixture/project".into());
            let frame = view.render("", &[], false, &[]);
            let path_row = frame
                .iter()
                .position(|row| row.contains("ctrl+p commands"))
                .expect("home path row renders");
            let leading = frame[path_row].len() - frame[path_row].trim_start().len();
            assert_eq!(
                leading, expected_left,
                "home path anchor at {cols} cols: {:?}",
                frame[path_row]
            );
        }
    }

    #[test]
    fn footer_short_directory_keeps_status_at_the_right_edge() {
        let mut view = NativeView::new(64, 20);
        view.set_workspace("/x".to_owned());
        let idle = view.render_typed("", &[], false, &[]).pop().unwrap();
        assert_eq!(idle.chars().count(), 64);
        assert!(idle.ends_with(&format!("{}  ", env!("CARGO_PKG_VERSION"))));
        let busy = view.render_typed("", &[], true, &[]).pop().unwrap();
        assert_eq!(busy.chars().count(), 64);
        assert!(busy.ends_with(&format!("{}  ", env!("CARGO_PKG_VERSION"))));
    }

    // CP-11 (`index.tsx:1901-1967`): the `prompt.footer.status` Switch paints
    // exactly one branch, so a running session replaces the idle directory
    // with the scanner + interrupt label in the composer footer slot while
    // keeping the frame geometry.
    #[test]
    fn cp11_running_status_replaces_idle_directory() {
        let mut view = NativeView::new(80, 24);
        view.set_session_route(true);
        view.set_workspace("/x".to_owned());
        let composer_footer = |rows: &[String]| rows[rows.len() - 2].clone();
        let idle = composer_footer(&view.render_typed("", &[], false, &[]));
        assert!(
            idle.contains("/x"),
            "idle composer footer shows the directory: {idle:?}"
        );
        assert!(
            !idle.contains("interrupt"),
            "idle composer footer has no status: {idle:?}"
        );
        let running = composer_footer(&view.render_typed("", &[], true, &[]));
        assert!(
            running.contains("interrupt"),
            "running composer footer shows the interrupt label: {running:?}"
        );
        assert!(
            !running.contains("/x"),
            "running status replaces the directory: {running:?}"
        );
        // Mutually exclusive labels, identical geometry.
        assert_eq!(idle.chars().count(), 80);
        assert_eq!(running.chars().count(), 80);
        // The static marker is used when animations are disabled.
        view.set_rail_status_clock(false, 0);
        let static_running = composer_footer(&view.render_typed("", &[], true, &[]));
        assert!(
            static_running.contains("[⋯]"),
            "animations off paints the static marker: {static_running:?}"
        );
    }

    // CP-08 (`index.tsx:1537-1567`): the live prompt labels go through the
    // ported memo transition, so a catalogue reload retains the previous model
    // label instead of dropping to the status summary.
    #[test]
    fn cp08_catalog_load_retains_previous_prompt_display() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.set_composer_model("gpt-4.1", "openai");
        view.set_composer_catalog_loading(true);
        let rows = view.render_typed("draft", &[], false, &[]);
        assert!(
            rows.join("\n").contains("gpt-4.1"),
            "load retains the previous model label: {}",
            rows.join("\n")
        );
        view.set_composer_catalog_loading(false);
        view.set_composer_model("claude-opus-4", "anthropic");
        assert!(
            view.render_typed("draft", &[], false, &[])
                .join("\n")
                .contains("claude-opus-4"),
            "resolution replaces the label once the catalogue reloads"
        );
    }

    // CP-11: the idle composer footer routes the directory through the rail's
    // own status projection (`status_slot` -> Location, `index.tsx:1935-1964`),
    // and the streaming/retry chrome keeps the scanner live.
    #[test]
    fn cp11_location_slot_and_prompt_turn_chrome_drive_the_composer_status_text() {
        let mut view = NativeView::new(80, 24);
        view.set_workspace("/selected/project".to_owned());
        let idle = view.composer_status_text(false);
        assert!(
            idle.contains("/selected/project"),
            "idle base is the rail location slot: {idle:?}"
        );
        assert!(!idle.contains("interrupt"), "idle has no scanner: {idle:?}");
        let running = view.composer_status_text(true);
        assert!(
            running.contains("interrupt"),
            "running owns the scanner: {running:?}"
        );
        // CP-42: a retained streaming phase keeps the scanner even though the
        // caller's own busy fact cleared (retry frame hold).
        view.set_prompt_turn(true);
        let held = view.composer_status_text(false);
        assert!(
            held.contains("interrupt"),
            "streaming chrome joins the status slot: {held:?}"
        );
        assert_eq!(view.prompt_turn_phase(), crate::native_composer::TurnPhase::Streaming);
        view.set_prompt_turn(false);
        assert_eq!(view.prompt_turn_phase(), crate::native_composer::TurnPhase::Idle);
        assert_eq!(view.composer_status_text(false).contains("interrupt"), false);
    }

    #[test]
    fn cp13_live_interrupt_arm_flips_the_composer_status_label() {
        // CP-13: the composer footer consumes the LIVE arm the loop installs
        // (`prompt/index.tsx:500-531`): unarmed while running shows the base
        // `esc interrupt`, and an armed press flips it to `again to interrupt`.
        let mut view = NativeView::new(80, 24);
        view.set_workspace("/selected/project".to_owned());
        view.set_rail_interrupt(crate::native_status_rail::InterruptArm::default(), 0);
        let unarmed = view.composer_status_text(true);
        assert!(unarmed.contains("interrupt"), "{unarmed:?}");
        assert!(
            !unarmed.contains("again"),
            "unarmed running shows the base label: {unarmed:?}"
        );
        let mut arm = crate::native_status_rail::InterruptArm::default();
        assert_eq!(
            arm.press(0, true, false, true, false, true),
            crate::native_status_rail::InterruptOutcome::Armed(1)
        );
        view.set_rail_interrupt(arm, 0);
        let armed = view.composer_status_text(true);
        assert!(
            armed.contains("again to interrupt"),
            "an armed press flips the label: {armed:?}"
        );
        // The loop expires on the monotonic clock before installing the arm
        // each frame; past the 5000 ms window the label reverts.
        arm.expire_at(crate::native_status_rail::INTERRUPT_EXPIRY_MS);
        view.set_rail_interrupt(arm, crate::native_status_rail::INTERRUPT_EXPIRY_MS);
        let expired = view.composer_status_text(true);
        assert!(
            !expired.contains("again"),
            "the arm expires after 5000 ms: {expired:?}"
        );
    }

    #[test]
    fn cp14_branch_is_appended_to_the_composer_idle_location() {
        // CP-14: the idle status slot is the home-abbreviated directory with
        // the session's live VCS branch appended (`index.tsx:1636-1643`); a
        // non-git directory hides the branch term.
        let mut view = NativeView::new(80, 24);
        view.set_workspace("/selected/project".to_owned());
        view.set_rail_location(Some("main".to_owned()), false);
        let with_branch = view.composer_status_text(false);
        assert!(
            with_branch.contains("/selected/project:main"),
            "the branch is appended: {with_branch:?}"
        );
        view.set_rail_location(None, false);
        let without_branch = view.composer_status_text(false);
        assert!(
            without_branch.contains("/selected/project")
                && !without_branch.contains(':'),
            "no branch hides the term: {without_branch:?}"
        );
    }

    #[test]
    fn borderless_composer_region_reclaims_unframed_content_height() {
        let mut view = NativeView::new(80, 24);
        view.set_session_route(true);
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.overrides.insert(
            crate::native_box_style::BoxId::ChatComposer,
            crate::native_box_style::BoxOverride {
                border_style: Some(crate::native_box_style::BorderStyle::None),
                padding: Some(2),
                ..Default::default()
            },
        );
        view.set_box_appearance(appearance);
        let rows = view.render_typed("draft", &[], false, &[]);
        let region = view
            .composer_region("draft")
            .expect("borderless composer region");
        assert_eq!(region.2, view.presentation().main_width - 4);
        assert!(rows
            .iter()
            .all(|row| !row.contains('┌') && !row.contains('┐')));
        assert!(region.1 + region.3 <= rows.len() as u16);
    }

    #[test]
    fn narrow_conversation_keeps_confirmed_model_and_provider_visible() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.set_model(Some("acme/two-client-fixture".to_owned()));
        view.set_composer_model("Two-client fixture", "acme");
        view.set_workspace("/selected/project".to_owned());
        let messages = [crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            "first reply",
        )];
        let rows = view.render_typed("draft", &messages, false, &[]);
        let joined = rows.join("\n");
        assert!(joined.contains("Two-client fixture"));
        assert!(joined.contains("acme"));
        assert!(joined.contains("first reply"));
        // FOOTER-CHROME: the confirmed directory stays visible in the composer
        // footer row — the single upstream location row
        // (`prompt/index.tsx:1943-1961`); the shell row no longer repeats it.
        assert!(rows
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|row| row.contains("/selected/project")));
        assert!(!rows
            .last()
            .is_some_and(|row| row.contains("/selected/project")));
        assert!(rows.iter().any(|row| row.trim_start().starts_with("┃  draft")));
        let (left, top, width, height) = view.composer_region("draft").unwrap();
        let (cursor_x, cursor_y) = view.chat_cursor("draft", 5).unwrap();
        assert!(cursor_x >= left && cursor_x < left + width);
        assert!(cursor_y > top && cursor_y < top + height);
    }

    #[test]
    fn composer_metadata_renders_only_observed_effort() {
        let mut view = NativeView::new(100, 32);
        view.set_composer_agent(Some("build".into()), None);
        view.set_composer_model("fixture", "openai");
        view.set_composer_effort(Some("high".into()));
        assert!(view
            .render_typed("draft", &[], false, &[])
            .join("\n")
            .contains("high"));
        view.set_composer_effort(None);
        assert!(!view
            .render_typed("draft", &[], false, &[])
            .join("\n")
            .contains("high"));
    }

    #[test]
    fn cp13_footer_line_threads_live_interrupt_into_show_details() {
        // The shared footer's RailFacts carry the live arm, so a second Escape
        // at a narrow width suppresses the detail hints (`show_details`),
        // without changing any other footer text.
        let mut view = NativeView::new(79, 24);
        view.set_session_route(true);
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("tab".to_owned()));
        view.set_rail_interrupt(crate::native_status_rail::InterruptArm::default(), 0);
        let idle = view.footer_line(79, false).0;
        assert!(idle.contains("commands"), "unarmed shows hints: {idle:?}");
        assert!(idle.contains("agents"), "unarmed shows agents: {idle:?}");

        let mut arm = crate::native_status_rail::InterruptArm::default();
        assert_eq!(
            arm.press(0, true, false, true, false, true),
            crate::native_status_rail::InterruptOutcome::Armed(1)
        );
        view.set_rail_interrupt(arm, 0);
        let armed = view.footer_line(79, false).0;
        assert!(
            !armed.contains("commands") && !armed.contains("agents"),
            "armed narrow row drops details: {armed:?}"
        );
        // At 80 columns the details return while the row keeps its chrome.
        let wide = view.footer_line(80, false).0;
        assert!(wide.contains("commands"), "details resume at 80: {wide:?}");
    }

    #[test]
    fn cp13_footer_statusline_span_styles_are_per_span_and_disabled_dim() {
        let mut view = NativeView::new(80, 24);
        view.set_session_route(true);
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("tab".to_owned()));
        view.set_rail_interactive(false);
        let styles = view.footer_statusline_span_styles(80, 10);
        // Four hint halves (tab/agents, ctrl+p/commands) plus one muted group
        // separator, tiled from the row's left inset with no gaps.
        assert_eq!(styles.len(), 5, "{styles:?}");
        assert_eq!(styles[0].0, 2);
        for pair in styles.windows(2) {
            assert_eq!(pair[0].0 + pair[0].2, pair[1].0);
        }
        let dim = styles
            .iter()
            .filter(|(_, _, _, _, attrs)| *attrs & crate::native_ui_style::ATTR_DIM != 0)
            .count();
        assert_eq!(dim, 4, "both halves of both hints are disabled+DIM: {styles:?}");

        // A focused composer removes the DIM override from every span; the
        // text and geometry are unchanged.
        view.set_rail_interactive(true);
        let styles = view.footer_statusline_span_styles(80, 10);
        assert_eq!(styles.len(), 5);
        assert!(
            styles
                .iter()
                .all(|(_, _, _, _, attrs)| *attrs & crate::native_ui_style::ATTR_DIM == 0)
        );
    }

    #[test]
    fn cp13_rendered_composer_footer_paints_interrupt_warning_and_flash() {
        // A real rendered frame applies the per-span styles to the in-body
        // composer footer row (not just the helper in isolation).
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/selected/project".to_owned());
        let mut arm = crate::native_status_rail::InterruptArm::default();
        assert_eq!(
            arm.press(0, true, false, true, false, true),
            crate::native_status_rail::InterruptOutcome::Armed(1)
        );
        let warning_on_row = |view: &NativeView, row: u16| {
            view.context_usage_styles()
                .iter()
                .filter(|(_, r, _, slot, _)| {
                    *r == row && *slot == crate::native_theme_runtime::Slot::Warning
                })
                .copied()
                .collect::<Vec<_>>()
        };

        // Inside the 0.22 s flash window both interrupt spans are warning+bold.
        view.set_rail_interrupt(arm, 0);
        let frame = view.render("draft", &[], true, &[]);
        let row = view.prompt_footer_hit().expect("composer footer row").1;
        let warning = warning_on_row(&view, row);
        assert_eq!(warning.len(), 2, "esc + label are warning spans: {warning:?}");
        assert!(warning.iter().all(|(_, _, _, _, a)| *a & crate::native_ui_style::ATTR_BOLD != 0));
        assert!(
            frame[usize::from(row)].contains("again to interrupt"),
            "armed hint text is unchanged: {:?}",
            frame[usize::from(row)]
        );

        // After the flash the plain warning hue stays until expiry; bold clears.
        view.set_rail_interrupt(arm, crate::native_status_rail::INTERRUPT_FLASH_MS);
        let frame = view.render("draft", &[], true, &[]);
        let row = view.prompt_footer_hit().expect("composer footer row").1;
        let warning = warning_on_row(&view, row);
        assert_eq!(warning.len(), 2);
        assert!(warning.iter().all(|(_, _, _, _, a)| *a & crate::native_ui_style::ATTR_BOLD == 0));
        assert!(
            frame[usize::from(row)].contains("again to interrupt"),
            "styling never rewrites text: {:?}",
            frame[usize::from(row)]
        );
    }

    #[test]
    fn cp14_rendered_composer_footer_location_hover_switches_to_base() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/selected/project".to_owned());
        view.set_rail_location(Some("main".to_owned()), false);
        let frame = view.render("draft", &[], false, &[]);
        let (left, row, _) = view.prompt_footer_hit().expect("composer footer row");
        // Idle location paints muted until hovered.
        let first = view
            .context_usage_styles()
            .iter()
            .find(|(_, r, _, _, _)| *r == row)
            .copied()
            .expect("a style covers the location text");
        assert_eq!(first.3, crate::native_theme_runtime::Slot::TextMuted);
        assert!(
            frame[usize::from(row)].contains("/selected/project:main"),
            "location label text unchanged: {:?}",
            frame[usize::from(row)]
        );

        // Hover the painted row: the same label now paints base, never DIM.
        assert!(view.set_prompt_footer_hover(left, row));
        let frame = view.render("draft", &[], false, &[]);
        let (_, row, _) = view.prompt_footer_hit().expect("composer footer row");
        let base = view
            .context_usage_styles()
            .iter()
            .find(|(_, r, _, _, _)| *r == row)
            .copied()
            .expect("style still covers the row");
        assert_eq!(base.3, crate::native_theme_runtime::Slot::Text);
        assert_eq!(base.4 & crate::native_ui_style::ATTR_DIM, 0);
        assert!(
            frame[usize::from(row)].contains("/selected/project:main"),
            "hovering does not rewrite text: {:?}",
            frame[usize::from(row)]
        );
    }

    #[test]
    fn cp20_rendered_shell_footer_paints_hints_per_span_disabled_dim() {
        let mut view = NativeView::new(80, 24);
        view.set_session_route(true);
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("tab".to_owned()));
        view.set_rail_interactive(false);
        let frame = view.render("draft", &[], false, &[]);
        let footer_row = frame.len().saturating_sub(1) as u16;
        let dim_count = |view: &NativeView, row: u16| {
            view.context_usage_styles()
                .iter()
                .filter(|(_, r, _, _, attrs)| {
                    *r == row && *attrs & crate::native_ui_style::ATTR_DIM != 0
                })
                .count()
        };
        assert_eq!(dim_count(&view, footer_row), 4, "both halves of both hints are DIM");
        // A focused composer removes DIM from every hint span in the real frame.
        view.set_rail_interactive(true);
        let frame = view.render("draft", &[], false, &[]);
        let footer_row = frame.len().saturating_sub(1) as u16;
        assert_eq!(dim_count(&view, footer_row), 0);
    }
}

#[cfg(test)]
mod composer_metadata_regression_tests {
    // COMPOSER-PARITY seam: shell mode short-circuits before the
    // empty-state labels (`metadata.tsx:26`), so a model-less shell prompt
    // (failed fetch / model-less catalogue clears composer_model) keeps the
    // shell/agent label and never leaks "No provider selected Connect a
    // provider" into the row.
    #[test]
    fn shell_mode_with_no_model_keeps_the_shell_label_and_never_leaks_empty_state() {
        let mut view = super::NativeView::new(140, 32);
        view.set_session_route(true);
        view.set_prompt_mode(true);
        view.set_composer_agent(Some("Build".into()), None);
        assert_eq!(
            view.composer_metadata(),
            "Build",
            "shell mode keeps the shell/agent label"
        );
        // Without an agent the shell row is exactly the shell label too.
        let mut bare = super::NativeView::new(140, 32);
        bare.set_session_route(true);
        bare.set_prompt_mode(true);
        assert_eq!(bare.composer_metadata(), "Shell");
        // The normal-mode no-model row is the unconnected empty state.
        let mut normal = super::NativeView::new(140, 32);
        normal.set_session_route(true);
        assert_eq!(
            normal.composer_metadata(),
            "No provider selected Connect a provider"
        );
    }
    #[test]
    fn home_insertion_caret_tracks_prefix_instead_of_line_end() {
        let mut view = super::NativeView::new(100, 32);
        view.set_session_route(false);
        let draft = "界ab\nxy";
        let _ = view.render_typed(draft, &[], false, &[]);
        let (left, top, _, _) = view.composer_region(draft).unwrap();
        assert_eq!(view.home_cursor_at(draft, 0), Some((left + 3, top + 1)));
        assert_eq!(view.home_cursor_at(draft, 3), Some((left + 5, top + 1)));
        assert_eq!(view.home_cursor_at(draft, 4), Some((left + 6, top + 1)));
        assert_eq!(view.home_cursor_at(draft, 6), Some((left + 3, top + 2)));
        assert_eq!(view.home_cursor_at(draft, 7), Some((left + 4, top + 2)));
        assert_eq!(view.home_cursor_at(draft, 1), None);
        assert_eq!(view.home_cursor_at(draft, draft.len() + 1), None);
    }
    use super::*;

    fn configured(width: u16, model: &str, provider: &str) -> NativeView {
        let mut view = NativeView::new(width, 32);
        view.set_session_route(true);
        view.set_composer_agent(Some("builder".into()), Some("balanced".into()));
        view.set_composer_model(model, provider);
        view.set_composer_effort(Some("high".into()));
        view
    }

    #[test]
    fn provider_fallback_boundaries_and_minimum_model_width_match_upstream() {
        let model = format!("{}x", "model".repeat(11));
        for (width, expected, expected_cells, absent) in [
            (115, format!("builder · {model} provider / vendor · balanced · high"), 102, None),
            (114, format!("builder · {model} vendor · balanced · high"), 91, None),
            (104, format!("builder · {model} vendor · balanced · high"), 91, None),
            (103, format!("builder · {model} · balanced · high"), 84, Some("vendor")),
            (44, "builder · modelmod… · balanced · high".to_owned(), 37, Some("provider")),
            (43, "modelmodelmodel… · balanced · high".to_owned(), 34, Some("builder")),
        ] {
            let mut view = configured(width, &model, "provider / vendor");
            let actual = view.composer_metadata();
            assert_eq!(actual, expected, "width {width}");
            assert_eq!(prompt_metadata_cells(&actual), expected_cells, "width {width}");
            if let Some(absent) = absent {
                assert!(!actual.contains(absent), "width {width}: {actual}");
            }
        }
    }

    #[test]
    fn unicode_measurement_truncation_and_provider_fallback_are_cell_aware() {
        assert_eq!(prompt_metadata_cells("界e\u{301}👩‍💻🇺🇳"), 7);
        assert_eq!(truncate_prompt_metadata("界e\u{301}👩‍💻Z", 4), "界e\u{301}…");

        let mut view = NativeView::new(56, 32);
        view.set_composer_agent(Some("builder".into()), None);
        view.set_composer_model("model123456789012345", "供应商名称 / 外部");
        assert_eq!(view.composer_metadata(), "builder · model123456789012345 外部");
    }

    #[test]
    fn chat_cursor_uses_unpadded_rendered_cells_and_unicode_boundaries() {
        let mut view = configured(100, "model", "provider");
        let draft = "界e\u{301}";
        let _ = view.render_typed(draft, &[], false, &[]);
        let (left, top, _, _) = view.composer_region(draft).expect("composer region");
        assert_eq!(view.chat_cursor(draft, draft.len()), Some((left + 6, top + 1)));
        assert_eq!(view.chat_cursor(draft, 1), None, "never split a UTF-8 scalar");
        assert_eq!(view.chat_cursor(draft, 2), None, "never split a UTF-8 scalar");
        assert_eq!(view.chat_cursor(draft, 3), Some((left + 5, top + 1)));
    }

    #[test]
    fn chat_cursor_wraps_long_rows_and_keeps_caret_visible() {
        let mut view = configured(20, "model", "provider");
        let draft = "123456789012345678901234567890";
        let frame = view.render_typed(draft, &[], false, &[]);
        let (left, top, _, height) = view.composer_region(draft).unwrap();
        // LAY-02: at 20 columns the route inset is 1, so the composer box is
        // 18 cells and the rail text budget is 18 - 1 - 2*1 = 15.
        assert_eq!(height, 6);
        assert!(frame[usize::from(top + 1)].contains("123456789012345"));
        assert!(frame[usize::from(top + 2)].contains("678901234567890"));
        assert_eq!(view.chat_cursor(draft, draft.len()), Some((left + 2 + 15, top + 2)));
        let multiline = "one\ntwo";
        let _ = view.render_typed(multiline, &[], false, &[]);
        let (left, top, _, _) = view.composer_region(multiline).unwrap();
        assert_eq!(view.chat_cursor(multiline, multiline.len()), Some((left + 5, top + 2)));
    }

    #[test]
    fn send_hitbox_edges_and_home_cursor_follow_composer_geometry() {
        let mut session = configured(100, "model", "provider");
        let _rows = session.render_typed("draft", &[], false, &[]);
        let (x, y, width) = session.send_button_region("draft").expect("send hitbox");
        assert_eq!(width, 6);
        assert!(session.send_button_hit("draft", x, y));
        assert!(session.send_button_hit("draft", x + width - 1, y));
        assert!(!session.send_button_hit("draft", x.saturating_sub(1), y));
        assert!(!session.send_button_hit("draft", x + width, y));
        assert!(!session.send_button_hit("draft", x, y.saturating_add(1)));

        let mut home = NativeView::new(100, 32);
        home.set_session_route(false);
        home.set_composer_model("model", "provider");
        let draft = "界e\u{301}";
        let _rows = home.render_typed(draft, &[], false, &[]);
        let (left, top, _, _) = home.composer_region(draft).expect("home composer");
        assert_eq!(home.home_cursor(draft), Some((left + 6, top + 1)));
    }
}

fn prompt_metadata_cells(text: &str) -> usize {
    let mut cells = 0;
    crate::native_view_layout::visit_unpadded_cells(text, text.len(), |_, width| {
        cells += width;
    });
    cells
}

fn truncate_prompt_metadata(text: &str, width: usize) -> String {
    if prompt_metadata_cells(text) <= width {
        return text.to_owned();
    }
    match width {
        0 => return String::new(),
        1 => return "…".to_owned(),
        _ => {}
    }
    let mut output = String::new();
    crate::native_view_layout::visit_unpadded_cells(text, width - 1, |glyph, _| {
        output.push_str(glyph);
    });
    while output.chars().last().is_some_and(char::is_whitespace) {
        output.pop();
    }
    output.push('…');
    output
}

#[cfg(test)]
mod context_pointer_regression {
    use super::*;

    #[test]
    fn context_usage_hitbox_tracks_rendered_footer_and_tab_geometry() {
        use crate::native_tabs::{TabOrientation, TabReservation};
        for (cols, rows, orientation) in [
            (100, 30, TabOrientation::Horizontal),
            (150, 32, TabOrientation::Vertical),
        ] {
            let mut view = NativeView::new(cols, rows);
            view.set_session_route(true);
            view.set_tab_reservation(TabReservation::for_view(orientation, cols, rows));
            view.set_context_window(Some(500));
            view.set_usage(120, 30, None, None);
            let draft = "unsent draft";
            let send = view.send_button_region(draft);
            let frame = view.render(draft, &[], false, &[]);
            let (x, y, width) = view.context_usage_region().expect("confirmed indicator drawn");
            assert!(frame[usize::from(y)].contains("150 (30%)"));
            assert!(view.context_usage_hit(x, y));
            assert!(!view.context_usage_hit(x.saturating_sub(1), y));
            assert!(!view.context_usage_hit(x.saturating_add(width), y));
            assert_eq!(send, view.send_button_region(draft));
            view.open_context_usage();
            assert_eq!(view.page(), Page::Context);
            assert!(!view.context_usage_hit(x, y));
        }
    }

    #[test]
    fn cp10_live_right_footer_paints_usage_cost_and_hints() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".to_owned());
        view.set_composer_model("fixture", "openai");
        view.set_context_window(Some(5_609));
        view.set_usage(1_234, 0, None, None);
        view.set_cost(Some(1.23));
        view.set_live_children(2, Some("ses_child".to_owned()));
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("ctrl+x".to_owned()));
        view.render_typed("", &[], false, &[]);
        let frame = view.render_typed("", &[], false, &[]);
        let row = frame.last().unwrap();
        // `formatContextUsage` (`util/session.ts:63-66`) -> `Locale.number`
        // (`util/locale.ts:19-27`): compact `1.2K` tokens +
        // `round(1234/5609*100)=22` percent.
        assert!(row.contains("1.2K (22%)"), "usage row: {row:?}");
        assert!(row.contains("$1.23"), "cost row: {row:?}");
        assert!(!row.contains("Context Usage"), "divergent label removed: {row:?}");
        // The live subagent count is painted by the in-body `prompt.footer`
        // slot (`composer_footer_row`), not the shared shell row.
        assert!(frame.join("\n").contains("2 subagents"), "live counts: {frame:?}");
        // The usage/cost group carries the `/context` click target.
        let (x, y, width) = view.context_usage_region().expect("status group admits a hit");
        assert!(view.context_usage_hit(x, y));
        assert!(width > 0);
    }

    #[test]
    fn cp10_live_footer_commands_hint_and_agents_hint_precedence() {
        // No usage: the empty-status rule shows shortcuts at width >= 44 and
        // the `agents` hint exists only while the live branch is empty
        // (`footer.tsx:57,99-120`).
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".to_owned());
        view.set_rail_shortcuts(Some("ctrl+p".to_owned()), Some("ctrl+x".to_owned()));
        let row = view.render_typed("", &[], false, &[]).pop().unwrap();
        assert!(row.contains("ctrl+p commands"), "commands hint: {row:?}");
        assert!(row.contains("ctrl+x agents"), "agents hint: {row:?}");
    }

    #[test]
    fn context_usage_target_retracts_on_home_and_resize_before_repaint() {
        let mut view = NativeView::new(150, 32);
        view.set_session_route(true);
        view.render("draft", &[], false, &[]);
        assert_eq!(view.context_usage_region(), None);
        view.set_usage(0, 0, None, None);
        view.render("draft", &[], false, &[]);
        let (x, y, _) = view.context_usage_region().expect("measured zero remains visible");
        assert!(view.context_usage_hit(x, y));
        view.set_session_route(false);
        assert_eq!(view.context_usage_region(), None);
        assert!(!view.context_usage_hit(x, y));
        view.set_session_route(true);
        assert!(!view.context_usage_hit(x, y), "rebinding requires a fresh frame");
        view.render("draft", &[], false, &[]);
        assert!(view.context_usage_region().is_some());
        view.resize(80, 24);
        assert_eq!(view.context_usage_region(), None);
        assert!(!view.context_usage_hit(x, y));
    }
}

fn padded(line: &str, width: u16) -> String {
    let padding = (width / 2).min(2);
    format!(
        "{}{}{}",
        " ".repeat(padding as usize),
        fit(line, width.saturating_sub(padding.saturating_mul(2))),
        " ".repeat(padding as usize)
    )
}

/// Session-route sibling of [`padded`]: the container padding is the LAY-02
/// route inset (`routes/session/index.tsx:1513-1515`, full terminal width
/// `< 44 ? 1 : 2`) instead of the fixed two cells. Tiny widths degrade the
/// padding exactly like `padded` so every row stays cell-exact.
fn padded_inset(line: &str, width: u16, inset: u16) -> String {
    let padding = inset.min(width / 2);
    format!(
        "{}{}{}",
        " ".repeat(padding as usize),
        fit(line, width.saturating_sub(padding.saturating_mul(2))),
        " ".repeat(padding as usize)
    )
}

/// Foreground slot for a painted dock span. `DockSurface` is a background
/// fill, which the native painter does not own in this package, so it maps to
/// no foreground span. The span's `bold` flag rides the same
/// `context_usage_styles` channel as an attribute bit, so the active tab title
/// and hint labels stay bold while the muted `esc`/shortcut labels do not.
fn dock_span_slot(style: DockStyle) -> Option<crate::native_theme_runtime::Slot> {
    use crate::native_theme_runtime::Slot;
    match style {
        DockStyle::DockSurface => None,
        DockStyle::TabActive
        | DockStyle::HintLabel
        | DockStyle::TerminalBase
        | DockStyle::ShellBase
        | DockStyle::SubagentBase
        | DockStyle::QueueCount => Some(Slot::Text),
        DockStyle::TabInactive
        | DockStyle::Esc
        | DockStyle::HintShortcut
        | DockStyle::SubagentStatusMuted
        | DockStyle::EmptyBody
        | DockStyle::QueuePreview => Some(Slot::TextMuted),
        DockStyle::TerminalActive
        | DockStyle::TerminalCurrent
        | DockStyle::ShellActive
        | DockStyle::SubagentActive
        | DockStyle::SubagentCurrent
        | DockStyle::SubagentStatusActive => Some(Slot::Primary),
        DockStyle::Border => Some(Slot::Border),
    }
}

/// Scrollbar thumb `(start, len)` from the shared OpenTUI scrollbox model, so
/// the painted bar and the bridge's scroll semantics can never diverge.
pub(crate) fn scrollbar_thumb(viewport: usize, total: usize, offset: usize) -> Option<(u16, u16)> {
    use opencode_rk_opentui_bridge::layout::Rect;
    use opencode_rk_opentui_bridge::scroll::ScrollBox;
    let track = u32::try_from(viewport).ok()?;
    if track == 0 {
        return None;
    }
    let content = u32::try_from(total).ok()?;
    let offset = u32::try_from(offset).ok()?;
    let mut scroll = ScrollBox::new(Rect::new(0, 0, 1, track));
    scroll.set_content_size(1, content);
    scroll.scroll_to_y(offset);
    let thumb = scroll.vertical_thumb(track)?;
    Some((
        u16::try_from(thumb.start).ok()?,
        u16::try_from(thumb.len).ok()?,
    ))
}

/// Honest startup page rows: `enabled` mirrors an actual reachable backend
/// route or an existing local capability; everything else states its exact
/// unsupported reason in `detail`.
pub fn initial_page_rows(backend: bool) -> Vec<PageRow> {
    vec![
        PageRow {
            id: "chat".to_owned(),
            label: "Chat".to_owned(),
            detail: "current transcript".to_owned(),
            enabled: true,
                    directory: None,
        },
        PageRow {
            id: "status".to_owned(),
            label: "Status".to_owned(),
            detail: "connection / model / session snapshot".to_owned(),
            enabled: true,
                    directory: None,
        },
        PageRow {
            id: "mcp".to_owned(),
            label: "MCP".to_owned(),
            detail: if backend {
                "GET /api/mcp snapshot".to_owned()
            } else {
                "unavailable: daemon offline".to_owned()
            },
            enabled: backend,
                    directory: None,
        },
        PageRow {
            id: "models".to_owned(),
            label: "Models".to_owned(),
            detail: if backend {
                "GET /api/models (picker via /models or Commands)".to_owned()
            } else {
                "unavailable: daemon offline".to_owned()
            },
            enabled: backend,
                    directory: None,
        },
        PageRow {
            id: "providers".to_owned(),
            label: "Providers".to_owned(),
            detail: "provider setup via /connect".to_owned(),
            enabled: true,
                    directory: None,
        },
        PageRow {
            id: "workspaces".to_owned(),
            label: "Workspaces".to_owned(),
            detail: if backend {
                "GET /api/workspaces (list only)".to_owned()
            } else {
                "unavailable: daemon offline".to_owned()
            },
            enabled: backend,
                    directory: None,
        },
        PageRow {
            id: "agents".to_owned(),
            label: "Agents".to_owned(),
            detail: "unavailable: no backend route in this build".to_owned(),
            enabled: false,
                    directory: None,
        },
        PageRow {
            id: "theme".to_owned(),
            label: "Theme".to_owned(),
            detail: "unavailable: theme page not wired in this build".to_owned(),
            enabled: false,
                    directory: None,
        },
        PageRow {
            id: "diff".to_owned(),
            label: "Diff".to_owned(),
            detail: "unavailable: no backend route in this build".to_owned(),
            enabled: false,
                    directory: None,
        },
        PageRow {
            id: "context".to_owned(),
            label: "Context".to_owned(),
            detail: "local breakdown only; no live turn attached".to_owned(),
            enabled: true,
                    directory: None,
        },
        PageRow {
            id: "commands".to_owned(),
            label: "Commands".to_owned(),
            detail: "local routes (open with /commands or Ctrl-K)".to_owned(),
            enabled: true,
                    directory: None,
        },
        PageRow {
            id: "help".to_owned(),
            label: "Help".to_owned(),
            detail: "keybinding reference (submit keymap aware)".to_owned(),
            enabled: true,
                    directory: None,
        },
    ]
}

/// Glue-level tests over the REAL part modules (real `SessionView` bounded
/// draft store, real `OwnedWorker` guard the event loop uses). No mirrored
/// boolean logic: each test drives the exact production entrypoints
/// (`bind_commit`, `OwnedWorker::owns`). The full event-loop effect
/// ("stale events never reach the transcript/busy flag") is enforced in
/// `tui_entry::native_loop` exclusively inside `owns_now` branches; its
/// end-to-end proof belongs to the future installed PTY test, not a fake
/// local simulation.
#[cfg(test)]
mod live_diff_panel_tests {
    use super::*;

    #[test]
    fn diff_panel_open_reserves_right_pane_and_paints_patch_rows() {
        let mut view = NativeView::new(140, 40);
        view.set_session_route(true);
        assert!(view.toggle_diff_panel(Some("--- a/main.rs\n+++ b/main.rs\n+new();".to_owned()), false));
        let frame = view.render_typed("draft", &[], false, &[]);
        assert!(view.diff_panel_open());
        assert_eq!(view.presentation().sidebar_offset, Some(70));
        assert!(frame.iter().any(|row| row.contains("Diff viewer")));
        assert!(frame.iter().any(|row| row.contains("+new();")));
        assert!(!frame.iter().any(|row| row.contains("Getting started")));
        view.toggle_diff_panel(None, false);
        assert!(!view.diff_panel_open());
    }

    #[test]
    fn diff_panel_fullscreen_hides_session_width_below_split_threshold() {
        let mut view = NativeView::new(107, 24);
        view.set_session_route(true);
        view.toggle_diff_panel(None, false);
        assert!(view.diff_panel_fullscreen());
        assert_eq!(view.presentation().main_width, 0);
    }

    // LAY-10: the live loop and the paint tests both read `tabs_visible()`, so
    // this asserts the shared decision, not a re-implemented expression. With a
    // 42-cell rail, 150 columns leave the 108 needed to dock the panel (tabs
    // stay); 149 columns force fullscreen (tabs hide). Explicit fullscreen
    // hides them at any width, and closing the panel restores them.
    #[test]
    fn lay10_tabs_visible_only_while_panel_is_docked() {
        use crate::native_tabs::TabOrientation;
        let shell = |cols: u16, rows: u16| {
            TabReservation::for_view_with_width(
                TabOrientation::Vertical, cols, rows, TabReservation::VERTICAL_WIDTH,
            )
        };

        // 150 columns: rail 42 leaves 108 — exactly split-capable. Docked,
        // so the shell is visible and the session column is still painted.
        let docked_shell = shell(150, 40);
        let mut docked = NativeView::new(150, 40);
        docked.set_session_route(true);
        docked.set_tab_reservation(docked_shell);
        assert!(docked.toggle_diff_panel(None, false));
        assert!(!docked.diff_panel_fullscreen());
        assert!(docked.tabs_visible());
        assert!(docked.presentation().main_width > 0);

        // 149 columns: rail 42 leaves 107 — below the split minimum, so the
        // panel is forced fullscreen and the shell hides.
        let hidden_shell = shell(149, 40);
        let mut hidden = NativeView::new(149, 40);
        hidden.set_session_route(true);
        hidden.set_tab_reservation(hidden_shell);
        assert!(hidden.toggle_diff_panel(None, false));
        assert!(hidden.diff_panel_fullscreen());
        assert!(!hidden.tabs_visible());
        assert_eq!(hidden.presentation().main_width, 0);

        // Explicit fullscreen at a wide viewport also hides the shell.
        let mut explicit = NativeView::new(150, 40);
        explicit.set_session_route(true);
        explicit.set_tab_reservation(docked_shell);
        assert!(explicit.toggle_diff_panel(None, true));
        assert!(!explicit.tabs_visible());

        // Closing the panel restores tabs regardless of viewport width.
        explicit.close_diff_panel();
        assert!(explicit.tabs_visible());
        hidden.close_diff_panel();
        assert!(hidden.tabs_visible());

        // The other half of `app.tsx:615-619` is `tabsAvailable`. With no tab
        // shell reserved at all (the default reservation, e.g. a viewport too
        // narrow to fit one) the tabs stay hidden even though no panel is
        // fullscreen — the decision is a conjunction, not just the panel flag.
        let mut no_shell = NativeView::new(150, 40);
        no_shell.set_session_route(true);
        assert!(!no_shell.diff_panel_open(), "no panel is open");
        assert!(!no_shell.tabs_visible(), "no tab shell means no tabs");
    }
}

#[cfg(test)]
mod tests {
    /// SIDE-01: `NativeView` forwards the sidebar title's rename-pending
    /// facts to the status projection that paints the sidebar title
    /// (`routes/session/sidebar.tsx:33-45`): DIM while pending with
    /// animations off, else BOLD.
    #[test]
    fn side01_title_state_forwards_to_status_projection() {
        fn sidebar_title_attr(view: &mut NativeView) -> u32 {
            let frame = view.render("draft", &[], false, &[]);
            let y = match frame.iter().position(|line| line.contains("Titled")) {
                Some(y) => y as u16,
                None => panic!("sidebar title not painted; offset={:?} frame={frame:?}", view.presentation().sidebar_offset),
            };
            let left = view.presentation().sidebar_offset.unwrap();
            view.sidebar_span_styles()
                .iter()
                .find(|(x, row, cells, ..)| {
                    *row == y && *cells as usize >= "Titled".len()
                        && u32::from(*x) >= u32::from(left)
                })
                .or_else(|| {
                    view.sidebar_span_styles()
                        .iter()
                        .find(|(_, row, ..)| *row == y)
                })
                .map(|span| span.4)
                .expect("sidebar title span painted")
        }
        let mut view = NativeView::new(148, 30);
        view.set_session_route(true);
        if view.presentation().sidebar_offset.is_none() {
            view.toggle_sidebar();
        }
        view.set_session_binding(
            Some(opencode_rk_contracts::SessionId::new().to_string()),
            Some("Titled".to_owned()),
            Some(0),
        );
        assert_eq!(sidebar_title_attr(&mut view), crate::native_ui_style::ATTR_BOLD);
        view.set_title_state(true, false);
        assert_eq!(sidebar_title_attr(&mut view), crate::native_ui_style::ATTR_DIM);
        view.set_title_state(true, true);
        assert_eq!(sidebar_title_attr(&mut view), crate::native_ui_style::ATTR_BOLD);
        view.set_title_state(false, false);
        assert_eq!(sidebar_title_attr(&mut view), crate::native_ui_style::ATTR_BOLD);
    }

    /// LAY-15: upstream reserves one row directly below the transcript for the
    /// history-loading / "Jump to latest" line, and that row exists even when no
    /// jump action is present (`routes/session/index.tsx:1570`;
    /// `docs/ui-parity/opencode-ui-parity-kit/audit-layout.md`). The live
    /// transcript render must keep that blank row above the composer regardless
    /// of jump state. Here no jump action is installed at all: with a transcript
    /// that fully fills the body, the row immediately above the composer must
    /// still be blank (before the reservation it would be transcript text).
    #[test]
    fn lay_15_reserved_blank_row_survives_without_jump_action() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(true);
        // One long assistant message yields contiguous content rows with no
        // blank group separators, so a full body really pushes text down to the
        // composer when the action row is not reserved.
        let text = (0..80)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let message = crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            text,
        );
        let _ = view.render_typed("", &[message], false, &[]);

        let classes = view.chat_row_classes();
        let composer_start = classes
            .iter()
            .position(|class| *class == crate::native_view_chat::ChatRowClass::Composer)
            .expect("composer row painted in the live transcript render");
        assert!(composer_start > 0, "a row exists above the composer");
        assert_eq!(
            classes[composer_start - 1],
            crate::native_view_chat::ChatRowClass::Blank,
            "LAY-15: one blank row stays reserved directly above the composer with no jump action: {classes:?}"
        );
    }

    /// LAY-15 ("regardless of jump state"): the reserved blank row must also
    /// survive when a jump action is logically active. Scrolling the transcript
    /// away from the tail is what makes the shell frame show "Jump to latest";
    /// the live transcript render reserves the row unconditionally (it is not
    /// gated on scroll/jump state), so the row directly above the composer must
    /// still be blank here.
    #[test]
    fn lay_15_reserved_blank_row_survives_when_scrolled_away_from_tail() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(true);
        let text = (0..80)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let message = crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            text,
        );
        // Non-zero scroll offset => "away from bottom" jump action upstream,
        // yet the reserved row above the composer must stay blank.
        view.scroll_up(5);
        let _ = view.render_typed("", &[message], false, &[]);

        let classes = view.chat_row_classes();
        let composer_start = classes
            .iter()
            .position(|class| *class == crate::native_view_chat::ChatRowClass::Composer)
            .expect("composer row painted in the live transcript render");
        assert!(composer_start > 0, "a row exists above the composer");
        assert_eq!(
            classes[composer_start - 1],
            crate::native_view_chat::ChatRowClass::Blank,
            "LAY-15: reserved blank row stays above the composer while scrolled away from tail: {classes:?}"
        );
    }

    /// LAY-15: the reserved blank row is a property of the live composer state,
    /// so it must also survive with a non-empty draft (an active prompt, still
    /// with no jump action). The draft exercises the active-composer scaffold —
    /// including the rail metadata row and send affordance — without which a
    /// reservation that only holds for an empty draft would be incomplete.
    #[test]
    fn lay_15_reserved_blank_row_survives_with_active_composer_and_no_jump() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(true);
        let text = (0..80)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let message = crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            text,
        );
        let frame = view.render_typed("a live draft", &[message], false, &[]);

        let classes = view.chat_row_classes();
        let composer_start = classes
            .iter()
            .position(|class| *class == crate::native_view_chat::ChatRowClass::Composer)
            .expect("composer row painted in the live transcript render");
        assert!(composer_start > 0, "a row exists above the composer");
        assert_eq!(
            classes[composer_start - 1],
            crate::native_view_chat::ChatRowClass::Blank,
            "LAY-15: one blank row stays reserved above an active composer with no jump action: {classes:?}"
        );
        assert!(
            frame[composer_start - 1].trim().is_empty(),
            "LAY-15: the reserved row carries no transcript text above an active composer: {:?}",
            frame[composer_start - 1]
        );
    }

    /// LAY-15: the reserved blank row above the composer must be present in
    /// every viewport size when no jump action exists. A full transcript is
    /// used at each height so that, before the reservation, the row would be
    /// transcript text rather than an incidental blank from a short render.
    /// Covering several layouts pins the guarantee to the render contract, not
    /// to a single terminal geometry.
    #[test]
    fn lay_15_reserved_blank_row_present_at_every_viewport_size_without_jump() {
        for (cols, rows) in [(100u16, 20u16), (80, 24), (160, 40)] {
            let mut view = super::NativeView::new(cols, rows);
            view.set_session_route(true);
            let text = (0..120)
                .map(|i| format!("line {i}"))
                .collect::<Vec<_>>()
                .join("\n");
            let message = crate::native_view_chat::ChatMessage::text(
                crate::native_view_chat::ChatRole::Assistant,
                text,
            );
            let frame = view.render_typed("", &[message], false, &[]);
            let classes = view.chat_row_classes();
            let composer_start = classes
                .iter()
                .position(|class| *class == crate::native_view_chat::ChatRowClass::Composer)
                .unwrap_or_else(|| panic!("composer painted at {cols}x{rows}: {classes:?}"));
            assert!(composer_start > 0, "a transcript row above composer at {cols}x{rows}");
            assert_eq!(
                classes[composer_start - 1],
                crate::native_view_chat::ChatRowClass::Blank,
                "LAY-15: reserved blank row above composer at {cols}x{rows}: {classes:?}"
            );
            // At wide geometries the docked sidebar paints its own border/text
            // into every frame row, including the reserved one, so the frame
            // text assertion is meaningful only when no sidebar is docked. The
            // row-class invariant above still holds in every geometry.
            if view.presentation().sidebar_offset.is_none() {
                assert!(
                    frame[composer_start - 1].trim().is_empty(),
                    "LAY-15: reserved row carries no transcript text at {cols}x{rows}: {:?}",
                    frame[composer_start - 1]
                );
            }
        }
    }

    /// LAY-15: the strongest "no jump action" case is an empty transcript —
    /// there is literally no history to jump to or load. Upstream still keeps
    /// the action row (`routes/session/index.tsx:1570`), so the live render must
    /// reserve the blank row directly above the composer even with zero
    /// messages. The reservation is unconditional in `render_styled_mode`
    /// (independent of scroll/message state), so this holds with no action.
    #[test]
    fn lay_15_reserved_blank_row_survives_empty_transcript_without_jump() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(true);
        // Empty typed transcript: no messages produce a jump/loading action.
        let frame = view.render_typed("", &[], false, &[]);

        let classes = view.chat_row_classes();
        let composer_start = classes
            .iter()
            .position(|class| *class == crate::native_view_chat::ChatRowClass::Composer)
            .expect("composer row painted in the live transcript render");
        assert!(composer_start > 0, "a row exists above the composer");
        assert_eq!(
            classes[composer_start - 1],
            crate::native_view_chat::ChatRowClass::Blank,
            "LAY-15: blank row stays reserved above composer with an empty transcript: {classes:?}"
        );
        assert!(
            frame[composer_start - 1].trim().is_empty(),
            "LAY-15: reserved row above an empty transcript carries no text: {:?}",
            frame[composer_start - 1]
        );
    }

    /// LAY-15: the reserved blank row above the composer is unconditional on
    /// jump state *and* on busy/streaming state. This is the strongest live-path
    /// case: a busy (history-loading / streaming) assistant turn whose text
    /// fills the body, with an empty draft and the transcript at the tail, so
    /// no jump action is installed. The row directly above the composer must
    /// still be reserved, carry no streaming/transcript text, and carry no
    /// markdown run spans — nothing may reclaim it for content in any of the
    /// three observable dimensions (row class, frame text, styled spans).
    /// The reservation lives in `render_styled_with_spans_mode` and is restated
    /// in screen order after the visible slice is painted, so it holds here.
    #[test]
    fn lay_15_reserved_blank_row_survives_busy_turn_without_jump_action() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(true);
        let text = (0..80)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let message = crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            text,
        );
        // Busy (streaming/history-loading), empty draft, tail position: no jump
        // action is present, yet the reserved row above the composer must hold.
        let frame = view.render_typed("", &[message], true, &[]);

        let classes = view.chat_row_classes();
        let composer_start = classes
            .iter()
            .position(|class| *class == crate::native_view_chat::ChatRowClass::Composer)
            .expect("composer row painted in the live transcript render");
        assert!(composer_start > 0, "a row exists above the composer");
        let reserved = composer_start - 1;
        assert_eq!(
            classes[reserved],
            crate::native_view_chat::ChatRowClass::Blank,
            "LAY-15: the reserved row stays blank during a busy turn with no jump action: {classes:?}"
        );
        assert!(
            frame[reserved].trim().is_empty(),
            "LAY-15: the reserved row carries no streaming text during a busy turn: {:?}",
            frame[reserved]
        );
        assert!(
            view.chat_markdown_spans()
                .get(reserved)
                .map_or(true, |spans| spans.is_empty()),
            "LAY-15: the reserved row carries no markdown spans during a busy turn"
        );
    }

    #[test]
    fn explicit_outline_prompt_wraps_and_tracks_cursor_through_resize() {
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.frame_mode = crate::native_box_style::FrameMode::Outline;
        for width in [28, 40] {
            let mut view = super::NativeView::new(width, 40);
            view.set_box_appearance(appearance.clone());
            let draft = "alpha beta gamma delta epsilon 界 end";
            let frame = view.render_typed(draft, &[], false, &[]);
            let (left, top, region_width, height) = view.composer_region(draft).unwrap();
            let layout = crate::native_view_chat::session_composer_layout(
                usize::from(region_width), view.session_body_height(), draft, &appearance,
                view.layout.cols, view.layout.rows);
            assert!(layout.framed);
            let wrapped = crate::native_prompt_layout::wrap_prompt(draft, usize::from(region_width - 4), draft.len());
            assert!(wrapped.rows.len() > 1);
            assert_eq!(usize::from(height), wrapped.rows.len() + 2);
            let (column, row) = wrapped.cursor.unwrap();
            assert!(frame[usize::from(top) + 1 + row].contains("end"));
            assert_eq!(view.chat_cursor(draft, draft.len()), Some((left + 3 + column as u16, top + 1 + row as u16)));
        }
    }

    #[test]
    fn narrow_home_cursor_never_underflows_input_width() {
        for width in 0..=10 {
            let mut view = super::NativeView::new(width, 40);
            view.set_session_route(false);
            let _ = view.render_typed("x", &[], false, &[]);
            let _ = view.home_cursor_at("x", 1);
        }
    }

    #[test]
    fn home_scroll_uses_original_cursor_offsets_before_ansi_normalization() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(false);
        let draft = format!("{}{}\x1b[0m", "\x1b[31m".repeat(40), (0..30).map(|n| format!("line-{n:02}")).collect::<Vec<_>>().join("\n"));
        let cursor = draft.find("line-10").unwrap();
        view.set_prompt_cursor(cursor);
        let frame = view.render_typed(&draft, &[], false, &[]);
        let (_, y) = view.home_cursor_at(&draft, cursor).unwrap();
        assert!(frame[usize::from(y)].contains("line-10"));
    }

    #[test]
    fn session_prompt_wraps_words_and_places_caret_on_the_rendered_continuation() {
        let mut view = super::NativeView::new(28, 40);
        view.set_session_route(true);
        let draft = "alpha beta gamma delta epsilon";
        let frame = view.render_typed(draft, &[], false, &[]);
        let (left, top, _, height) = view.composer_region(draft).unwrap();
        assert_eq!(height, 6, "two wrapped input rows plus four chrome rows");
        // LAY-02: at 28 columns the route inset is 1, so the composer box is
        // 26 cells and the rail text budget is 26 - 1 - 2*1 = 23 — the first
        // wrapped row now carries `delta` too.
        assert!(frame[usize::from(top + 1)].contains("alpha beta gamma delta"));
        assert!(frame[usize::from(top + 2)].contains("epsilon"));
        assert_eq!(view.chat_cursor(draft, draft.len()), Some((left + 2 + 7, top + 2)));
    }

    #[test]
    fn session_prompt_scrolls_to_the_insertion_row_after_its_height_cap() {
        let mut view = super::NativeView::new(80, 24);
        view.set_session_route(true);
        let draft = (0..30).map(|i| format!("line-{i:02}")).collect::<Vec<_>>().join("\n");
        let frame = view.render_typed(&draft, &[], false, &[]);
        let (left, top, _, height) = view.composer_region(&draft).unwrap();
        assert!(height <= 12);
        assert!(frame.iter().any(|row| row.contains("line-29")), "last insertion line stays visible");
        assert!(!frame[usize::from(top + 1)].contains("line-00"));
        let (x, y) = view.chat_cursor(&draft, draft.len()).expect("visible insertion caret");
        assert_eq!(x, left + 3 + 7);
        assert!(y > top && y < top + height - 3);
    }

    #[test]
    fn home_prompt_wraps_instead_of_clipping_and_keeps_the_end_caret_visible() {
        let mut view = super::NativeView::new(120, 40);
        view.set_session_route(false);
        let draft = format!("{}ENDMARK", "word ".repeat(20));
        let frame = view.render_typed(&draft, &[], false, &[]);
        let (_, top, _, height) = view.composer_region(&draft).unwrap();
        assert!(height > 5, "height={height}, width={}, rows={:?}", view.home_prompt_width(), crate::native_prompt_layout::wrap_prompt(&draft, 70, draft.len()).rows);
        assert!(frame.iter().any(|line| line.contains("ENDMARK")));
        let (_, y) = view.home_cursor_at(&draft, draft.len()).unwrap();
        assert!(y > top + 1 && y < top + height - 3);
    }

    #[test]
    fn default_session_prompt_has_upstream_rail_and_inner_metadata() {
        use super::*;
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_model(Some("fixture-model".into()));
        // COMPOSER-PARITY: the metadata row reads the composer's own
        // selected-model fact (the status fallback is now the upstream
        // unconnected empty state, not a model-label leak).
        view.set_composer_model("fixture-model", "fixture-provider");
        let frame = view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.composer_region("draft"), Some((2, 33, 116, 5)));
        assert_eq!(view.chat_cursor("draft", 2), Some((7, 34)));
        assert!(frame[33].trim_start().starts_with('┃'));
        assert!(frame[34].trim_start().starts_with("┃  draft"));
        assert!(frame[36].trim_start().starts_with("┃  fixture-model"), "metadata is inside the raised prompt");
        assert!(frame[37].trim_start().starts_with('╹'));
        assert!(!frame[34].contains("> draft"));
        let (x, y, width) = view.send_button_region("draft").unwrap();
        assert_eq!(y, 36, "approved Send extension stays on the metadata row");
        assert!(view.send_button_hit("draft", x + width - 1, y));
    }

    #[test]
    fn session_prompt_height_boundaries_keep_geometry_and_controls_in_frame() {
        for height in 0..=48 {
            for draft in ["", "draft", "a\nb\nc\nd\ne\nf\ng\nh\ni\nj"] {
                let mut view = NativeView::new(80, height);
                view.set_session_route(true);
                let rows = view.render_typed(draft, &[], false, &[]);
                assert_eq!(rows.len(), usize::from(height));
                if let Some((left, top, width, prompt_height)) = view.composer_region(draft) {
                    assert!(top + prompt_height <= height);
                    assert!(left + width <= 80);
                    if view.session_prompt_rail(draft) {
                        assert!(rows[usize::from(top)].trim_start().starts_with('┃'));
                        assert!(rows[usize::from(top + prompt_height - 1)].trim_start().starts_with('╹'));
                        if let Some((_, row, _)) = view.send_button_region(draft) {
                            assert_eq!(row, top + prompt_height - 2);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn inline_permission_replaces_entire_rail_prompt_and_keeps_bottom_choices() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".into());
        view.dialogs.open_permission("req-inline", "ses-inline", "Run command").unwrap();
        let permission = vec!["Permission required".into(), "Allow once · Deny once".into()];
        let rows = view.render_typed_permission("unsent-private-draft", &[], false, &[], &permission);
        assert!(!rows.iter().any(|row| row.contains("unsent-private-draft")), "permission replaces the input, not only its metadata");
        assert!(!rows.iter().any(|row| row.contains('╹')), "no composer mask beneath permission");
        assert!(rows[29].contains("Permission required"));
        assert!(rows[30].contains("Allow once · Deny once"));
        assert!(!view.chat_row_classes().contains(&crate::native_view_chat::ChatRowClass::Composer));
    }

    // CP-01: the live session composer slot is resolved by the single authority
    // `native_prompt_pane::prompt_slot`, not the ad-hoc `permission_rows.is_some()`.
    #[test]
    fn cp01_live_session_slot_defers_to_prompt_slot_authority() {
        use crate::native_prompt_pane::{prompt_slot, PromptSlot};
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        // No dock, no form, no permission: the editable Prompt.
        assert_eq!(view.session_prompt_slot(false), PromptSlot::Prompt);
        // Permission pending: Permission wins over Prompt.
        assert_eq!(view.session_prompt_slot(true), PromptSlot::Permission);
        // A pending permission still outranks a pending form (upstream Switch
        // order: promptedPermissions before forms).
        view.set_global_forms(1);
        assert_eq!(view.session_prompt_slot(true), PromptSlot::Permission);
        assert_eq!(view.session_prompt_slot(false), PromptSlot::Form);
        view.set_global_forms(0);
        // The live resolver is exactly the pure authority, over the inputs the
        // session route reaches (location-missing/disabled never reach it).
        assert_eq!(
            view.session_prompt_slot(true),
            prompt_slot(false, false, true, false, false, false)
        );
        assert_eq!(
            view.session_prompt_slot(false),
            prompt_slot(false, false, false, false, false, false)
        );
    }

    // CP-01: an open auxiliary composer (the dock) wins the slot, so the live
    // path must not paint a queued permission over it and must keep the composer.
    #[test]
    fn cp01_live_dock_slot_beats_permission_rows() {
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.toggle_dock();
        assert!(view.dock_open());
        assert_eq!(
            view.session_prompt_slot(true),
            crate::native_prompt_pane::PromptSlot::AuxiliaryComposer
        );
        let permission = vec!["Permission required".into(), "Allow once".into()];
        let frame = view.render_typed_permission("draft", &[], false, &[], &permission);
        assert!(
            !frame.iter().any(|row| row.contains("Permission required")),
            "an open auxiliary composer owns the slot; the permission must not replace it"
        );
        assert!(
            frame.iter().any(|row| row.contains('╹')),
            "the composer lip stays painted under the auxiliary slot"
        );
    }

    // CP-22: the resolved bottom slot actually owns the rendered composer
    // foot, and its facts come from live state (modal form overlay, the
    // loop-fed directory fact and the session route) instead of literals.
    #[test]
    fn cp22_bottom_slot_renders_live_form_location_and_route_facts() {
        use crate::native_prompt_pane::PromptSlot;
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);

        // Idle: the editable prompt owns the foot.
        let idle = view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.rendered_bottom_slot(), Some(PromptSlot::Prompt));
        assert!(
            idle.iter().any(|row| row.contains('╹')),
            "the idle frame paints the editable composer lip"
        );

        // A form open in the live modal stack feeds `global_forms` and raises
        // the Form slot; the editable composer is dropped from the foot so the
        // form overlay is the sole owner (no second editable prompt, no
        // duplicated inline form band).
        view.dialogs
            .open_form(
                "frm-live",
                "ses-live",
                "Details",
                None,
                vec![crate::native_view_dialogs::form_overlay::FormField::new(
                    "q",
                    crate::native_view_dialogs::form_overlay::FieldKind::Text,
                )],
            )
            .expect("live form opens");
        let form_frame = view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.global_forms(), 1, "global_forms mirrors the live form");
        assert_eq!(view.session_prompt_slot(false), PromptSlot::Form);
        assert_eq!(view.rendered_bottom_slot(), Some(PromptSlot::Form));
        assert!(
            !form_frame.iter().any(|row| row.contains('╹')),
            "the Form slot removes the editable composer from the foot: {form_frame:?}"
        );
        // A pending permission still outranks a pending form (upstream order).
        assert_eq!(view.session_prompt_slot(true), PromptSlot::Permission);
        view.dialogs.close();
        view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.global_forms(), 0, "closing the form clears the live feed");

        // A real loop-fed missing-location fact paints a replacement band and
        // suppresses the editable composer.
        view.set_session_location_missing(true);
        assert!(view.session_location_missing());
        let missing_frame = view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.session_prompt_slot(false), PromptSlot::LocationMissing);
        assert_eq!(view.rendered_bottom_slot(), Some(PromptSlot::LocationMissing));
        assert!(
            missing_frame
                .iter()
                .any(|row| row.contains("Project location unavailable")),
            "the location-missing band is painted: {missing_frame:?}"
        );
        assert!(!missing_frame.iter().any(|row| row.contains('╹')));
        view.set_session_location_missing(false);

        // `enabled` comes from the live route fact: off the session route the
        // resolver is Hidden and Home owns its own foot (no published slot).
        view.set_session_route(false);
        assert_eq!(view.session_prompt_slot(false), PromptSlot::Hidden);
        view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.rendered_bottom_slot(), None);
    }

    // CP-21: the queued-message dock hover is reached through the LIVE pointer
    // -> `compute_chat_hover_mask` seam the painter consumes, not a helper
    // invoked with a literal `is_hovered`.
    #[test]
    fn cp21_queue_dock_hover_uses_live_pointer_seam() {
        use crate::native_view_chat::{ChatRowClass, QueuedPrompt};
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_queued_prompts([QueuedPrompt {
            id: "queued-0".to_owned(),
            text: "next".to_owned(),
        }]);
        let frame = view.render_typed("draft", &[], false, &[]);
        let summary = frame
            .iter()
            .position(|row| row.contains("1 queued"))
            .expect("the queued summary row is painted");
        assert_eq!(view.chat_row_classes()[summary], ChatRowClass::QueueDock);
        assert!(
            !view.chat_hovered_rows().iter().any(|hovered| *hovered),
            "no pointer -> no hovered mask"
        );

        // Point at an inner cell (right of the left rail) of the summary row.
        let presentation = view.presentation();
        let inset = presentation.main_padding.min(presentation.main_width / 2);
        let x = u16::try_from(u32::from(presentation.main_offset) + u32::from(inset) + 2)
            .expect("pointer column fits");
        assert!(view.set_chat_pointer(x, u16::try_from(summary).expect("row fits")));
        view.render_typed("draft", &[], false, &[]);
        let mask = view.chat_hovered_rows();
        let dock_rows: Vec<usize> = view
            .chat_row_classes()
            .iter()
            .enumerate()
            .filter(|(_, class)| **class == ChatRowClass::QueueDock)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(dock_rows.len(), 3, "rail, summary, rail");
        assert!(mask[summary], "the summary row hovers from the live pointer");
        for row in &dock_rows {
            assert!(mask[*row], "the whole dock run hovers together");
        }
    }

    #[test]
    fn sidebar_breakpoint_uses_width_remaining_after_vertical_tabs() {
        use super::*;
        use crate::native_tabs::TabOrientation;
        for cols in [140, 162, 163] {
            let mut view = NativeView::new(cols, 40);
            view.set_session_route(true);
            view.set_tab_reservation(TabReservation::for_view(TabOrientation::Vertical, cols, 40));
            let wide = cols > 162;
            assert_eq!(view.sidebar_visible(), wide, "available width, not terminal width, controls auto sidebar");
            if !wide {
                assert_eq!(view.presentation().main_width, cols - 42);
                view.toggle_sidebar();
                assert!(view.sidebar_visible());
                assert_eq!(view.sidebar_backdrop_alpha(), 70, "manually opened narrow sidebar is an overlay");
                assert_eq!(view.presentation().main_width, cols - 42, "overlay does not reserve another 42 columns");
            } else {
                assert_eq!(view.sidebar_backdrop_alpha(), 0);
                assert_eq!(view.presentation().main_width, cols - 84);
            }
            assert_eq!(view.presentation().sidebar_offset, Some(cols - 42), "sidebar is right-aligned in absolute screen coordinates");
            assert_eq!(view.presentation().sidebar_width, 42);
            let frame = view.render_typed("", &[], false, &[]);
            assert_eq!(frame.len(), 40);
            assert!(view.ui_regions().iter().all(|region|
                region.x.saturating_add(region.width) <= cols),
                "sidebar style/hit regions stay inside its rendered screen pane");
        }
    }
    #[test]
    fn appended_session_rows_keep_explicit_nonselectable_metadata() {
        use super::*;
        use crate::native_tabs::TabOrientation;
        use crate::native_view_chat::ChatRowClass;
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let mut view = NativeView::new(120, 40);
            view.set_session_route(true);
            view.set_model(Some("fixture-model".into()));
            // COMPOSER-PARITY: the metadata row reads the composer's own
            // selected-model fact (the status fallback is now the upstream
            // unconnected empty state, not a model-label leak).
            view.set_composer_model("fixture-model", "fixture-provider");
            view.set_tab_reservation(TabReservation::for_view(orientation, 120, 40));
            let frame = view.render_typed("draft", &[], false, &[]);
            let metadata_rows: Vec<_> = frame.iter().enumerate()
                .filter(|(_, row)| row.contains("fixture-model"))
                .map(|(index, _)| index).collect();
            assert_eq!(metadata_rows.len(), 1,
                "observed model belongs once in the composer, without a duplicate top header");
            let metadata_row = metadata_rows[0];
            assert_eq!(view.chat_row_classes()[metadata_row], ChatRowClass::Metadata,
                "composer model row is not generic blank padding");
            assert_eq!(view.chat_text_bounds()[metadata_row], None);
            let permissions = ["permission heading".into(), "permission choice".into()];
            let frame = view.render_typed_permission("draft", &[], false, &[], &permissions);
            assert_eq!(view.chat_row_classes().len(), frame.len());
            for marker in &permissions {
                let row = frame.iter().position(|row| row.contains(marker)).unwrap();
                assert_eq!(view.chat_row_classes()[row], ChatRowClass::Metadata,
                    "inline permission rows have explicit nonselectable chrome metadata");
                assert_eq!(view.chat_text_bounds()[row], None);
            }
        }
    }

    #[test]
    fn home_odd_free_space_matches_reference_lower_half_rounding() {
        let mut view = super::NativeView::new(120, 59);
        view.set_session_route(false);
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Horizontal, 120, 59));
        let draft = "alpha beta gamma delta epsilon ".to_owned()
            + &"hello  world source boundary prompt wrapping ".repeat(5);
        let (count, logo, input) = view.home_positions(&draft);
        assert_eq!(count, 4);
        assert_eq!(logo + 1, 23, "matched120x59 reference logo starts at screen row23");
        assert_eq!(input + 1, 30, "matched reference first input row30");
    }

    #[test]
    fn compact_home_matches_reference_prompt_and_stacked_logo_regions() {
        let mut view = super::NativeView::new(43, 24);
        view.set_session_route(false);
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Horizontal, 43, 24));
        let draft = "alpha beta gamma delta epsilon ".to_owned()
            + &"hello  world source boundary prompt wrapping ".repeat(5);
        let frame = view.render_typed(&draft, &[], false, &[]);
        let (left, top, width, _) = view.composer_region(&draft).unwrap();
        assert_eq!((left, top, width), (1, 12, 41));
        assert_eq!(view.home_logo_region(&draft), Some((12, 3)));
        assert!(frame[3].contains("█▀▀█ █▀▀█ █▀▀█ █▀▀▄"));
        assert!(frame[7].contains("█▀▀▀ █▀▀█ █▀▀█ █▀▀█"));
        assert!(frame[13].starts_with(" ┃ alpha beta gamma delta epsilon hello"));
        assert_eq!(view.home_cursor_at(&draft, 0), Some((3, 13)));
    }
    #[test]
    fn home_multiline_prompt_footer_stays_inside_body_sibling() {
        use super::*;
        for height in [16, 24, 40] {
            let mut view = NativeView::new(120, height);
            view.set_session_route(false);
            view.set_workspace("/fixture/project".into());
            let frame = view.render(&"line\n".repeat(12), &[], false, &[]);
            let body_end = usize::from(height) - view.home_footer_rows();
            let prompt_footer = frame.iter().position(|row| row.contains("ctrl+p commands"))
                .expect("bounded multiline editor leaves room for its prompt footer");
            assert!(prompt_footer < body_end, "prompt footer stays before reserved Home footer rows");
            assert!(frame[prompt_footer].contains("project"));
            assert!(frame[body_end + 1].contains(env!("CARGO_PKG_VERSION")));
            assert!(frame[body_end].trim().is_empty());
            assert!(frame[body_end + 2].trim().is_empty());
        }
    }

    #[test]
    fn lay20b_home_footer_paints_plugin_failure_block() {
        use super::*;
        let mut view = NativeView::new(80, 24);
        view.set_session_route(false);
        let footer_rows = view.home_footer_rows();
        let footer_row = 24 - footer_rows + usize::from(footer_rows == 3);
        assert!(
            !view.render("", &[], false, &[])[footer_row].contains("plugin"),
            "plugin block hidden while the failure count is 0"
        );
        view.set_home_plugins_failed(1);
        let frame = view.render("", &[], false, &[]);
        assert!(frame[footer_row].contains("\u{2299} 1 plugin failed /plugins"));
        assert!(frame[footer_row].contains(env!("CARGO_PKG_VERSION")));
        // Width 64..79 keeps the plugin block and version but gates `/plugins`.
        let mut narrow = NativeView::new(64, 24);
        narrow.set_session_route(false);
        narrow.set_home_plugins_failed(2);
        let narrow_rows = narrow.home_footer_rows();
        let narrow_row = 24 - narrow_rows + usize::from(narrow_rows == 3);
        let frame = narrow.render("", &[], false, &[]);
        assert!(frame[narrow_row].contains("\u{2299} 2 plugins failed"));
        assert!(!frame[narrow_row].contains("/plugins"));
        assert!(frame[narrow_row].contains(env!("CARGO_PKG_VERSION")));
        // Below 64 the version is gated off; the plugin block survives.
        let mut tiny = NativeView::new(63, 24);
        tiny.set_session_route(false);
        tiny.set_home_plugins_failed(1);
        let tiny_rows = tiny.home_footer_rows();
        let tiny_row = 24 - tiny_rows + usize::from(tiny_rows == 3);
        let frame = tiny.render("", &[], false, &[]);
        assert!(frame[tiny_row].contains("\u{2299} 1 plugin failed"));
        assert!(!frame[tiny_row].contains("/plugins"));
        assert!(!frame[tiny_row].contains(env!("CARGO_PKG_VERSION")));
    }
    /// LAY-19 seam: `NativeView` owns the upstream Home global-forms field
    /// (`data.session.form.list("global", currentLocation())`,
    /// `routes/home.tsx:36-38`) and the Home prompt gate consumes it
    /// (`routes/home.tsx:102` `Prompt disabled={forms().length > 0}`).
    #[test]
    fn lay19b_home_global_form_field_disables_prompt_and_drives_overlay() {
        use super::*;
        let mut view = NativeView::new(43, 24);
        view.set_session_route(false);
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Horizontal, 43, 24));
        let draft = "alpha beta gamma delta epsilon ".to_owned()
            + &"hello  world source boundary prompt wrapping ".repeat(5);
        let _ = view.render_typed(&draft, &[], false, &[]);
        // Baseline: no forms, the prompt projects its insertion point (the
        // exact projection the input loop places the cursor from).
        assert_eq!(view.global_forms(), 0);
        assert!(!view.home_prompt_disabled());
        assert_eq!(view.home_cursor_at(&draft, 0), Some((3, 13)));

        // One global form disables the prompt; upstream hides the disabled
        // cursor (`component/prompt/index.tsx:355` paints it in the background
        // colour), so the projection yields no insertion point.
        view.set_global_forms(1);
        assert_eq!(view.global_forms(), 1);
        assert!(
            view.home_prompt_disabled(),
            "forms().length > 0 disables the prompt"
        );
        assert_eq!(view.home_cursor_at(&draft, 0), None);
        assert_eq!(view.home_cursor(&draft), None);

        // The same field drives the overlay band at the expected bottom
        // inset/z-order (`routes/home.tsx:109-116`).
        let overlay = crate::native_home::form_overlay(view.global_forms());
        assert!(overlay.visible);
        assert!(overlay.prompt_disabled);
        assert_eq!(overlay.bottom_inset, crate::native_home::FORM_BOTTOM_INSET);
        assert_eq!(overlay.pad_x, crate::native_home::FORM_PAD_X);
        assert!(
            overlay.z_index > overlay.prompt_z_index,
            "form band (zIndex 2000) paints above the prompt wrapper (zIndex 1000)"
        );
        assert_eq!(
            crate::native_home::form_band(view.layout.rows, 5),
            Some((18, 22)),
            "band floats one row above the terminal bottom"
        );

        // Clearing the field re-enables the prompt unchanged.
        view.set_global_forms(0);
        assert!(!view.home_prompt_disabled());
        assert_eq!(view.home_cursor_at(&draft, 0), Some((3, 13)));
    }

    #[test]
    fn lay20c_home_footer_gates_on_full_terminal_size_with_tab_strip() {
        use super::*;
        // Terminal 64x14 with the default horizontal tab strip (1 row):
        // `home/footer.tsx:82-85` gates on `useTerminalDimensions()`, so the
        // footer band still renders (1 row at height 14) and the version
        // still shows at width 64 even though the route area is 13 rows.
        let mut view = NativeView::new(64, 14);
        view.set_session_route(false);
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Horizontal,
            64,
            14,
        ));
        assert_eq!(view.home_footer_rows(), 1, "height 14 gates on terminal rows");
        let frame = view.render("", &[], false, &[]);
        assert!(
            frame.iter().any(|row| row.contains(env!("CARGO_PKG_VERSION"))),
            "version renders in the 1-row footer band at terminal width 64"
        );
        // Height 13 stays gated off with the same reservation.
        let mut short = NativeView::new(64, 13);
        short.set_session_route(false);
        short.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Horizontal,
            64,
            13,
        ));
        assert_eq!(short.home_footer_rows(), 0, "height 13 hides the footer");
        let frame = short.render("", &[], false, &[]);
        assert!(!frame.iter().any(|row| row.contains(env!("CARGO_PKG_VERSION"))));
    }
    #[test]
    fn tab_reservations_shift_chat_paint_and_selection_with_text() {
        use super::*;
        use crate::native_tabs::TabOrientation;
        use crate::native_view_chat::{ChatMessage, ChatRole, ChatRowClass};
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let mut view = NativeView::new(120, 40);
            view.set_session_route(true);
            let reservation = TabReservation::for_view(orientation, 120, 40);
            view.set_tab_reservation(reservation);
            let frame = view.render_typed("", &[ChatMessage::text(ChatRole::User, "needle")], false, &[]);
            assert_eq!(view.chat_row_classes().len(), frame.len(), "paint metadata covers resized frame rows");
            assert_eq!(view.chat_text_bounds().len(), frame.len(), "selection metadata covers resized frame rows");
            assert_eq!(view.chat_row_classes().last(), Some(&ChatRowClass::Blank));
            assert_eq!(view.chat_text_bounds().last(), Some(&None));
            let row = frame.iter().position(|line| line.contains("needle")).unwrap();
            assert_eq!(view.chat_row_classes()[row], ChatRowClass::UserCard);
            assert_eq!(view.chat_row_classes()[row + 1], ChatRowClass::UserCard,
                "bottom raised padding stays aligned with the rail");
            let (left, _) = view.chat_text_bounds()[row].expect("actual text keeps its selection interval");
            assert_eq!(left, reservation.x_offset() + 5, "two outer plus three inner columns, shifted by rail");
            let prefix = &frame[row][..frame[row].find("needle").unwrap()];
            let text_cell = crate::native_view_layout::visit_unpadded_cells(prefix, 120, |_, _| {});
            assert_eq!(text_cell, usize::from(left),
                "selection starts at the actual rendered text cell, not a UTF-8 byte position");
            if reservation.y_offset() > 0 {
                assert_eq!(view.chat_row_classes()[0], ChatRowClass::Blank, "tab strip has no transcript surface");
            }
        }
    }
    #[test]
    fn send_button_hover_flips_send_region_role_to_selected() {
        use super::*;
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Horizontal,
            120,
            40,
        ));
        let draft = "hover me";
        let frame = view.render(draft, &[], false, &[]);
        assert!(
            frame.iter().any(|line| line.contains("[Send]")),
            "the send button renders: {frame:?}"
        );
        let (left, row, width) = view.send_button_region(draft).expect("send region");
        fn region_of<'a>(
            regions: &'a [crate::native_ui_style::Region],
            left: u16,
            row: u16,
            width: u16,
            label: &str,
        ) -> &'a crate::native_ui_style::Region {
            regions
                .iter()
                .find(|region| region.x == left && region.y == row && region.width == width)
                .unwrap_or_else(|| panic!("send region painted at ({left},{row}): {label}"))
        }
        // Pointer parked off the button: the region keeps the plain enabled
        // slot and the setter reports no transition.
        assert!(!view.set_send_pointer(draft, 0, 0), "off-button pointer transitions");
        let base = view.ui_regions();
        assert_eq!(
            region_of(&base, left, row, width, "unhovered").role,
            crate::native_ui_style::Role::Heading,
            "enabled unhovered send paints the Heading slot"
        );
        // Entering the button is a real transition and the next frame paints
        // the Selected role upstream uses for pointer-over.
        assert!(view.set_send_pointer(draft, left, row), "entering send must transition");
        let frame = view.render(draft, &[], false, &[]);
        assert!(frame.iter().any(|line| line.contains("[Send]")));
        let hovered = view.ui_regions();
        assert_eq!(
            region_of(&hovered, left, row, width, "hovered").role,
            crate::native_ui_style::Role::Selected,
        "hovered send paints the Selected slot"
        );
        // Re-hovering the same cell is not another transition.
        assert!(!view.set_send_pointer(draft, left, row), "same-cell re-hover transitions");
        // Leaving the button transitions and the role flips back.
        assert!(view.set_send_pointer(draft, left, row.saturating_sub(1)), "leaving send must transition");
        let frame = view.render(draft, &[], false, &[]);
        assert!(frame.iter().any(|line| line.contains("[Send]")));
        let left_region = view.ui_regions();
        assert_eq!(
            region_of(&left_region, left, row, width, "left").role,
            crate::native_ui_style::Role::Heading,
        );
    }
    #[test]
    fn pinned_home_footer_reserves_padding_before_centering() {
        use super::*;
        for (width, height, footer_row, logo_top) in [(120, 40, 38, 14), (269, 59, 57, 24)] {
            let mut view = NativeView::new(width, height);
            view.set_session_route(false);
            view.set_workspace("/fixture/project".into());
            let frame = view.render("draft", &[], false, &[]);
            assert!(frame[footer_row].contains(env!("CARGO_PKG_VERSION")), "version sits between padded footer rows");
            assert!(frame[usize::from(height) - 1].trim().is_empty(), "one bottom footer-padding row");
            let (_, top, _) = view.home_positions("draft");
            assert_eq!(top, logo_top, "center within body after excluding three-row footer");
            assert!(frame.iter().any(|row| row.contains("/fixture/project")), "location remains in prompt footer");
        }
        for (width, height, visible) in [(43, 40, false), (120, 13, false), (44, 14, false), (64, 15, true), (64, 16, true)] {
            let mut view = NativeView::new(width, height);
            view.set_session_route(false);
            let frame = view.render("", &[], false, &[]).join("\n");
            assert_eq!(frame.contains(env!("CARGO_PKG_VERSION")), visible,
                "version requires visible footer and width>=64 at {width}x{height}");
        }
    }
    use super::*;

    fn row(id: &str) -> SessionRow {
        SessionRow {
            id: id.to_owned(),
            title: format!("title {id}"),
            directory: None,
        }
    }

    /// Real transcript consumer shape (production passes
    /// `tui_entry::append_transcript` as the same `fn` pointer type).
    fn test_append(transcript: &mut Vec<String>, line: String) {
        transcript.push(line);
    }

    fn view_with_sessions(active: &str, ids: &[&str]) -> NativeView {
        // Wide viewport: the status projection and session listing render in
        // the optional 42-column sidebar (`cols > 120`), which is the only
        // place they are painted after the main-column parity change.
        let mut view = NativeView::new(160, 30);
        let rows: Vec<SessionRow> = ids.iter().map(|id| row(id)).collect();
        view.sessions.set_rows(rows, Some(active.to_owned()));
        view.set_session(Some(active.to_owned()));
        view
    }

    #[test]
    fn failed_fetch_transaction_leaves_draft_session_transcript_unchanged() {
        let mut view = view_with_sessions("a", &["a", "b"]);
        view.sessions.set_draft("a", "unsent").unwrap();
        let mut transcript = vec!["old: line".to_owned()];
        let result = view.bind_commit(
            Err("daemon unreachable".to_owned()),
            "unsent",
            &mut transcript,
            test_append,
        );
        assert!(result.is_err());
        assert_eq!(view.sessions.active_id(), Some("a"));
        assert_eq!(view.sessions.draft("a"), Some("unsent"));
        assert_eq!(transcript, vec!["old: line".to_owned()]);
    }

    #[test]
    fn native_view_applies_authenticated_session_mcp_projection_to_sidebar() {
        let mut view = NativeView::new(160, 30);
        view.set_session_route(true);
        view.set_session(Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".to_owned()));
        let session_projection = serde_json::json!({
            "status": {
                "alpha": {"status": "connected"},
                "beta": {"status": "connected"}
            },
            "included": {"alpha": false, "beta": true}
        });
        view.apply_mcp(&session_projection)
            .expect("authenticated session MCP response should reach the sidebar");
        let frame = view.render("draft", &[], false, &[]).join("\n");
        assert!(frame.contains("alpha"));
        assert!(frame.to_ascii_lowercase().contains("excluded"));
        assert!(frame.contains("beta"));
    }

    #[test]
    fn a_to_b_to_a_restores_unsent_draft() {
        // Canonical UUID fixture ids: production listings can only ever
        // contain ids that parsed through the contracts `SessionId`
        // parser, so a SUCCESSFUL bind target is the real validated shape
        // end to end (an un-canonical id is a zero-state refusal, never a
        // partial commit).
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = view_with_sessions(A, &[A, B]);
        let mut transcript = vec!["a-old".to_owned()];
        let commit = view
            .bind_commit(
                Ok((
                    B.to_owned(),
                    vec!["b-hist".to_owned()],
                    vec![row(A), row(B)],
                    2,
                )),
                "draft-a",
                &mut transcript,
                test_append,
            )
            .expect("bind a->b");
        assert_eq!(commit.session_id, B);
        assert_eq!(commit.draft, "", "b had no stored draft");
        assert_eq!(view.sessions.draft(A), Some("draft-a"));
        // The first bind must ACTUALLY commit: the real active marker is
        // the target (a silent ACK no-op here would let the next bind
        // save "draft-b" under A's id).
        assert_eq!(view.sessions.active_id(), Some(B), "a->b commits active");
        assert_eq!(transcript, vec!["b-hist".to_owned()]);
        let commit = view
            .bind_commit(
                Ok((
                    A.to_owned(),
                    vec!["a-hist".to_owned()],
                    vec![row(A), row(B)],
                    1,
                )),
                "draft-b",
                &mut transcript,
                test_append,
            )
            .expect("bind b->a");
        assert_eq!(commit.draft, "draft-a", "A->B->A restores the unsent draft");
        assert_eq!(view.sessions.draft(B), Some("draft-b"));
        assert_eq!(
            view.sessions.draft(A),
            Some("draft-a"),
            "restoring never clears the store copy"
        );
        assert_eq!(view.sessions.active_id(), Some(A));
        assert_eq!(transcript, vec!["a-hist".to_owned()]);
    }

    #[test]
    fn draft_store_capacity_refusal_leaves_active_and_transcript_unchanged() {
        // MAX_DRAFTS = 32: fill the store for every id except the active
        // one, so the outgoing save hits real capacity and must refuse
        // instead of silently discarding. Canonical UUID ids keep this a
        // genuine CAPACITY refusal (the step-0b canonical-id guard must
        // never be the reason this test passes).
        let ids: Vec<String> = (0..34)
            .map(|i| format!("00000000-0000-4000-8000-{:012}", i))
            .collect();
        let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let mut view = view_with_sessions(&id_refs[0], &id_refs);
        for id in &ids[1..=32] {
            view.sessions.set_draft(id, "stored").unwrap();
        }
        let fresh_rows: Vec<SessionRow> = ids.iter().map(|id| row(id)).collect();
        let mut transcript = vec!["keep".to_owned()];
        let result = view.bind_commit(
            Ok((ids[33].clone(), vec!["hist".to_owned()], fresh_rows, 1)),
            "unsent-in-s0",
            &mut transcript,
            test_append,
        );
        assert!(result.is_err(), "capacity must refuse the whole switch");
        assert_eq!(view.sessions.active_id().as_deref(), Some(id_refs[0]));
        assert_eq!(
            view.sessions.draft(&id_refs[0]),
            None,
            "no partial store write"
        );
        assert_eq!(transcript, vec!["keep".to_owned()]);
    }

    /// Detached-draft retention (existing user contract, now enforced in
    /// the bind glue): an outgoing session omitted from the fresh listing
    /// keeps its saved draft — a refresh NEVER prunes, only an explicit
    /// user discard may. The target still commits (active == B) and the
    /// owned `SessionView` guard is unchanged: the removed session accepts
    /// no NEW draft updates while its retained draft stays readable.
    #[test]
    fn omitted_outgoing_session_keeps_its_draft_and_target_commits() {
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = view_with_sessions(A, &[A, B]);
        let mut transcript = vec!["a-old".to_owned()];
        let commit = view
            .bind_commit(
                Ok((
                    B.to_owned(),
                    vec!["b-hist".to_owned()],
                    vec![row(B)], // A is absent from the fresh listing
                    1,
                )),
                "draft-a",
                &mut transcript,
                test_append,
            )
            .expect("bind a->b succeeds with A omitted");
        assert_eq!(commit.session_id, B);
        assert_eq!(view.sessions.active_id(), Some(B), "target commits active");
        assert_eq!(
            view.sessions.draft(A),
            Some("draft-a"),
            "detached draft retained — no automatic prune on refresh"
        );
        // The owned unknown-session guard is unchanged: a session no longer
        // listed accepts NO new draft updates, and its retained draft is
        // never silently altered or deleted.
        assert!(
            view.sessions.set_draft(A, "more").is_err(),
            "removed session refuses new draft updates"
        );
        assert_eq!(view.sessions.draft(A), Some("draft-a"));
    }

    /// Preflight refusals (steps 0b/0c) fire BEFORE the first mutation:
    /// an un-canonical target or a too-large listing leaves every bit of
    /// state — active marker, draft store, transcript — byte-identical,
    /// exactly like the existing failed-fetch and missing-target refusals.
    #[test]
    fn preflight_refusals_leave_every_bit_of_state_unchanged() {
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = view_with_sessions(A, &[A, B]);
        view.sessions.set_draft(A, "unsent").unwrap();
        let mut transcript = vec!["keep".to_owned()];
        // Current target invalid: LISTED but not a canonical session id —
        // refused ahead of the first mutation.
        let result = view.bind_commit(
            Ok((
                "not-a-canonical-id".to_owned(),
                vec!["h".to_owned()],
                vec![row(A), row("not-a-canonical-id"), row(B)],
                1,
            )),
            "unsent",
            &mut transcript,
            test_append,
        );
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("un-canonical target must refuse before mutation"),
        };
        assert!(
            error.contains("not a canonical session id"),
            "refusal names the contract: {error}"
        );
        assert_eq!(view.sessions.active_id(), Some(A));
        assert_eq!(view.sessions.draft(A), Some("unsent"));
        assert_eq!(transcript, vec!["keep".to_owned()]);
        // Too large: beyond the accepted row bound the refresh could
        // truncate and silently drop the target — refused ahead of the
        // first mutation.
        let mut rows: Vec<SessionRow> = (0..MAX_BIND_FRESH_ROWS)
            .map(|i| row(&format!("00000000-0000-4000-8000-{i:012}")))
            .collect();
        rows.push(row(B));
        let result = view.bind_commit(
            Ok((B.to_owned(), vec!["h".to_owned()], rows, 1)),
            "unsent",
            &mut transcript,
            test_append,
        );
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("oversize listing must refuse before mutation"),
        };
        assert!(
            error.contains("too large"),
            "refusal names the bound: {error}"
        );
        assert_eq!(view.sessions.active_id(), Some(A));
        assert_eq!(view.sessions.draft(A), Some("unsent"));
        assert_eq!(transcript, vec!["keep".to_owned()]);
    }

    #[test]
    fn stale_worker_event_never_owned_by_current_binding() {
        let owned = OwnedWorker::new((), "session-a", 3);
        assert!(owned.owns(Some("session-a"), 3), "matching binding owns");
        assert!(
            !owned.owns(Some("session-b"), 3),
            "other session never owns"
        );
        assert!(
            !owned.owns(Some("session-a"), 4),
            "later generation never owns"
        );
        assert!(
            !owned.owns(Some("session-a"), 2),
            "older generation never owns"
        );
        assert!(!owned.owns(None, 3), "no active binding owns");
        assert_eq!(owned.session_id(), "session-a");
        assert_eq!(owned.generation(), 3);
    }

    #[test]
    fn listing_missing_target_refuses_zero_state() {
        // The authenticated listing arrived and parsed, but it does NOT
        // contain the fetched target: the transaction must refuse before
        // the old-draft save, row registration, active/status/transcript
        // changes — zero mutation.
        let mut view = view_with_sessions("a", &["a", "b"]);
        view.sessions.set_draft("a", "unsent").unwrap();
        let mut transcript = vec!["old".to_owned()];
        let result = view.bind_commit(
            Ok((
                "c".to_owned(),
                vec!["c-hist".to_owned()],
                vec![row("a"), row("b")],
                1,
            )),
            "unsent",
            &mut transcript,
            test_append,
        );
        // Extract the refusal WITHOUT `expect_err`: that API demands
        // `BindCommit: Debug`, and deriving Debug on the commit would hand
        // every future formatting path a way to expose the unsent `draft`
        // field. The Ok arm panics with the identical message; the refusal
        // contract and every assertion below are byte-for-byte unchanged.
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("target missing from listing must refuse"),
        };
        assert!(
            error.contains("missing from fresh listing"),
            "refusal names the contract: {error}"
        );
        assert_eq!(view.sessions.active_id(), Some("a"));
        assert_eq!(view.sessions.draft("a"), Some("unsent"));
        assert_eq!(transcript, vec!["old".to_owned()]);
    }

    #[test]
    fn generation_max_reserve_fails_closed_no_new_worker_identity() {
        assert_eq!(reserve_generation(0), Some(1));
        assert_eq!(reserve_generation(u64::MAX - 1), Some(u64::MAX));
        // Exhaustion fails closed. Production (Ctrl-G and /new) reserves
        // BEFORE any fetch/POST, so no bind can commit, no generation is
        // reused, and no worker identity can be minted from the reservation.
        let reserved = reserve_generation(u64::MAX);
        assert!(reserved.is_none(), "u64::MAX must never wrap to 0");
        assert!(
            reserved
                .map(|generation| OwnedWorker::new((), "session-a", generation))
                .is_none(),
            "a failed reservation must never construct a new worker identity"
        );
    }

    #[test]
    fn modal_priority_render_and_dispatch_precede_setup_overlay() {
        let mut view = view_with_sessions("a", &["a"]);
        view.dialogs
            .open_permission("req-1", "session-a", "run shell: rm x")
            .expect("open pending decision");
        // The exact predicates the input loop dispatches on: the modal
        // owns input (paste/printables/pages intercepted) while open.
        assert!(view.dialogs.intercepts_input());
        assert!(view.dialogs.is_open());
        // The exact render path: the modal's real title is visible even
        // when a native_setup credential overlay is handed to the facade —
        // the API-key panel must never show behind a permission decision.
        let frame = view.render("", &[], false, &["API KEY BEHIND".to_owned()]);
        let joined = frame.join("\n");
        assert!(
            joined.contains("run shell: rm x"),
            "modal title must be visible: {joined}"
        );
        assert!(
            !joined.contains("API KEY BEHIND"),
            "setup overlay must be hidden behind the modal: {joined}"
        );
    }

    #[test]
    fn page_confirm_preserves_composer_draft() {
        let mut view = view_with_sessions("a", &["a"]);
        view.set_page_rows(initial_page_rows(true));
        view.open_page(Page::Status);
        let mut draft = "unsent chat draft".to_owned();
        // Production Enter-in-page path: applies real page state, never
        // touches the composer draft (backend/row outcomes included).
        view.confirm_page(&mut draft);
        assert_eq!(
            draft, "unsent chat draft",
            "page confirmation must preserve the composer draft"
        );
    }

    /// Installed-frame contract (PTY receipt
    /// `native-ui-installed-navigation-v2/receipts/shell-pty-result.json`
    /// rows 97-126: workspace header AND composer both rode frame row 0/1
    /// with an empty transcript below the composer): the product banner
    /// owns frame row 0, the chat workspace header — the ACTUAL caller
    /// workspace path from `set_workspace`, never a fabricated label —
    /// sits directly below on row 1, the empty transcript viewport
    /// occupies rows 2..=28 as blank center cells (no synthesized
    /// content), and the composer prompt lands on the LAST frame row.
    /// Compact/tiny frames keep whole-frame chat priority (workspace +
    /// draft visible) with no reserved chrome row.
    #[test]
    // Contract supersession: the current explicit upstream-parity requirement
    // replaces banner/workspace/thirds placement, preserving bounded transcript
    // and composer priority. See upstream-ui-contract-adjudication-v1.
    fn full_frame_chat_keeps_chrome_header_transcript_and_composer_rows() {
        let mut view = NativeView::new(120, 30);
        view.set_workspace("/private/tmp/real-project".to_owned());
        let lw = usize::from(view.layout.left_width);
        let cw = usize::from(view.layout.center_width);
        let frame = view.render("", &[], false, &[]);
        assert_eq!(frame.len(), 30, "full frame height");
        // Center column of one composed row: left segment + border, then
        // `center_width` cells (ASCII test content: chars == display cells).
        let center = |i: usize| -> String { frame[i].chars().skip(lw + 1).take(cw).collect() };
        // Row 0: global chrome — banner in the left pane, center blank.
        assert!(
            frame[0].trim().is_empty(),
            "upstream scrollbox starts with a spacer: {frame0:?}",
            frame0 = frame[0]
        );
        assert!(
            !center(0).contains("real-project"),
            "workspace label must not ride the chrome row: {:?}",
            center(0)
        );
        // Row 1: workspace header shows the real caller path.
        assert!(
            center(1).trim().is_empty(),
            "no permanent workspace header in the upstream scrollbox: {:?}",
            center(1)
        );
        // Rows 2..=28: empty transcript viewport — blank center cells,
        // no fabricated filler, no prompt creeping up under the header.
        let (_, prompt_top, _, prompt_height) = view.composer_region("").unwrap();
        assert_eq!((prompt_top, prompt_height), (23, 5), "independent default rail geometry");
        for i in 2..usize::from(prompt_top) {
            assert_eq!(
                center(i).trim(),
                "",
                "empty transcript viewport on row {i}: {:?}",
                center(i)
            );
        }
        // Row 29: composer prompt on the last frame row.
        assert!(
            center(24).trim_start().starts_with('┃'),
            "default input row is inside the left-rail prompt: {:?}",
            center(24)
        );
        assert!(center(27).trim_start().starts_with('╹'));
        assert_eq!(view.chat_row_classes()[26], crate::native_view_chat::ChatRowClass::Metadata);

        // Tiny frame (2 rows): whole-frame chat priority — workspace
        // header and draft composer stay visible, no chrome row steals
        // the last usable row (available-later contract).
        let mut tiny = NativeView::new(120, 2);
        tiny.set_workspace("/ws".to_owned());
        let frame = tiny.render("draft here", &[], false, &[]);
        assert_eq!(frame.len(), 2);
        assert!(
            frame[0].trim().is_empty(),
            "tiny transcript spacer remains blank: {frame0:?}",
            frame0 = frame[0]
        );
        assert!(
            frame[1].contains("> draft here"),
            "tiny frame keeps the draft composer: {frame1:?}",
            frame1 = frame[1]
        );

        // Height 1: composer priority wins outright (compact viewport).
        let mut one = NativeView::new(120, 1);
        one.set_workspace("/ws".to_owned());
        let frame = one.render("draft", &[], false, &[]);
        assert_eq!(frame.len(), 1);
        assert!(
            frame[0].trim_start().starts_with("> "),
            "height-1 keeps composer priority: {frame0:?}",
            frame0 = frame[0]
        );
    }

    #[test]
    fn home_preserves_multiline_draft_and_does_not_reserve_sidebar() {
        let mut view = NativeView::new(160, 30);
        view.set_session_route(false);
        let frame = view.render("first line\n第二行", &[], false, &[]);
        assert!(frame.iter().any(|row| row.contains("first line")));
        assert!(frame.iter().any(|row| row.contains("第二行")));
        assert_eq!(view.presentation().main_width, 160);
        assert_eq!(view.presentation().sidebar_width, 0);
        assert!(!frame.iter().any(|row| row.contains("Sessions")));
    }

    #[test]
    fn narrow_sidebar_overlays_and_hide_reclaims_wide_main_width() {
        let mut view = NativeView::new(120, 30);
        assert_eq!(view.presentation().sidebar_width, 0);
        view.toggle_sidebar();
        assert_eq!(view.presentation().sidebar_offset, Some(78));
        assert_eq!(view.presentation().main_width, 120);
        view.resize(160, 30);
        assert_eq!(view.presentation().main_width, 118);
        view.toggle_sidebar();
        assert_eq!(view.presentation().main_width, 160);
        view.set_parent_session(true);
        view.toggle_sidebar();
        assert_eq!(view.presentation().sidebar_width, 0);
        assert_eq!(view.presentation().main_width, 160);
    }

    /// LAY-09. `component/session-frame.tsx:108` (`if
    /// data.session.get(id)?.parentID return false`): a child session
    /// suppresses the information sidebar even when it was manually requested
    /// (`sidebarOpen()` true), so no width is reserved and no rows paint.
    #[test]
    fn child_session_suppresses_manually_requested_sidebar() {
        // Narrow view: the auto rule is off, so the sidebar is present only
        // because it was explicitly toggled open (a manual request).
        let mut view = NativeView::new(100, 30);
        view.set_session_route(true);
        assert!(!view.sidebar_visible(), "auto sidebar is off below the threshold");
        view.toggle_sidebar();
        assert!(view.sidebar_visible(), "manual open shows the overlay sidebar");
        assert_eq!(view.presentation().sidebar_width, 42);
        assert_eq!(view.presentation().sidebar_offset, Some(58));
        assert_eq!(view.presentation().main_width, 100, "narrow sidebar never shrinks the transcript");

        view.set_parent_session(true);
        assert!(!view.sidebar_visible(), "a child session suppresses the manual sidebar");
        assert_eq!(view.presentation().sidebar_width, 0);
        assert_eq!(view.presentation().sidebar_offset, None);
        assert_eq!(view.presentation().main_width, 100);
    }

    /// LAY-08. `component/session-frame.tsx:385-397` shows the sidebar as an
    /// absolute overlay when the pane is not wide, and
    /// `routes/session/index.tsx:252-261` enables the "Close sidebar"
    /// Escape/Ctrl+C layer exactly while that overlay is up (sidebarVisible &&
    /// width - verticalTabsWidth <= 120). The predicate is therefore true only
    /// for a visible, non-wide sidebar, and toggling it off leaves the overlay.
    #[test]
    fn narrow_sidebar_overlay_close_predicate_matches_upstream_layer() {
        // Narrow manual open: overlay up, predicate true, toggle closes it.
        let mut view = NativeView::new(100, 30);
        view.set_session_route(true);
        assert!(!view.narrow_sidebar_overlay_open(), "no sidebar, no layer");
        view.toggle_sidebar();
        assert!(view.sidebar_visible());
        assert!(view.narrow_sidebar_overlay_open(), "narrow visible overlay");
        view.toggle_sidebar();
        assert!(!view.narrow_sidebar_overlay_open(), "closed overlay disables the layer");

        // Wide auto sidebar: visible but inline, so the layer stays off.
        let mut wide = NativeView::new(160, 30);
        wide.set_session_route(true);
        assert!(wide.sidebar_visible());
        assert!(
            !wide.narrow_sidebar_overlay_open(),
            "a wide inline sidebar never arms the close layer"
        );

        // A child session suppresses the sidebar entirely: no layer.
        let mut child = NativeView::new(100, 30);
        child.set_session_route(true);
        child.toggle_sidebar();
        child.set_parent_session(true);
        assert!(!child.narrow_sidebar_overlay_open());
    }

    #[test]
    fn modal_and_manual_sidebar_rows_stay_within_tiny_ascii_viewports() {
        for cols in [0, 1, 2, 3, 4, 5, 40, 60, 120] {
            let mut view = NativeView::new(cols, 8);
            view.toggle_sidebar();
            let sidebar = view.render("draft", &[], false, &[]);
            assert!(
                sidebar
                    .iter()
                    .all(|line| line.chars().count() == cols as usize),
                "sidebar {cols}: {sidebar:?}"
            );
            let modal = view.render(
                "draft",
                &[],
                false,
                &["API key (OpenAI)".to_owned(), "masked".to_owned()],
            );
            assert!(
                modal
                    .iter()
                    .all(|line| line.chars().count() == cols as usize),
                "modal {cols}: {modal:?}"
            );
            assert_eq!(modal.len(), if cols == 0 { 0 } else { 8 });
        }
    }

    #[test]
    fn sessions_page_request_acks_only_through_real_verdict() {
        let mut view = NativeView::new(120, 30);
        // Production glue order: `/sessions` opens the real pages-v5
        // `Page::Sessions` FIRST, then the authenticated listing loads as
        // its rows (rows bind to the page current at load time). Mapping:
        // id = backend UUID, label = title, detail = active marker.
        view.open_page(Page::Sessions);
        view.set_page_rows(vec![
            PageRow {
                id: "sess-a".to_owned(),
                label: "A".to_owned(),
                detail: "active".to_owned(),
                enabled: true,
                    directory: None,
            },
            PageRow {
                id: "sess-b".to_owned(),
                label: "B".to_owned(),
                detail: "".to_owned(),
                enabled: true,
                    directory: None,
            },
        ]);
        // Enter intent is a real pending Request for the SELECTED row (the
        // module clamps selection onto the first loaded row) — never a
        // fake shortcut and never an ACK.
        let action = view.activate_open_page();
        assert!(
            matches!(
            action,
            crate::native_view_pages::PageAction::Request {
                page: Page::Sessions,
                ref id,
            } if id == "sess-a"
            ),
            "expected pending Request for the selected row, got {action:?}"
        );
        // Refusal verdict (busy turn / bind error): no applied change is
        // returned as a Request, rows and selection are retained, and the
        // bounded reason becomes the page's visible error.
        let applied = view.resolve_page_ack(crate::native_view_pages::Ack::Rejected(
            "busy: turn in progress".to_owned(),
        ));
        assert!(matches!(
            applied,
            Some(crate::native_view_pages::PageAction::Unsupported {
                page: Page::Sessions,
                ..
            })
        ));
        assert_eq!(
            view.page_selected().map(|row| row.id.as_str()),
            Some("sess-a"),
            "rejection must retain rows and selection"
        );
        // A REAL bind success is the only verdict that returns the Request
        // for the caller to apply (glue commits the bind first, then ACKs
        // and reloads rows).
        let action = view.activate_open_page();
        assert!(
            matches!(
                action,
                crate::native_view_pages::PageAction::Request {
                    page: Page::Sessions,
                    ..
                }
            ),
            "got {action:?}"
        );
        let applied = view.resolve_page_ack(crate::native_view_pages::Ack::Ok);
        assert!(matches!(
            applied,
            Some(crate::native_view_pages::PageAction::Request {
                page: Page::Sessions,
                ..
            })
        ));
    }

    /// Ctrl-K command input: an independent bounded buffer that filters
    /// the Commands page while an unsent Unicode composer draft and the
    /// per-session draft store stay byte-identical — through open, typing,
    /// confirm, dispatch and cancel (Esc = `close_page` in production).
    #[test]
    fn command_input_keeps_unsent_unicode_draft_and_store() {
        let mut view = view_with_sessions("a", &["a", "b"]);
        let stored = "unsent ünïcode 🎯 draft";
        view.sessions.set_draft("a", stored).unwrap();
        let mut draft = format!("{stored} — not yet sent");
        let before = draft.clone();
        // Production Ctrl-K path: single open with static route rows.
        view.open_commands_page();
        assert_eq!(view.page(), Page::Commands);
        // Typed command buffer: Unicode round-trips, bounded push.
        for c in "/stätus".chars() {
            assert!(view.page_query_push(c));
        }
        assert_eq!(view.page_query(), "/stätus");
        assert!(view.page_query_backspace());
        assert_eq!(view.page_query(), "/stätu");
        // Confirm never mutates the composer (production `confirm_page`).
        view.confirm_page(&mut draft);
        assert_eq!(draft, before, "confirm must not touch the draft");
        // Clear the unicode text, type an exact recognized route, and
        // dispatch through the real production helper.
        while view.page_query_backspace() {}
        assert_eq!(view.page_query(), "");
        for c in "/status".chars() {
            assert!(view.page_query_push(c));
        }
        assert_eq!(view.dispatch_command(), Some("/status"));
        // Cancel (production Esc = `close_page`): query buffer leaves with
        // the page, draft and store are byte-identical.
        view.close_page();
        assert_eq!(draft, before, "cancel must restore/keep the exact draft");
        assert_eq!(view.sessions.draft("a"), Some(stored));
        assert_eq!(view.sessions.active_id(), Some("a"));
        // Bound: the 257th character is refused, buffer intact.
        view.open_commands_page();
        for _ in 0..MAX_PAGE_QUERY_CHARS {
            assert!(view.page_query_push('a'));
        }
        assert!(!view.page_query_push('a'));
        assert_eq!(view.page_query().chars().count(), MAX_PAGE_QUERY_CHARS);
    }

    /// Sessions search: a real UUID-shaped row list is filtered by the
    /// facade-owned query (selecting across filtered rows) while the chat
    /// composer draft and the per-session draft store are untouched.
    #[test]
    fn sessions_query_filters_uuid_rows_without_touching_drafts() {
        let uuid_a = "11111111-1111-1111-1111-111111111111";
        let uuid_b = "22222222-2222-2222-2222-222222222222";
        let mut view = view_with_sessions(uuid_a, &[uuid_a, uuid_b]);
        view.sessions.set_draft(uuid_a, "stored ünïcode").unwrap();
        view.open_page(Page::Sessions);
        view.set_page_rows(vec![
            PageRow {
                id: uuid_a.to_owned(),
                label: "Alpha".to_owned(),
                detail: String::new(),
                enabled: true,
                    directory: None,
            },
            PageRow {
                id: uuid_b.to_owned(),
                label: "Beta".to_owned(),
                detail: "active".to_owned(),
                enabled: true,
                    directory: None,
            },
        ]);
        let mut draft = "unsent chat draft".to_owned();
        for c in "beta".chars() {
            assert!(view.page_query_push(c));
        }
        assert_eq!(view.page_query(), "beta");
        // The filter is real: only the Beta row remains visible/selected.
        assert_eq!(
            view.page_selected().map(|row| row.label.as_str()),
            Some("Beta")
        );
        // Selection moves across the FILTERED rows (clamped to one row).
        view.page_next();
        assert_eq!(
            view.page_selected().map(|row| row.id.as_str()),
            Some(uuid_b)
        );
        view.page_prev();
        assert_eq!(
            view.page_selected().map(|row| row.id.as_str()),
            Some(uuid_b)
        );
        // Chat draft and per-session store are untouched by the query.
        assert_eq!(draft, "unsent chat draft");
        assert_eq!(view.sessions.draft(uuid_a), Some("stored ünïcode"));
        assert_eq!(view.sessions.active_id(), Some(uuid_a));
    }

    /// Permission broker ACK contract (the exact production classifier):
    /// ONLY an empty `204 No Content` accepts; `202`, `200`, `201`, `404`
    /// and a `204` carrying a body all refuse (fail closed).
    #[cfg(feature = "native")]
    #[test]
    fn permission_reply_accepts_only_empty_204() {
        use crate::tui_entry::permission_reply_accepted;
        assert!(permission_reply_accepted(204, ""));
        assert!(!permission_reply_accepted(202, ""));
        assert!(!permission_reply_accepted(200, ""));
        assert!(!permission_reply_accepted(201, ""));
        assert!(!permission_reply_accepted(404, ""));
        assert!(!permission_reply_accepted(204, "{}"));
        assert!(!permission_reply_accepted(500, ""));
    }

    /// `/new` ACK extraction (the exact production helper): only the
    /// nested `session.id` with a valid UUID is accepted; the old
    /// top-level `id` shape, a missing id, a non-UUID value and broken
    /// JSON are all static refusals — never a bind, never an invented id.
    #[cfg(feature = "native")]
    #[test]
    fn new_ack_extracts_only_nested_valid_session_id() {
        use crate::tui_entry::parse_created_session_id;
        let uuid = "11111111-1111-1111-1111-111111111111";
        let nested = format!(r#"{{"session":{{"id":"{uuid}"}},"title":"Chat"}}"#);
        assert_eq!(parse_created_session_id(&nested).as_deref(), Ok(uuid));
        // The old top-level shape must be refused even with a valid UUID.
        let top_level = format!(r#"{{"id":"{uuid}"}}"#);
        assert!(parse_created_session_id(&top_level).is_err());
        assert!(parse_created_session_id(r#"{"session":{}}"#).is_err());
        assert!(parse_created_session_id(r#"{"session":{"id":"not-a-uuid"}}"#).is_err());
        assert!(parse_created_session_id("{broken").is_err());
    }

    /// Failed-ACK empty-poll loophole: a REJECTED acknowledgement
    /// (`accepted: false` — the module reopens the choice as
    /// `AckOutcome::Rejected`) leaves the dialog OPEN, answerable and
    /// focus-owning, and the empty-GET poll must NEVER close it — not on
    /// the first None, not on any repeated None. The flag keys on the
    /// ACK outcome, never on the intent kind: this fixture dispatched an
    /// APPROVE intent whose reply was not accepted (transport failure or
    /// non-204 status — the exact production classification), and it must
    /// still await an explicit retry. Stale ACKs preserve flag and focus.
    /// No backend/network: the test drives the exact facade helpers the
    /// production dispatch and poll call.
    #[test]
    fn rejected_ack_keeps_dialog_open_through_empty_polls() {
        use crate::native_view_dialogs::{AckOutcome, DecisionIntent, DialogAck};
        let mut view = NativeView::new(120, 30);
        view.dialogs
            .open_permission("req-1", "session-1", "run shell: rm x")
            .expect("open pending decision");
        // Production Enter path: explicit selection, then the answer intent
        // carries the correlated attempt.
        view.dialogs.next();
        let intent = view.dialogs.answer().expect("answerable choice");
        assert!(
            matches!(intent, DecisionIntent::Approve { .. }),
            "approve intent: the ACK outcome, not the kind, drives the retry flag"
        );
        let attempt = intent.attempt();
        let outcome = view
            .ack_permission_reply(DialogAck {
                request_id: "req-1".to_owned(),
                session_id: "session-1".to_owned(),
                accepted: false,
                attempt,
            })
            .expect("matching ack");
        assert_eq!(
            outcome,
            AckOutcome::Rejected,
            "matching non-accepted ACK reopens, never closes"
        );
        assert!(view.permission_retry_open(), "retry awaits explicit input");
        // Empty authenticated GET, repeatedly: the poll never swallows the
        // decision — identical state every time.
        for _ in 0..2 {
            assert!(
                !view.permission_backend_resolved_close(),
                "rejected-ACK dialog is never backend-closed"
            );
            assert!(view.dialogs.is_open(), "decision stays open");
            assert!(!view.dialogs.pending(), "no in-flight ack expected");
            assert!(view.dialogs.intercepts_input(), "modal keeps focus");
        }
        // Still answerable: a fresh explicit selection produces the NEXT
        // attempt (production Esc/Enter retry — explicit user input only).
        view.dialogs.next();
        let retry = view
            .dialogs
            .answer()
            .expect("reopened choice is answerable");
        assert!(retry.attempt() > attempt, "retry carries a higher attempt");
        // A stale/mismatched ACK is refused by the module with NO state
        // change: flag and focus preserved.
        let stale = view.ack_permission_reply(DialogAck {
            request_id: "req-1".to_owned(),
            session_id: "session-1".to_owned(),
            accepted: false,
            attempt: retry.attempt() + 99,
        });
        assert!(stale.is_err(), "stale attempt must be refused");
        assert!(view.permission_retry_open(), "stale ack preserves the flag");
        assert!(view.dialogs.is_open());
    }

    /// Successful deny (empty-204 ACK accepted) is a LEGITIMATE close: the
    /// explicit Reject intent is answered, the dialog closes, the retry
    /// flag is cleared, and a later empty GET keeps it closed — never a
    /// reopen, never a retry.
    #[test]
    fn accepted_204_ack_closes_and_empty_poll_stays_closed() {
        use crate::native_view_dialogs::{AckOutcome, DecisionIntent, DialogAck};
        let mut view = NativeView::new(120, 30);
        view.dialogs
            .open_permission("req-2", "session-2", "write /tmp/x")
            .expect("open pending decision");
        // Explicit deny: select index 1 ("deny") → DecisionIntent::Reject.
        view.dialogs.next();
        view.dialogs.next();
        let intent = view.dialogs.answer().expect("explicit deny choice");
        assert!(matches!(intent, DecisionIntent::Reject { .. }));
        let attempt = intent.attempt();
        let outcome = view
            .ack_permission_reply(DialogAck {
                request_id: "req-2".to_owned(),
                session_id: "session-2".to_owned(),
                accepted: true,
                attempt,
            })
            .expect("matching ack");
        assert_eq!(
            outcome,
            AckOutcome::Closed,
            "empty-204 deny legitimately closes"
        );
        assert!(!view.permission_retry_open(), "no retry after a real close");
        assert!(!view.dialogs.is_open());
        // Empty GET stays closed: no resurrection, no reopen.
        assert!(!view.permission_backend_resolved_close());
        assert!(!view.dialogs.is_open());
        assert!(!view.dialogs.intercepts_input());
    }

    /// Unsubmitted open dialog (nothing dispatched — the backend request
    /// was resolved elsewhere) MAY close on the authenticated empty GET:
    /// that is the legitimate backend resolution, and it is the ONLY open
    /// dialog the poll is allowed to close.
    #[test]
    fn unsubmitted_open_dialog_closes_as_backend_resolution() {
        let mut view = NativeView::new(120, 30);
        view.dialogs
            .open_permission("req-3", "session-3", "net connect")
            .expect("open pending decision");
        assert!(!view.permission_retry_open(), "nothing dispatched yet");
        assert!(
            view.permission_backend_resolved_close(),
            "legitimate backend resolution closes the unsubmitted dialog"
        );
        assert!(!view.dialogs.is_open());
        assert!(
            !view.permission_backend_resolved_close(),
            "a closed dialog is a no-op for the poll helper"
        );
    }

    /// RECOVERY-DURABILITY-001: a REFUSED bind (failed fetch) keeps the
    /// previously accepted title/id pair, the drafts and the transcript
    /// atomically — status projection assertions added additively; the
    /// existing draft/state assertions are unchanged.
    #[test]
    fn refused_bind_keeps_bound_title_id_and_draft() {
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = view_with_sessions(A, &[A, B]);
        view.sessions.set_draft(B, "b-unsent").unwrap();
        view.set_session_binding(Some(A.to_owned()), Some("Alpha".to_owned()), Some(4));
        let mut transcript = vec!["old".to_owned()];
        let result = view.bind_commit(
            Err("daemon unreachable".to_owned()),
            "a-draft",
            &mut transcript,
            test_append,
        );
        assert!(result.is_err());
        // The binding tuple is exposed through the reachable Status page,
        // rather than the superseded permanently visible status column.
        view.open_page(Page::Status);
        let frame = view.render("a-draft", &transcript, false, &[]);
        assert!(
            frame.iter().any(|r| r.contains("session: Alpha (live)")),
            "bound title survives a refused bind"
        );
        assert!(
            frame.iter().any(|r| r.contains("messages: 4")),
            "confirmed snapshot count survives a refused bind"
        );
        // Right pane is 39 cols at 120: `session id: ` (12 cols) + the
        // first 27 chars of the canonical UUID are the exact visible
        // prefix — clipping can only truncate, never regroup. Full
        // identity stays asserted at state level below (active_id).
        assert!(
            frame
                .iter()
                .any(|r| r.contains("session id: aaaaaaaa-aaaa-4aaa-8aaa-aaa")),
            "bound id survives a refused bind"
        );
        assert_eq!(view.sessions.active_id(), Some(A));
        assert_eq!(view.sessions.draft(B), Some("b-unsent"));
        assert_eq!(transcript, vec!["old".to_owned()]);
        // Draft-capacity refusal (32 KiB + 1) likewise mutates nothing.
        let mut view2 = view_with_sessions(A, &[A, B]);
        view2.sessions.set_draft(B, "b-unsent").unwrap();
        view2.set_session_binding(Some(A.to_owned()), Some("Alpha".to_owned()), Some(4));
        let mut transcript2 = vec!["old".to_owned()];
        let oversized = "x".repeat(32 * 1024 + 1);
        let result2 = view2.bind_commit(
            Ok((B.to_owned(), vec![], vec![row(A), row(B)], 7)),
            &oversized,
            &mut transcript2,
            test_append,
        );
        assert!(result2.is_err());
        view2.open_page(Page::Status);
        let frame2 = view2.render("a-draft", &transcript2, false, &[]);
        assert!(
            frame2.iter().any(|r| r.contains("session: Alpha (live)")),
            "capacity refusal keeps the bound pair"
        );
        assert!(
            frame2.iter().any(|r| r.contains("messages: 4")),
            "capacity refusal keeps the confirmed count (the refused 7 is never applied)"
        );
        assert!(
            !frame2.iter().any(|r| r.contains("messages: 7")),
            "the refused snapshot count never reaches the projection"
        );
        assert_eq!(view2.sessions.active_id(), Some(A));
        assert_eq!(view2.sessions.draft(B), Some("b-unsent"));
        assert_eq!(transcript2, vec!["old".to_owned()]);
    }

    /// RECOVERY-DURABILITY-001: a successful bind commits id, title and
    /// the confirmed persisted message count TOGETHER from the one
    /// accepted snapshot tuple (the same payload the `LiveSnapshot`
    /// title/count come from) — never a stale title or count on the new
    /// id, never a bare id left bound from before the switch.
    #[test]
    fn successful_bind_commits_id_and_title_together() {
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = view_with_sessions(A, &[A, B]);
        view.set_session_binding(Some(A.to_owned()), Some("Alpha".to_owned()), Some(4));
        let mut transcript = vec!["old".to_owned()];
        let fresh = vec![
            SessionRow {
                id: A.to_owned(),
                title: "Alpha".to_owned(),
                directory: None,
            },
            SessionRow {
                id: B.to_owned(),
                title: "Beta".to_owned(),
                directory: None,
            },
        ];
        let commit = view
            .bind_commit(
                Ok((B.to_owned(), vec!["h".to_owned()], fresh, 3)),
                "draft-a",
                &mut transcript,
                test_append,
            )
            .expect("bind commits");
        assert_eq!(commit.session_id, B);
        view.open_page(Page::Status);
        let frame = view.render("draft-a", &transcript, false, &[]);
        // `fresh` is the accepted authenticated listing — the exact payload
        // the `LiveSnapshot` title comes from — so id and title commit
        // together in this one transaction.
        assert!(
            frame.iter().any(|r| r.contains("session: Beta (live)")),
            "new bound title rendered: {frame:?}"
        );
        assert!(
            frame.iter().any(|r| r.contains("messages: 3")),
            "confirmed snapshot count rendered with the new tuple"
        );
        // Exact visible prefix of the new canonical id: 39-col right pane
        // keeps `session id: ` + the first 27 UUID chars (state-level full
        // identity is `commit.session_id` above).
        assert!(
            frame
                .iter()
                .any(|r| r.contains("session id: bbbbbbbb-bbbb-4bbb-8bbb-bbb")),
            "new identity rendered"
        );
        // No stale pair: the old bound status row is gone (the left pane's
        // row list legitimately shows the fresh titles, but the status
        // projection can never keep the old title next to the new id).
        assert!(
            !frame.contains(&"session: Alpha (live)".to_owned()),
            "no stale title on the new id"
        );
        // Full-shell rows begin with the left pane, so the single identity
        // row is counted by membership: exactly one frame row carries the
        // `session id:` segment (no duplicate identity row).
        assert_eq!(
            frame.iter().filter(|r| r.contains("session id: ")).count(),
            1
        );
        assert_eq!(transcript, vec!["h".to_owned()]);
    }

    /// RECOVERY-DURABILITY-001 (v4): a successful bind replaces the FULL
    /// accepted tuple — id, title and confirmed persisted count — in one
    /// atomic commit. A confirmed count of 0 (valid empty history) is a
    /// real accepted fact and renders truthfully; the previous count and
    /// title never survive the switch.
    #[test]
    fn successful_switch_replaces_id_title_and_count_together() {
        const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let mut view = view_with_sessions(A, &[A, B]);
        view.set_session_binding(Some(A.to_owned()), Some("Alpha".to_owned()), Some(4));
        let mut transcript = vec!["old".to_owned()];
        let commit = view
            .bind_commit(
                Ok((
                    B.to_owned(),
                    vec![],
                    vec![
                        SessionRow {
                            id: A.to_owned(),
                            title: "Alpha".to_owned(),
                            directory: None,
                        },
                        SessionRow {
                            id: B.to_owned(),
                            title: "Beta".to_owned(),
                            directory: None,
                        },
                    ],
                    0,
                )),
                "draft-a",
                &mut transcript,
                test_append,
            )
            .expect("bind commits");
        assert_eq!(commit.session_id, B);
        view.open_page(Page::Status);
        let frame = view.render("draft-a", &transcript, false, &[]);
        assert!(frame.iter().any(|r| r.contains("session: Beta (live)")));
        assert!(
            frame
                .iter()
                .any(|r| r.contains("session id: bbbbbbbb-bbbb-4bbb-8bbb-bbb")),
            "new identity rendered"
        );
        assert!(
            frame.iter().any(|r| r.contains("messages: 0")),
            "confirmed empty-history count 0 is a valid accepted fact"
        );
        assert!(
            !frame.iter().any(|r| r.contains("messages: 4")),
            "no stale count on the new id"
        );
        assert!(
            !frame.iter().any(|r| r.contains("session: Alpha (live)")),
            "no stale title on the new id"
        );
    }
}

#[cfg(test)]
mod modal_full_viewport_geometry_tests {
    use super::*;
    use crate::native_tabs::{TabOrientation, TabReservation};

    // Capture-backed fixtures from the pinned upstream TUI at
    // 450e7b92412c780a7b5a75226bb8d49aaca24e22 (Message Actions dialog),
    // `10-render-capture/dialog-geometry-summary.json`, SHA-256
    // 9d6067be0d0d41547cd0882f8238958415bbf2b8bfb714d3207a267365e5e828.
    // In 24/24 captures the panel top is exactly floor((rows + 2) / 4); the
    // header cell sits at panel_x + 4 and is NOT the outer panel edge.  The
    // raw frame `dialog-geometry-vertical-120x20.json`, SHA-256
    // f8d00f461a129f46e35d5c90dad50538fae55bcb3a5be82b61ffef27fc8365f7,
    // shows the 60-cell dialog background at columns 30..=89, proving the
    // outer panel x = (120 - 60) / 2 = 30 for the vertical-tab fixture while
    // its header cell is at x = 34.
    //
    // Case tuples are (cols, rows, panel_x, panel_y, content_budget) with
    // default (zero) box padding: content_y = panel_y + 1 (upstream panel
    // `paddingTop=1`) and budget = rows - 1 (footer) - content_y
    // - 1 (panel bottom row) - padding, all in the FULL viewport frame.
    const HORIZONTAL_CASES: &[(u16, u16, u16, u16, usize)] = &[
        (80, 19, 10, 5, 11),
        (80, 20, 10, 5, 12),
        (80, 21, 10, 5, 13),
        (80, 22, 10, 6, 13),
        (80, 23, 10, 6, 14),
        (80, 24, 10, 6, 15),
        (80, 25, 10, 6, 16),
        (80, 26, 10, 7, 16),
        (80, 27, 10, 7, 17),
        (80, 28, 10, 7, 18),
        (80, 29, 10, 7, 19),
        (80, 30, 10, 8, 19),
        (80, 31, 10, 8, 20),
        (80, 32, 10, 8, 21),
        (80, 33, 10, 8, 22),
        (80, 34, 10, 9, 22),
        (80, 35, 10, 9, 23),
        (80, 36, 10, 9, 24),
    ];

    const VERTICAL_CASES: &[(u16, u16, u16, u16, usize)] = &[
        (120, 20, 30, 5, 12),
        (120, 21, 30, 5, 13),
        (120, 24, 30, 6, 15),
        (120, 25, 30, 6, 16),
        (120, 32, 30, 8, 21),
        (120, 33, 30, 8, 22),
    ];

    /// Assert the shared rectangle/budget/footer/hit contract for one
    /// capture fixture.  `rows` is the FULL viewport height (the frame
    /// `content_y` is measured in); the footer is its last row.
    fn assert_exact_geometry(
        view: &NativeView,
        cols: u16,
        rows: u16,
        expected_x: u16,
        expected_y: u16,
        expected_budget: usize,
    ) {
        let modal = view.modal_presentation();
        let budget = view.modal_content_height();
        assert_eq!(modal.x, expected_x, "{cols}x{rows}: panel x (outer edge)");
        assert_eq!(modal.y, expected_y, "{cols}x{rows}: panel y");
        assert_eq!(
            modal.content_y,
            expected_y + 1,
            "{cols}x{rows}: content_y = panel_y + paddingTop(1)"
        );
        assert_eq!(
            budget, expected_budget,
            "{cols}x{rows}: exact full-frame content budget"
        );
        // Explicit rectangle bounds: panel inside the viewport ...
        assert_eq!(modal.width, 60, "{cols}x{rows}: capture fixture is the medium preset");
        assert!(
            usize::from(modal.x) + usize::from(modal.width) <= usize::from(cols),
            "{cols}x{rows}: panel exceeds frame width"
        );
        // ... content rect inside the panel rect ...
        assert!(modal.content_x >= modal.x, "{cols}x{rows}: content_x left of panel");
        assert_eq!(
            modal.content_x,
            modal.x + 2,
            "{cols}x{rows}: zero-padding content inset is two cells"
        );
        assert!(
            usize::from(modal.content_x) + usize::from(modal.content_width)
                <= usize::from(modal.x) + usize::from(modal.width),
            "{cols}x{rows}: content exceeds panel width"
        );
        // ... content below the panel's top padding row ...
        assert!(modal.content_y > modal.y, "{cols}x{rows}: top/content overlap");
        // ... and content + bottom padding + the panel's bottom row end
        // exactly above the footer row.
        assert_eq!(
            usize::from(modal.content_y) + budget + usize::from(modal.bottom_padding) + 1,
            usize::from(rows) - 1,
            "{cols}x{rows}: modal panel must end exactly above the footer row"
        );
        // Hit regions agree with the painted budget: the first content cell
        // maps to (0, 0); the first row past the budget and the footer row
        // are outside.
        assert_eq!(
            modal.content_point(modal.content_x, modal.content_y, budget),
            Some((0, 0)),
            "{cols}x{rows}: first content cell"
        );
        assert_eq!(
            modal.content_point(modal.content_x, modal.content_y + budget as u16, budget),
            None,
            "{cols}x{rows}: first row past the budget"
        );
        assert_eq!(
            modal.content_point(modal.content_x, rows - 1, budget),
            None,
            "{cols}x{rows}: footer row"
        );
    }

    #[test]
    fn horizontal_panels_match_captured_top_floor_rows_plus_2_div4() {
        for &(cols, rows, x, y, budget) in HORIZONTAL_CASES {
            let mut view = NativeView::new(cols, rows);
            // Simulate the horizontal tab strip (1 row at top) like the captures.
            let reservation = TabReservation::for_view(TabOrientation::Horizontal, cols, rows);
            view.set_tab_reservation(reservation);
            assert_exact_geometry(&view, cols, rows, x, y, budget);
        }
    }

    #[test]
    fn vertical_tab_panels_center_against_full_viewport_not_content_area() {
        for &(cols, rows, x, y, budget) in VERTICAL_CASES {
            let mut view = NativeView::new(cols, rows);
            let reservation = TabReservation::for_view(TabOrientation::Vertical, cols, rows);
            view.set_tab_reservation(reservation);
            assert_exact_geometry(&view, cols, rows, x, y, budget);
        }
    }

    #[test]
    fn no_tabs_120x32_preserves_existing_y8() {
        // Regression guard: the existing no-tabs 120x32 y=8 must remain correct.
        let mut view = NativeView::new(120, 32);
        view.set_tab_reservation(TabReservation::default());
        assert_exact_geometry(&view, 120, 32, 30, 8, 21);
    }

    #[test]
    fn modal_content_budget_counts_the_horizontal_tab_row_in_the_full_frame() {
        // Regression for the reviewed mixed-frame defect
        // (`modal-full-viewport-review-combined/REPORT.md` finding 4): the
        // horizontal tab strip lives INSIDE the full viewport frame that
        // `content_y` is measured from, so the budget must count it.  A
        // `render_height()`-based budget (tab-reduced rows) returns 12 here
        // (render_height = 21 for a 22-row frame with a 1-row tab strip);
        // the exact full-frame budget is
        // 22 - 1 (footer) - 7 (content_y) - 1 (panel bottom row) - 0 = 13.
        let mut view = NativeView::new(80, 22);
        view.set_tab_reservation(TabReservation::for_view(TabOrientation::Horizontal, 80, 22));
        let modal = view.modal_presentation();
        assert_eq!(modal.y, 6);
        assert_eq!(modal.content_y, 7);
        assert_eq!(view.modal_content_height(), 13);
        // The vertical orientation has y_offset = 0, so its frame is already
        // full-height: the same formula must hold unchanged.
        let mut vertical = NativeView::new(120, 22);
        vertical.set_tab_reservation(TabReservation::for_view(TabOrientation::Vertical, 120, 22));
        assert_eq!(vertical.modal_presentation().content_y, 7);
        assert_eq!(vertical.modal_content_height(), 13);
    }

    #[test]
    fn tiny_viewports_never_produce_negative_or_overflowing_geometry() {
        use crate::native_box_style::{BoxAppearance, MAX_PADDING};
        // Every 0..=10 cols/rows pair x every dialog size preset x every
        // padding value x both tab orientations and the untabbed default.
        // The exact budget identity, rectangle containment and hit mapping
        // are asserted unconditionally; height bounds never depend on width
        // degeneracy (the only waived case is a 0-1 row frame, which is
        // footer-only and inert by construction).
        for cols in 0u16..=10 {
            for rows in 0u16..=10 {
                for preset in [DialogSize::Medium, DialogSize::Large, DialogSize::XLarge] {
                    for padding in 0u8..=MAX_PADDING {
                        for orientation in
                            [None, Some(TabOrientation::Horizontal), Some(TabOrientation::Vertical)]
                        {
                            let mut view = NativeView::new(cols, rows);
                            view.set_dialog_size(preset);
                            view.set_box_appearance(BoxAppearance {
                                padding,
                                ..BoxAppearance::default()
                            });
                            view.set_tab_reservation(match orientation {
                                Some(orientation) => {
                                    TabReservation::for_view(orientation, cols, rows)
                                }
                                None => TabReservation::default(),
                            });
                            let modal = view.modal_presentation();
                            let budget = view.modal_content_height();
                            let label =
                                format!("{cols}x{rows} {preset:?} pad={padding} {orientation:?}");
                            // Exact budget identity in the full-viewport
                            // frame, from first principles (never from the
                            // tab-reduced render height):
                            // rows - footer(1) - content_y - panel bottom(1)
                            // - bottom padding.
                            let frame_rows = if cols == 0 { 0usize } else { usize::from(rows) };
                            let expected = if modal.content_width == 0 {
                                0
                            } else {
                                frame_rows
                                    .saturating_sub(1)
                                    .saturating_sub(usize::from(modal.content_y))
                                    .saturating_sub(1)
                                    .saturating_sub(usize::from(modal.bottom_padding))
                            };
                            assert_eq!(budget, expected, "budget {label}");
                            // The content start never lands past the frame's
                            // last row (the rejected test admitted
                            // content_y == rows here).
                            assert!(
                                usize::from(modal.content_y) <= usize::from(rows).saturating_sub(1),
                                "content_y outside frame {label}"
                            );
                            // Panel containment in the frame width.
                            assert!(
                                usize::from(modal.x) + usize::from(modal.width)
                                    <= usize::from(cols),
                                "panel width overflow {label}"
                            );
                            assert_eq!(
                                modal.width,
                                cols.saturating_sub(2).min(preset.width()),
                                "width clamp {label}"
                            );
                            // Content containment inside the panel (width).
                            assert!(modal.content_x >= modal.x, "content_x {label}");
                            assert!(
                                usize::from(modal.content_x) + usize::from(modal.content_width)
                                    <= usize::from(modal.x) + usize::from(modal.width),
                                "content width overflow {label}"
                            );
                            if rows >= 2 {
                                // Top pad row and content rows do not overlap.
                                assert!(modal.content_y > modal.y, "top/content overlap {label}");
                            }
                            if budget > 0 {
                                // Real content: content + bottom padding + the
                                // panel's bottom row end exactly above the
                                // footer row (rows - 1).
                                assert_eq!(
                                    usize::from(modal.content_y)
                                        + budget
                                        + usize::from(modal.bottom_padding)
                                        + 1,
                                    usize::from(rows) - 1,
                                    "footer separation {label}"
                                );
                            }
                            if rows <= 1 {
                                // A 0-1 row frame is footer-only: no content
                                // row can exist.
                                assert_eq!(budget, 0, "inert frame {label}");
                            }
                            // Hit testing matches the content rectangle
                            // exactly, whatever the width degeneracy: cells
                            // in the content rect map to (column, row), every
                            // other cell misses.
                            for y in 0..=rows {
                                for x in 0..=cols {
                                    let inside = x >= modal.content_x
                                        && usize::from(x)
                                            < usize::from(modal.content_x)
                                                + usize::from(modal.content_width)
                                        && y >= modal.content_y
                                        && usize::from(y)
                                            < usize::from(modal.content_y) + budget;
                                    match modal.content_point(x, y, budget) {
                                        Some((column, row)) => {
                                            assert!(
                                                inside,
                                                "hit outside content rect {label} at {x},{y}"
                                            );
                                            assert_eq!(column, x - modal.content_x, "{label}");
                                            assert_eq!(
                                                row,
                                                usize::from(y - modal.content_y),
                                                "{label}"
                                            );
                                        }
                                        None => assert!(
                                            !inside,
                                            "miss inside content rect {label} at {x},{y}"
                                        ),
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn modal_overlapping_left_rail_preserves_hit_test_identity() {
        // Vertical tabs overlap the modal panel. Hit testing must still work
        // in full-viewport coordinates; content_point must not double-apply
        // the x_offset.  Every content rect cell maps to itself and every
        // cell outside (rail cells, footer row, rows past the budget) misses.
        let mut view = NativeView::new(120, 32);
        let reservation = TabReservation::for_view(TabOrientation::Vertical, 120, 32);
        view.set_tab_reservation(reservation);
        let modal = view.modal_presentation();
        let content_height = view.modal_content_height();
        assert_eq!(modal.x, 30, "panel overlays the 42-cell left rail (capture x=30)");
        assert_eq!(content_height, 21, "full-frame budget 32 - 1 - 9 - 1");
        // A click on the first content cell maps to (0, 0).
        assert_eq!(
            modal.content_point(modal.content_x, modal.content_y, content_height),
            Some((0, 0)),
        );
        // A click on the left rail (before content_x) is outside the modal.
        assert_eq!(
            modal.content_point(modal.content_x.saturating_sub(1), modal.content_y, content_height),
            None,
        );
        // A click below the content area is outside.
        assert_eq!(
            modal.content_point(
                modal.content_x,
                modal.content_y.saturating_add(u16::try_from(content_height).unwrap() + 1),
                content_height
            ),
            None,
        );
        // The last content row maps in; the footer row maps out.
        let last = modal.content_y + u16::try_from(content_height).unwrap() - 1;
        assert_eq!(
            modal.content_point(modal.content_x, last, content_height),
            Some((0, content_height - 1)),
        );
        assert_eq!(modal.content_point(modal.content_x, 31, content_height), None);
    }

    #[test]
    fn modal_overlapping_top_tabs_preserves_hit_test_identity() {
        // Horizontal tabs overlap the modal panel. Hit testing must work in
        // full-viewport coordinates; the panel geometry must be identical to
        // the untabbed frame of the same terminal size.
        let mut view = NativeView::new(80, 24);
        let reservation = TabReservation::for_view(TabOrientation::Horizontal, 80, 24);
        view.set_tab_reservation(reservation);
        let modal = view.modal_presentation();
        let content_height = view.modal_content_height();
        let mut untabbed = NativeView::new(80, 24);
        untabbed.set_tab_reservation(TabReservation::default());
        assert_eq!(modal, untabbed.modal_presentation(), "viewport-owned overlay geometry");
        assert_eq!(modal.y, 6);
        assert_eq!(modal.content_y, 7);
        assert_eq!(content_height, 15, "full-frame budget 24 - 1 - 7 - 1");
        assert_eq!(
            modal.content_point(modal.content_x, modal.content_y, content_height),
            Some((0, 0)),
        );
        // Click in the tab row (above panel y) is outside the modal content.
        assert_eq!(modal.content_point(modal.content_x, modal.y, content_height), None);
        // The footer row (23) is outside.
        assert_eq!(modal.content_point(modal.content_x, 23, content_height), None);
    }
}


#[cfg(test)]
mod p05_footer_caller_regression {
    use super::NativeView;

    fn display_cells(text: &str) -> usize {
        let mut cells = 0;
        crate::native_view_layout::visit_unpadded_cells(text, usize::from(u16::MAX), |_, width| {
            cells += width;
        });
        cells
    }

    #[test]
    fn shell_footer_uses_full_padded_row_and_returns_to_original_idle_footer() {
        let mut view = NativeView::new(80, 12);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".to_owned());
        view.set_context_window(Some(10_000));
        view.set_usage(1_000, 0, None, None);
        view.set_prompt_mode(true);

        let wide = view.render_typed("", &[], false, &[]);
        let wide_row = wide.last().expect("footer row");
        assert_eq!(display_cells(wide_row), 80);
        assert!(wide_row.starts_with("  esc exit shell mode"), "source inset: {wide_row:?}");
        assert_eq!(wide_row.trim(), "esc exit shell mode");

        view.resize(43, 12);
        let narrow = view.render_typed("", &[], false, &[]);
        let narrow_row = narrow.last().expect("narrow footer row");
        assert_eq!(display_cells(narrow_row), 43);
        assert!(narrow_row.starts_with("  esc shell"), "source inset: {narrow_row:?}");
        assert_eq!(narrow_row.trim(), "esc shell");

        view.set_prompt_mode(false);
        view.resize(80, 12);
        let idle = view.render_typed("", &[], false, &[]);
        let idle_row = idle.last().expect("idle footer row");
        assert_eq!(display_cells(idle_row), 80);
        assert!(!idle_row.contains("esc shell"));
        assert!(!idle_row.contains("exit shell mode"));
        // FOOTER-CHROME: the idle directory is restored in the composer
        // footer row — the single upstream location row
        // (`prompt/index.tsx:1943-1961`) — and the shared shell row restores
        // the usage chrome without repeating the path.
        assert_eq!(
            idle.iter().filter(|row| row.contains("/fixture/project")).count(),
            1,
            "exactly one directory row after shell mode: {idle:?}"
        );
        assert!(
            !idle_row.contains("/fixture/project"),
            "shell row must not duplicate the directory: {idle_row:?}"
        );
        assert!(idle_row.contains("1.0K (10%)"), "persistent context restored: {idle_row:?}");
    }
}

#[cfg(test)]
mod dialog_stack_composition_tests {
    use super::*;
    use crate::native_modal_layer::{DialogSize as StackSize, ModalKey};
    use crate::native_view_dialogs::{DialogKind, DialogRequest};

    fn confirm(title: &str) -> DialogRequest {
        DialogRequest {
            id: "req-1".to_owned(),
            session_id: "ses-1".to_owned(),
            kind: DialogKind::Confirm,
            title: title.to_owned(),
            choices: vec!["continue".to_owned(), "cancel".to_owned()],
            message: None,
            disabled: Vec::new(),
            error: None,
            description: None,
        }
    }

    /// The panel that paints and the entry that gates input read one size
    /// class: the dialog store (`ui/dialog.tsx:432-434`), not a parallel
    /// view-local preset.
    #[test]
    fn dialog_panel_width_comes_from_the_stack_size_class() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_dialog_size(DialogSize::Medium);
        view.dialogs
            .open_request_sized(confirm("Stack sized dialog"), StackSize::Large, false)
            .expect("valid request");

        let modal = view.modal_presentation();
        assert_eq!(modal.width, 88, "panel width follows the dialog store");
        assert_eq!(modal.x, 16);
        assert_eq!(modal.content_width, 84);
        let frame = view.render("", &[], false, &[]);
        assert_eq!(
            frame[usize::from(modal.content_y)].find("Stack sized dialog"),
            Some(usize::from(modal.content_x)),
            "the composed heading lands on the presentation content origin"
        );
    }

    /// `set_dialog_size` is the shell's `dialog.setSize()`: it writes the
    /// store, while opening resets it (`replace()`) so an overlay preset never
    /// leaks into the next dialog. The local preset still positions overlays
    /// that have no stack entry.
    #[test]
    fn set_dialog_size_writes_the_store_and_opening_resets_it() {
        let mut view = NativeView::new(120, 32);
        view.set_dialog_size(DialogSize::XLarge);
        assert_eq!(view.dialogs.dialog_size(), StackSize::XLarge);
        assert_eq!(view.modal_presentation().width, 116, "closed overlay preset");

        view.dialogs
            .open_permission("req-x", "ses-x", "run fixture command")
            .expect("open permission");
        assert_eq!(view.dialogs.dialog_size(), StackSize::Medium, "replace() resets the store");
        assert_eq!(view.modal_presentation().width, 60, "open dialog paints the store size");

        view.dialogs.close();
        assert_eq!(
            view.modal_presentation().width,
            116,
            "overlay preset survives the dialog store reset"
        );
    }

    /// DIALOG-01: the live modal geometry must be the `native_modal_layer`
    /// helper output (`dialogWidth(size)` capped by
    /// `maxWidth={dimensions().width - 2}` and the backdrop's
    /// `alignItems="center"`, `ui/dialog.tsx:30-34,63,80-81`), not a locally
    /// re-derived copy of the same formulas.
    #[test]
    fn modal_presentation_matches_dialog_panel_helpers() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.dialogs
            .open_permission("req-x", "ses-x", "run fixture command")
            .expect("open permission");
        let size = view.dialogs.dialog_size();
        let center_cols = view.layout.cols;
        let modal = view.modal_presentation();
        assert_eq!(
            modal.width,
            crate::native_modal_layer::dialog_panel_width(size, center_cols),
            "live width is dialog_panel_width"
        );
        assert_eq!(
            modal.x,
            crate::native_modal_layer::dialog_panel_x(size, center_cols),
            "live x is dialog_panel_x"
        );
    }

    /// Rows come from the stack entry itself: closing through the modal stack
    /// (Escape route) removes the painted rows, and no boolean mirror can keep
    /// them on screen.
    #[test]
    fn composed_rows_belong_to_the_stack_entry_and_stop_when_it_closes() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.dialogs
            .open_permission("req-1", "ses-1", "write /tmp/example")
            .expect("open permission");
        let frame = view.render("", &[], false, &[]);
        assert!(
            frame.iter().any(|row| row.contains("write /tmp/example")),
            "the open entry paints"
        );

        let route = view.dialogs.escape_route(false);
        assert_eq!(route.key, ModalKey::Closed);
        assert!(!view.dialogs.is_open());
        let frame = view.render("", &[], false, &[]);
        assert!(
            !frame.iter().any(|row| row.contains("write /tmp/example")),
            "a closed stack paints no dialog rows"
        );
    }

    /// Paint and pointer input address the same cells: the footer cell a user
    /// clicks is the cell the composed row painted, at the documented content
    /// width, and the rows are exactly the composed rows.
    #[test]
    fn painted_dialog_cells_are_the_cells_pointer_hit_testing_addresses() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.dialogs
            .open_permission("req-9", "ses-9", "run fixture command")
            .expect("open permission");
        let modal = view.modal_presentation();
        let budget = view.modal_content_height();
        let frame = view.render("", &[], false, &[]);

        let first = usize::from(modal.content_y);
        let (row_index, footer_start) = frame
            .iter()
            .enumerate()
            .skip(first)
            .find_map(|(row, line)| {
                line.find("click here confirm")
                    .map(|start| (row - first, start))
            })
            .expect("painted confirm footer");
        assert!(footer_start >= usize::from(modal.content_x));
        let column = footer_start - usize::from(modal.content_x);
        assert_eq!(
            modal.content_point(
                u16::try_from(footer_start).expect("column fits"),
                u16::try_from(first + row_index).expect("row fits"),
                budget
            ),
            Some((u16::try_from(column).expect("column fits"), row_index)),
            "pointer coordinates resolve to the painted footer cell"
        );
        assert!(
            view.dialogs.confirm_at_cell_with_metrics(
                view.dialog_layout_metrics(modal.content_width),
                row_index,
                column
            ),
            "the hit-test path confirms the painted footer cell"
        );

        let composed = view
            .dialogs
            .compose_at(view.dialog_frame_rect(modal), budget)
            .expect("an open stack composes");
        assert_eq!(composed.rows.len(), budget);
        for (index, row) in composed.rows.iter().enumerate() {
            let start = usize::from(modal.content_x);
            let end = start + row.text.len();
            assert_eq!(
                &frame[first + index][start..end],
                row.text.as_str(),
                "painted row {index} is the composed row"
            );
        }
    }
}

#[cfg(test)]
mod transcript_scrollbar_tests {
    use super::*;
    use crate::native_view_chat::{ChatMessage, ChatRole};

    fn long_conversation(count: usize) -> Vec<ChatMessage> {
        (0..count)
            .map(|index| {
                ChatMessage::text(
                    if index % 2 == 0 { ChatRole::User } else { ChatRole::Assistant },
                    format!("message {index} lorem ipsum dolor sit amet consectetur"),
                )
            })
            .collect()
    }

    #[test]
    fn disabled_scrollbar_paints_nothing_and_preserves_text_width() {
        let mut view = NativeView::new(96, 24);
        view.set_session_route(true);
        let messages = long_conversation(40);
        let _ = view.render_typed("draft", &messages, false, &[]);
        assert_eq!(view.transcript_scrollbar(), None);
        assert!(!view.scrollbar_enabled());
    }

    #[test]
    fn staged_revert_card_renders_at_the_transcript_foot() {
        // MSG-009: a staged revert paints the real card (`index.tsx:2254-2324`)
        // in the transcript, above the composer, and consumes its own rows from
        // the body budget.
        let mut view = NativeView::new(96, 24);
        view.set_session_route(true);
        view.set_session_revert(Some(crate::native_view_chat::RevertCard::new(
            2,
            [crate::native_view_chat::RevertFileChange {
                file: "src/a.rs".to_owned(),
                status: crate::native_view_chat::RevertFileStatus::Modified,
                additions: 3,
                deletions: 1,
            }],
        )));
        let messages = long_conversation(3);
        let frame = view.render_typed("draft", &messages, false, &[]);
        let joined = frame.join("\n");
        assert!(
            joined.contains("2 messages reverted"),
            "the revert card count row is painted: {joined:?}"
        );
        assert!(
            joined.contains("M src/a.rs") && joined.contains("+3") && joined.contains("-1"),
            "the file row carries status and line counts: {joined:?}"
        );
        assert!(
            joined.contains("/redo to restore"),
            "the redo hint is painted: {joined:?}"
        );
        // Clearing the card removes it from the next frame.
        view.set_session_revert(None);
        let cleared = view.render_typed("draft", &messages, false, &[]).join("\n");
        assert!(!cleared.contains("messages reverted"), "cleared card is gone: {cleared:?}");
    }

    #[test]
    fn enabled_scrollbar_reserves_two_cells_and_tracks_the_viewport() {
        let mut view = NativeView::new(96, 24);
        view.set_session_route(true);
        view.set_scrollbar_enabled(true);
        let messages = long_conversation(40);
        let frame = view.render_typed("draft", &messages, false, &[]);
        let scrollbar = view.transcript_scrollbar().expect("overflowing transcript shows the bar");
        assert_eq!(scrollbar.total_rows > usize::from(scrollbar.height), true);
        assert!(scrollbar.thumb.is_some(), "overflowing content paints a thumb");
        // Track sits on the viewport's right edge: the last padded cell before
        // the view's own 2-cell right margin.
        assert_eq!(scrollbar.x, view.presentation().main_width - 3);
        let (start, len) = scrollbar.thumb.unwrap();
        assert_eq!(scrollbar.offset, scrollbar.total_rows - usize::from(scrollbar.height), "a fresh render follows the tail");
        assert!(len >= 1 && start + len <= scrollbar.height);
        assert_eq!(start + len, scrollbar.height, "the tail pins the thumb to the track bottom");
        // Reserved cells: no transcript text reaches the track column.
        for row in scrollbar.y..scrollbar.y + scrollbar.height {
            let cell = crate::native_view_layout::slice_cells(&frame[usize::from(row)], scrollbar.x, 1);
            assert_eq!(cell, " ", "row {row} must not paint under the track: {cell:?}");
        }
    }

    #[test]
    fn thumb_moves_up_when_the_transcript_scrolls_away_from_the_tail() {
        let mut view = NativeView::new(96, 24);
        view.set_session_route(true);
        view.set_scrollbar_enabled(true);
        let messages = long_conversation(60);
        let _ = view.render_typed("draft", &messages, false, &[]);
        let tail = view.transcript_scrollbar().expect("bar").thumb.expect("thumb");
        view.scroll_up(10);
        let _ = view.render_typed("draft", &messages, false, &[]);
        let scrolled = view.transcript_scrollbar().expect("bar").thumb.expect("thumb");
        assert!(scrolled.0 < tail.0, "scrolling up moves the thumb toward the top: {scrolled:?} vs {tail:?}");
    }

    #[test]
    fn fitting_content_shows_the_track_without_a_thumb() {
        let mut view = NativeView::new(96, 24);
        view.set_session_route(true);
        view.set_scrollbar_enabled(true);
        let messages = vec![ChatMessage::text(ChatRole::User, "short")];
        let _ = view.render_typed("draft", &messages, false, &[]);
        let scrollbar = view.transcript_scrollbar().expect("the bar reserves its cells whenever shown");
        assert_eq!(scrollbar.thumb, None, "content that fits has no thumb");
    }
}

#[cfg(test)]
mod live_footer_tests {
    use super::*;

    // Upstream `prompt/footer.tsx:22-28,80-96`: the live span reads
    // `N subagent(s)` and sits at the end of the footer status row, and its
    // pointer target is the span rectangle (`:84-88`).
    #[test]
    fn live_subagent_label_paints_and_hits_its_own_cells() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.set_composer_model("fixture", "openai");
        view.set_live_children(2, Some("ses_child".into()));
        let frame = view.render_typed("draft", &[], false, &[]);
        let (x, y, cells) = view.live_footer_hit().expect("label admitted");
        let row = &frame[usize::from(y)];
        assert!(row.contains("2 subagents"), "footer row: {row:?}");
        let painted: String = row
            .chars()
            .skip(usize::from(x))
            .take(usize::from(cells))
            .collect();
        assert_eq!(painted, "2 subagents");
        assert_eq!(view.live_footer_action(x, y), Some("ses_child"));
        assert_eq!(view.live_footer_action(x.saturating_sub(1), y), None);
        assert_eq!(view.live_footer_action(x, y.saturating_add(1)), None);
    }

    #[test]
    fn live_subagent_label_is_singular_and_absent_at_zero() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.set_composer_model("fixture", "openai");
        view.set_live_children(1, Some("ses_child".into()));
        let frame = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(frame.contains("1 subagent "), "{frame}");
        assert!(!frame.contains("1 subagents"));

        view.set_live_children(0, Some("ses_child".into()));
        let frame = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(!frame.contains("subagent"), "no count at zero: {frame}");
        assert_eq!(view.live_footer_hit(), None);
    }

    #[test]
    fn live_label_stays_off_home_and_off_rows_that_would_clip_it() {
        let mut view = NativeView::new(100, 32);
        view.set_composer_model("fixture", "openai");
        view.set_live_children(2, Some("ses_child".into()));
        view.set_session_route(false);
        let home = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(!home.contains("subagent"), "home prompt has no session footer: {home}");
        assert_eq!(view.live_footer_hit(), None);

        // A long workspace directory on a narrow main column leaves no room
        // for the label; it is omitted rather than clipped mid-word, so no
        // hit rectangle is published over cells that were never painted.
        let mut narrow = NativeView::new(40, 24);
        narrow.set_session_route(true);
        narrow.set_composer_model("fixture", "openai");
        narrow.set_workspace("/tmp/some/deeply/nested/workspace/path/that/fills/the/row".into());
        narrow.set_live_children(2, Some("ses_child".into()));
        let frame = narrow.render_typed("draft", &[], false, &[]);
        assert!(!frame.join("\n").contains("2 subagents"), "{frame:?}");
        assert_eq!(narrow.live_footer_hit(), None);
    }

    #[test]
    fn published_hit_always_covers_painted_label_cells() {
        // A hit rectangle must never extend past the cells `padded` actually
        // painted (its interior is `width - 2 * padding`), and a label that
        // does not fit is dropped whole, never truncated with a live target.
        for width in [24u16, 30, 40, 52, 60, 80, 100] {
            let mut view = NativeView::new(width, 24);
            view.set_session_route(true);
            view.set_composer_model("fixture", "openai");
            view.set_workspace("/tmp/ws-with-a-moderately-long-name".into());
            view.set_live_children(2, Some("ses_child".into()));
            let frame = view.render_typed("draft", &[], false, &[]);
            match view.live_footer_hit() {
                Some((x, y, cells)) => {
                    let painted: String = frame[usize::from(y)]
                        .chars()
                        .skip(usize::from(x))
                        .take(usize::from(cells))
                        .collect();
                    assert_eq!(painted, "2 subagents", "width {width}: {:?}", frame[usize::from(y)]);
                }
                None => assert!(
                    !frame.join("\n").contains("subagent"),
                    "width {width}: an unpainted label must not leave text behind: {frame:?}"
                ),
            }
        }
    }

    #[test]
    fn shell_mode_never_paints_the_subagent_label() {
        let mut view = NativeView::new(100, 32);
        view.set_session_route(true);
        view.set_composer_model("fixture", "openai");
        view.set_live_children(2, Some("ses_child".into()));
        view.set_prompt_mode(true);
        let frame = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(!frame.contains("subagent"), "{frame}");
        assert_eq!(view.live_footer_hit(), None);
    }

    #[test]
    fn live_label_hit_follows_the_tab_reservation_offset() {
        let mut view = NativeView::new(120, 30);
        view.set_session_route(true);
        view.set_composer_model("fixture", "openai");
        view.set_live_children(3, Some("ses_child".into()));
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Vertical,
            120,
            30,
        ));
        let frame = view.render_typed("draft", &[], false, &[]);
        let (x, y, cells) = view.live_footer_hit().expect("label admitted");
        let painted: String = frame[usize::from(y)]
            .chars()
            .skip(usize::from(x))
            .take(usize::from(cells))
            .collect();
        assert_eq!(painted, "3 subagents", "frame row: {:?}", frame[usize::from(y)]);
    }
}

#[cfg(test)]
mod footer_facts_tests {
    use super::*;
    use crate::native_status_rail::{EditorRange, EditorState};

    const ROOT: &str = "11111111-1111-1111-1111-111111111111";

    fn live_children_status() -> crate::native_children::live::Status {
        let mut status = crate::native_children::live::Status::default();
        status
            .apply(
                ROOT,
                &serde_json::json!({ "children": [
                    {
                        "session_id": "22222222-2222-2222-2222-222222222222",
                        "parent_id": ROOT,
                        "description": "first child",
                        "agent": "explore",
                        "state": "running"
                    },
                    {
                        "session_id": "33333333-3333-3333-3333-333333333333",
                        "parent_id": ROOT,
                        "description": "second child",
                        "agent": "build",
                        "state": "running"
                    }
                ] }),
            )
            .expect("fixture children listing");
        status
    }

    /// The in-body composer footer row, located by the live-count hit that
    /// same row publishes. Counts and the editor file slot paint HERE (the
    /// `prompt.footer` rail slots), never in the shared shell statusline.
    fn composer_footer_row(view: &NativeView, frame: &[String]) -> String {
        let (_, y, _) = view.live_footer_hit().expect("live label admitted");
        frame[usize::from(y)].clone()
    }

    /// CP-15/CP-16: the single producer exposes the observed counts and editor
    /// context on `RailFacts` itself — the exact fields the footer rail paints —
    /// instead of leaving the hardcoded `0/0` from the shared statusline. This
    /// asserts the wiring contract directly, before any fitting/clipping in the
    /// painted row can hide it.
    #[test]
    fn cp16_composer_footer_facts_expose_live_counts_and_editor() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".to_owned());

        // No observations: the producer reports no counts and no editor fact,
        // never a fabricated `0 subagents · 0 shells` or a guessed path.
        {
            let facts = view.composer_footer_facts();
            assert_eq!(facts.subagents, 0);
            assert_eq!(facts.shells, 0);
            assert!(facts.editor.is_none());
        }

        // Install real facts from the live child-navigation status, the daemon
        // shell listing and the editor integration, then read them back off the
        // very `RailFacts` value the footer paints.
        view.set_live_children_status(&live_children_status());
        view.set_live_shell_rows(
            vec![crate::native_shell::ShellEntry::new(
                "sh-live",
                "cargo test",
                "running",
            )],
            &[],
        );
        view.set_editor_selection(Some((
            "/fixture/project/src/app.tsx".to_owned(),
            vec![EditorRange {
                start_line: 4,
                start_character: 0,
                end_line: 4,
                end_character: 3,
            }],
            EditorState::Attached,
        )));

        let facts = view.composer_footer_facts();
        assert_eq!(facts.subagents, 2, "running children from /children");
        assert_eq!(facts.shells, 1, "records from GET /api/shell");
        let editor = facts.editor.expect("editor fact is exposed on RailFacts");
        assert_eq!(editor.path, "/fixture/project/src/app.tsx");
        assert_eq!(editor.state, EditorState::Attached);
        assert_eq!(editor.ranges.len(), 1);
        assert_eq!(editor.ranges[0].start_line, 4);
    }

    /// CP-16: the footer's live-count producer reads the retained `/children`
    /// status and the acknowledged `GET /api/shell` listing — never a
    /// hardcoded zero. A shell status transition leaves the count unchanged
    /// (upstream `footer.tsx:29-35` counts records by identity, not status).
    #[test]
    fn cp16_footer_paints_live_children_and_shell_counts_from_view_state() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".to_owned());

        // No producer facts: no fabricated counts anywhere in the frame.
        assert_eq!(view.live_shell_count(), 0);
        let frame = view.render_typed("", &[], false, &[]);
        let all = frame.join("\n");
        assert!(!all.contains("subagent"), "no children observed: {all}");
        assert_eq!(view.live_footer_hit(), None);

        // Real facts: two running children (the live navigation status) and
        // two daemon shell records.
        view.set_live_children_status(&live_children_status());
        assert_eq!(view.live_subagents, 2, "two running children were observed");
        view.set_live_shell_rows(
            vec![
                crate::native_shell::ShellEntry::new("s1", "cargo test", "running"),
                crate::native_shell::ShellEntry::new("s2", "tail -f log", "completed"),
            ],
            &[],
        );
        assert_eq!(view.live_shell_count(), 2);
        let frame = view.render_typed("", &[], false, &[]);
        let row = composer_footer_row(&view, &frame);
        assert!(row.contains("2 subagents · 2 shells"), "live counts: {row:?}");
        assert_eq!(row.matches("2 subagents").count(), 1, "single paint: {row:?}");
        assert_eq!(
            frame.join("\n").matches("2 subagents").count(),
            1,
            "counts must not be painted twice in one frame"
        );
        // The shared shell statusline must stay count-free: the rail's `Live`
        // span maps to `RailSlot::Footer`, so feeding live counts into that
        // footer would duplicate the label here (the prior regression).
        let shared = frame.last().expect("statusline row");
        assert!(!shared.contains("subagent"), "no double paint: {shared:?}");
        assert!(!shared.contains("shell"), "no double paint: {shared:?}");

        // A shell transitioning running -> completed is still the same record.
        view.set_live_shell_rows(
            vec![
                crate::native_shell::ShellEntry::new("s1", "cargo test", "completed"),
                crate::native_shell::ShellEntry::new("s2", "tail -f log", "completed"),
            ],
            &[],
        );
        assert_eq!(view.live_shell_count(), 2);
        let frame = view.render_typed("", &[], false, &[]);
        let row = composer_footer_row(&view, &frame);
        assert!(
            row.contains("2 shells"),
            "a status transition never changes the count: {row:?}"
        );

        // Retraction: losing the daemon listing clears the count honestly.
        view.set_live_shell_rows(Vec::new(), &[]);
        assert_eq!(view.live_shell_count(), 0);
        let frame = view.render_typed("", &[], false, &[]);
        let row = composer_footer_row(&view, &frame);
        assert!(!row.contains("shell"), "retracted shells: {row:?}");
        assert!(row.contains("2 subagents"), "children remain: {row:?}");

        // The editor selection rides the same footer rail: a confirmed fact
        // paints its file/selection label, a retracted one paints nothing.
        view.set_editor_selection(Some((
            "/fixture/project/src/app.tsx".to_owned(),
            vec![EditorRange {
                start_line: 3,
                start_character: 0,
                end_line: 3,
                end_character: 8,
            }],
            EditorState::Attached,
        )));
        // Upstream `index.tsx:246-250`: non-`index.*` files render their
        // basename (`app.tsx`), not a directory-qualified path; the single
        // range on line 3 yields the `#3` selection suffix.
        let frame = view.render_typed("", &[], false, &[]);
        let row = composer_footer_row(&view, &frame);
        assert!(row.contains("app.tsx#3"), "editor fact: {row:?}");
        assert_eq!(row.matches("app.tsx#3").count(), 1, "single paint: {row:?}");
    }

    /// CP-15: the editor-file rail slot follows the producer. An explicit
    /// `None` paints nothing; a confirmed `(path, ranges, state)` tuple paints
    /// the file/selection label; retraction removes it.
    #[test]
    fn cp15_footer_editor_slot_follows_the_selection_producer() {
        let mut view = NativeView::new(120, 32);
        view.set_session_route(true);
        view.set_workspace("/fixture/project".to_owned());

        view.set_editor_selection(None);
        let frame = view.render_typed("", &[], false, &[]);
        let all = frame.join("\n");
        assert!(!all.contains("index.tsx"), "no editor fact: {all}");
        assert!(!all.contains("#7-9"), "no selection: {all}");

        let range = EditorRange {
            start_line: 7,
            start_character: 2,
            end_line: 9,
            end_character: 4,
        };
        view.set_editor_selection(Some((
            "/fixture/project/src/index.tsx".to_owned(),
            vec![range],
            EditorState::Pending,
        )));
        let frame = view.render_typed("", &[], false, &[]);
        // No live counts -> no hit, so locate the row by the editor label.
        let row = frame
            .iter()
            .find(|row| row.contains("index.tsx"))
            .expect("editor label painted")
            .clone();
        assert!(row.contains("src/index.tsx"), "editor path: {row:?}");
        assert!(row.contains("#7-9"), "selection label: {row:?}");
        assert_eq!(
            frame.join("\n").matches("src/index.tsx").count(),
            1,
            "the file slot paints once, not in the shared statusline"
        );

        // The alias setter is the same producer, so it can retract just as well.
        view.set_editor_context(None);
        let frame = view.render_typed("", &[], false, &[]);
        let all = frame.join("\n");
        assert!(!all.contains("index.tsx"), "retracted editor fact: {all}");
        assert!(!all.contains("#7-9"), "retracted selection: {all}");
    }
}

#[cfg(test)]
mod composer_dock_tests {
    use super::*;
    use crate::native_dock::{DockKey, DockKeyOutcome, DockStyle, DockTabId};
    use serde_json::json;

    const ROOT: &str = "11111111-1111-1111-1111-111111111111";
    const A: &str = "22222222-2222-2222-2222-222222222222";
    const B: &str = "33333333-3333-3333-3333-333333333333";

    fn status(children: serde_json::Value) -> crate::native_children::live::Status {
        let mut status = crate::native_children::live::Status::default();
        status
            .apply(ROOT, &json!({ "children": children }))
            .expect("fixture listing");
        status
    }

    fn children() -> serde_json::Value {
        json!([
            {
                "session_id": A,
                "parent_id": ROOT,
                "description": "first child",
                "agent": "explore",
                "state": "running"
            },
            {
                "session_id": B,
                "parent_id": ROOT,
                "description": "second child",
                "agent": "build",
                "state": "running"
            }
        ])
    }

    fn view_with(children: serde_json::Value) -> NativeView {
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_model(Some("fixture-model".into()));
        // COMPOSER-PARITY: the metadata row's model cell comes from the
        // composer's own selected-model fact, not a status-summary leak
        // through the old fallback (now the upstream unconnected state).
        view.set_composer_model("fixture-model", "fixture-provider");
        view.set_live_children_status(&status(children));
        view
    }

    // CP-23: the production view registers both always-mounted composer tabs
    // (`composer/index.tsx:127-128`), so Subagents (the first) is active.
    #[test]
    fn production_dock_registers_the_always_mounted_tabs() {
        let view = view_with(children());
        assert_eq!(view.dock_active_tab(), Some(DockTabId::Subagents));
    }

    #[test]
    fn cp23_live_dock_receives_tab_hints_through_set_hints() {
        let mut view = view_with(children());
        view.toggle_dock();
        let frame = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(
            frame.contains("interrupt") || frame.contains("show inactive"),
            "missing Subagents hint: {frame}"
        );
        assert!(frame.contains("tabs ←/→"), "missing tab footer hint: {frame}");
    }

    // CP-26: the production frame feeds the live `/api/shell` projection into
    // the mounted Shell tab. This is intentionally a rendered-frame assertion
    // (rather than only inspecting model state), because the pre-wire behavior
    // retained the list but painted an empty/nonexistent Shell body.
    #[test]
    fn cp26_live_dock_shell_tab_lists_live_shells() {
        let mut view = view_with(children());
        view.set_live_shell_rows(
            vec![crate::native_shell::ShellEntry::new(
                "shell-1",
                "cargo test --locked",
                "running",
            )],
            &[],
        );
        view.toggle_dock();
        assert_eq!(view.dock_active_tab(), Some(DockTabId::Subagents));
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Shell)
        );

        let frame = view.render_typed("draft", &[], false, &[]);
        assert!(
            frame.iter().any(|row| row.contains("cargo test --locked")),
            "Shell tab did not render the live shell row: {frame:?}"
        );
    }

    // CP-26: the Shell tab body lists only running shells, one row per command,
    // and never paints the captured output as an extra tail row.
    #[test]
    fn cp26_dock_shell_body_lists_only_running_shells_without_tail_row() {
        let mut view = view_with(children());
        let mut running = crate::native_shell::BackgroundShell::new(
            Some("shell-1".into()),
            None,
            Some("tail-only-text".into()),
            "running",
            true,
        );
        let _ = running.set_expanded(true, 0);
        view.set_live_shell_rows(
            vec![
                crate::native_shell::ShellEntry::new("shell-1", "cargo test\nverbose", "running"),
                crate::native_shell::ShellEntry::new("shell-2", "completed job", "completed"),
            ],
            &[running],
        );
        view.toggle_dock();
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Shell)
        );
        let frame = view.render_typed("draft", &[], false, &[]);
        let painted = frame.join("\n");
        assert!(painted.contains("cargo test"), "running command must paint: {painted}");
        assert!(!painted.contains("verbose"), "a multiline command is one row: {painted}");
        assert!(!painted.contains("completed job"), "completed shell must not list: {painted}");
        assert!(!painted.contains("tail-only-text"), "output is an action, not a row: {painted}");
        // The footer count is the full retained listing, not the filtered dock
        // rows — a status transition must not change that count (CP-16).
        assert_eq!(view.live_shell_rows().len(), 2);
    }

    /// Find the painted dock span whose text contains `needle`, across every
    /// composed row (border, title, body and hint rows).
    fn painted_span<'a>(
        block: &'a crate::native_dock::DockBlock,
        needle: &str,
    ) -> Option<&'a crate::native_dock::DockSpan> {
        block
            .rows
            .iter()
            .flat_map(|row| row.spans.iter())
            .find(|span| span.text.contains(needle))
    }

    // CP-26: the running-only action model's focused row is now VISIBLE in the
    // painted dock: exactly that row carries ShellActive + bold, every other
    // running row stays ShellBase, and a completed shell is never highlighted.
    // This is the regression the diagnosis confirmed (rows were all active=false).
    #[test]
    fn cp26_dock_shell_paints_the_focused_row_as_active() {
        let mut view = view_with(children());
        view.set_live_shell_rows(
            vec![
                crate::native_shell::ShellEntry::new("s1", "first command", "running"),
                crate::native_shell::ShellEntry::new("s2", "second command", "running"),
                crate::native_shell::ShellEntry::new("s3", "finished job", "completed"),
            ],
            &[],
        );
        // Mirror the action model's focus onto the second running shell.
        view.set_live_shell_selected(Some("s2"));
        assert_eq!(view.live_shell_selected(), Some("s2"));
        view.toggle_dock();
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Shell)
        );

        let block = view.dock_block_for(116).expect("shell dock block");
        let active = painted_span(&block, "second command").expect("focused row painted");
        assert_eq!(active.style, DockStyle::ShellActive, "focused row uses primary surface");
        assert!(active.bold, "focused row is bold (audit-composer.md:182)");

        let base = painted_span(&block, "first command").expect("other running row painted");
        assert_eq!(base.style, DockStyle::ShellBase);
        assert!(!base.bold, "a non-focused running row is not bold");
        assert!(painted_span(&block, "finished job").is_none(), "completed shell not listed");
    }

    // CP-26: moving the focus re-paints which row is active, and dropping the
    // focused shell out of the running set clears the stale highlight instead
    // of leaving another row falsely selected.
    #[test]
    fn cp26_dock_shell_selection_follows_focus_and_retraction() {
        let mut view = view_with(children());
        let running = || {
            vec![
                crate::native_shell::ShellEntry::new("s1", "alpha job", "running"),
                crate::native_shell::ShellEntry::new("s2", "beta job", "running"),
            ]
        };
        view.set_live_shell_rows(running(), &[]);
        view.set_live_shell_selected(Some("s1"));
        view.toggle_dock();
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Shell)
        );

        let block = view.dock_block_for(116).expect("block");
        assert_eq!(painted_span(&block, "alpha job").unwrap().style, DockStyle::ShellActive);

        view.set_live_shell_selected(Some("s2"));
        let block = view.dock_block_for(116).expect("block");
        assert_eq!(painted_span(&block, "alpha job").unwrap().style, DockStyle::ShellBase);
        assert_eq!(painted_span(&block, "beta job").unwrap().style, DockStyle::ShellActive);

        // The focused shell stops running: no row inherits its highlight.
        view.set_live_shell_rows(
            vec![
                crate::native_shell::ShellEntry::new("s1", "alpha job", "running"),
                crate::native_shell::ShellEntry::new("s2", "beta job", "completed"),
            ],
            &[],
        );
        assert_eq!(view.live_shell_selected(), None);
        let block = view.dock_block_for(116).expect("block");
        assert_eq!(painted_span(&block, "alpha job").unwrap().style, DockStyle::ShellBase);
    }

    // CP-26: the retained output tail is readable (no longer write-only) but
    // is never painted as a second dock row — output is the select action.
    #[test]
    fn cp26_dock_shell_tail_is_readable_but_not_painted() {
        use crate::native_shell::BackgroundShell;

        let mut view = view_with(children());
        let mut shell = BackgroundShell::new(
            Some("shell-1".into()),
            None,
            Some("unique-tail-text".into()),
            "running",
            true,
        );
        let _ = shell.set_expanded(true, 0);
        view.set_live_shell_rows(
            vec![crate::native_shell::ShellEntry::new("shell-1", "running cmd", "running")],
            &[shell],
        );
        assert_eq!(view.live_shell_tail("shell-1"), Some("unique-tail-text"));
        assert_eq!(view.live_shell_tail("missing"), None);
        view.toggle_dock();
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Shell)
        );
        let painted = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(!painted.contains("unique-tail-text"), "tail is not a dock row: {painted}");
        assert!(painted.contains("running cmd"), "command still paints: {painted}");
    }

    // CP-27: the guarded tab is mounted by the live producer and paints the
    // session's real terminal records plus the trailing New-terminal row.
    #[test]
    fn cp27_dock_terminals_tab_paints_records_and_new_terminal_row() {
        let mut view = view_with(children());
        view.set_terminals_available(true);
        view.set_terminals(
            vec![
                crate::native_dock::TerminalEntry::new("t1", Some("vim".into()), Some("editor".into())),
                crate::native_dock::TerminalEntry::new("t2", None, Some("build logs".into())),
            ],
            Some("t1"),
        );
        view.toggle_dock();
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Shell)
        );
        assert_eq!(
            view.dock_key(DockKey::Right, None),
            DockKeyOutcome::Switched(DockTabId::Terminals)
        );
        let frame = view.render_typed("draft", &[], false, &[]);
        let painted = frame.join("\n");
        assert!(painted.contains("vim"), "foregroundProcess wins: {painted}");
        assert!(painted.contains("build logs"), "title fallback: {painted}");
        assert!(
            painted.contains(crate::native_dock::NEW_TERMINAL_LABEL),
            "New-terminal row must paint: {painted}"
        );
        assert_eq!(view.visible_terminal_id(), Some("t1"));
        assert_eq!(view.terminal_selected(), Some(0));
    }

    // CP-27: an empty terminal list still mounts the tab and paints the New
    // terminal row; retracting the producer unmounts it and falls back to Shell.
    #[test]
    fn cp27_dock_terminals_empty_list_still_mounts_and_retraction_unmounts() {
        let mut view = view_with(children());
        view.set_terminals_available(true);
        view.set_terminals(Vec::new(), None);
        view.toggle_dock();
        assert_eq!(view.dock_key(DockKey::Right, None), DockKeyOutcome::Switched(DockTabId::Shell));
        assert_eq!(view.dock_key(DockKey::Right, None), DockKeyOutcome::Switched(DockTabId::Terminals));
        let painted = view.render_typed("draft", &[], false, &[]).join("\n");
        assert!(painted.contains(crate::native_dock::NEW_TERMINAL_LABEL), "{painted}");
        assert_eq!(view.terminal_selected(), None);

        view.set_terminals_available(false);
        assert_eq!(view.dock_active_tab(), Some(DockTabId::Subagents));
        assert!(!view.dock_registered_tabs().contains(&DockTabId::Terminals));
    }

    // CP-27: up/down/enter are routed to composer.terminal.* only while the
    // Terminals tab owns the dock; select closes first and reports the effect.
    #[test]
    fn cp27_dock_terminal_commands_route_to_composer_terminal() {
        use crate::native_dock::TerminalEffect;

        let mut view = view_with(children());
        view.set_terminals_available(true);
        view.set_terminals(
            vec![
                crate::native_dock::TerminalEntry::new("t1", Some("vim".into()), None),
                crate::native_dock::TerminalEntry::new("t2", Some("htop".into()), None),
            ],
            Some("t1"),
        );
        // Inactive tab refuses every composer.terminal command.
        assert_eq!(view.dock_terminal_command(TERMINAL_SELECT_COMMAND), None);

        view.toggle_dock();
        assert_eq!(view.dock_key(DockKey::Right, None), DockKeyOutcome::Switched(DockTabId::Shell));
        assert_eq!(view.dock_key(DockKey::Right, None), DockKeyOutcome::Switched(DockTabId::Terminals));

        let down = view
            .dock_terminal_command(TERMINAL_DOWN_COMMAND)
            .expect("down is claimed by the active Terminals tab");
        assert_eq!(down.effect, TerminalEffect::Noop);
        assert_eq!(view.terminal_selected(), Some(1));
        let up = view.dock_terminal_command(TERMINAL_UP_COMMAND).expect("up claimed");
        assert_eq!(up.effect, TerminalEffect::Noop);
        assert_eq!(view.terminal_selected(), Some(0));

        // Wrap to the trailing New-terminal row and select: upstream closes the
        // composer first and asks for a new terminal.
        assert!(view.dock_terminal_command(TERMINAL_DOWN_COMMAND).is_some());
        assert!(view.dock_terminal_command(TERMINAL_DOWN_COMMAND).is_some());
        assert_eq!(view.terminal_selected(), Some(2));
        let select = view.dock_terminal_command(TERMINAL_SELECT_COMMAND).expect("select claimed");
        assert!(select.close_composer);
        assert_eq!(select.effect, TerminalEffect::Create);
        assert!(!view.dock_open());
    }

    // CP-27: select of a real record produces Select with that id, and the
    // failure toast is the exact upstream text surfaced to the live loop.
    #[test]
    fn cp27_dock_terminal_select_effect_and_failure_toast() {
        use crate::native_dock::TerminalEffect;

        let mut view = view_with(children());
        view.set_terminals_available(true);
        view.set_terminals(
            vec![crate::native_dock::TerminalEntry::new("t1", Some("vim".into()), None)],
            Some("t1"),
        );
        view.toggle_dock();
        assert_eq!(view.dock_key(DockKey::Right, None), DockKeyOutcome::Switched(DockTabId::Shell));
        assert_eq!(view.dock_key(DockKey::Right, None), DockKeyOutcome::Switched(DockTabId::Terminals));
        let select = view.dock_terminal_command(TERMINAL_SELECT_COMMAND).expect("select claimed");
        assert!(select.close_composer);
        assert_eq!(select.effect, TerminalEffect::Select("t1".into()));
        assert_eq!(view.take_terminal_toast(), None);
        view.terminal_failure();
        assert_eq!(
            view.take_terminal_toast().as_deref(),
            Some(crate::native_dock::TERMINAL_FAILURE_TOAST)
        );
    }

    // CP-24: the subagents-tab command ids dispatch through the live dock tab
    // while the Subagents tab owns the dock, and are refused (None) otherwise,
    // so no upstream keybinding reaches an inactive tab
    // (subagents-tab.tsx:73-96,142-196; keybind.ts:249-252).
    #[test]
    fn cp24_dock_command_dispatches_only_while_subagents_tab_active() {
        use crate::native_children::{
            SubagentAction, SUBAGENT_DOWN_COMMAND, SUBAGENT_SELECT_COMMAND, SUBAGENT_UP_COMMAND,
        };

        let mut view = view_with(children());
        // No open dock: every command is refused without mutating the tab.
        assert_eq!(view.dock_command(SUBAGENT_SELECT_COMMAND), None);

        view.toggle_dock();
        assert_eq!(view.dock_active_tab(), Some(DockTabId::Subagents));

        // select on the first family row navigates to that session
        // (`:165-173`).
        assert_eq!(
            view.dock_command(SUBAGENT_SELECT_COMMAND),
            Some(SubagentAction::Navigate(A.to_owned()))
        );
        // down then up move the selection and report the new index
        // (`:142-164`).
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1))
        );
        assert_eq!(
            view.dock_command(SUBAGENT_UP_COMMAND),
            Some(SubagentAction::Selected(0))
        );
    }

    // CP-24 repair: the mirror is re-synced on EVERY dock transition (open,
    // close, tab switch), so the `composer.active("subagents")` effect re-runs
    // and the tab selection tracks the dock the way upstream does
    // (subagents-tab.tsx:73-96; keybind.ts:249-252).
    #[test]
    fn cp24_live_active_mirror_tracks_dock_open_close_and_tab_switch() {
        use crate::native_children::{SubagentAction, SUBAGENT_DOWN_COMMAND, SUBAGENT_SELECT_COMMAND};

        let mut view = view_with(children());

        // (a) Closed dock: every command is refused (dock commands are refused
        // while the composer layer owns no slot above it).
        assert_eq!(view.dock_command(SUBAGENT_SELECT_COMMAND), None);

        // (b) Opening the dock re-syncs the mirror onto the current route
        // session (index 0), so the first `down` lands on index 1.
        view.toggle_dock();
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1))
        );

        // Closing re-syncs the mirror (dropping the active selection); the next
        // open re-syncs to the current row again, so `down` lands on index 1.
        // A stale mirror would leave the selection at index 1 and `down` would
        // wrap to index 0.
        view.toggle_dock(); // close
        assert_eq!(view.dock_command(SUBAGENT_DOWN_COMMAND), None);
        view.toggle_dock(); // reopen
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1))
        );

        // (c) Switching the dock to a non-Subagents tab re-syncs the mirror so
        // every subagents command is refused again.
        let _ = view.dock_key(DockKey::Right, None);
        assert_eq!(view.dock_command(SUBAGENT_SELECT_COMMAND), None);

        // (d) A pointer close (the right-aligned `esc` affordance) must also
        // re-sync the mirror: the next open starts from the current row, so
        // `down` lands on index 1 rather than wrapping from a stale index 1.
        view.toggle_dock(); // close the non-subagents tab from (c)
        view.toggle_dock(); // reopen on Subagents
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1))
        );
        // `dock_command` consumes the hit rect, so re-render to repaint it.
        let _ = view.render_typed("draft", &[], false, &[]);
        let (click_x, click_y, _) = view.dock_hits()[0];
        assert!(view.dock_click(click_x, click_y));
        assert!(!view.dock_open());
        view.toggle_dock(); // reopen
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1)),
            "a pointer close must reset the mirror"
        );

        // (e) Leaving the session route closes the dock and re-syncs the mirror.
        view.set_session_route(false);
        assert!(!view.dock_open());
        view.set_session_route(true);
        view.toggle_dock(); // reopen on Subagents
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1)),
            "a route close must reset the mirror"
        );

        // (f) A parent-session transition closes the dock and re-syncs the mirror.
        view.set_parent_session(true);
        assert!(!view.dock_open());
        view.set_parent_session(false);
        view.toggle_dock(); // reopen on Subagents
        assert_eq!(
            view.dock_command(SUBAGENT_DOWN_COMMAND),
            Some(SubagentAction::Selected(1)),
            "a parent-session close must reset the mirror"
        );
    }

    // A closed dock is the pre-dock frame cell-for-cell: it publishes no hit
    // rectangle and does not move the composer.
    #[test]
    fn closed_dock_leaves_session_rows_and_composer_geometry_unchanged() {
        let mut view = view_with(children());
        let before = view.render_typed("draft", &[], false, &[]);
        let composer_before = view.composer_region("draft");
        view.toggle_dock();
        assert!(view.dock_open());
        view.toggle_dock();
        assert!(!view.dock_open());
        let after = view.render_typed("draft", &[], false, &[]);
        assert_eq!(after, before);
        assert_eq!(view.composer_region("draft"), composer_before);
        assert!(view.dock_hits().is_empty());
    }

    // Two family rows add an eight-row block (padding, title, gap, two rows,
    // gap, hint, padding) directly above the bottom-anchored composer, and the
    // transcript viewport gives up exactly those rows.
    #[test]
    fn open_dock_sits_directly_above_the_composer_and_shrinks_the_transcript() {
        let mut view = view_with(children());
        let _ = view.render_typed("", &[], false, &[]);
        let (_, composer_top_before, _, composer_height_before) =
            view.composer_region("").expect("composer");
        let viewport_before = view.chat.transcript_viewport_rows();

        view.toggle_dock();
        let frame = view.render_typed("", &[], false, &[]);
        let (_, composer_top, _, composer_height) =
            view.composer_region("").expect("composer");
        assert_eq!(composer_top, composer_top_before, "the composer stays bottom-anchored");
        assert_eq!(composer_height, composer_height_before);

        let dock_height = 8;
        let dock_top = usize::from(composer_top) - dock_height;
        assert!(
            frame[dock_top + 1].contains("Subagents"),
            "dock title begins on its second row (padding, then tabs): {:?}",
            frame[dock_top + 1]
        );
        assert!(
            frame[dock_top].trim_start().starts_with('┃'),
            "every dock row carries its left border: {:?}",
            frame[dock_top]
        );
        assert!(
            frame[usize::from(composer_top) - 1].trim_start().starts_with('┃'),
            "the dock row directly above the composer carries its left border: {:?}",
            frame[usize::from(composer_top) - 1]
        );
        assert!(
            frame[usize::from(composer_top)].trim_start().starts_with('┃'),
            "the composer is still painted below the dock: {:?}",
            frame[usize::from(composer_top)]
        );
        assert_eq!(
            viewport_before - view.chat.transcript_viewport_rows(),
            dock_height,
            "the transcript viewport gives up exactly the dock rows"
        );
    }

    // An empty family paints the upstream literal and invents no row.
    #[test]
    fn empty_family_renders_its_empty_body_row_without_inventing_entries() {
        let mut view = view_with(json!([]));
        view.toggle_dock();
        let frame = view.render_typed("", &[], false, &[]);
        let text = frame.join("\n");
        assert!(text.contains(" No active subagents"), "{text}");
        assert!(!text.contains("Running"), "no fabricated status cell: {text}");
        let (_, composer_top, _, _) = view.composer_region("").expect("composer");
        // Empty body block: padding, title, gap, the empty line, gap, hint,
        // padding = seven rows.
        let dock_top = usize::from(composer_top) - 7;
        assert!(
            frame[dock_top + 1].contains("Subagents"),
            "{:?}",
            frame[dock_top + 1]
        );
        assert!(view.dock_open());
    }

    // The rail metadata row is still the second-to-last body row and the
    // footer still follows the body, with the dock spliced above both.
    #[test]
    fn rail_metadata_row_stays_on_the_second_to_last_body_row_with_the_dock() {
        let mut view = view_with(children());
        view.toggle_dock();
        let frame = view.render_typed("draft", &[], false, &[]);
        let (_, top, _, height) = view.composer_region("draft").expect("composer");
        let metadata_row = usize::from(top) + usize::from(height) - 2;
        assert_eq!(metadata_row, frame.len() - 4, "body.len() - 2");
        assert!(
            frame[metadata_row].trim_start().starts_with('┃'),
            "rail metadata row: {:?}",
            frame[metadata_row]
        );
        assert!(frame[metadata_row].contains("fixture-model"));
        assert_eq!(
            view.chat_row_classes()[metadata_row],
            crate::native_view_chat::ChatRowClass::Metadata
        );
    }

    // The footer live label is the upstream `session.child.first` trigger: it
    // opens the Subagents tab, then closes, and a child session always closes.
    #[test]
    fn footer_live_label_toggles_the_dock_and_parent_sessions_close() {
        let mut view = view_with(children());
        let _ = view.render_typed("draft", &[], false, &[]);
        let (x, y, _) = view.live_footer_hit().expect("live label");
        assert!(view.live_footer_action(x, y).is_some());

        view.toggle_dock();
        assert!(view.dock_open());
        assert_eq!(view.dock_active_tab(), Some(DockTabId::Subagents));

        view.toggle_dock();
        assert!(!view.dock_open());

        view.toggle_dock();
        assert!(view.dock_open());
        view.set_parent_session(true);
        assert!(!view.dock_open(), "a parent session closes the dock");

        view.set_parent_session(false);
        view.toggle_dock();
        assert!(view.dock_open());
        view.set_parent_session(true);
        assert!(!view.dock_open());
    }

    // The dock publishes one bounded rectangle (the right-aligned `esc`), it
    // never overlaps the send or usage targets, and escape closes.
    #[test]
    fn dock_hits_are_disjoint_and_escape_closes() {
        let mut view = view_with(children());
        view.toggle_dock();
        let frame = view.render_typed("draft", &[], false, &[]);
        let hits = view.dock_hits().to_vec();
        assert_eq!(hits.len(), 1, "only the esc affordance is clickable");
        let (x, y, cells) = hits[0];
        // The hit rect must cover real painted glyphs: the right-aligned `esc`
        // is off-flow in the dock line, so the composed row has to carry it.
        let painted_cells: String = frame[usize::from(y)]
            .chars()
            .skip(usize::from(x))
            .take(usize::from(cells))
            .collect();
        assert_eq!(painted_cells, crate::native_dock::DOCK_ESC_LABEL);
        // The right-aligned `esc` is a positioned span, not part of the row's
        // left-aligned text, so its paint proof is the foreground-span channel.
        // The esc label is muted and NOT bold (`index.tsx:132-151`: only the
        // hint label is bold), so its attribute bit must stay clear.
        let painted = view.context_usage_styles().iter().any(|(sx, sy, scells, slot, attrs)| {
            *sy == y
                && *sx == x
                && *scells == cells
                && *slot == crate::native_theme_runtime::Slot::TextMuted
                && *attrs == crate::native_ui_style::ATTR_NONE
        });
        assert!(painted, "the esc hit must cover a painted muted, non-bold span");
        assert!(
            frame[usize::from(y)].contains("Subagents"),
            "the esc sits on the title row: {:?}",
            frame[usize::from(y)]
        );

        let (send_x, send_y, send_width) = view.send_button_region("draft").expect("send");
        let overlaps_send = y == send_y
            && x < send_x.saturating_add(send_width)
            && send_x < x.saturating_add(cells);
        assert!(!overlaps_send, "dock hit overlaps the send button");
        if let Some((usage_x, usage_y, usage_width)) = view.context_usage_region() {
            let overlaps_usage = y == usage_y
                && x < usage_x.saturating_add(usage_width)
                && usage_x < x.saturating_add(cells);
            assert!(!overlaps_usage, "dock hit overlaps the context usage label");
        }

        assert!(view.dock_click(x, y));
        assert!(!view.dock_open());
        assert!(view.dock_hits().is_empty());

        view.toggle_dock();
        let _ = view.render_typed("draft", &[], false, &[]);
        assert_eq!(view.dock_key(DockKey::Escape, None), DockKeyOutcome::Closed);
        assert!(!view.dock_open());
        assert!(view.dock_hits().is_empty());
    }

    // CP-23: the active tab title is bold upstream
    // (`routes/session/index.tsx:102-104,113-114`), and the dock hint labels
    // are bold (`:136-138`). The painter only learns that through the
    // attribute bit on the `context_usage_styles` channel, so an open dock must
    // publish at least one `Slot::Text` span carrying `ATTR_BOLD`, while the
    // muted `esc` span stays non-bold (asserted above).
    #[test]
    fn dock_active_tab_and_hint_labels_publish_the_bold_attribute() {
        let mut view = view_with(children());
        view.toggle_dock();
        let _ = view.render_typed("draft", &[], false, &[]);
        let bold_spans: Vec<_> = view
            .context_usage_styles()
            .iter()
            .filter(|(_, _, _, slot, attrs)| {
                *slot == crate::native_theme_runtime::Slot::Text
                    && *attrs == crate::native_ui_style::ATTR_BOLD
            })
            .collect();
        assert!(
            !bold_spans.is_empty(),
            "an open dock must publish a bold Slot::Text span (active tab / hint label)"
        );
        // The frame really paints the active tab title the span belongs to.
        let frame = view.render_typed("draft", &[], false, &[]);
        assert!(
            frame.iter().any(|row| row.contains("Subagents")),
            "the active tab title is painted: {frame:?}"
        );
    }

    // CP-21: the production render boundary publishes queue-dock rows only for
    // the active session. An empty publish (upstream `queuedPrompts().length >
    // 0` false, `index.tsx:1591`) paints no `QueueDock` row; a populated
    // publish paints the upstream rail block (`index.tsx:2485-2513`): two `┃`
    // rails around the `{n} queued · {flattened next}` summary row.
    #[test]
    fn queue_dock_paints_only_the_published_active_session_rows() {
        use crate::native_view_chat::{ChatRowClass, QueuedPrompt};
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_model(Some("fixture-model".into()));
        // COMPOSER-PARITY: the metadata row reads the composer's own
        // selected-model fact (the status fallback is now the upstream
        // unconnected empty state, not a model-label leak).
        view.set_composer_model("fixture-model", "fixture-provider");

        // No publish -> no dock row and no `QueueDock` paint class.
        view.set_queued_prompts(std::iter::empty());
        let frame = view.render_typed("draft", &[], false, &[]);
        assert!(
            !view.chat_row_classes().contains(&ChatRowClass::QueueDock),
            "an empty publish paints no queue-dock row"
        );
        assert!(
            !frame.iter().any(|row| row.contains("queued")),
            "no summary is painted for an empty queue"
        );

        // Active session's draft published -> the upstream rail block. Newlines
        // are flattened into the summary (`index.tsx:2487`).
        view.set_queued_prompts([QueuedPrompt {
            id: "queued-0".to_string(),
            text: "hello\nworld".to_string(),
        }]);
        let frame = view.render_typed("draft", &[], false, &[]);
        let queue_rows = view
            .chat_row_classes()
            .iter()
            .filter(|class| **class == ChatRowClass::QueueDock)
            .count();
        assert_eq!(queue_rows, 3, "rail, summary, rail (index.tsx:2499-2512)");        assert!(
            frame.iter().any(|row| row.contains("1 queued · hello world")),
            "the flattened head prompt is painted: {frame:?}"
        );
    }
}

    /// Rendered pin at the acceptance geometry: with the docked panel open,
    /// the transcript wraps inside the shrunk main column and never paints
    /// under the pane's columns; the footer path stays left of the pane.
    #[test]
    fn right_pane_docked_frame_never_paints_under_the_panel_at_140x40() {
        use crate::native_view::NativeView;
        let mut view = NativeView::new(140, 40);
        view.set_session_route(true);
        view.set_workspace("/private/tmp/p1-ui-session3/project".to_owned());
        view.set_sidebar_location(Some("/private/tmp/p1-ui-session3/project".to_owned()), None);
        view.set_onboarding(Some(crate::native_view_status::native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let long = "assistant reply token ".repeat(12);
        let messages = [crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            long.as_str(),
        )];
        let frame = view.render_typed("draft", &messages, false, &[]);
        assert_eq!(frame.len(), 40);
        let presentation = view.presentation();
        let offset = usize::from(presentation.sidebar_offset.expect("wide session docks the pane"));
        assert_eq!(offset, 98);
        assert_eq!(usize::from(presentation.main_width), 98);
        assert!(!view.narrow_sidebar_overlay_open(), "wide viewports dock");
        // The transcript's distinctive token never reaches the pane's columns.
        for (y, row) in frame.iter().enumerate() {
            let pane_region: String = row.chars().skip(offset).collect();
            assert!(
                !pane_region.contains("reply token"),
                "transcript paints under the docked panel at row {y}: {pane_region:?}"
            );
        }
        // The panel's own content lives inside its columns.
        let title_row = frame
            .iter()
            .position(|row| row.contains("Getting started"))
            .expect("getting-started panel renders when known and undismissed");
        let title_col = frame[title_row].find("Getting started").unwrap();
        assert!(title_col >= offset, "panel title left of its own pane");
        // The footer path (composer footer row) stays left of the pane.
        let footer_row = &frame[frame.len() - 2];
        let path_col = footer_row
            .find("/private/tmp")
            .expect("footer path renders in the composer footer row");
        assert!(path_col < offset, "footer path must not render under the pane");
    }

    /// Rendered facts for the narrow drawer regime (vertical tabs keep the
    /// effective width at/below the dock threshold): the geometry matches the
    /// upstream drawer, and the measured overlap defect is documented for the
    /// integrator seam (see
    /// `docs/worklogs/research/right-panel-scratchpad.md`).
    #[test]
    fn right_pane_overlay_geometry_matches_the_upstream_drawer() {
        use crate::native_view::NativeView;
        let mut view = NativeView::new(140, 40);
        view.set_session_route(true);
        view.set_workspace("/private/tmp/p1-ui-session3/project".to_owned());
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Vertical,
            140,
            40,
        ));
        // Auto visibility stays off below the dock threshold
        // (`session-frame.tsx:112-114`).
        assert_eq!(view.presentation().sidebar_offset, None);
        // An explicit open shows the drawer.
        view.toggle_sidebar();
        view.set_sidebar_location(Some("/private/tmp/p1-ui-session3/project".to_owned()), None);
        let presentation = view.presentation();
        assert!(view.narrow_sidebar_overlay_open(), "drawer regime");
        assert_eq!(usize::from(presentation.main_offset), 42);
        assert_eq!(usize::from(presentation.main_width), 98);
        assert_eq!(presentation.sidebar_offset, Some(98));
        assert_eq!(usize::from(presentation.sidebar_width), 42);
        // The layout authority prescribes the same geometry.
        let layout = crate::native_view_layout::session_pane_layout(140, 42, 40, true, false, true, false, false, 70);
        assert!(!layout.docked);
        assert_eq!(layout.main_width, 98);
        assert_eq!(layout.sidebar_offset, Some(98));
    }

    /// RIGHT-PANEL-OVERLAP integrator seam pin: with the drawer open the
    /// pane's columns are covered for the FULL frame height
    /// (`session-frame.tsx:384-393` absolute box), so no transcript cell
    /// survives under the pane in any row — the ragged clip the user reported
    /// as content "partially hidden behind the right sidebar".
    #[test]
    fn right_pane_drawer_covers_the_pane_columns_for_the_full_frame() {
        use crate::native_view::NativeView;
        let mut view = NativeView::new(140, 40);
        view.set_session_route(true);
        view.set_workspace("/private/tmp/p1-ui-session3/project".to_owned());
        view.set_tab_reservation(crate::native_tabs::TabReservation::for_view(
            crate::native_tabs::TabOrientation::Vertical,
            140,
            40,
        ));
        view.toggle_sidebar();
        view.set_sidebar_location(Some("/private/tmp/p1-ui-session3/project".to_owned()), None);
        view.set_onboarding(Some(crate::native_view_status::native_sidebar::Onboarding {
            dismissed: false,
            integrations_known: true,
            connected_provider: false,
        }));
        let long = "assistant reply token ".repeat(12);
        let messages = [crate::native_view_chat::ChatMessage::text(
            crate::native_view_chat::ChatRole::Assistant,
            long.as_str(),
        )];
        let frame = view.render_typed("draft", &messages, false, &[]);
        assert_eq!(frame.len(), 40);
        let offset = usize::from(view.presentation().sidebar_offset.expect("drawer open"));
        assert!(view.narrow_sidebar_overlay_open(), "drawer regime");
        for (y, row) in frame.iter().enumerate() {
            let pane_region: String = row.chars().skip(offset).collect();
            assert!(
                !pane_region.contains("reply token"),
                "transcript paints under the drawer at row {y}: {pane_region:?}"
            );
        }
        // The pane's columns are fully covered: every row carries the pane's
        // own cells (content or blank background), never raw transcript text.
        let title_row = frame
            .iter()
            .position(|row| row.contains("Getting started"))
            .expect("drawer paints the panel");
        assert!(frame[title_row].find("Getting started").unwrap() >= offset);
    }

/// Legacy-render splice safety: `chat_markdown_spans` is only populated by the
/// typed render path, so on the plain `render()` path it stays empty while
/// `body` grows. The queue-dock and MSG-009 revert insertions must clamp their
/// splice index (`insert.min(len)`, exactly like the CP-38 strip and footer
/// insertions) so a non-empty queue/revert with `insert > 0` cannot panic on
/// `splice(insert..insert, ..)` past the empty span vector.
#[cfg(test)]
mod legacy_render_splice_clamp_tests {
    use super::NativeView;
    use crate::native_view_chat::{QueuedPrompt, RevertCard, RevertFileChange, RevertFileStatus};

    #[test]
    fn plain_render_with_a_queue_does_not_panic_on_empty_markdown_spans() {
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_model(Some("fixture-model".into()));
        // COMPOSER-PARITY: the metadata row reads the composer's own
        // selected-model fact (the status fallback is now the upstream
        // unconnected empty state, not a model-label leak).
        view.set_composer_model("fixture-model", "fixture-provider");
        view.set_queued_prompts([QueuedPrompt {
            id: "queued-0".to_string(),
            text: "hello".to_string(),
        }]);
        // A non-empty transcript makes `insert = body.len() - prompt.height`
        // exceed zero while `chat_markdown_spans` stays empty after its clear.
        let frame = view.render("draft", &["transcript line".to_string()], false, &[]);
        assert!(
            view.chat_markdown_spans().iter().all(Vec::is_empty),
            "the plain render path never populates typed markdown spans"
        );
        // The queue rows really reached the splice (no vacuous pass).
        assert!(
            frame.iter().any(|row| row.contains("queued")),
            "the queue summary is painted on the plain render path: {frame:?}"
        );
    }

    #[test]
    fn plain_render_with_a_revert_card_does_not_panic_on_empty_markdown_spans() {
        let mut view = NativeView::new(120, 40);
        view.set_session_route(true);
        view.set_model(Some("fixture-model".into()));
        // COMPOSER-PARITY: the metadata row reads the composer's own
        // selected-model fact (the status fallback is now the upstream
        // unconnected empty state, not a model-label leak).
        view.set_composer_model("fixture-model", "fixture-provider");
        view.set_session_revert(Some(RevertCard::new(
            2,
            [RevertFileChange {
                file: "src/a.rs".to_owned(),
                status: RevertFileStatus::Modified,
                additions: 3,
                deletions: 1,
            }],
        )));
        let frame = view.render("draft", &["transcript line".to_string()], false, &[]);
        assert!(
            view.chat_markdown_spans().iter().all(Vec::is_empty),
            "the plain render path never populates typed markdown spans"
        );
        // The revert card really reached the splice (no vacuous pass).
        assert!(
            frame.iter().any(|row| row.contains("messages reverted")),
            "the revert card is painted on the plain render path: {frame:?}"
        );
    }
}

/// DIFF-001 review fix: the diff viewer's open-time split rule must be
/// resolved from the width the viewer will actually have (the XLarge size
/// class), not the default Medium modal width that `modal_presentation()`
/// reports before any dialog is open.
#[cfg(test)]
mod diff_viewer_width_tests {
    use super::NativeView;

    #[test]
    fn diff001_live_width_resolves_split_on_a_wide_terminal() {
        // 120 cols: XLarge panel = min(118, 116) = 116; content = 116 - 4 = 112
        // >= MIN_SPLIT_WIDTH (100) -> Split.
        let wide = NativeView::new(120, 30);
        assert!(
            wide.diff_viewer_patch_width() >= 100,
            "wide terminal must reach the split threshold: {}",
            wide.diff_viewer_patch_width()
        );
        // The pre-open default modal is Medium (60), which would always be
        // below the threshold — the bug this helper fixes.
        assert!(wide.modal_presentation().content_width < 100);
    }

    #[test]
    fn diff001_live_width_stays_unified_on_a_narrow_terminal() {
        // 80 cols: XLarge panel = min(78, 116) = 78; content = 78 - 4 = 74
        // < MIN_SPLIT_WIDTH (100) -> Unified.
        let narrow = NativeView::new(80, 30);
        assert!(
            narrow.diff_viewer_patch_width() < 100,
            "narrow terminal must stay below the split threshold: {}",
            narrow.diff_viewer_patch_width()
        );
    }
}

// STATE group (STATE-001/003/004): each test drives the LIVE `NativeView`
// footer/progress seam that `tui_entry`'s paint block feeds, so the model is
// reachable from the running TUI, not test-only.
#[cfg(test)]
mod state_group_live_tests {
    use super::NativeView;

    const FOOTER_W: u16 = 80;

    fn footer_status(nv: &NativeView) -> String {
        nv.shell_footer()
            .status_rows(FOOTER_W)
            .last()
            .map(|row| row.text.clone())
            .unwrap_or_default()
    }

    /// STATE-001: the live footer scanner advances on the 40 ms clock across
    /// consecutive renderer frames, honours animations-off, and culls a hidden
    /// spinner (no time accrues while hidden). `spinner.tsx:80ms`,
    /// `spinner-renderable.ts:onUpdate` culling.
    #[test]
    fn state001_footer_advance_drives_spinner_and_culling() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.shell_footer_mut().set_running(true);
        nv.shell_footer_mut().set_animations(true);
        // Frame 0 mounts the scanner at its first frame.
        assert!(!nv.shell_footer_advance(0, 0, 0));
        let first = footer_status(&nv);
        // A culled (hidden) generic progress spinner never accrues time.
        nv.set_progress_visible(false);
        nv.shell_footer_advance(0, 0, 0);
        // Two consecutive 40 ms frames step the footer scanner exactly once.
        let mut changed = false;
        for frame in 1..=2u64 {
            changed |= nv.shell_footer_advance(frame, 40, frame * 40);
        }
        assert!(changed, "the 40 ms scanner must step across consecutive frames");
        assert_ne!(footer_status(&nv), first, "the painted spinner frame changed");
        // animations-off paints the static marker regardless of the clock.
        nv.shell_footer_mut().set_animations(false);
        let off = footer_status(&nv);
        assert!(off.contains("[⋯]"), "animations-off paints the fallback: {off:?}");
    }

    /// STATE-001 destroy: `destroySelf()` stops the live generic progress
    /// timer permanently.
    #[test]
    fn state001_destroy_stops_the_live_progress_spinner() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.shell_footer_mut().set_running(false);
        assert!(nv.progress_spinner().repaint_delay_ms().is_some());
        nv.progress_spinner_destroy();
        assert!(nv.progress_spinner().is_destroyed());
        assert!(nv.progress_spinner().repaint_delay_ms().is_none());
    }

    /// STATE-001 parent background composition: the spinner defaults to
    /// `transparent`, so the parent row background shows through unchanged.
    #[test]
    fn state001_parent_background_shows_through_transparent_spinner() {
        let nv = NativeView::new(FOOTER_W, 24);
        let parent = crate::native_progress::Rgba([10, 20, 30, 255]);
        assert_eq!(nv.progress_spinner_background(parent), parent);
    }

    /// STATE-003: the live footer diagnostics paint the retry countdown for a
    /// future deadline, the due form for a past one, and the ordinary error
    /// line, all through the live `footer_diagnostic_rows` seam.
    #[test]
    fn state003_footer_diagnostic_rows_from_retry_and_error() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.shell_footer_mut().set_retry(Some(crate::native_progress::RetryState {
            at_ms: 30_000,
            attempt: 2,
            message: "boom".to_owned(),
        }));
        let future = nv.footer_diagnostic_rows(0, FOOTER_W);
        assert!(
            future.iter().any(|row| row.contains("Retrying in 30s · attempt 2 · boom")),
            "future deadline countdown: {future:?}"
        );
        // A past deadline paints the zero/due form.
        let past = nv.footer_diagnostic_rows(60_000, FOOTER_W);
        assert!(
            past.iter().any(|row| row.contains("Retry due · attempt 2 · boom")),
            "past deadline form: {past:?}"
        );
        // Retry cleared -> the ordinary error line owns the row.
        nv.shell_footer_mut().set_retry(None);
        nv.shell_footer_mut().set_error(Some(crate::native_shell::FooterError {
            message: "connection refused".to_owned(),
            interrupted: false,
            free_limit_reset: None,
        }));
        let plain = nv.footer_diagnostic_rows(0, FOOTER_W);
        assert!(
            plain.iter().any(|row| row.contains("Error: connection refused")),
            "ordinary error line: {plain:?}"
        );
        // Interruption suppresses the error line.
        nv.shell_footer_mut().set_error(Some(crate::native_shell::FooterError {
            message: "Step interrupted".to_owned(),
            interrupted: true,
            free_limit_reset: None,
        }));
        assert!(nv.footer_diagnostic_rows(0, FOOTER_W).is_empty());
    }

    /// STATE-003 free limit: the live two-line notice replaces `Error:`.
    #[test]
    fn state003_free_limit_notice_replaces_the_error_line() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.shell_footer_mut().set_error(Some(crate::native_shell::FooterError {
            message: "free limit".to_owned(),
            interrupted: false,
            free_limit_reset: Some("14:00".to_owned()),
        }));
        let rows = nv.footer_diagnostic_rows(0, FOOTER_W);
        assert!(rows.iter().any(|row| row.contains("reset at 14:00")), "{rows:?}");
        assert!(rows.iter().any(|row| row.contains("/connect") && row.contains("/models")), "{rows:?}");
    }

    /// STATE-004: the background hint is absent before 3 s, appears once the
    /// work has been eligible that long, and clears on completion, all through
    /// the live `footer_hint_rows` seam.
    #[test]
    fn state004_footer_hint_rows_after_delay() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.shell_footer_mut().set_background_shortcut("ctrl+b");
        let tool = crate::native_progress::RunningTool::new("m1", "p1", "shell", "running", 0);
        assert!(nv
            .shell_footer_mut()
            .set_background_work(0, std::slice::from_ref(&tool)));
        // Absent before 3 s.
        assert!(nv.footer_hint_rows(FOOTER_W).is_empty());
        nv.shell_footer_advance(0, 0, 2_999);
        assert!(nv.footer_hint_rows(FOOTER_W).is_empty());
        // Present at/after 3 s: a margin gap row then the hint row.
        nv.shell_footer_advance(1, 16, 3_000);
        let rows = nv.footer_hint_rows(FOOTER_W);
        assert_eq!(rows.len(), 2, "marginTop gap + hint row: {rows:?}");
        assert!(rows[0].trim().is_empty(), "margin gap row: {rows:?}");
        assert!(
            rows[1].contains("Press ctrl+b to move running work to the background"),
            "hint row: {rows:?}"
        );
        // Completion clears it at once.
        nv.shell_footer_mut().set_background_work(3_100, &[]);
        assert!(nv.footer_hint_rows(FOOTER_W).is_empty());
    }

    /// TEST INTEGRITY: drive the LIVE stable-start feed and assert the RENDERED
    /// splice. A shell first observed running at t=0 must still be invisible
    /// at t=2.999s and visible at t=3.1s, with the SAME start time each frame
    /// (the frame-clock bug reset the identity every frame and never fired).
    #[test]
    fn state004_live_feed_stable_start_renders_hint_after_delay() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.set_session_route(true);
        nv.shell_footer_mut().set_background_shortcut("ctrl+b");
        let started = 0u64;
        // Two frames before the delay: the identity must be stable.
        nv.feed_background_work(0, &[("sh-1".to_owned(), started)]);
        nv.shell_footer_advance(1, 16, 16);
        nv.feed_background_work(1_000, &[("sh-1".to_owned(), started)]);
        nv.shell_footer_advance(2, 984, 1_000);
        let early = nv.render_typed("", &[], true, &[]);
        assert!(
            !early.iter().any(|row| row.contains("move running work")),
            "hint must be absent before 3 s: {early:?}"
        );
        // At 3.1 s the same stable-start subject fires the hint and it paints.
        nv.feed_background_work(3_100, &[("sh-1".to_owned(), started)]);
        nv.shell_footer_advance(3, 100, 3_100);
        let late = nv.render_typed("", &[], true, &[]);
        assert!(
            late.iter().any(|row| row.contains("Press ctrl+b to move running work to the background")),
            "hint must render after 3 s: {late:?}"
        );
        // Completion clears it from the rendered frame.
        nv.feed_background_work(3_200, &[]);
        let done = nv.render_typed("", &[], true, &[]);
        assert!(
            !done.iter().any(|row| row.contains("move running work")),
            "hint must clear on completion: {done:?}"
        );
    }

    /// TEST INTEGRITY: an ordinary live error must render the real error line
    /// and must NOT fabricate a retry countdown that suppresses it.
    #[test]
    fn state003_live_error_renders_line_without_fake_retry() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.set_session_route(true);
        nv.feed_live_error(Some("provider.error"), "connection refused", 1_000);
        let frame = nv.render_typed("", &[], false, &[]);
        assert!(
            frame.iter().any(|row| row.contains("Error: connection refused")),
            "ordinary error line must render: {frame:?}"
        );
        assert!(
            !frame.iter().any(|row| row.contains("Retrying") || row.contains("Retry due")),
            "no fabricated retry countdown: {frame:?}"
        );
        assert!(nv.footer_diagnostic_rows(1_000, FOOTER_W).iter().all(|row| !row.contains("Retry")));
        // Interruption suppresses the line entirely.
        nv.feed_live_error(Some("cancelled"), "Step interrupted", 2_000);
        let cancelled = nv.render_typed("", &[], false, &[]);
        assert!(
            !cancelled.iter().any(|row| row.contains("Error:") || row.contains("Retrying")),
            "interruption suppresses the error and retry rows: {cancelled:?}"
        );
    }

    /// TEST INTEGRITY: the live error row keeps the error foreground class, so
    /// the spliced row is not collapsed to muted `Metadata`.
    #[test]
    fn state003_live_error_row_carries_error_class() {
        let mut nv = NativeView::new(FOOTER_W, 24);
        nv.set_session_route(true);
        nv.feed_live_error(Some("provider.error"), "kaboom", 0);
        let _ = nv.render_typed("", &[], false, &[]);
        assert!(
            nv.chat_row_classes
                .iter()
                .any(|class| *class == crate::native_view_chat::ChatRowClass::FooterError),
            "live error row must be classed FooterError (error fg)"
        );
    }
}

/// LAY-02 route-inset boundary: the session route's horizontal inset flips
/// 1 -> 2 exactly at the 44-column FULL terminal width
/// (`routes/session/index.tsx:1513-1515`, `paddingLeft/right:
/// dimensions().width < 44 ? 1 : 2`). The predicate keys on the terminal
/// width — never on the main-column width a tab rail or sidebar leaves —
/// and every session-route consumer (painted frame cells, composer region,
/// cursor projection, send/pointer rectangles) must derive from that one
/// value so the painted frame and the geometry projection cannot disagree.
#[cfg(test)]
mod route_inset_boundary_tests {
    use super::*;

    /// The predicate itself, observed through the shared helper and the
    /// published presentation: 1 cell below 44 full terminal columns, 2 from
    /// 44 up, including the degenerate 0/1/2-column viewports.
    #[test]
    fn route_inset_flips_exactly_at_the_44_column_terminal_boundary() {
        for (cols, expected) in [(0u16, 1u16), (1, 1), (2, 1), (43, 1), (44, 2)] {
            let mut view = NativeView::new(cols, 24);
            view.set_session_route(true);
            assert_eq!(
                view.session_route_inset(),
                expected,
                "inset helper at {cols} columns"
            );
            assert_eq!(
                view.presentation().main_padding,
                expected,
                "presentation main_padding at {cols} columns"
            );
        }
    }

    /// LAY-02 single-source guard: the composer box geometry — the former site
    /// of a literal `width - 4` inset — is derived from the SAME published
    /// `presentation().main_padding` at the 43/44 boundary. The box left edge
    /// starts at the inset, its width subtracts both insets, and the prompt and
    /// footer rows stay inside the viewport. If any consumer regressed to a
    /// hardcoded 1/2/4, this assertion on the published authority catches it.
    #[test]
    fn composer_geometry_uses_published_main_padding_at_43_and_44() {
        for (cols, inset) in [(43u16, 1u16), (44, 2)] {
            let mut view = NativeView::new(cols, 12);
            view.set_session_route(true);
            let padding = view.presentation().main_padding;
            assert_eq!(padding, inset, "main_padding at {cols} columns");
            assert_eq!(
                view.session_route_inset(),
                padding,
                "composer inset reads the published main_padding at {cols}"
            );
            let draft = "draft";
            let rows = view.render_typed(draft, &[], false, &[]);
            let (left, top, width, height) =
                view.composer_region(draft).expect("composer region");
            assert_eq!(
                (left, width),
                (padding, cols.saturating_sub(2 * padding)),
                "composer box derives its left and width from main_padding at {cols}"
            );
            assert!(
                usize::from(left) + usize::from(width) <= usize::from(cols),
                "composer stays inside the {cols}-column view"
            );
            assert!(
                usize::from(top) + usize::from(height) <= rows.len(),
                "composer/prompt rows stay inside the {cols}-row view"
            );
            for row in &rows {
                let mut cells = 0usize;
                crate::native_view_layout::visit_unpadded_cells(
                    row,
                    usize::from(u16::MAX),
                    |_, cell| cells += cell,
                );
                assert_eq!(cells, usize::from(cols), "cell-exact row at {cols}: {row:?}");
            }
        }
    }

    /// LAY-02 full-terminal-width invariant: the inset is keyed on the WHOLE
    /// terminal width (`dimensions().width < 44 ? 1 : 2`), never on the narrower
    /// session column left beside a vertical tab rail. A wide viewport whose
    /// tab rail shrinks `main_width` must still publish inset 2, and a 43/44
    /// boundary viewport must not shift its inset just because a rail is
    /// installed. This guards the predicate input that the whole composer math
    /// depends on.
    #[test]
    fn route_inset_keys_on_full_width_not_the_narrowed_session_column() {
        use crate::native_tabs::{TabOrientation, TabReservation};

        for (cols, expected) in [(43u16, 1u16), (44, 2), (148, 2)] {
            let mut view = NativeView::new(cols, 30);
            view.set_session_route(true);
            let rail = TabReservation::for_view(TabOrientation::Vertical, cols, 30);
            view.set_tab_reservation(rail);
            // At 148 the vertical rail really narrows the session column
            // (`main_width == cols - rail width`), so the two widths differ.
            assert!(
                cols != 148 || view.presentation().main_width < cols,
                "the wide case must actually narrow the session column"
            );
            assert_eq!(
                view.presentation().main_padding,
                expected,
                "presentation inset keys on full terminal width {cols}"
            );
            assert_eq!(
                view.session_route_inset(),
                expected,
                "composer inset authority keys on full terminal width {cols}"
            );
        }
    }

    /// LAY-02 observable: crossing 43 -> 44 flips the published inset 1 -> 2,
    /// and the flip is consumed by the composer box width (41 -> 40), so the
    /// prompt/footer columns shrink rather than overflowing the view. Reading
    /// geometry back from `composer_region` (not from the inset helper) proves
    /// the composer math is driven by `presentation().main_padding`.
    #[test]
    fn composer_width_shrinks_when_the_inset_flips_from_43_to_44() {
        let mut measured = Vec::new();
        for (cols, inset, expected_width) in [(43u16, 1u16, 41u16), (44, 2, 40)] {
            let mut view = NativeView::new(cols, 14);
            view.set_session_route(true);
            let presentation = view.presentation();
            assert_eq!(presentation.main_padding, inset, "published inset at {cols}");
            assert_eq!(
                presentation.main_width.saturating_sub(2 * presentation.main_padding),
                expected_width,
                "main_width minus the two published insets at {cols}"
            );
            let draft = "draft";
            let (left, _, width, _) =
                view.composer_region(draft).expect("composer region at {cols}");
            assert_eq!(
                (left, width),
                (inset, expected_width),
                "composer box consumes the published inset at {cols}"
            );
            let rows = view.render_typed(draft, &[], false, &[]);
            for row in &rows {
                let mut cells = 0usize;
                crate::native_view_layout::visit_unpadded_cells(
                    row,
                    usize::from(u16::MAX),
                    |_, cell| cells += cell,
                );
                assert_eq!(cells, usize::from(cols), "prompt/footer row fits {cols}: {row:?}");
            }
            measured.push(width);
        }
        assert_eq!(measured, vec![41, 40], "the inset flip narrows the composer one cell");
    }

    /// LAY-02 single-authority sweep across the breakpoint neighbours: the
    /// published [`ViewPresentation::main_padding`] is the one inset value that
    /// drives every session-route geometry consumer. For each width the inset
    /// helper, the composer box's left edge and its width must all agree with
    /// that published value, and the strict `< 44` predicate must hold at both
    /// immediate neighbours of the flip (42/43 -> 1, 44/45 -> 2). If any
    /// consumer regressed to a literal 1/2/4, one of these equalities breaks.
    #[test]
    fn lay_02_inset_authority_sweep_at_breakpoint_neighbours() {
        for (cols, inset) in [(42u16, 1u16), (43, 1), (44, 2), (45, 2)] {
            let mut view = NativeView::new(cols, 16);
            view.set_session_route(true);
            let published = view.presentation().main_padding;
            assert_eq!(published, inset, "published inset at {cols} columns");
            assert_eq!(
                view.session_route_inset(),
                published,
                "every consumer reads the single published inset at {cols}"
            );
            let (left, _, width, _) =
                view.composer_region("draft").expect("composer region at {cols}");
            assert_eq!(left, published, "composer left edge is the published inset at {cols}");
            assert_eq!(
                width,
                view.presentation().main_width - 2 * published,
                "composer width derives from the published inset at {cols}"
            );
            assert!(
                usize::from(left) + usize::from(width) <= usize::from(cols),
                "composer/prompt stays inside the {cols}-column view"
            );
        }
    }

    /// LAY-02 observable at the exact breakpoint: the published inset flips
    /// 1 -> 2 between 43 and 44 full terminal columns, and the composer box
    /// that carries the prompt/footer rows is narrowed by that SAME published
    /// inset on both sides, so it never spills outside the view. Reading the
    /// geometry back from `composer_region` proves the composer math is driven
    /// by `presentation().main_padding`, not a literal 2 / `width - 4`.
    #[test]
    fn lay_02_published_inset_narrows_composer_at_43_and_44() {
        let mut widths = Vec::new();
        for (cols, inset) in [(43u16, 1u16), (44, 2)] {
            let mut view = NativeView::new(cols, 16);
            view.set_session_route(true);
            let presentation = view.presentation();
            assert_eq!(presentation.main_padding, inset, "published inset at {cols} columns");
            assert_eq!(
                view.session_route_inset(),
                presentation.main_padding,
                "every consumer reads the one published inset at {cols}"
            );
            let (left, _, width, _) =
                view.composer_region("draft").expect("composer region at {cols}");
            assert_eq!(left, inset, "composer left edge is the published inset at {cols}");
            assert_eq!(
                width,
                presentation.main_width.saturating_sub(2 * presentation.main_padding),
                "composer width subtracts both published insets at {cols}"
            );
            assert!(
                usize::from(left) + usize::from(width) <= usize::from(cols),
                "composer/prompt stays inside the {cols}-column view"
            );
            widths.push(width);
        }
        assert_eq!(widths, vec![41, 40], "the 43->44 inset flip narrows the composer by one cell per side");
    }

    /// LAY-02 end-to-end observable at the exact breakpoint: the published
    /// route inset flips 1 -> 2 between 43 and 44 FULL terminal columns, and
    /// every row the composer paints (prompt and footer included) still has
    /// exactly `cols` cells, so nothing spills past the right edge even though
    /// the box narrows by one column on each side. The immediate neighbours
    /// 42/45 are swept too so an off-by-one breakpoint is visible. This pins
    /// the user-visible contract behind the single-`main_padding` authority:
    /// a consumer that kept a literal 2 / `width - 4` would break one of these
    /// equalities at 43 or 44.
    #[test]
    fn lay_02_inset_flip_keeps_prompt_footer_within_view() {
        let mut observed = Vec::new();
        for (cols, expected_inset) in [(42u16, 1u16), (43, 1), (44, 2), (45, 2)] {
            let mut view = NativeView::new(cols, 14);
            view.set_session_route(true);
            let presentation = view.presentation();
            assert_eq!(
                presentation.main_padding, expected_inset,
                "LAY-02 published inset at {cols} columns"
            );
            assert_eq!(
                view.session_route_inset(),
                presentation.main_padding,
                "inset helper reads the one published value at {cols}"
            );
            let (left, _, width, _) =
                view.composer_region("draft").expect("composer region at {cols}");
            assert_eq!(left, expected_inset, "composer left edge is the inset at {cols}");
            assert_eq!(
                width,
                cols.saturating_sub(2 * expected_inset),
                "composer width subtracts both published insets at {cols}"
            );
            assert!(
                usize::from(left) + usize::from(width) <= usize::from(cols),
                "composer/prompt stays inside the {cols}-column view"
            );
            let rows = view.render_typed("draft", &[], false, &[]);
            for row in &rows {
                let mut cells = 0usize;
                crate::native_view_layout::visit_unpadded_cells(
                    row,
                    usize::from(u16::MAX),
                    |_, cell| cells += cell,
                );
                assert_eq!(
                    cells,
                    usize::from(cols),
                    "painted prompt/footer row fits {cols}: {row:?}"
                );
            }
            observed.push((cols, presentation.main_padding, width));
        }
        assert_eq!(
            observed,
            vec![(42, 1, 40), (43, 1, 41), (44, 2, 40), (45, 2, 41)],
            "the 43->44 inset flip narrows the composer despite the wider terminal"
        );
    }

    /// Degenerate viewports exercise the saturating half of the inset math:
    /// the painted frame never exceeds the terminal width and the container
    /// padding degrades to the largest pad that fits instead of underflowing.
    #[test]
    fn tiny_viewports_keep_the_inset_rows_finite_and_cell_exact() {
        for cols in [1u16, 2] {
            let mut view = NativeView::new(cols, 6);
            view.set_session_route(true);
            let rows = view.render_typed("draft", &[], false, &[]);
            assert_eq!(rows.len(), 6, "frame height at {cols} columns");
            for row in &rows {
                let mut cells = 0usize;
                crate::native_view_layout::visit_unpadded_cells(
                    row,
                    usize::from(u16::MAX),
                    |_, cell| cells += cell,
                );
                assert_eq!(
                    cells,
                    usize::from(cols),
                    "cell-exact {cols}-column row: {row:?}"
                );
            }
        }
        assert_eq!(padded_inset("x", 0, 2), "");
        assert_eq!(padded_inset("x", 1, 2), "x");
        assert_eq!(padded_inset("x", 2, 2), "  ");
        assert_eq!(padded_inset("x", 3, 2), " x ");
        let mut zero = NativeView::new(0, 6);
        zero.set_session_route(true);
        assert!(zero.render_typed("draft", &[], false, &[]).is_empty());
        assert_eq!(zero.session_route_inset(), 1);
    }

    /// Transcript measurement is keyed on the same route inset: the
    /// pagination row count and the rendered anchor capture/restore must
    /// measure at `terminal - 2 * inset` (plus the scrollbar reservation when
    /// shown), never the old fixed `terminal - 4`. A message body that wraps
    /// differently at the fixed width makes a stale hardcoded width visible.
    #[test]
    fn chat_measurement_and_anchor_use_the_route_inset_width() {
        use crate::native_view_chat::{ChatMessage, ChatRole};

        for (cols, inset) in [(43u16, 1u16), (44, 2)] {
            let mut view = NativeView::new(cols, 24);
            view.set_session_route(true);
            let content = usize::from(cols - 2 * inset);
            for len in [12usize, 31, 47, 73] {
                let message = ChatMessage::text(ChatRole::Assistant, "w".repeat(len));
                let messages = [message];
                let expected =
                    view.chat
                        .styled_message_rows(content, &messages, &view.box_appearance);
                assert_eq!(
                    view.chat_message_rows(&messages),
                    expected,
                    "rows measured at {content} content cells ({cols} terminal, len {len})"
                );
            }

            let entries = vec![(
                "entry-0".to_owned(),
                ChatMessage::text(ChatRole::User, "w".repeat(47)),
            )];
            let anchor = view
                .chat_rendered_anchor(&entries)
                .expect("same measured width captures the rendered anchor");
            assert_eq!(anchor.id, "entry-0");
            assert!(
                view.restore_chat_rendered_anchor(&entries, &anchor),
                "anchor restore uses the same route-inset width at {cols} columns"
            );
        }
    }

    /// Selection bounds are expressed in painted frame cells, so the route
    /// inset in front of the transcript must be folded into the published
    /// interval. The bound must land exactly on the painted text cell rather
    /// than a fixed 2-cell gutter.
    #[test]
    fn chat_selection_bounds_include_the_route_inset() {
        use crate::native_view_chat::{ChatMessage, ChatRole};

        for (cols, inset) in [(43u16, 1u16), (44, 2)] {
            let mut view = NativeView::new(cols, 24);
            view.set_session_route(true);
            let frame = view.render_typed(
                "",
                &[ChatMessage::text(ChatRole::User, "needle")],
                false,
                &[],
            );
            let row = frame
                .iter()
                .position(|line| line.contains("needle"))
                .expect("user card paints the marker");
            let (left, width) = view.chat_text_bounds()[row]
                .expect("selectable card text keeps its painted interval");
            let prefix = &frame[row][..frame[row].find("needle").expect("marker byte")];
            let painted = crate::native_view_layout::visit_unpadded_cells(
                prefix,
                usize::from(cols),
                |_, _| {},
            );
            assert_eq!(
                usize::from(left),
                painted,
                "selection starts at the painted text cell at {cols} columns"
            );
            assert!(width > 0, "selection interval stays non-empty at {cols}");
            assert!(
                usize::from(left) >= usize::from(inset),
                "selection never starts left of the route inset at {cols}"
            );
        }
    }

    /// At both sides of the boundary the painted frame, the composer region,
    /// the caret projection and the send/pointer rectangles agree on the
    /// same inset: the rail border paints exactly on the region's left edge
    /// and every composer row stays cell-exact to the terminal width.
    #[test]
    fn composer_frame_region_cursor_and_send_agree_on_the_inset_at_43_and_44() {
        for (cols, inset) in [(43u16, 1u16), (44, 2)] {
            let mut view = NativeView::new(cols, 24);
            view.set_session_route(true);
            // The rail footer publishes the location slot, so a live workspace
            // is what makes the footer hit real. The in-box metadata row is a
            // separate surface, set here too so the frame carries both.
            view.set_workspace("/Users/example/project".into());
            view.set_composer_agent(Some("builder".into()), None);
            view.set_composer_model("fixture-model", "fixture-provider");
            view.preview_items = vec![crate::native_paste::PreviewItem {
                uri: "data:image/png;base64,AAAA".to_owned(),
                failed: false,
            }];
            let draft = "draft";
            let rows = view.render_typed(draft, &[], false, &[]);
            assert_eq!(rows.len(), 24, "full frame at {cols} columns");
            let (left, top, width, height) = view.composer_region(draft).expect("composer region");
            assert_eq!(
                (left, width),
                (inset, cols - 2 * inset),
                "composer box owns exactly the inset-subtracted column range at {cols}"
            );
            assert!(
                usize::from(top) + usize::from(height) <= rows.len(),
                "composer region inside the frame at {cols}"
            );
            // The lip row is the one composer row without the rail border, so
            // the invariant is: no rail border sits left of the region's left
            // edge, and the border that does paint sits exactly on it.
            let mut bordered = 0usize;
            for index in top..top + height {
                let row = &rows[usize::from(index)];
                if let Some(border) = row.chars().position(|cell| cell == '┃') {
                    assert_eq!(
                        border, usize::from(left),
                        "rail border column at {cols} row {index}: {row:?}"
                    );
                    bordered += 1;
                }
                let mut cells = 0usize;
                crate::native_view_layout::visit_unpadded_cells(
                    row,
                    usize::from(u16::MAX),
                    |_, cell| cells += cell,
                );
                assert_eq!(cells, usize::from(cols), "cell-exact composer row at {cols}: {row:?}");
            }
            assert!(
                bordered > 0,
                "the rail border paints inside the composer region at {cols}"
            );
            assert!(
                rows[usize::from(top + 1)].contains(draft),
                "editor row renders the draft after border + inset at {cols}: {:?}",
                rows[usize::from(top + 1)]
            );
            // The caret projection shares the same region and inset.
            let (caret_x, caret_y) = view.chat_cursor(draft, draft.len()).expect("caret");
            assert!(
                caret_x >= left
                    && caret_x < left.saturating_add(width)
                    && caret_y >= top
                    && caret_y < top.saturating_add(height),
                "caret ({caret_x},{caret_y}) inside the composer region at {cols}"
            );
            // The send button and its pointer rectangle live inside the box,
            // and the hit test agrees with the region edges.
            let (sx, sy, sw) = view.send_button_region(draft).expect("send button region");
            assert_eq!(sw, 6, "send button width at {cols}");
            assert!(
                sx >= left
                    && sx.saturating_add(sw) <= left.saturating_add(width)
                    && sy >= top
                    && sy < top.saturating_add(height),
                "send button ({sx},{sy}) inside the composer region at {cols}"
            );
            assert!(
                view.send_button_hit(draft, sx, sy),
                "hit agrees with the region at {cols}"
            );
            assert!(
                !view.send_button_hit(draft, sx.saturating_sub(1), sy),
                "the cell left of the button misses at {cols}"
            );
            assert!(
                !view.send_button_hit(draft, sx.saturating_add(sw), sy),
                "the cell right of the button misses at {cols}"
            );
            assert!(
                view.set_send_pointer(draft, sx, sy),
                "entering the button transitions the pointer at {cols}"
            );
            // The composer footer pointer rectangle begins exactly where the
            // painted footer text begins: one route-inset cell in, not a fixed
            // 0/lip column.
            let (fx, fy, fcells) = view.prompt_footer_hit().expect("composer footer hit");
            assert_eq!(fx, inset, "footer hit starts on the route inset at {cols}");
            assert!(fcells > 0, "footer hit spans the painted text at {cols}");
            assert!(
                !view.set_prompt_footer_hover(fx.saturating_sub(1), fy),
                "the cell left of the footer text misses at {cols}"
            );
            assert!(
                view.set_prompt_footer_hover(fx, fy),
                "the first painted footer cell hovers at {cols}"
            );
            // The preview strip shares the container pass, so its click
            // rectangle starts on the same composer left edge as the border.
            let (px, py, _, _) = view.preview_strip_hit(draft).expect("preview strip hit");
            assert_eq!(px, left, "strip hit starts at the composer left edge at {cols}");
            assert!(py < top, "the strip sits above the composer box at {cols}");
        }
    }

    /// A wide terminal with narrow remaining content: a 60-cell vertical tab
    /// rail at 100 columns leaves a 40-cell main column, but the inset
    /// predicate still keys on the FULL 100-column terminal and stays 2 —
    /// the composer, its painted border and the pointer rectangles all keep
    /// the wide inset at the tab-shifted absolute columns.
    #[test]
    fn wide_terminal_narrow_main_column_keeps_the_full_terminal_inset() {
        let mut view = NativeView::new(100, 30);
        view.set_session_route(true);
        view.set_tab_reservation(crate::native_tabs::TabReservation {
            orientation: Some(crate::native_tabs::TabOrientation::Vertical),
            width: 60,
            ..Default::default()
        });
        let presentation = view.presentation();
        assert_eq!(presentation.main_offset, 60, "tab rail offset");
        assert_eq!(presentation.main_width, 40, "narrow remaining main column");
        assert_eq!(
            presentation.main_padding, 2,
            "the inset keys on the 100-column terminal, never the 40-cell column"
        );
        let draft = "draft";
        let rows = view.render_typed(draft, &[], false, &[]);
        assert_eq!(rows.len(), 30, "full shifted frame");
        let (left, top, width, height) = view.composer_region(draft).expect("composer region");
        assert_eq!(
            (left, width),
            (62, 36),
            "tab offset + wide inset on the left edge, box width subtracts both insets"
        );
        assert_eq!(
            usize::from(view.session_content_width()),
            usize::from(width),
            "transcript measurement also subtracts the full-terminal inset from the 40-cell column"
        );
        assert!(
            usize::from(top) + usize::from(height) <= rows.len(),
            "composer region inside the shifted frame"
        );
        let mut bordered = 0usize;
        for index in top..top + height {
            let row = &rows[usize::from(index)];
            if let Some(border) = row.chars().position(|cell| cell == '┃') {
                assert_eq!(
                    border, usize::from(left),
                    "rail border at the tab-shifted absolute column {left}: {row:?}"
                );
                bordered += 1;
            }
            let mut cells = 0usize;
            crate::native_view_layout::visit_unpadded_cells(
                row,
                usize::from(u16::MAX),
                |_, cell| cells += cell,
            );
            assert_eq!(cells, 100, "cell-exact shifted composer row: {row:?}");
        }
        assert!(bordered > 0, "the rail border paints inside the shifted region");
        assert!(
            rows[usize::from(top + 1)].contains(draft),
            "editor row renders the draft after border + inset: {:?}",
            rows[usize::from(top + 1)]
        );
        let (caret_x, caret_y) = view.chat_cursor(draft, draft.len()).expect("caret");
        assert!(
            caret_x >= left
                && caret_x < left.saturating_add(width)
                && caret_y >= top
                && caret_y < top.saturating_add(height),
            "caret ({caret_x},{caret_y}) inside the shifted composer region"
        );
        let (sx, sy, sw) = view.send_button_region(draft).expect("send button region");
        assert!(
            sx >= left
                && sx.saturating_add(sw) <= left.saturating_add(width)
                && sy >= top
                && sy < top.saturating_add(height),
            "send button ({sx},{sy}) inside the shifted composer region"
        );
        assert!(view.send_button_hit(draft, sx, sy), "hit agrees with the region");
        assert!(
            !view.send_button_hit(draft, sx.saturating_sub(1), sy),
            "the cell left of the button misses"
        );
    }

    /// LAY-02 / CP-04 / PAR-14 direct probe contract, in one sweep: at every
    /// boundary width the published inset, the composer box edges, the actually
    /// painted frame cells, the U+2503 rail border column and the caret/send
    /// rectangles all agree. The inset flips 1 -> 2 exactly at FULL terminal
    /// width 44 (never at the narrower tab-rail/sidebar column), every painted
    /// row is cell-exact to the whole terminal width (saturating on tiny
    /// viewports), and the composer box — when it fits — is inset on both sides
    /// by that one value. Expectations are derived from the published inset so
    /// a consumer that regressed to a literal 2 / `width - 4` breaks an
    /// equality rather than a hand-copied constant.
    #[test]
    fn route_inset_probe_contract_across_boundary_widths() {
        let draft = "draft";
        for (cols, expected_inset) in [(0u16, 1u16), (1, 1), (2, 1), (43, 1), (44, 2)] {
            let mut view = NativeView::new(cols, 24);
            view.set_session_route(true);
            assert_eq!(
                view.session_route_inset(),
                expected_inset,
                "inset helper at {cols}"
            );
            assert_eq!(
                view.presentation().main_padding,
                expected_inset,
                "published presentation inset keys on full terminal width {cols}"
            );

            let rows = view.render_typed(draft, &[], false, &[]);
            if cols == 0 {
                assert!(rows.is_empty(), "zero-width frame paints no rows");
                continue;
            }
            for row in &rows {
                let mut cells = 0usize;
                crate::native_view_layout::visit_unpadded_cells(
                    row,
                    usize::from(u16::MAX),
                    |_, cell| cells += cell,
                );
                assert_eq!(cells, usize::from(cols), "cell-exact row at {cols}: {row:?}");
            }

            // The composer box is suppressed on tiny viewports (`width <= 4`).
            // Where it exists its left edge and width come from the published
            // inset with saturating math, so the painted frame cannot disagree
            // with the geometry projection at the 43/44 boundary.
            let Some((left, top, width, height)) = view.composer_region(draft) else {
                continue;
            };
            let pad = expected_inset.min(cols / 2);
            assert_eq!(left, pad, "composer left edge at {cols}");
            assert_eq!(
                width,
                cols.saturating_sub(2 * pad),
                "composer width at {cols}"
            );

            // The actual U+2503 rail border paints exactly on the region's left
            // edge — this is the rendered cell, not just the metadata box.
            let mut bordered = 0usize;
            for index in top..top + height {
                let row = &rows[usize::from(index)];
                if let Some(border) = row.chars().position(|cell| cell == '┃') {
                    assert_eq!(
                        border,
                        usize::from(left),
                        "U+2503 border column at {cols} row {index}: {row:?}"
                    );
                    bordered += 1;
                }
            }
            assert!(
                bordered > 0,
                "the rail border paints inside the composer region at {cols}"
            );

            // The caret projection and the send pointer rectangle share the
            // same inset-derived box, and the hit test agrees with its edges.
            let (caret_x, caret_y) = view.chat_cursor(draft, draft.len()).expect("caret");
            assert!(
                caret_x >= left
                    && caret_x < left.saturating_add(width)
                    && caret_y >= top
                    && caret_y < top.saturating_add(height),
                "caret ({caret_x},{caret_y}) inside the composer region at {cols}"
            );
            let (sx, sy, sw) = view.send_button_region(draft).expect("send button region");
            assert!(
                sx >= left
                    && sx.saturating_add(sw) <= left.saturating_add(width)
                    && sy >= top
                    && sy < top.saturating_add(height),
                "send button ({sx},{sy}) inside the composer region at {cols}"
            );
            assert!(view.send_button_hit(draft, sx, sy), "send hit agrees at {cols}");
            assert!(
                !view.send_button_hit(draft, sx.saturating_sub(1), sy),
                "the cell left of the send button misses at {cols}"
            );
        }

        // Wide terminal whose remaining content column is narrow: a 60-cell
        // vertical tab rail at 100 columns leaves a 40-cell main column, yet
        // the inset predicate still keys on the FULL 100-column terminal (2),
        // and the border/caret follow the tab-shifted absolute columns.
        let mut wide = NativeView::new(100, 30);
        wide.set_session_route(true);
        wide.set_tab_reservation(crate::native_tabs::TabReservation {
            orientation: Some(crate::native_tabs::TabOrientation::Vertical),
            width: 60,
            ..Default::default()
        });
        let presentation = wide.presentation();
        assert_eq!(presentation.main_offset, 60, "tab rail offset");
        assert_eq!(presentation.main_width, 40, "narrow remaining main column");
        assert_eq!(
            presentation.main_padding, 2,
            "inset keys on the 100-column terminal, not the 40-cell column"
        );
        let rows = wide.render_typed(draft, &[], false, &[]);
        let (left, top, width, height) = wide.composer_region(draft).expect("composer region");
        assert_eq!(
            (left, width),
            (62, 36),
            "tab offset + wide inset on the left, box subtracts both insets"
        );
        let mut bordered = 0usize;
        for index in top..top + height {
            let row = &rows[usize::from(index)];
            if let Some(border) = row.chars().position(|cell| cell == '┃') {
                assert_eq!(
                    border,
                    usize::from(left),
                    "U+2503 border at the tab-shifted column {left}: {row:?}"
                );
                bordered += 1;
            }
        }
        assert!(bordered > 0, "the rail border paints inside the shifted region");
        let (caret_x, caret_y) = wide.chat_cursor(draft, draft.len()).expect("caret");
        assert!(
            caret_x >= left
                && caret_x < left.saturating_add(width)
                && caret_y >= top
                && caret_y < top.saturating_add(height),
            "caret ({caret_x},{caret_y}) inside the shifted composer region"
        );
    }
}

/// Whole-card user-message hover regressions (upstream `UserMessage`
/// `onMouseOver`/`onMouseOut` box semantics at `packages/tui/src/routes/
/// session/index.tsx` 2354-2482, pin 450e7b92412c780a7b5a75226bb8d49aaca24e22).
///
/// These tests pin the per-render identity rule: hover groups rows by the
/// message batch identity carried from the typed render projection
/// (`chat_row_groups`, recomputed every render — never a durable message id),
/// never by contiguous `UserCard` classes. Contiguous class runs are
/// insufficient in two production shapes covered here: appearance-padding
/// cards whose pad rows are `Blank`, and user cards whose inner metadata row
/// splits the `UserCard` run.
#[cfg(test)]
mod user_card_hover_tests {
    use super::*;
    use crate::native_tabs::{TabOrientation, TabReservation};
    use crate::native_view_chat::{
        ChatMessage, ChatPart, ChatRowClass, ChatRole, NO_MESSAGE_GROUP,
    };

    /// Session viewport with one tab reservation and an initial frame so
    /// paint metadata (classes/groups/bounds) covers every returned row.
    fn hover_view(orientation: TabOrientation, cols: u16, rows: u16) -> NativeView {
        let mut view = NativeView::new(cols, rows);
        view.set_session_route(true);
        view.set_tab_reservation(TabReservation::for_view(orientation, cols, rows));
        view
    }

    fn render(view: &mut NativeView, messages: &[ChatMessage]) -> Vec<String> {
        let frame = view.render_typed("", messages, false, &[]);
        assert_eq!(
            view.chat_row_classes().len(),
            frame.len(),
            "row classes cover the final frame"
        );
        assert_eq!(
            view.chat_row_groups().len(),
            frame.len(),
            "message identity covers the final frame"
        );
        assert_eq!(view.chat_hovered_rows().len(), frame.len());
        frame
    }

    fn row_with(frame: &[String], marker: &str) -> usize {
        frame
            .iter()
            .position(|line| line.contains(marker))
            .unwrap_or_else(|| panic!("marker {marker:?} missing from frame"))
    }

    fn group_rows(view: &NativeView, row: usize) -> Vec<usize> {
        let group = view.chat_row_groups()[row];
        (0..view.chat_row_groups().len())
            .filter(|&r| view.chat_row_groups()[r] == group)
            .collect()
    }

    /// First cell strictly inside the message content surface (same bounds
    /// `tui_entry::chat_row_background_at` paints).
    fn surface_x(view: &NativeView) -> u16 {
        let presentation = view.presentation();
        let inset = presentation.main_padding.min(presentation.main_width / 2);
        presentation.main_offset + inset + 1
    }

    fn outside_x(view: &NativeView) -> u16 {
        let presentation = view.presentation();
        let inset = presentation.main_padding.min(presentation.main_width / 2);
        presentation.main_offset + presentation.main_width.saturating_sub(inset)
    }

    fn hover_mask(view: &mut NativeView, messages: &[ChatMessage], x: u16, y: usize) -> Vec<bool> {
        assert!(view.set_chat_pointer(x, y as u16), "pointer must move");
        // Render so the per-frame hover mask is computed; the frame itself is
        // asserted inside `render`. Return the computed mask (not the frame).
        let _ = render(view, messages);
        view.chat_hovered_rows().to_vec()
    }
    fn mask_rows(mask: &[bool]) -> Vec<usize> {
        mask.iter().enumerate().filter(|(_, hit)| **hit).map(|(r, _)| r).collect()
    }

    #[test]
    fn multirow_user_card_hovers_whole_card_including_padding() {
        for orientation in [TabOrientation::Horizontal, TabOrientation::Vertical] {
            let (cols, rows) = match orientation {
                TabOrientation::Horizontal => (80, 30),
                TabOrientation::Vertical => (120, 30),
            };
            let mut view = hover_view(orientation, cols, rows);
            let messages = [ChatMessage::text(
                ChatRole::User,
                "alpha-one ".repeat(14).trim_end().to_owned(),
            )];
            let frame = render(&mut view, &messages);
            let content_rows: Vec<usize> = (0..frame.len())
                .filter(|&r| frame[r].contains("alpha-one"))
                .collect();
            assert!(
                content_rows.len() >= 2,
                "fixture must wrap to a multirow card: {content_rows:?}"
            );
            let first = content_rows[0];
            let last = *content_rows.last().unwrap();
            let expected: Vec<usize> = (first - 1..=last + 1).collect();
            assert_eq!(
                group_rows(&view, first),
                expected,
                "card identity covers both raised padding rows and every content row"
            );
            for &row in &expected {
                assert_eq!(view.chat_row_classes()[row], ChatRowClass::UserCard);
            }
            // Pointer on a content row raises the whole card.
            let hover_x = surface_x(&view);
            let mask = hover_mask(&mut view, &messages, hover_x, first);
            assert_eq!(mask_rows(&mask), expected);
            // Padding is hoverable: the raised top padding row admits too.
            let hover_x = surface_x(&view);
            let mask = hover_mask(&mut view, &messages, hover_x, first - 1);
            assert_eq!(mask_rows(&mask), expected);
            // Outside the message surface (right margin) never hovers.
            let hover_x = outside_x(&view);
            let mask = hover_mask(&mut view, &messages, hover_x, first);
            assert!(mask_rows(&mask).is_empty(), "off-surface miss: {:?}", mask_rows(&mask));
        }
    }

    #[test]
    fn two_adjacent_user_messages_hover_independent_cards() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 30);
        let messages = [
            ChatMessage::text(ChatRole::User, "alpha-card"),
            ChatMessage::text(ChatRole::User, "beta-card"),
        ];
        let frame = render(&mut view, &messages);
        let a_row = row_with(&frame, "alpha-card");
        let b_row = row_with(&frame, "beta-card");
        let a_rows = group_rows(&view, a_row);
        let b_rows = group_rows(&view, b_row);
        assert_ne!(view.chat_row_groups()[a_row], view.chat_row_groups()[b_row],
            "adjacent user messages carry distinct identities");
        // Whole-card hover on the first card never reaches the second.
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, a_row);
        assert_eq!(mask_rows(&mask), a_rows);
        assert!(!mask[b_row], "adjacent distinct card must not merge");
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, b_row);
        assert_eq!(mask_rows(&mask), b_rows);
        assert!(!mask[a_row]);
        // The gap row between the cards belongs to no message box.
        let gap = ((a_row + 1)..b_row)
            .find(|&r| view.chat_row_classes()[r] == ChatRowClass::Separator)
            .expect("group separator row between adjacent user messages");
        assert_eq!(view.chat_row_groups()[gap], NO_MESSAGE_GROUP);
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, gap);
        assert!(mask_rows(&mask).is_empty(), "gap rows never hover: {:?}", mask_rows(&mask));
    }

    #[test]
    fn user_card_with_inner_metadata_row_hovers_every_card_row() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 30);
        let messages = [ChatMessage {
            role: ChatRole::User,
            parts: vec![ChatPart::Text("kept-inside".to_owned())],
            agent: None,
            model: Some("fixture-model".to_owned()),
            assistant_facts: None,
            message_id: None,
            files: Vec::new(),
            skills: Vec::new(),
        }];
        let frame = render(&mut view, &messages);
        let meta_row = row_with(&frame, "fixture-model");
        let text_row = row_with(&frame, "kept-inside");
        assert_eq!(view.chat_row_classes()[meta_row], ChatRowClass::Metadata);
        assert_eq!(view.chat_row_classes()[text_row], ChatRowClass::UserCard);
        let rows = group_rows(&view, text_row);
        assert!(rows.contains(&meta_row),
            "metadata row shares the card identity: {rows:?}");
        assert!(rows.contains(&(text_row - 2)),
            "top raised padding shares the card identity: {rows:?}");
        // Contiguous UserCard classes would split at the metadata row and
        // drop the top padding; identity grouping must mark the whole card.
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert_eq!(mask_rows(&mask), rows);
        assert!(mask[meta_row] && mask[text_row - 2] && mask[text_row + 1]);
        // Pointer on the card's metadata row raises the same card.
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, meta_row);
        assert_eq!(mask_rows(&mask), rows);
    }

    #[test]
    fn appearance_padding_card_hovers_its_blank_padding_rows() {
        let mut appearance = crate::native_box_style::BoxAppearance::default();
        appearance.overrides.insert(
            crate::native_box_style::BoxId::User,
            crate::native_box_style::BoxOverride {
                padding: Some(1),
                ..Default::default()
            },
        );
        let mut view = hover_view(TabOrientation::Horizontal, 80, 30);
        view.set_box_appearance(appearance);
        let messages = [ChatMessage::text(ChatRole::User, "padded-card")];
        let frame = render(&mut view, &messages);
        let text_row = row_with(&frame, "padded-card");
        let (top, bottom) = (text_row - 1, text_row + 1);
        assert_eq!(view.chat_row_classes()[top], ChatRowClass::Blank,
            "appearance padding renders raised Blank pad rows");
        assert_eq!(view.chat_row_classes()[bottom], ChatRowClass::Blank);
        assert_eq!(view.chat_row_classes()[text_row], ChatRowClass::UserCard);
        let rows = group_rows(&view, text_row);
        assert_eq!(rows, vec![top, text_row, bottom]);
        // Blank pad rows are NOT UserCard class: contiguous-class grouping
        // would drop them; identity grouping must hover the full card.
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert_eq!(mask_rows(&mask), rows);
        assert!(mask[top] && mask[bottom]);
    }

    #[test]
    fn assistant_card_never_hovers() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 30);
        let messages = [ChatMessage::text(ChatRole::Assistant, "assistant-prose")];
        let frame = render(&mut view, &messages);
        let text_row = row_with(&frame, "assistant-prose");
        assert_ne!(view.chat_row_groups()[text_row], NO_MESSAGE_GROUP,
            "assistant rows carry identity but no user-card ownership");
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert!(mask_rows(&mask).is_empty(), "assistant cards never raise: {:?}", mask_rows(&mask));
    }

    #[test]
    fn clipped_card_at_window_edge_hovers_only_its_visible_rows() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 16);
        let messages: Vec<ChatMessage> = (1..=12)
            .map(|i| ChatMessage::text(ChatRole::User, format!("msg-{i:02}")))
            .collect();
        let _ = render(&mut view, &messages);
        // Scroll so the window boundary cuts the tail card's bottom padding
        // row: only part of that card is on screen.
        view.set_chat_scroll_offset(1);
        let frame = render(&mut view, &messages);
        let clipped_row = row_with(&frame, "msg-12");
        let clipped_rows = group_rows(&view, clipped_row);
        assert_eq!(clipped_rows, vec![clipped_row - 1, clipped_row],
            "fixture: the tail card is clipped to pad+text at the window edge");
        // Whole-card hover covers every visible row of the clipped card.
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, clipped_row);
        assert_eq!(mask_rows(&mask), clipped_rows);
        // The previous card's rows stay out of the hover even though they
        // share the same row classes.
        let prev_row = row_with(&frame, "msg-11");
        let prev_rows = group_rows(&view, prev_row);
        assert!(prev_rows.iter().all(|&r| !clipped_rows.contains(&r)));
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, prev_row);
        assert_eq!(mask_rows(&mask), prev_rows);
    }

    #[test]
    fn scroll_invalidates_pointer_and_rows_are_reused_by_new_identity() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 16);
        let messages = [
            ChatMessage::text(ChatRole::User, "alpha-card"),
            ChatMessage::text(ChatRole::User, "beta-card"),
            ChatMessage::text(ChatRole::User, "gamma-card"),
        ];
        let frame = render(&mut view, &messages);
        let beta_row = row_with(&frame, "beta-card");
        let beta_rows = group_rows(&view, beta_row);
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, beta_row);
        assert_eq!(mask_rows(&mask), beta_rows);
        // Scrolling drops the cached mask immediately while retaining the
        // pointer for the next frame's hit-grid projection.
        view.set_chat_scroll_offset(2);
        assert!(
            view.chat_hovered_rows().is_empty(),
            "scroll invalidates the hover mask immediately"
        );
        let frame = render(&mut view, &messages);
        assert!(mask_rows(view.chat_hovered_rows()).is_empty(),
            "retained pointer over the reused gap row stays unhovered");
        // The same screen row now belongs to a different projection row
        // (the gap under the previous card): a fresh pointer there must not
        // resurrect the stale card.
        assert_eq!(view.chat_row_groups()[beta_row], NO_MESSAGE_GROUP,
            "fixture: reused row holds the gap after scrolling");
        // The stationary pointer was already rechecked over the gap. Move
        // off-surface before explicitly exercising a new motion onto that row.
        let _ = view.set_chat_pointer(outside_x(&view), beta_row as u16);
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, beta_row);
        assert!(mask_rows(&mask).is_empty(), "stale identity must not transfer: {:?}", mask_rows(&mask));
        // Hovering the card at its NEW rows follows the new identity.
        let new_beta_row = row_with(&frame, "beta-card");
        let new_beta_rows = group_rows(&view, new_beta_row);
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, new_beta_row);
        assert_eq!(mask_rows(&mask), new_beta_rows);
    }

    #[test]
    fn resize_modal_and_route_changes_clear_hover() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 30);
        let messages = [ChatMessage::text(ChatRole::User, "clear-case")];
        let frame = render(&mut view, &messages);
        let text_row = row_with(&frame, "clear-case");
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert!(!mask_rows(&mask).is_empty());
        // Resize invalidates.
        view.resize(70, 24);
        assert!(view.chat_hovered_rows().is_empty(),
            "resize invalidates the hover mask immediately (pointer retained)");
        let messages = [ChatMessage::text(ChatRole::User, "clear-case")];
        let frame = render(&mut view, &messages);
        let new_text_row = row_with(&frame, "clear-case");
        let expected_rows = group_rows(&view, new_text_row);
        assert!(expected_rows.contains(&text_row),
            "fixture: retained old pointer remains inside this sole user card");
        assert_eq!(mask_rows(view.chat_hovered_rows()), expected_rows,
            "resize reprojects current card under retained pointer");
        let text_row = row_with(&frame, "clear-case");
        let _ = view.set_chat_pointer(outside_x(&view), text_row as u16);
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert!(!mask_rows(&mask).is_empty());
        // Page open (non-chat route) clears and suppresses hover.
        view.open_page(Page::Memory);
        assert!(view.chat_hovered_rows().is_empty(), "page open clears hover");
        let _ = render(&mut view, &messages);
        assert!(mask_rows(view.chat_hovered_rows()).is_empty());
        let _ = view.set_chat_pointer(surface_x(&view), text_row as u16);
        let _ = render(&mut view, &messages);
        assert!(mask_rows(view.chat_hovered_rows()).is_empty(),
            "page route suppresses card hover");
        view.close_page();
        let frame = render(&mut view, &messages);
        let text_row = row_with(&frame, "clear-case");
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert!(!mask_rows(&mask).is_empty());
        // Home route clears and suppresses hover.
        view.set_session_route(false);
        assert!(view.chat_hovered_rows().is_empty(), "route change clears hover");
        let _ = render(&mut view, &messages);
        assert!(mask_rows(view.chat_hovered_rows()).is_empty());
        view.set_session_route(true);
        // Modal open suppresses card hover even with a live pointer (the
        // input loop additionally drops hover state every frame under an
        // overlay; the view gate is the authoritative suppression).
        let frame = render(&mut view, &messages);
        let text_row = row_with(&frame, "clear-case");
        let _ = view.set_chat_pointer(surface_x(&view), text_row as u16);
        view.dialogs
            .open_permission("req-1", "ses-1", "Run command")
            .expect("permission modal opens");
        let _ = render(&mut view, &messages);
        assert!(mask_rows(view.chat_hovered_rows()).is_empty(),
            "modal suppresses card hover");
    }

    #[test]
    fn tab_strip_footer_and_sidebar_cells_never_hover() {
        let mut view = hover_view(TabOrientation::Horizontal, 80, 30);
        let messages = [ChatMessage::text(ChatRole::User, "surface-case")];
        let frame = render(&mut view, &messages);
        let text_row = row_with(&frame, "surface-case");
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        // Header/tab-strip and the shared footer row never raise.
        assert!(!mask[0], "tab strip row has no transcript surface");
        assert!(!mask[frame.len() - 1], "shared footer row never raises");
        // Overlay sidebar columns never admit hover.
        view.toggle_sidebar();
        let sidebar_left = view.presentation().sidebar_offset.expect("overlay sidebar");
        let _ = render(&mut view, &messages);
        let _ = view.set_chat_pointer(sidebar_left + 3, text_row as u16);
        let _ = render(&mut view, &messages);
        assert!(mask_rows(view.chat_hovered_rows()).is_empty(),
            "sidebar-covered columns never hover");
        // A pointer left of the sidebar still reaches the card surface.
        let hover_x = surface_x(&view);
        let mask = hover_mask(&mut view, &messages, hover_x, text_row);
        assert!(!mask_rows(&mask).is_empty());
    }
}

#[cfg(test)]
mod composer_metadata_reveal_tests {
    use super::NativeView;
    use crate::native_prompt_pane::METADATA_FADE_MS;

    #[test]
    fn composer_reveal_alpha_is_clock_keyed_and_never_replays() {
        let mut view = NativeView::new(80, 24);
        // Fresh mount (remount = false) plays the 160 ms smoothstep `createFadeIn`
        // once, keyed to the caller's render clock (`fade_alpha`).
        assert_eq!(view.composer_metadata_alpha(1_000, false, true, true), 0.0);
        assert!(
            (view.composer_metadata_alpha(1_000 + METADATA_FADE_MS / 2, false, true, true) - 0.5)
                .abs()
                < 1e-9
        );
        assert_eq!(
            view.composer_metadata_alpha(1_000 + METADATA_FADE_MS, false, true, true),
            1.0
        );
        // Hiding the composer resets the tween clock but keeps the revealed
        // state; showing it again jumps to full alpha instead of replaying
        // (upstream WeakSet hit).
        assert_eq!(view.composer_metadata_alpha(2_000, true, false, true), 0.0);
        assert_eq!(view.composer_metadata_alpha(2_001, true, true, true), 1.0);
        assert_eq!(view.composer_metadata_alpha(9_999, true, true, true), 1.0);
    }

    #[test]
    fn composer_reveal_remount_flag_jumps_straight_to_full_alpha() {
        let mut view = NativeView::new(80, 24);
        // A prompt instance revealed on a previous mount (WeakSet hit) is
        // constructed with the remount flag and never animates.
        assert_eq!(view.composer_metadata_alpha(0, true, true, true), 1.0);
        assert_eq!(view.composer_metadata_alpha(METADATA_FADE_MS / 2, true, true, true), 1.0);
    }

    #[test]
    fn composer_reveal_resets_for_a_new_prompt_identity() {
        let mut view = NativeView::new(80, 24);
        // The first prompt plays its one-shot fade.
        assert_eq!(view.composer_metadata_alpha(1_000, false, true, true), 0.0);
        assert_eq!(view.composer_metadata_alpha(1_000 + METADATA_FADE_MS, false, true, true), 1.0);
        // A newly opened session is a new prompt component instance: the loop
        // clears the reveal, so that prompt animates on its own mount instead
        // of inheriting the previously settled alpha.
        view.reset_composer_reveal();
        assert_eq!(view.composer_metadata_alpha(2_000, false, true, true), 0.0);
        assert!(
            (view.composer_metadata_alpha(2_000 + METADATA_FADE_MS / 2, false, true, true) - 0.5)
                .abs()
                < 1e-9
        );
        assert_eq!(view.composer_metadata_alpha(2_000 + METADATA_FADE_MS, false, true, true), 1.0);
    }

    #[test]
    fn composer_reveal_reduced_motion_is_static_and_muted_shell_facts_are_observable() {
        let mut view = NativeView::new(80, 24);
        // Reduced motion collapses to a static full alpha.
        assert_eq!(view.composer_metadata_alpha(0, false, true, false), 1.0);
        assert_eq!(view.composer_metadata_alpha(METADATA_FADE_MS, false, true, false), 1.0);
        // The border state facts the live paint consumes are observable here.
        assert!(!view.composer_muted());
        assert!(!view.prompt_shell());
        view.set_prompt_mode(true);
        assert!(view.prompt_shell());
        view.set_global_forms(1);
        assert!(view.composer_muted(), "a pending global form mutes the prompt");
        view.set_global_forms(0);
        view.set_session_location_missing(true);
        assert!(view.composer_muted(), "a missing location mutes the prompt");
    }
}

/// LAY-13: live right-pane resize producer. The model in `native_pane_resize`
/// already carries the tested clamp/drag/double-click semantics; these tests
/// prove the LIVE render publishes the painted target and that a committed
/// width persists into the frame geometry across a reflow.
#[cfg(test)]
mod lay13_live_resize_producer_tests {
    use super::NativeView;
    use crate::native_pane_resize::{PaneMouseButton, PaneResize};

    fn open_panel(cols: u16, rows: u16) -> NativeView {
        let mut view = NativeView::new(cols, rows);
        view.set_session_route(true);
        assert!(view.toggle_diff_panel(Some("--- a/x\n+++ b/x\n+new();".to_owned()), false));
        view
    }

    /// The docked `/diff` panel publishes a 2-cell target for the full frame
    /// height and a 1-cell highlight that paints only while active. Both come
    /// from `frame_resize_handle` (the same descriptor arithmetic upstream
    /// uses), so the painted target and the pointer band cannot disagree.
    #[test]
    fn lay13_clamp_and_fit_paints_two_cell_target_and_one_cell_highlight_live() {
        let mut view = open_panel(160, 24);
        let _ = view.render("draft", &[], false, &[]);
        let hit = view.resize_handle_hit().expect("docked panel paints a handle");
        // default_pane_width(160) = 80, so left = 160 - 80 - 1 = 79.
        assert_eq!(hit, (79, 0, 2, 24), "2-cell target spanning the frame box");
        assert!(view.resize_highlight_cell().is_none(), "idle handle has no highlight");

        // Hover/resize arms the single raised cell, painted every frame row.
        view.set_pane_resize(80, true);
        let frame = view.render("draft", &[], false, &[]);
        assert_eq!(view.resize_highlight_cell(), Some((80, 0)));
        let raised = view
            .ui_regions()
            .iter()
            .filter(|region| {
                region.x == 80
                    && region.width == 1
                    && region.role == crate::native_ui_style::Role::Action
            })
            .count();
        assert_eq!(raised, frame.len(), "exactly one highlight cell per row");
        // The 2-cell target and the 1-cell highlight share one boundary.
        assert_eq!(hit.0 + 1, view.resize_highlight_cell().unwrap().0);
    }

    /// A drag beyond bounds clamps, release commits once, and the committed
    /// width persists into the frame. A later narrower reflow display-clamps
    /// the dock without overwriting the stored value.
    #[test]
    fn lay13_drag_release_cancel_persists_committed_width_live() {
        let mut pane = PaneResize::new(160, 160, Some(80));
        assert!(pane.on_mouse_down(PaneMouseButton::Left, 1_000));
        // From the left edge: from_mouse(0) = 159, clamped to the 116 upper
        // bound of a 160-wide panel (`clamp_session_pane_width`).
        assert!(pane.on_mouse_drag(0));
        assert_eq!(pane.preferred(), 116);
        assert!(pane.on_mouse_drag_end(0, 1_100));
        let committed = pane.last_commit().expect("a drag commits on release");
        assert_eq!(committed, 116);
        assert_eq!(pane.commits(), 1);

        let mut view = open_panel(160, 24);
        view.set_pane_resize(committed, false);
        let _ = view.render("draft", &[], false, &[]);
        assert_eq!(view.docked_pane_width(), committed, "committed width persisted");
        assert_eq!(view.presentation().sidebar_width, 116, "dock follows the commit");
        let hit = view.resize_handle_hit().unwrap();
        assert_eq!(hit.0, 160 - committed - 1, "handle follows the committed dock");

        // A narrower frame clamps the dock for display but keeps the stored
        // value, so a later wide frame restores the committed width.
        let mut narrow = open_panel(140, 24);
        narrow.set_pane_resize(committed, false);
        let _ = narrow.render("draft", &[], false, &[]);
        assert_eq!(narrow.presentation().sidebar_width, 96, "display clamp");
        assert_eq!(narrow.docked_pane_width(), committed, "stored value survives");

        // A cancelled drag commits nothing and leaves the persisted width.
        assert!(pane.on_mouse_down(PaneMouseButton::Left, 2_000));
        pane.cancel();
        assert_eq!(pane.last_commit(), Some(committed));
        assert!(!pane.double_click_armed(2_001), "cancel clears the double-click latch");
    }
}
